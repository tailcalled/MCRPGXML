//! Fields of blocks (docs/SCRIPT.md): `powered` and `open` are attributes and members of the blocks
//! that have them (the table: `crate::version::moving`), `locked` of containers; an error on any other.
//! In code they are the block's own: only a `ref` or `#id` naming the block itself has them (user,
//! 2026-12-10), never an element holding one nor a component, even one whose root is the block.

use super::env::Origin;
use super::expr::one_element;
use super::types::Ty;
use super::{Checker, TagTarget, fields};
use crate::syntax::ast::{Expr, Ident, Registry};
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

    /// `m` is a block's field (`locked`, `open`, `powered`) read or assigned on an element of type
    /// `bt`: only the vanilla block itself has it, never an element holding one (a `<group>`, a
    /// `<room>`) nor a component, even one whose root is that block (refs stay private; a
    /// component exposes it with a state of its own). Where neither the element nor its
    /// component is known (a `ref Prop` param, `x.children`), the script compiler checks.
    pub(super) fn has_block_state(&mut self, bt: &Ty, m: &Ident) {
        let Some(et) = one_element(bt) else {
            return;
        };
        let target = match et.el {
            Some(r) => self.tables[r.file.0 as usize]
                .elements
                .get(&r.node)
                .map(|i| i.target.clone()),
            None => et
                .comp
                .filter(|c| self.env.comp(*c).origin == Origin::User)
                .map(TagTarget::Component),
        };
        match target {
            Some(TagTarget::Vanilla {
                registry: Registry::Block,
                id,
                ..
            }) => self.block_has(&id, &m.name, m.span),
            Some(TagTarget::Component(c)) => {
                let name = self.env.comp(c).name.clone();
                self.error(
                    Diagnostic::error(m.span, fields::through_component(&name, &m.name))
                        .note(fields::expose_note(&m.name)),
                );
            }
            Some(TagTarget::Native(c)) => {
                let tag = self.env.comp(c).name.clone();
                self.error(
                    Diagnostic::error(m.span, fields::not_a_block(&format!("`<{tag}>`"), &m.name))
                        .note(fields::name_the_block(&m.name)),
                );
            }
            _ => {}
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
