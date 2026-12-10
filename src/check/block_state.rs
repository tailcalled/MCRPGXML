//! Fields of blocks (docs/SCRIPT.md): `powered` and `open` are attributes and members of the blocks
//! that have them (the table: `crate::version::moving`), `locked` of containers; an error on any other.

use super::expr::one_element;
use super::types::{ElementRef, Ty};
use super::{Checker, TagTarget, fields};
use crate::syntax::ast::{Expr, Ident, Item, Node, Registry};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::{FileId, Span};
use crate::version::moving;

impl Checker<'_> {
    /// `name` is written on, or read of, the vanilla block `id`: an error if it is a block's state
    /// and this block hasn't got it.
    pub(super) fn block_has(&mut self, id: &str, name: &str, at: Span) {
        // A lock: containers have one.
        if name == "locked" {
            let slots = crate::world::BlockState::parse(id)
                .ok()
                .and_then(|s| crate::version::chunk::block_entity_slots(s.id()));
            if slots.is_none_or(|n| n == 0) {
                self.error(Diagnostic::error(
                    at,
                    format!("`<{id}>` has no `locked`: containers (chests, barrels, shulker boxes...) have it"),
                ));
            }
            return;
        }
        let Some((_, who)) = moving::WHO.iter().find(|(f, _)| *f == name) else {
            return;
        };
        let has = moving::moving(id);
        if has.is_some_and(|m| m.field == name) {
            return;
        }
        let mut d = Diagnostic::error(at, format!("`<{id}>` has no `{name}`: {who} have it"));
        if let Some(m) = has {
            d = d.note(format!("did you mean `{}`?", m.field));
        } else if moving::answers_a_hand(id) {
            d = d.note(format!(
                "a `{id}` moves for a moment and goes back by itself: say what it does with `on:use={{...}}`"
            ));
        }
        self.error(d);
    }

    /// `m` is a block's state read (or assigned) on an element of type `bt`: where the element is
    /// known, it must be such a block, or a component that is one.
    pub(super) fn has_block_state(&mut self, bt: &Ty, m: &Ident) {
        let Some(r) = one_element(bt).and_then(|et| et.el) else {
            return;
        };
        match self.root_of(r, 0) {
            Some(TagTarget::Vanilla {
                registry: Registry::Block,
                id,
                ..
            }) => self.block_has(&id, &m.name, m.span),
            // A lock is the container's own, never that of an element holding one (user,
            // 2026-12-08): a native element (`<group>`, `<room>`) or a component rooted in one.
            Some(TagTarget::Native(_)) if m.name == "locked" => {
                let tag = self.tables[r.file.0 as usize]
                    .elements
                    .get(&r.node)
                    .map_or_else(String::new, |i| self.tag_name(&i.target));
                self.error(
                    Diagnostic::error(
                        m.span,
                        format!("`<{tag}>` isn't a container: `locked` is a container's own (`<chest>`, `<barrel>`, a shulker box...), not that of an element holding one"),
                    )
                    .note("give the container itself a `ref` (`<chest ref=\"box\">`) and write `box.locked`"),
                );
            }
            _ => {}
        }
    }

    /// The tag an element target is written as (for messages).
    fn tag_name(&self, t: &TagTarget) -> String {
        match t {
            TagTarget::Component(c) | TagTarget::Native(c) => self.env.comp(*c).name.clone(),
            TagTarget::Vanilla { id, .. } => id.clone(),
            TagTarget::Placeholder(n) => n.clone(),
            TagTarget::Error => String::new(),
        }
    }

    /// What an element is, through the components rooted in another element: a vanilla or
    /// native element (`None`: not known, e.g. a component rooted in an `{% if %}`).
    fn root_of(&self, r: ElementRef, depth: usize) -> Option<TagTarget> {
        let info = self.tables[r.file.0 as usize].elements.get(&r.node)?;
        match &info.target {
            t @ (TagTarget::Vanilla { .. } | TagTarget::Native(_)) => Some(t.clone()),
            TagTarget::Component(c) if depth < 16 => {
                let comp = self.env.comp(*c);
                let items = &self.prog.files.get(comp.file.0 as usize)?.items;
                let Item::Component(ac) = items.get(comp.item?)? else {
                    return None;
                };
                let Some(Node::Element(root)) = &ac.markup else {
                    return None;
                };
                let root = ElementRef {
                    file: comp.file,
                    node: root.id,
                };
                self.root_of(root, depth + 1)
            }
            _ => None,
        }
    }

    /// Whether `target` is a block's state being assigned (`valve.powered = false;`).
    pub(super) fn assigns_block(&self, file: FileId, target: &Expr) -> bool {
        matches!(
            self.tables[file.0 as usize].names.get(&target.id),
            Some(super::NameRef::Native(n)) if fields::is_block_field(n)
        )
    }
}
