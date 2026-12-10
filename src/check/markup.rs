//! Markup: component kinds, type-directed tag resolution, `ref`/`#id`/`slot`, attributes and
//! children.
//!
//! A tag resolves by what its slot expects (LANGUAGE.md §4): a user component (visible from the
//! file), a native element (`<room>`), or a vanilla id whose registry fits the slot (`<chest/>`
//! is the item in an item slot and the block in a room). `item:`/`block:`/`entity:` force a
//! registry. Where several registries fit and nothing decides (a component's root), the error
//! suggests the prefixed forms. Under a placeholder (expected type unknown), blocks win over
//! entities over items, silently: nothing better is known yet.
//!
//! Children go to the `children` param, or to the param named by `slot=`, and must fit its
//! type. `<group>` is transparent: its children are checked against what its parent expects,
//! and its type is the union of its children's types ([`Checker::group_type`]).

use std::collections::{BTreeMap, BTreeSet};

use super::env::{DeclRef, FIXED_ATTRS, Origin};
use super::expr::Scope;
use super::places::{self, Ctx, Elem, Sink};
use super::suggest;
use super::types::*;
use super::{AttrTarget, Checker, ElementInfo, TagTarget};
use crate::syntax::ast::{self, AttrValue, Item, Node, NodeId, Registry};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::{FileId, Span};
use crate::version::registries::RegistryKind;

/// The vanilla id of a text display, and the params only it takes (prelude `vanilla entity`).
const TEXT_DISPLAY: &str = "text_display";
const TEXT_DISPLAY_PARAMS: [&str; 5] = ["text", "billboard", "background", "see_through", "shown"];

/// The registry a vanilla tag can come from, and the kind its elements have.
pub fn registry_kind(r: Registry) -> (RegistryKind, &'static str) {
    match r {
        Registry::Block => (RegistryKind::Block, "Prop"),
        Registry::Item => (RegistryKind::Item, "Item"),
        Registry::Entity => (RegistryKind::Entity, "Entity"),
    }
}

/// Preference when nothing decides between registries (under a placeholder).
const REGISTRY_PREFERENCE: [Registry; 3] = [Registry::Block, Registry::Entity, Registry::Item];

/// The root element of a component or test markup (through a root `{% if %}`'s first branch).
pub(super) fn root_element(node: &ast::Node) -> Option<&ast::Element> {
    match node {
        Node::Element(e) => Some(e),
        Node::If(i) => i
            .branches
            .first()
            .and_then(|(_, body)| body.iter().find_map(root_element)),
        _ => None,
    }
}

/// The plain text of a string attribute (`ref="x"`), if it is one.
fn plain_attr(a: &ast::Attr) -> Option<String> {
    match &a.value {
        AttrValue::Str(s) => s.as_plain(),
        _ => None,
    }
}

impl<'a> Checker<'a> {
    /// The markup of a user component or test.
    pub(super) fn comp_markup(&self, c: CompId) -> Option<&'a ast::Node> {
        let comp = self.env.comp(c);
        let item = comp.item?;
        match &self.file(comp.file).items[item] {
            Item::Component(x) => x.markup.as_ref(),
            Item::Test(t) => t.markup.as_ref(),
            _ => None,
        }
    }

    /// The expressions of component `c`'s `fn build`, in source order (outermost ones): the
    /// element values among them are what it may place (`place(<lamppost/>, ...)`).
    pub(super) fn build_exprs(&self, c: CompId) -> Vec<&'a ast::Expr> {
        let comp = self.env.comp(c);
        let mut out = Vec::new();
        let Some(Item::Component(x)) = comp.item.map(|i| &self.file(comp.file).items[i]) else {
            return out;
        };
        for m in &x.members {
            if let ast::Member::Fn(f) = m
                && f.name.name == "build"
            {
                block_exprs(&f.body, &mut out);
            }
        }
        out
    }

    /// The elements written inside an element, in the same markup: its children (through
    /// `{% for %}`, `{% if %}`, `{% pick %}`) and the elements given as attribute values
    /// (`post={<lamppost/>}`), and theirs. An event fired at one of them goes out through the
    /// element around them (LANGUAGE.md §9).
    fn written_inside<'e>(nodes: &'e [Node], attrs: &'e [ast::Attr]) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<&Node> = nodes.iter().collect();
        let mut values: Vec<&ast::Element> = Vec::new();
        let given = |attrs: &'e [ast::Attr], values: &mut Vec<&'e ast::Element>| {
            for a in attrs {
                if let AttrValue::Expr(x) = &a.value {
                    super::flow::walk(x, &mut |e| {
                        if let ast::ExprKind::Element(el) = &e.kind {
                            values.push(el);
                        }
                    });
                }
            }
        };
        given(attrs, &mut values);
        loop {
            if let Some(el) = values.pop() {
                out.push(el.id);
                stack.extend(&el.children);
                given(&el.attrs, &mut values);
                continue;
            }
            let Some(n) = stack.pop() else {
                break;
            };
            match n {
                Node::Element(e) => {
                    out.push(e.id);
                    stack.extend(&e.children);
                    given(&e.attrs, &mut values);
                }
                Node::For(f) => stack.extend(&f.body),
                Node::If(i) => {
                    for (_, b) in &i.branches {
                        stack.extend(b);
                    }
                    stack.extend(i.else_body.iter().flatten());
                }
                Node::Pick(p) => {
                    for b in &p.branches {
                        stack.extend(&b.body);
                    }
                }
                Node::Text(_) | Node::Expr(_) => {}
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Whether component `c`'s `fn build` reads its param `name`: an expression in the build
    /// whose name resolved to that param (a local that shadows it doesn't count; a `let`
    /// computed from it is a read where it is computed). A build with a `when ... changes`
    /// block may keep its blocks up to date itself (docs/SCRIPT.md, "What a build may read"):
    /// left to `build`. Reads through other functions are left to `build` too.
    fn build_reads_param(&self, c: CompId, name: &str) -> bool {
        let comp = self.env.comp(c);
        if comp.param(name).is_none() {
            return false;
        }
        let Some(Item::Component(x)) = comp.item.map(|i| &self.file(comp.file).items[i]) else {
            return false;
        };
        if ast::whens(&x.members)
            .iter()
            .any(|(w, _)| w.changes.is_some())
        {
            return false;
        }
        let mut exprs = Vec::new();
        for m in &x.members {
            if let ast::Member::Fn(f) = m
                && f.name.name == "build"
            {
                block_exprs(&f.body, &mut exprs);
            }
        }
        self.names_param(comp.file, c, name, &exprs)
    }

    /// Whether component `c`'s markup reads its param `name` (an attribute, `{...}`, a
    /// template, text, an element value in it), by resolved names.
    fn markup_reads_param(&self, c: CompId, name: &str) -> bool {
        let comp = self.env.comp(c);
        if comp.param(name).is_none() {
            return false;
        }
        let Some(markup) = self.comp_markup(c) else {
            return false;
        };
        let mut exprs = Vec::new();
        node_exprs(markup, &mut exprs);
        self.names_param(comp.file, c, name, &exprs)
    }

    /// Whether an expression in `exprs` (or in one) resolved to param `name` of `c`.
    fn names_param(&self, file: FileId, c: CompId, name: &str, exprs: &[&ast::Expr]) -> bool {
        let names = &self.tables[file.0 as usize].names;
        let mut found = false;
        for e in exprs {
            visit_expr(e, &mut |x| {
                if matches!(names.get(&x.id), Some(super::NameRef::Param(d, p)) if *d == c && p == name)
                {
                    found = true;
                }
            });
        }
        found
    }

    /// Checks deferred until every name is resolved ([`Self::check_scripts`] resolves the
    /// builds'): a value reaching a param, which is an error only if the component reads it
    /// there.
    pub(super) fn check_param_reaches(&mut self) {
        for (c, name, build, d) in std::mem::take(&mut self.pending_param_reads) {
            let reads = if build {
                self.build_reads_param(c, &name)
            } else {
                self.markup_reads_param(c, &name)
            };
            if reads {
                self.error(d);
            }
        }
    }

    /// A read of an `int` or `real` state in `e` (directly, not through a call), as words
    /// for an error.
    fn number_state_read(&self, file: FileId, e: &ast::Expr) -> Option<String> {
        use ast::ExprKind;
        let rec = |x: &ast::Expr| self.number_state_read(file, x);
        match &e.kind {
            ExprKind::Name(_) | ExprKind::Member(..) => {
                if let Some(super::NameRef::State(c, s)) =
                    self.tables[file.0 as usize].names.get(&e.id)
                    && let Some(st) = self.env.comp(*c).states.get(s)
                    && matches!(&st.ty, Ty::Int | Ty::Real)
                {
                    return Some(format!("the state `{s}`"));
                }
                match &e.kind {
                    ExprKind::Member(b, _) => rec(b),
                    _ => None,
                }
            }
            ExprKind::Paren(x) | ExprKind::Unary(_, x) => rec(x),
            ExprKind::Binary(_, a, b) => rec(a).or_else(|| rec(b)),
            ExprKind::If(c, a, b) => rec(c).or_else(|| rec(a)).or_else(|| rec(b)),
            _ => None,
        }
    }

    pub(super) fn user_comps(&self) -> Vec<CompId> {
        (0..self.env.comps.len())
            .map(|i| CompId(i as u32))
            .filter(|c| matches!(self.env.comp(*c).origin, Origin::User | Origin::Test))
            .collect()
    }

    // ===================== pass 2: kinds =====================

    pub(super) fn compute_kinds(&mut self) {
        let comps = self.user_comps();
        for c in comps {
            let mut visiting = BTreeSet::new();
            let k = self.kind_of(c, &mut visiting);
            self.env.comps[c.0 as usize].kind = k;
        }
    }

    fn kind_of(&mut self, c: CompId, visiting: &mut BTreeSet<CompId>) -> Ty {
        let comp = self.env.comp(c);
        if comp.origin != Origin::User {
            return comp.kind.clone();
        }
        if !matches!(comp.kind, Ty::Unknown) {
            return comp.kind.clone();
        }
        if let Some(k) = &comp.declared_kind {
            return k.clone();
        }
        let file = comp.file;
        let Some(root) = self.comp_markup(c).and_then(root_element) else {
            return Ty::Unknown;
        };
        if !visiting.insert(c) {
            return Ty::Unknown; // a cycle; reported where it is placed
        }
        let k = match self.resolve_tag(file, &root.name, None, false, Some(root)) {
            TagTarget::Component(d) => self.kind_of(d, visiting),
            // A group-rooted component (`square`) is whatever its group holds, without the
            // children's own components (it is an element of this one).
            TagTarget::Native(n) if self.is_transparent(n) => {
                match self.group_type(c, file, root, &Ty::Unknown, visiting) {
                    Some(t) => strip_elements(&t),
                    None => Ty::nothing(),
                }
            }
            TagTarget::Native(n) => self.env.comp(n).kind.clone(),
            TagTarget::Vanilla { registry, .. } => self.env.kind_named(registry_kind(registry).1),
            TagTarget::Placeholder(_) | TagTarget::Error => Ty::Unknown,
        };
        visiting.remove(&c);
        k
    }

    pub(super) fn is_transparent(&self, c: CompId) -> bool {
        let comp = self.env.comp(c);
        comp.origin == Origin::Native && comp.name == "group"
    }

    /// The type of a `<group>`: the union of its children's types (through `{% for %}`,
    /// `{% if %}` and `{% pick %}`, and nested groups), the same whether it spills into its
    /// parent or lays out a box. `expected`: what the group's parent expects of its children
    /// (it decides between registries, as when the children are resolved). A `{name}` child
    /// naming a param of `owner` (`{children}`) holds that param's elements; another
    /// expression child is unknown (`Unknown`, which fits anywhere), and text adds nothing.
    /// `None`: no children at all.
    pub(super) fn group_type(
        &mut self,
        owner: CompId,
        file: FileId,
        el: &ast::Element,
        expected: &Ty,
        visiting: &mut BTreeSet<CompId>,
    ) -> Option<Ty> {
        let mut types: Vec<Ty> = Vec::new();
        let mut nodes: Vec<&ast::Node> = el.children.iter().rev().collect();
        while let Some(n) = nodes.pop() {
            match n {
                Node::Element(e) if super::text::is_text_element(e) => {}
                Node::Element(e) => {
                    if let Some(t) = self.child_type(owner, file, e, expected, visiting) {
                        types.push(t);
                    }
                }
                Node::For(f) => nodes.extend(f.body.iter().rev()),
                Node::If(i) => {
                    let mut all: Vec<&ast::Node> = Vec::new();
                    for (_, b) in &i.branches {
                        all.extend(b);
                    }
                    all.extend(i.else_body.iter().flatten());
                    nodes.extend(all.into_iter().rev());
                }
                Node::Pick(p) => {
                    let all: Vec<&ast::Node> = p.branches.iter().flat_map(|b| &b.body).collect();
                    nodes.extend(all.into_iter().rev());
                }
                Node::Expr(x) => match &x.kind {
                    ast::ExprKind::Name(id) => {
                        if let Some(p) = self.env.comp(owner).param(&id.name) {
                            let t = p.ty.slot_elem();
                            if t.is_lenient()
                                || t.alternatives().iter().any(|a| matches!(a, Ty::Elem(_)))
                            {
                                types.push(t);
                            }
                        } else {
                            types.push(Ty::Unknown);
                        }
                    }
                    ast::ExprKind::Element(e) => {
                        if let Some(t) = self.child_type(owner, file, e, expected, visiting) {
                            types.push(t);
                        }
                    }
                    _ => types.push(Ty::Unknown),
                },
                Node::Text(_) => {}
            }
        }
        self.env.kind_tree.union_of(&types)
    }

    /// The type of one element inside a group, for [`Self::group_type`] (`None`: an empty
    /// nested group).
    fn child_type(
        &mut self,
        owner: CompId,
        file: FileId,
        e: &ast::Element,
        expected: &Ty,
        visiting: &mut BTreeSet<CompId>,
    ) -> Option<Ty> {
        let target = self.resolve_tag(file, &e.name, Some(expected), false, Some(e));
        Some(match target {
            TagTarget::Component(d) => with_comp(&self.kind_of(d, visiting), d),
            TagTarget::Native(n) if self.is_transparent(n) => {
                return self.group_type(owner, file, e, expected, visiting);
            }
            TagTarget::Native(n) => with_comp(&self.env.comp(n).kind, n),
            TagTarget::Vanilla { registry, sig, .. } => {
                with_comp(&self.env.kind_named(registry_kind(registry).1), sig)
            }
            TagTarget::Placeholder(_) => Ty::Unknown,
            TagTarget::Error => Ty::Error,
        })
    }

    // ===================== tag resolution =====================

    /// Resolves a tag name given what its slot expects (`None`: nothing expected, e.g. a root).
    /// Reports problems only if `report`.
    pub(super) fn resolve_tag(
        &mut self,
        file: FileId,
        tag: &ast::TagName,
        expected: Option<&Ty>,
        report: bool,
        el: Option<&ast::Element>,
    ) -> TagTarget {
        let parts = &tag.path.parts;
        // `item:x`, `block:x`, `entity:x`
        if let Some(prefix) = &tag.registry {
            let id = parts[0].name.clone();
            let (rk, _) = registry_kind(prefix.registry);
            if !rk.contains(&id) {
                if report {
                    let mut d = Diagnostic::error(
                        tag.span,
                        format!("unknown {} id `{id}` in `<{}>`", rk.noun(), tag.text()),
                    );
                    if let Some(s) = suggest::did_you_mean(&id, rk.ids().iter().copied()) {
                        d = d.note(s);
                    }
                    self.error(d);
                }
                return TagTarget::Error;
            }
            return TagTarget::Vanilla {
                registry: prefix.registry,
                sig: self.env.vanilla_sig(prefix.registry),
                id,
            };
        }
        // `lamp.wayshrine`
        if parts.len() > 1 {
            let alias = self.env.scopes[file.0 as usize]
                .aliases
                .get(&parts[0].name)
                .copied();
            let Some((target, _)) = alias else {
                if report {
                    let aliases: Vec<String> = self.env.scopes[file.0 as usize]
                        .aliases
                        .keys()
                        .cloned()
                        .collect();
                    self.error(
                        Diagnostic::error(
                            tag.span,
                            format!("`{}` in `<{}>` is not an import alias", parts[0].name, tag.text()),
                        )
                        .note(format!(
                            "a dotted tag is `<alias.component>`, after `import \"file.rml\" as alias;`; this file's aliases: {}",
                            suggest::list(&aliases, 10)
                        )),
                    );
                }
                return TagTarget::Error;
            };
            if parts.len() == 2
                && let Some(DeclRef::Comp(c)) =
                    self.lookup_own(target, &parts[1].name, |d| matches!(d, DeclRef::Comp(_)))
            {
                return TagTarget::Component(c);
            }
            if report {
                let names = self.own_comp_names(target);
                let mut d = Diagnostic::error(
                    tag.span,
                    format!(
                        "`{}` declares no component `{}`",
                        self.prog.sources.get(target).path.display(),
                        parts[1..]
                            .iter()
                            .map(|p| p.name.as_str())
                            .collect::<Vec<_>>()
                            .join(".")
                    ),
                );
                if let Some(s) =
                    suggest::did_you_mean(&parts[1].name, names.iter().map(String::as_str))
                {
                    d = d.note(s);
                }
                self.error(d);
            }
            return TagTarget::Error;
        }
        let name = parts[0].name.as_str();
        match self.lookup_decl(file, name, |d| matches!(d, DeclRef::Comp(_))) {
            Ok(Some(DeclRef::Comp(c))) => return TagTarget::Component(c),
            Err(cands) => {
                if report {
                    self.report_ambiguous(tag.span, name, &cands);
                }
                return TagTarget::Error;
            }
            _ => {}
        }
        if let Some(n) = self.env.native_comp(name) {
            return TagTarget::Native(n);
        }
        let present: Vec<Registry> = Registry::ALL
            .into_iter()
            .filter(|r| registry_kind(*r).0.contains(name))
            .collect();
        if !present.is_empty() {
            let fitting: Vec<Registry> = match expected {
                None => present.clone(),
                Some(e) if e.is_lenient() => present.clone(),
                Some(e) => present
                    .iter()
                    .copied()
                    .filter(|r| {
                        // Where an element in the world is expected the tag still resolves,
                        // and the mismatch is reported as one.
                        let e = super::types::with_refs(e, false);
                        self.env.fits(&self.env.kind_named(registry_kind(*r).1), &e)
                    })
                    .collect(),
            };
            let chosen = match (expected, fitting.len()) {
                (_, 1) => fitting[0],
                // Nothing fits: take the first; the slot check reports the mismatch.
                (_, 0) => present[0],
                (Some(e), _) if e.is_lenient() => REGISTRY_PREFERENCE
                    .into_iter()
                    .find(|r| fitting.contains(r))
                    .unwrap_or(fitting[0]),
                (_, _) => {
                    if report {
                        let forms: Vec<String> = fitting
                            .iter()
                            .map(|r| {
                                format!(
                                    "`<{}:{name}>` ({})",
                                    r.prefix(),
                                    registry_kind(*r).0.noun()
                                )
                            })
                            .collect();
                        let why = match expected {
                            None => "nothing here says which one is meant".to_string(),
                            Some(e) => format!(
                                "this slot accepts `{}`, which fits more than one",
                                self.env.show(e)
                            ),
                        };
                        self.error(
                            Diagnostic::error(
                                tag.span,
                                format!(
                                    "`<{name}>` is ambiguous: there is a vanilla {}",
                                    fitting
                                        .iter()
                                        .map(|r| registry_kind(*r).0.noun())
                                        .collect::<Vec<_>>()
                                        .join(" and a vanilla ")
                                ),
                            )
                            .note(why)
                            .note(format!("write {}", forms.join(" or "))),
                        );
                    }
                    return TagTarget::Error;
                }
            };
            return TagTarget::Vanilla {
                registry: chosen,
                sig: self.env.vanilla_sig(chosen),
                id: name.to_string(),
            };
        }
        // Unknown: a typo of something defined is an error; anything else is a placeholder.
        let mut cands = self.visible_names(file, |d| matches!(d, DeclRef::Comp(_)));
        cands.extend(
            self.env
                .comps
                .iter()
                .filter(|c| c.origin == Origin::Native)
                .map(|c| c.name.clone()),
        );
        // A near-miss is a typo only if everything written on the element fits the near
        // component (`<hil rise={10}/>`); otherwise it's a new name (`<hall pillars={2x3}>`:
        // `hill` has no `pillars`), a placeholder that still suggests the near one.
        let near = suggest::nearest(name, cands.iter().map(String::as_str)).map(str::to_string);
        if let Some(near) = &near {
            let fits = match (el, self.comp_named(file, near)) {
                (Some(el), Some(c)) => self.written_fits(file, el, c),
                _ => true,
            };
            if fits {
                if report {
                    self.error(
                        Diagnostic::error(tag.span, format!("unknown component `<{name}>`"))
                            .note(format!("did you mean `<{near}>`?"))
                            .note(format!(
                                "taken as a typo because everything written on it fits `<{near}>`; a new component this close in spelling must be defined first"
                            )),
                    );
                }
                return TagTarget::Error;
            }
        }
        if report {
            let key = format!("component `{name}`");
            let first = !self.placeholders.contains_key(&key);
            self.placeholder(key, tag.span, format!("component `<{name}>`"));
            if let (true, Some(n)) = (first, &near) {
                let d = self.diags.last_mut().expect("just pushed");
                d.notes.push(format!(
                    "did you mean `<{n}>`? not taken as a typo: what is written on it doesn't fit `<{n}>`"
                ));
            }
        }
        TagTarget::Placeholder(name.to_string())
    }

    /// The component `name` names from `file` (a visible user component or a native).
    fn comp_named(&self, file: FileId, name: &str) -> Option<CompId> {
        match self.lookup_decl(file, name, |d| matches!(d, DeclRef::Comp(_))) {
            Ok(Some(DeclRef::Comp(c))) => Some(c),
            _ => self.env.native_comp(name),
        }
    }

    /// Whether everything written on `el` fits component `c`: each attribute is one of its
    /// params (or anything, if it forwards `..rest`), a placement, a fixed attribute or a
    /// declared property; `slot="x"` children name its params; other children need its
    /// `children` param. Event handlers (`on:`) fit anything.
    fn written_fits(&self, file: FileId, el: &ast::Element, c: CompId) -> bool {
        let comp = self.env.comp(c);
        let props = self.visible_names(file, |d| matches!(d, DeclRef::Prop(_)));
        let attrs_fit = el.attrs.iter().all(|a| {
            if a.name.prefix.is_some() {
                return true;
            }
            let n = a.name.text();
            comp.rest.is_some()
                || comp.param(&n).is_some()
                || self.env.placements.contains_key(&n)
                || FIXED_ATTRS.contains(&n.as_str())
                || props.contains(&n)
        });
        let takes_children = comp.param("children").is_some();
        let children_fit = el.children.iter().all(|ch| match ch {
            Node::Text(t) => t.as_plain().is_some_and(|s| s.trim().is_empty()) || takes_children,
            Node::Element(e) => {
                match e
                    .attrs
                    .iter()
                    .find(|a| a.name.prefix.is_none() && a.name.text() == "slot")
                    .and_then(plain_attr)
                {
                    Some(slot) => comp.param(&slot).is_some(),
                    None => takes_children,
                }
            }
            _ => takes_children,
        });
        attrs_fit && children_fit
    }

    fn own_comp_names(&self, file: FileId) -> Vec<String> {
        self.env.scopes[file.0 as usize]
            .own
            .iter()
            .filter(|(_, ds)| ds.iter().any(|d| matches!(d, DeclRef::Comp(_))))
            .map(|(n, _)| n.clone())
            .collect()
    }

    /// The type an element with this target has. A `<group>`'s is its children's
    /// ([`Self::group_type`]); this gives `Unknown` for it until they are resolved.
    fn target_type(&self, t: &TagTarget, el: ElementRef) -> Ty {
        let elem = |k: &Ty, comp: Option<CompId>| {
            map_elements(k, |e| ElemTy {
                kind: e.kind,
                comp,
                el: Some(el),
                is_ref: false,
            })
        };
        match t {
            TagTarget::Component(c) => elem(&self.env.comp(*c).kind, Some(*c)),
            TagTarget::Native(n) if self.is_transparent(*n) => Ty::Unknown,
            TagTarget::Native(n) => elem(&self.env.comp(*n).kind, Some(*n)),
            TagTarget::Vanilla { registry, sig, .. } => {
                elem(&self.env.kind_named(registry_kind(*registry).1), Some(*sig))
            }
            TagTarget::Placeholder(_) => Ty::Unknown,
            TagTarget::Error => Ty::Error,
        }
    }

    /// The signature (component) behind a target, if it has one.
    fn target_sig(t: &TagTarget) -> Option<CompId> {
        match t {
            TagTarget::Component(c) | TagTarget::Native(c) => Some(*c),
            TagTarget::Vanilla { sig, .. } => Some(*sig),
            _ => None,
        }
    }

    /// `<x>` as a person would describe it: `<chest>` (a block), `<lamp_column>` (Prop).
    pub(super) fn describe_element(&self, el: &ast::Element, t: &TagTarget, ty: &Ty) -> String {
        match t {
            TagTarget::Vanilla { registry, .. } => format!(
                "`<{}>` (a vanilla {}, kind {})",
                el.name.text(),
                registry_kind(*registry).0.noun(),
                self.env.show(ty)
            ),
            _ => format!("`<{}>` ({})", el.name.text(), self.env.show(ty)),
        }
    }

    // ===================== pass 3: resolve every element =====================

    pub(super) fn resolve_all_markup(&mut self) {
        for c in self.user_comps() {
            for e in self.build_exprs(c) {
                self.declare_value_ids(c, self.env.comp(c).file, e);
            }
            let Some(root) = self.comp_markup(c) else {
                continue;
            };
            let expected = self.env.comp(c).declared_kind.clone();
            let file = self.env.comp(c).file;
            if let Some(Ty::Elem(_)) = &expected {
                self.resolve_node(c, file, root, expected.as_ref(), None, None);
            } else {
                self.resolve_node(c, file, root, None, None, None);
            }
            if let Node::If(i) = root {
                for (_, body) in &i.branches {
                    self.check_single_root(body);
                }
                if let Some(b) = &i.else_body {
                    self.check_single_root(b);
                }
            }
        }
    }

    fn check_single_root(&mut self, body: &[Node]) {
        let n = body
            .iter()
            .filter(|n| matches!(n, Node::Element(_)))
            .count();
        let other = body.iter().find(|n| !matches!(n, Node::Element(_)));
        if n > 1 || other.is_some() {
            let span = other.map(Node::span).unwrap_or_else(|| body[1].span());
            self.error(
                Diagnostic::error(
                    span,
                    "a root `{% if %}` holds exactly one element in each branch",
                )
                .note(
                    "the component's kind is the kind of that element; wrap several in one element",
                ),
            );
        }
    }

    /// Resolves a markup node's elements. `expected` is what the slot accepts (`None`: nothing
    /// expected; `Some(Unknown)`: under a placeholder). `slot_parent` is the element whose
    /// children these are.
    fn resolve_node(
        &mut self,
        owner: CompId,
        file: FileId,
        node: &'a Node,
        expected: Option<&Ty>,
        parent: Option<&ParentSlots>,
        value: Option<bool>,
    ) {
        match node {
            // Styled text: checked as text, not resolved as an element (`super::text`).
            Node::Element(el) if super::text::is_text_element(el) => {}
            Node::Element(el) => {
                let exp = match parent {
                    Some(p) => p.expect_for(self, el),
                    None => expected.cloned(),
                };
                self.resolve_element(owner, file, el, exp.as_ref(), value);
            }
            Node::For(f) => {
                for n in &f.body {
                    self.resolve_node(owner, file, n, expected, parent, value);
                }
            }
            Node::If(i) => {
                for (_, body) in &i.branches {
                    for n in body {
                        self.resolve_node(owner, file, n, expected, parent, value);
                    }
                }
                for n in i.else_body.iter().flatten() {
                    self.resolve_node(owner, file, n, expected, parent, value);
                }
            }
            Node::Pick(p) => {
                for b in &p.branches {
                    for n in &b.body {
                        self.resolve_node(owner, file, n, expected, parent, value);
                    }
                }
            }
            // An element value in markup (`{<x id="a"/>}`): its ids are declared now, so uses
            // anywhere find them; the value itself is resolved when its expression is checked.
            Node::Expr(e) if value.is_none() => self.declare_value_ids(owner, file, e),
            Node::Text(_) | Node::Expr(_) => {}
        }
    }

    /// Resolves one element (and its subtree) and checks it fits `expected`. `value_ctx`:
    /// `None` for an element of markup; `Some(id_ok)` for an element written as an expression
    /// value (or inside one), which can't have a `ref`, and has an `id` only where it is placed
    /// with what it is given to (`id_ok`: in markup, `post={<lamppost id="x"/>}`), not where
    /// code makes it at run time (`spawn_near(boss, <x/>)`).
    pub(super) fn resolve_element(
        &mut self,
        owner: CompId,
        file: FileId,
        el: &'a ast::Element,
        expected: Option<&Ty>,
        value_ctx: Option<bool>,
    ) -> Ty {
        let value = value_ctx.is_some();
        let build = self.in_build;
        let r = ElementRef { file, node: el.id };
        self.elements.insert(r, el);
        let target = self.resolve_tag(file, &el.name, expected, true, Some(el));
        let group = matches!(target, TagTarget::Native(n) if self.is_transparent(n));
        let mut ty = self.target_type(&target, r);
        self.tab(file).elements.insert(
            el.id,
            ElementInfo {
                target: target.clone(),
                ty: ty.clone(),
                owner,
            },
        );
        // A record goes anywhere an element does (it takes no space), except where the
        // slot names the record types it holds (`children: [step | reward]`).
        let typed = expected.is_some_and(|e| {
            let inner = e.slot_elem();
            inner.alternatives().iter().any(|t| {
                matches!(t.slot_elem(), Ty::Elem(x) if x.comp.is_some() && self.is_record_kind(&Ty::Elem(x.clone())))
            })
        });
        let anywhere = !value && !typed && e_holds_elements(expected);
        // A group's children are checked one by one against what its parent expects.
        if let Some(e) = expected
            && !group
            && !ty
                .alternatives()
                .iter()
                .all(|t| self.env.fits(t, e) || (anywhere && self.is_record_kind(t)))
        {
            let found = self.describe_element(el, &target, &ty);
            let mut d = self.ref_mismatch(&ty, e, el.name.span).unwrap_or_else(|| {
                Diagnostic::error(
                    el.name.span,
                    format!("{found} can't go here: expected `{}`", self.env.show(e)),
                )
                .note(format!("allowed here: {}", self.allowed_text(e)))
            });
            if value && *e == Ty::Id(crate::version::registries::RegistryKind::Item) {
                d = d.note(format!(
                    "items are matched by identity, so `has`, `count`, `holds` and `take` take an item type: its bare name (`{}`), not an element, whose params would be ignored",
                    el.name.text()
                ));
            }
            self.error(d);
        }
        if value && let Some(sp) = el.spreads.first() {
            self.error(
                Diagnostic::error(
                    sp.span,
                    "an element written as a value can't spread `..rest`",
                )
                .note("a component forwards its attributes to elements of its own markup, not to values"),
            );
        }
        for a in &el.attrs {
            if a.name.prefix.is_some() || a.name.path.len() != 1 {
                continue;
            }
            let name = a.name.path[0].name.as_str();
            if name != "ref" && name != "id" {
                continue;
            }
            let Some(text) = plain_attr(a) else {
                self.error(
                    Diagnostic::error(
                        a.span,
                        format!("`{name}` takes a plain name in quotes: `{name}=\"lamp\"`"),
                    )
                    .note("names are fixed at compile time, so no `{...}`"),
                );
                continue;
            };
            match (value_ctx, name) {
                (Some(_), "ref") => {
                    self.error(
                        Diagnostic::error(a.span, "an element written as a value can't have `ref`")
                            .note(if build {
                                "`place` gives the placed element back: `let lamp = place(<lamppost/>, ...)`"
                            } else {
                                "a `ref` names an element of the markup it is written in; give the element an `id` instead, or write it as a slot child (`<lamppost slot=\"post\" ref=\"lamp\"/>`)"
                            }),
                    );
                    continue;
                }
                (Some(false), _) => {
                    self.error(
                        Diagnostic::error(a.span, "an element made by code can't have `id`")
                            .note("an `#id` names one placed element; an element value in code (`spawn_near(boss, <x/>)`) is made at run time, maybe many times"),
                    );
                    continue;
                }
                _ => {}
            }
            if name == "id" {
                self.declare_id(owner, file, r, &text, a);
            } else {
                self.check_script_name(&text, a.span, "ref");
                self.tab(file)
                    .attrs
                    .insert(a.id, AttrTarget::Ref(text.clone()));
                let comp = &mut self.env.comps[owner.0 as usize];
                if let Some(prev) = comp.refs.get(&text) {
                    let prev = prev.span;
                    self.error(
                        Diagnostic::error(
                            a.span,
                            format!("ref `{text}` is used twice in this component"),
                        )
                        .label(prev, "first used here"),
                    );
                } else if comp.params.iter().any(|p| p.name == text)
                    || comp.states.contains_key(&text)
                    || comp.fns.contains_key(&text)
                {
                    self.error(Diagnostic::error(
                        a.span,
                        format!("ref `{text}` has the same name as a param, state or function of this component"),
                    ));
                } else {
                    comp.refs.insert(
                        text,
                        super::env::RefInfo {
                            el: r,
                            span: a.span,
                        },
                    );
                }
            }
        }
        // Children.
        let parent = ParentSlots {
            target: target.clone(),
            transparent_expected: expected.cloned(),
            tag: el.name.text(),
        };
        for child in &el.children {
            self.resolve_node(owner, file, child, None, Some(&parent), value_ctx);
        }
        // A group is the union of its children (an empty one holds nothing).
        if group {
            let exp = expected.cloned().unwrap_or(Ty::Unknown);
            ty = match self.group_type(owner, file, el, &exp, &mut BTreeSet::new()) {
                Some(t) => map_elements(&t, |e| ElemTy {
                    el: None,
                    ..e.clone()
                }),
                None => Ty::nothing(),
            };
            if let Some(info) = self.tab(file).elements.get_mut(&el.id) {
                info.ty = ty.clone();
            }
        }
        // Element values in markup attributes (`post={<lamppost id="x"/>}`): declare their ids
        // now (see `declare_value_ids`).
        if value_ctx.is_none() {
            for a in &el.attrs {
                if let AttrValue::Expr(e) = &a.value {
                    self.declare_value_ids(owner, file, e);
                }
            }
        }
        ty
    }

    /// Declares `#id` `text` on element `r` (attribute `a`). Element values in markup are
    /// declared while resolving the markup around them and again when their expression is
    /// checked: the second time finds itself and only records the attribute.
    fn declare_id(
        &mut self,
        owner: CompId,
        file: FileId,
        r: ElementRef,
        text: &str,
        a: &ast::Attr,
    ) {
        self.tab(file)
            .attrs
            .insert(a.id, AttrTarget::Id(text.to_string()));
        match self.ids.get(text) {
            Some((prev_r, _)) if *prev_r == r => {}
            // Allowed in different branches of one `{% if %}` (`check_duplicate_ids`).
            Some(_) => {
                if !self.dup_ids.iter().any(|(_, d, _)| *d == r) {
                    self.dup_ids.push((text.to_string(), r, a.span));
                }
            }
            None => {
                self.ids.insert(text.to_string(), (r, a.span));
                self.env.comps[owner.0 as usize]
                    .ids
                    .push((text.to_string(), a.span));
            }
        }
    }

    /// Declares the `#id`s of the element values in a markup expression (and inside them),
    /// before any expression is checked, so a use earlier in the file finds them. Malformed
    /// ids are reported when the value is resolved.
    fn declare_value_ids(&mut self, owner: CompId, file: FileId, e: &'a ast::Expr) {
        let mut els: Vec<&'a ast::Element> = Vec::new();
        element_values(e, &mut els);
        while let Some(el) = els.pop() {
            if super::text::is_text_element(el) {
                continue;
            }
            let r = ElementRef { file, node: el.id };
            self.elements.insert(r, el);
            for a in &el.attrs {
                if a.name.prefix.is_none()
                    && a.name.text() == "id"
                    && let Some(text) = plain_attr(a)
                {
                    self.declare_id(owner, file, r, &text, a);
                    // What it is, for uses checked before the value itself is (which resolves
                    // it again, knowing what is expected there).
                    if !self.tab(file).elements.contains_key(&el.id) {
                        let target = self.resolve_tag(file, &el.name, None, false, Some(el));
                        let ty = self.target_type(&target, r);
                        self.tab(file)
                            .elements
                            .insert(el.id, ElementInfo { target, ty, owner });
                    }
                }
                if let AttrValue::Expr(x) = &a.value {
                    element_values(x, &mut els);
                }
            }
            let mut nodes: Vec<&'a Node> = el.children.iter().collect();
            while let Some(n) = nodes.pop() {
                match n {
                    Node::Element(c) => els.push(c),
                    Node::Expr(x) => element_values(x, &mut els),
                    Node::For(f) => nodes.extend(&f.body),
                    Node::If(i) => {
                        for (_, b) in &i.branches {
                            nodes.extend(b);
                        }
                        nodes.extend(i.else_body.iter().flatten());
                    }
                    Node::Pick(p) => {
                        for b in &p.branches {
                            nodes.extend(&b.body);
                        }
                    }
                    Node::Text(_) => {}
                }
            }
        }
    }

    /// The kinds allowed for an expected type, for "allowed here" notes.
    pub(super) fn allowed_text(&self, e: &Ty) -> String {
        let mut kinds: Vec<String> = Vec::new();
        let mut records: Vec<String> = Vec::new();
        let mut other: Vec<String> = Vec::new();
        for a in e.alternatives() {
            let (list, s) = match a {
                Ty::Elem(x) if x.comp.is_some() && self.is_record_kind(a) => {
                    (&mut records, format!("`<{}>`", self.env.show(a)))
                }
                // A kind with subkinds names them: "`Region` (`Area`, `Landform`)".
                Ty::Elem(x) if x.comp.is_none() => (&mut kinds, self.env.show_kind_family(x.kind)),
                Ty::Elem(_) => (&mut kinds, format!("`{}`", self.env.show(a))),
                Ty::Text => (&mut other, "quoted text".to_string()),
                t => (&mut other, format!("`{}`", self.env.show(t))),
            };
            if !list.contains(&s) {
                list.push(s);
            }
        }
        let mut parts = Vec::new();
        if !kinds.is_empty() {
            parts.push(format!("elements of kind {}", kinds.join(", ")));
        }
        if !records.is_empty() {
            parts.push(format!("the records {}", records.join(", ")));
        }
        parts.extend(other);
        parts.join("; ")
    }

    // ===================== pass 4a: attributes and children =====================

    pub(super) fn check_all_markup(&mut self) {
        for c in self.user_comps() {
            let Some(root) = self.comp_markup(c) else {
                continue;
            };
            let file = self.env.comp(c).file;
            let mut sc = Scope::new(Some(c), file, self.env.comp(c).origin == Origin::Test);
            sc.in_markup = true;
            self.check_node(&mut sc, root, None);
        }
    }

    /// Checks attributes, expression and text children, and loops/ifs in a markup node.
    /// `parent`: the element these are children of (`None` for a root).
    pub(super) fn check_node(
        &mut self,
        sc: &mut Scope,
        node: &'a Node,
        parent: Option<&ast::Element>,
    ) {
        match node {
            Node::Element(el) if super::text::is_text_element(el) => {
                self.check_text_element(sc, el);
                if let Some(p) = parent {
                    self.check_text_child(sc.file, p, el.span, "styled text", &Ty::Text);
                }
            }
            Node::Element(el) => self.check_element(sc, el),
            Node::Text(s) => {
                self.check_interpolations(sc, s);
                if let Some(p) = parent {
                    self.check_text_child(sc.file, p, s.span, "quoted text", &Ty::Text);
                }
            }
            Node::Expr(e) => {
                let t = self.check_expr(sc, e, None);
                // `{x}` places markup; an element in the world stays where it is.
                let items = t.slot_elem();
                if super::types::may_be(&items, true) {
                    let x = self.text_of(e.span);
                    let ts = self.env.show(&t);
                    if super::types::may_be(&items, false) {
                        let m = self.env.show(&self.either(&items, false));
                        let test = if items == t {
                            format!("{{% if {x} is {m} %}}{{{x}}}{{% endif %}}")
                        } else {
                            format!(
                                "{{% for y in {x} %}}{{% if y is {m} %}}{{y}}{{% endif %}}{{% endfor %}}"
                            )
                        };
                        self.error(
                            Diagnostic::error(
                                e.span,
                                format!("`{x}` may be an element in the world (`{ts}`); only markup can be placed"),
                            )
                            .note(format!("test that it is markup first: `{test}`")),
                        );
                        return;
                    }
                    self.error(
                        Diagnostic::error(
                            e.span,
                            format!("`{x}` is an element in the world (`{ts}`); only markup can be placed"),
                        )
                        .note("`{x}` in markup places markup to place (an element value, a markup param); an element named by a `ref`, an `#id` or `x.children` is already placed"),
                    );
                    return;
                }
                if let Some(p) = parent {
                    self.check_text_child(sc.file, p, e.span, "this value", &t);
                }
            }
            Node::For(f) => {
                let it = self.loop_list(sc, f.ty.as_ref(), &f.iter);
                self.for_at_runtime(sc, &f.iter);
                let var_ty = match it {
                    Ty::Range => Ty::Int,
                    Ty::List(t) => *t,
                    t if t.is_lenient() => Ty::Unknown,
                    t => {
                        let shown = self.env.show(&t);
                        self.error(
                            Diagnostic::error(
                                f.iter.span,
                                format!("`{{% for %}}` needs a range or a list, found `{shown}`"),
                            )
                            .note("e.g. `{% for i in 0..3 %}` or `{% for i in 2..=floors %}`"),
                        );
                        Ty::Error
                    }
                };
                sc.push();
                sc.define(&f.var.name, var_ty, false);
                for n in &f.body {
                    self.check_node(sc, n, parent);
                }
                sc.pop();
            }
            Node::If(i) => {
                let outer = self.entity_if.clone();
                // What the conditions so far prove present by failing (`{% if x == none %}`).
                let mut failed: Vec<String> = Vec::new();
                for (cond, body) in &i.branches {
                    sc.push_narrow_typed(failed.clone(), Vec::new());
                    self.check_expr(sc, cond, Some(&Ty::Bool));
                    self.follows_state(sc, cond);
                    if let Some(reads) = self.reactive_if_here(sc, cond) {
                        self.entity_if = Some((cond.span, reads));
                    }
                    // `{% if x is lamppost %}`: `x` is a `lamppost` inside; `{% if x != none %}`:
                    // `x` is there.
                    let types = self.type_facts(sc, cond);
                    let (present, absent) = self.facts(sc, cond);
                    sc.push_narrow_typed(present, types);
                    for n in body {
                        self.check_node(sc, n, parent);
                    }
                    sc.pop_narrow();
                    sc.pop_narrow();
                    failed.extend(absent);
                }
                sc.push_narrow_typed(failed, Vec::new());
                for n in i.else_body.iter().flatten() {
                    self.check_node(sc, n, parent);
                }
                sc.pop_narrow();
                self.entity_if = outer;
            }
            Node::Pick(p) => {
                for b in &p.branches {
                    for n in &b.body {
                        self.check_node(sc, n, parent);
                    }
                }
            }
        }
    }

    /// A text or `{value}` child of `p`: it must fit `p`'s `children` param.
    fn check_text_child(&mut self, file: FileId, p: &ast::Element, span: Span, what: &str, t: &Ty) {
        let Some(info) = self.tables[file.0 as usize].elements.get(&p.id).cloned() else {
            return;
        };
        let Some(sig) = Self::target_sig(&info.target) else {
            return; // placeholder: anything goes
        };
        if self.is_transparent(sig) {
            return; // checked against the group's parent? Text in a group is unusual; allow.
        }
        let comp = self.env.comp(sig);
        let Some(ch) = comp.param("children").cloned() else {
            self.error(
                Diagnostic::error(
                    span,
                    format!("`<{}>` takes no children, found {what}", p.name.text()),
                )
                .note(self.params_note(sig)),
            );
            return;
        };
        let ok = self.env.fits(t, &ch.ty) || self.env.fits(t, &ch.ty.slot_elem());
        if !ok {
            self.error(
                Diagnostic::error(
                    span,
                    format!(
                        "{what} (`{}`) can't be a child of `<{}>`: its children are `{}`",
                        self.env.show(t),
                        p.name.text(),
                        self.env.show(&ch.ty)
                    ),
                )
                .note(format!(
                    "allowed here: {}",
                    self.allowed_text(&ch.ty.slot_elem())
                )),
            );
        }
    }

    pub(super) fn params_note(&self, sig: CompId) -> String {
        let comp = self.env.comp(sig);
        let ps: Vec<String> = comp
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, self.env.show(&p.ty)))
            .collect();
        let name = match comp.origin {
            Origin::Vanilla(r) => format!("a vanilla {}", registry_kind(r).0.noun()),
            _ => format!("`<{}>`", comp.name),
        };
        let base = if ps.is_empty() {
            format!("{name} declares no params")
        } else {
            format!("{name} takes: {}", ps.join(", "))
        };
        match self.forwarded_note(sig) {
            Some(f) => format!("{base}; and {f}"),
            None => base,
        }
    }

    /// Checks one element's attributes and children (its tag is already resolved).
    pub(super) fn check_element(&mut self, sc: &mut Scope, el: &'a ast::Element) {
        let file = sc.file;
        let Some(info) = self.tables[file.0 as usize].elements.get(&el.id).cloned() else {
            return;
        };
        let sig = Self::target_sig(&info.target);
        let placeholder = matches!(info.target, TagTarget::Placeholder(_) | TagTarget::Error);
        let mut given: BTreeSet<String> = BTreeSet::new();
        let here = self.places.last().map_or(Ctx::World, |(c, _)| *c);
        let (elem, is_use) = self.elem_of(&info.target, el);
        let tag = el.name.text();
        self.check_text_display(el, &info.target, here, elem);
        // In a reactive `{% if %}` among an entity's children: is this one allowed to come
        // and go?
        if let Some((at, reads)) = self.entity_if.clone()
            && let Sink::Fixed(f) = here.presence(elem)
        {
            self.error(places::fixed(f, &format!("`<{tag}>`"), at, &reads));
        }
        for (i, a) in el.attrs.iter().enumerate() {
            let name = a.name.text();
            if a.name.prefix.is_none()
                && el.attrs[..i]
                    .iter()
                    .any(|b| b.name.prefix.is_none() && b.name.text() == name)
            {
                self.error(Diagnostic::error(
                    a.span,
                    format!("`{name}` is written twice on this `<{tag}>`; keep one"),
                ));
            }
            let outer = self.text_place.take();
            // Params and placements are places; a property's value flows on to where it is
            // read, and judged there.
            let place = a.name.prefix.is_none()
                && !is_use
                && (sig.is_some_and(|s| self.env.comp(s).param(&name).is_some())
                    || self.env.placements.contains_key(&name));
            // `head={<iron_helmet/>}` is the child `<iron_helmet slot="head"/>`.
            let slot_attr = place && sig.is_some_and(|s| self.env.comp(s).holds_element(&name));
            let slot_ctx = here.enter(elem, is_use).slot_attr();
            let sink = if slot_attr {
                Some(slot_ctx.content())
            } else if place {
                here.attr(elem, &name)
            } else {
                None
            };
            let outer_if = slot_attr.then(|| {
                self.places.push((slot_ctx, tag.clone()));
                self.entity_if.take()
            });
            let what = format!("`<{tag}>`'s `{name}`");
            // Text in it (a string's `{...}`, a `<text>`'s `{% if %}`) is judged as it is
            // checked.
            if let Some(sink) = sink {
                self.text_place = Some((sink, what.clone()));
            }
            let before = self.diags.len();
            self.check_attr(sc, el, a, &info, sig, placeholder, &mut given);
            self.text_place = outer;
            if let Some(outer_if) = outer_if {
                self.places.pop();
                self.entity_if = outer_if;
            }
            // A value that follows the state: what it reads must announce its changes.
            if let (Some(sk), AttrValue::Expr(e)) = (sink, &a.value)
                && sk.is_watched()
            {
                self.watched_value(sc, e);
            }
            // Any other value reading runtime state directly, in a place written once (once).
            if let (Some(Sink::Fixed(f)), AttrValue::Expr(e)) = (sink, &a.value)
                && self.diags[before..].iter().all(|d| !d.is_error())
                && let Some(reads) = self.runtime_read(sc, e)
            {
                self.error(places::fixed(f, &what, e.span, &reads));
            }
            // A value from the state reaching an item component's stack through a param, where
            // the stack is made once (given by a script, loose): found by `build` before.
            if let (TagTarget::Component(c), AttrValue::Expr(e)) = (&info.target, &a.value)
                && a.name.prefix.is_none()
                && is_use
                && self.is_item_kind(&self.env.comp(*c).kind)
                && let Sink::Fixed(f) = here
                    .enter(elem, true)
                    .inner(Elem::Item { slot: false })
                    .content()
                && self.diags[before..].iter().all(|d| !d.is_error())
                && let Some(reads) = self.runtime_read(sc, e)
            {
                let d = places::fixed(f, &what, e.span, &reads);
                self.pending_param_reads.push((*c, name.clone(), false, d));
            }
            // A number from the state reaching a `build` through a param: the build can't be
            // drawn in every state of it (found by `build` before; user, 2026-12-07).
            if let (TagTarget::Component(c), AttrValue::Expr(e)) = (&info.target, &a.value)
                && a.name.prefix.is_none()
                && let Some(read) = self.number_state_read(file, e)
            {
                self.pending_param_reads.push((
                    *c,
                    name.clone(),
                    true,
                    Diagnostic::error(
                        e.span,
                        format!(
                            "`<{tag}>`'s `build` reads `{name}`, which depends on {read} and changes at runtime"
                        ),
                    )
                    .note("a build is drawn in every state of the true/false and enum state it reads, but not of numbers or values computed from them")
                    .note("use an enum for a few states, or keep the blocks up to date with `box.set` in a `when <value> changes` block"),
                ));
            }
        }
        // Slot children fill params too.
        let by_attr = given.clone();
        for child in &el.children {
            if let Node::Element(c) = child
                && let Some(slot) = self.tables[file.0 as usize].child_slots.get(&c.id).cloned()
                && slot != "children"
                && !given.insert(slot.clone())
            {
                let sig_ty = sig.and_then(|s| self.env.comp(s).param(&slot).map(|p| p.ty.clone()));
                if !matches!(sig_ty, Some(Ty::List(_))) {
                    self.given_twice(c.span, &slot, &tag, by_attr.contains(&slot));
                }
            }
        }
        if let Some(sig) = sig
            && !self.is_transparent(sig)
        {
            let user = matches!(info.target, TagTarget::Component(_));
            for child in &el.children {
                if !matches!(child, Node::Element(_)) {
                    self.template_slots(file, el, sig, child, user, &mut given, &by_attr);
                }
            }
            let comp = self.env.comp(sig).clone();
            let has_children = el
                .children
                .iter()
                .any(|c| !matches!(c, Node::Element(e) if self.tables[file.0 as usize].child_slots.get(&e.id).is_some_and(|s| s != "children")));
            // On an element a component spreads its `..rest` onto, the forwarded params come
            // from the component's use (and are required there instead).
            let spread_here = self.spreads_onto(info.owner, ElementRef { file, node: el.id });
            let from_use: Vec<String> = if spread_here {
                self.forwarded_names(info.owner)
            } else {
                Vec::new()
            };
            let missing: Vec<String> = comp
                .params
                .iter()
                .filter(|p| !p.has_default && !given.contains(&p.name))
                .filter(|p| p.name != "children" || !has_children)
                .filter(|p| !from_use.contains(&p.name))
                .map(|p| p.name.clone())
                .collect();
            if comp.rest.is_some() {
                let fwd = self.forwarded(sig);
                for p in &fwd.params {
                    if p.has_default || given.contains(&p.name) {
                        continue;
                    }
                    let shown = self.env.show(&p.ty);
                    self.error(
                        Diagnostic::error(
                            el.name.span,
                            format!(
                                "`<{}>` is missing `{}` (`{shown}`), which it forwards to its {} and has no default",
                                el.name.text(),
                                p.name,
                                fwd.target
                            ),
                        )
                        .note(format!("set `{}={{...}}`", p.name)),
                    );
                }
            }
            for m in missing {
                let ty = comp
                    .param(&m)
                    .map(|p| self.env.show(&p.ty))
                    .unwrap_or_default();
                let how = if m == "children" {
                    "write them between the tags".to_string()
                } else if el.children.is_empty()
                    || matches!(comp.param(&m).map(|p| &p.ty), Some(Ty::Elem(_)))
                {
                    format!("set `{m}={{...}}`, or pass a child with `slot=\"{m}\"`")
                } else {
                    format!("set `{m}={{...}}`")
                };
                self.error(
                    Diagnostic::error(
                        el.name.span,
                        format!(
                            "`<{}>` is missing `{m}` (`{ty}`), which has no default",
                            el.name.text()
                        ),
                    )
                    .note(how)
                    .note(self.params_note(sig)),
                );
            }
            // Element children where there is no `children` param.
            if comp.param("children").is_none() {
                for child in &el.children {
                    if let Node::Element(c) = child
                        && self.tables[file.0 as usize]
                            .child_slots
                            .get(&c.id)
                            .map(String::as_str)
                            == Some("children")
                    {
                        self.error(
                            Diagnostic::error(
                                c.name.span,
                                format!("`<{}>` takes no children", el.name.text()),
                            )
                            .note("pass an element to a param with `slot=\"name\"`")
                            .note(self.params_note(sig)),
                        );
                        break;
                    }
                }
            }
        }
        let outer = self.text_place.take();
        let outer_if = self.entity_if.take();
        // A component's children go where its markup puts them (judged there).
        let inner = here.enter(elem, is_use);
        if matches!(elem, Elem::Native("lore" | "page")) {
            self.text_place = Some((inner.text(), format!("`<{tag}>`")));
        }
        self.places.push((inner, tag));
        for child in &el.children {
            self.check_node(sc, child, Some(el));
        }
        self.places.pop();
        self.text_place = outer;
        self.entity_if = outer_if;
    }

    /// The rules of text displays and riders (docs/reference.md, "Entities"): the
    /// text-display params only on a `<text_display>`; an entity among an entity's children
    /// rides it, which only a text display can yet, and a rider has no handlers yet.
    fn check_text_display(
        &mut self,
        el: &ast::Element,
        target: &TagTarget,
        here: Ctx,
        elem: Elem<'_>,
    ) {
        let tag = el.name.text();
        if let TagTarget::Vanilla {
            registry: Registry::Entity,
            id,
            ..
        } = target
            && id != TEXT_DISPLAY
        {
            for a in &el.attrs {
                let name = a.name.text();
                if a.name.prefix.is_none() && TEXT_DISPLAY_PARAMS.contains(&name.as_str()) {
                    self.error(
                        Diagnostic::error(
                            a.name.span,
                            format!("`{name}` is a text display's: `<{tag}>` has no `{name}`"),
                        )
                        .note("a floating text is a `<text_display>`; written among an entity's children, it rides it (`<zombie><text_display text=\"...\"/></zombie>`)")
                        .note(format!("only a `<text_display>` takes {}", TEXT_DISPLAY_PARAMS.map(|p| format!("`{p}`")).join(", "))),
                    );
                }
            }
        }
        if here != Ctx::Entity || elem != Elem::Entity {
            return;
        }
        if let TagTarget::Vanilla { id, .. } = target
            && id != TEXT_DISPLAY
        {
            self.error(
                Diagnostic::error(
                    el.name.span,
                    format!("not yet: `<{tag}>` riding an entity"),
                )
                .note("an entity among an entity's children rides it; only a `<text_display>` can yet (a name or a sign over it)")
                .note("place it beside the entity instead"),
            );
        }
        if let Some(a) = el
            .attrs
            .iter()
            .find(|a| a.name.prefix.as_ref().is_some_and(|p| p.name == "on"))
        {
            self.error(
                Diagnostic::error(
                    a.name.span,
                    format!("not yet: a handler on `<{tag}>`, which rides an entity"),
                )
                .note("bind the event on the entity it rides; its riders follow the state with their attributes (`shown={seen}`)"),
            );
        }
    }

    /// What an element is for the places it makes (super::places), and whether it is a use of
    /// a user component (whose params aren't places: their values flow on).
    fn elem_of(&self, target: &TagTarget, el: &ast::Element) -> (Elem<'static>, bool) {
        let slot = el
            .attrs
            .iter()
            .any(|a| a.name.prefix.is_none() && a.name.text() == "slot");
        let (is, is_use) = match target {
            TagTarget::Vanilla { registry, .. } => (places::Is::vanilla(*registry), false),
            TagTarget::Native(c) => (places::Is::Native(&self.env.comp(*c).name), false),
            TagTarget::Component(c) => (
                places::Is::component(&self.env, &self.env.comp(*c).kind),
                true,
            ),
            TagTarget::Placeholder(_) | TagTarget::Error => (places::Is::Other, true),
        };
        (places::elem(is, slot, is_use), is_use)
    }

    /// `slot=` on elements inside a template block `n` among `parent`'s children (docs/CHECKER.md,
    /// "Content model"; user, 2026-11-30): an `{% if %}` or `{% pick %}` may fill a slot when
    /// each of its branches yields at most one element for it (exactly one when the param is
    /// neither optional nor a list); `{% for %}` may not. For a user component (`user`), the
    /// block must hold only elements for that one slot (it becomes the param's value). Each
    /// slot filled is added to `given` (twice is an error, as for direct children).
    #[allow(clippy::too_many_arguments)]
    fn template_slots(
        &mut self,
        file: FileId,
        parent: &ast::Element,
        sig: CompId,
        n: &Node,
        user: bool,
        given: &mut BTreeSet<String>,
        by_attr: &BTreeSet<String>,
    ) {
        let y = self.slot_yield(file, parent, sig, n, false);
        if y.slots.is_empty() {
            return;
        }
        let tag = parent.name.text();
        if user && (y.other || y.slots.len() > 1) {
            let s = y.slots.keys().next().cloned().unwrap_or_default();
            self.error(
                Diagnostic::error(
                    n.span(),
                    format!("this template block fills `slot=\"{s}\"` of `<{tag}>` but holds other children too"),
                )
                .note("a block filling a slot of a component holds only elements for that slot")
                .note(format!("wrap it in a group that fills the slot: `<group slot=\"{s}\">{{% if ... %}}...{{% endif %}}</group>`")),
            );
            return;
        }
        for s in y.slots.keys() {
            let is_list = matches!(
                self.env.comp(sig).param(s).map(|p| &p.ty),
                Some(Ty::List(_))
            );
            if !given.insert(s.clone()) && !is_list {
                self.given_twice(n.span(), s, &tag, by_attr.contains(s));
            }
        }
    }

    /// Child `at` fills param `slot` of `<tag>`, which already has its one element; `by_attr`:
    /// from an attribute.
    fn given_twice(&mut self, at: Span, slot: &str, tag: &str, by_attr: bool) {
        self.error(if by_attr {
            Diagnostic::error(
                at,
                format!("`{slot}` of `<{tag}>` is given twice: as the attribute `{slot}=` and as a child with `slot=\"{slot}\"`"),
            )
            .note("the two are the same thing written differently; keep one")
        } else {
            Diagnostic::error(at, format!("`{slot}` of `<{tag}>` is given more than once"))
        });
    }

    /// What template node `n` yields for slots: per slot, the most elements one evaluation
    /// gives (`in_for`: inside a `{% for %}`, where a slot is an error), and whether it yields
    /// anything else. Reports branches yielding more than one element for a slot (or none for
    /// a param that must be given).
    fn slot_yield(
        &mut self,
        file: FileId,
        parent: &ast::Element,
        sig: CompId,
        n: &Node,
        in_for: bool,
    ) -> SlotYield {
        let mut y = SlotYield::default();
        let branches: Vec<&[Node]> = match n {
            Node::Element(ce) => {
                match self.tables[file.0 as usize]
                    .child_slots
                    .get(&ce.id)
                    .cloned()
                {
                    Some(s) if s != "children" => {
                        if in_for && let Some(a) = ce.attrs.iter().find(|a| a.name.text() == "slot")
                        {
                            self.error(
                                Diagnostic::error(
                                    a.span,
                                    format!("`slot=\"{s}\"` can't be inside a `{{% for %}}`: only a direct child of `<{}>`, or one in an `{{% if %}}` or `{{% pick %}}`, fills a slot", parent.name.text()),
                                )
                                .note(format!("wrap the whole block in a group that fills the slot: `<group slot=\"{s}\">{{% for ... %}}...{{% endfor %}}</group>`")),
                            );
                        }
                        y.slots.insert(s, 1);
                    }
                    _ => y.other = true,
                }
                return y;
            }
            Node::Text(_) | Node::Expr(_) => {
                y.other = true;
                return y;
            }
            Node::For(f) => {
                for c in &f.body {
                    // A slot in it is an error (reported); it counts as given.
                    let inner = self.slot_yield(file, parent, sig, c, true);
                    y.other |= inner.other;
                    y.slots.extend(inner.slots);
                }
                return y;
            }
            Node::If(i) => {
                let mut v: Vec<&[Node]> = i.branches.iter().map(|(_, b)| b.as_slice()).collect();
                // No `else`: the branch yielding nothing.
                v.push(i.else_body.as_deref().unwrap_or(&[]));
                v
            }
            Node::Pick(p) => p.branches.iter().map(|b| b.body.as_slice()).collect(),
        };
        let mut per_branch: Vec<BTreeMap<String, usize>> = Vec::new();
        for b in &branches {
            let mut here: BTreeMap<String, usize> = BTreeMap::new();
            for c in *b {
                let inner = self.slot_yield(file, parent, sig, c, in_for);
                y.other |= inner.other;
                for (s, k) in inner.slots {
                    *here.entry(s).or_default() += k;
                }
            }
            per_branch.push(here);
        }
        let all: BTreeSet<String> = per_branch.iter().flat_map(|m| m.keys().cloned()).collect();
        let tag = parent.name.text();
        for s in all {
            let ty = self.env.comp(sig).param(&s).map(|p| p.ty.clone());
            let is_list = matches!(ty, Some(Ty::List(_)));
            let may_be_empty = is_list || matches!(ty, Some(Ty::Opt(_)));
            let most = per_branch
                .iter()
                .map(|m| m.get(&s).copied().unwrap_or(0))
                .max()
                .unwrap_or(0);
            let least = per_branch
                .iter()
                .map(|m| m.get(&s).copied().unwrap_or(0))
                .min()
                .unwrap_or(0);
            if most > 1 && !is_list {
                self.error(
                    Diagnostic::error(
                        n.span(),
                        format!("a branch of this block fills `slot=\"{s}\"` of `<{tag}>` with {most} elements; it takes one"),
                    )
                    .note("each branch of an `{% if %}` or `{% pick %}` may fill a slot with at most one element"),
                );
            } else if least == 0 && !may_be_empty && !in_for {
                let what = if matches!(n, Node::If(i) if i.else_body.is_none()) {
                    "add an `{% else %}` that fills it too"
                } else {
                    "fill it in every branch"
                };
                self.error(
                    Diagnostic::error(
                        n.span(),
                        format!("`<{tag}>`'s `{s}` must be given, but a branch of this block doesn't fill `slot=\"{s}\"`"),
                    )
                    .note(what.to_string()),
                );
            }
            y.slots.insert(s, most);
        }
        y
    }

    #[allow(clippy::too_many_arguments)]
    fn check_attr(
        &mut self,
        sc: &mut Scope,
        el: &ast::Element,
        a: &'a ast::Attr,
        info: &ElementInfo,
        sig: Option<CompId>,
        placeholder: bool,
        given: &mut BTreeSet<String>,
    ) {
        let file = sc.file;
        let full = a.name.text();
        // on:event={handler}
        if let Some(prefix) = &a.name.prefix {
            if prefix.name != "on" {
                self.error(
                    Diagnostic::error(
                        prefix.span,
                        format!("unknown attribute prefix `{}:`", prefix.name),
                    )
                    .note("only `on:` (event bindings) has a prefix"),
                );
                return;
            }
            let event = a
                .name
                .path
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            self.tab(file)
                .attrs
                .insert(a.id, AttrTarget::Handler(event.clone()));
            let AttrValue::Expr(e) = &a.value else {
                self.error(
                    Diagnostic::error(
                        a.span,
                        format!("`on:{event}` needs a function: `on:{event}={{handler}}`"),
                    )
                    .note("a handler is a `fn` of this component, written without `()`"),
                );
                return;
            };
            let t = self.check_expr(sc, e, None);
            let func = match t {
                Ty::Fn(f) => f,
                t if t.is_lenient() => FnRef::Unknown,
                t => {
                    let shown = self.env.show(&t);
                    self.error(
                        Diagnostic::error(e.span, format!("`on:{event}` needs a function, found `{shown}`"))
                            .note("a handler is a `fn` of this component, written without `()`: `on:use={try_light}`"),
                    );
                    return;
                }
            };
            self.pending_handlers.push(super::events::PendingHandler {
                file,
                attr: a.id,
                span: e.span,
                event,
                event_span: a.name.span,
                func,
                element: info.clone(),
                node: el.id,
                tag: el.name.text(),
                inside: Self::written_inside(&el.children, &el.attrs),
            });
            return;
        }
        let name = full.as_str();
        // Fixed attributes.
        match name {
            "ref" | "id" => return, // done while resolving
            "slot" => {
                if plain_attr(a).is_none() {
                    self.error(Diagnostic::error(
                        a.span,
                        "`slot` takes a param name in quotes: `slot=\"head\"`",
                    ));
                } else {
                    self.tab(file)
                        .attrs
                        .insert(a.id, AttrTarget::Slot(plain_attr(a).unwrap_or_default()));
                }
                return;
            }
            "style" => {
                self.tab(file).attrs.insert(a.id, AttrTarget::Style);
                let exp = Ty::Union(vec![Ty::Style, Ty::List(Box::new(Ty::Style))]);
                if let AttrValue::Str(s) = &a.value {
                    self.error(
                        Diagnostic::error(
                            s.span,
                            "`style` takes a style name in braces, not a string",
                        )
                        .note(format!(
                            "write `style={{{}}}`",
                            s.as_plain().unwrap_or_else(|| "name".into())
                        )),
                    );
                    return;
                }
                self.check_attr_value(sc, a, &exp);
                return;
            }
            _ => {}
        }
        // A param of the element (a group's own params are only its layout's: `size`).
        if let Some(sig) = sig
            && (!self.is_transparent(sig) || name != "children")
        {
            let comp = self.env.comp(sig);
            if let Some(p) = comp.param(name).cloned() {
                if name == "children" {
                    self.error(
                        Diagnostic::error(
                            a.span,
                            "`children` is passed between the tags, not as an attribute",
                        )
                        .note(format!("write `<{0}>...</{0}>`", el.name.text())),
                    );
                    return;
                }
                given.insert(name.to_string());
                self.tab(file)
                    .attrs
                    .insert(a.id, AttrTarget::Param(name.to_string()));
                self.check_attr_value(sc, a, &p.ty);
                if let TagTarget::Vanilla {
                    registry: Registry::Block,
                    id,
                    ..
                } = &info.target
                {
                    let id = id.clone();
                    self.block_has(&id, name, a.name.span);
                }
                let comp = self.env.comp(sig);
                if let Some(n) = super::not_yet::lookup(comp, name) {
                    self.error(super::not_yet::warning(n, a.name.span));
                }
                let comp = self.env.comp(sig);
                let native = comp.origin != Origin::User;
                let owner = comp.name.clone();
                if native
                    && !super::text::rich_param(&owner, name)
                    && let AttrValue::Expr(e) = &a.value
                {
                    self.plain_only(e, &format!("`{name}` on `<{}>`", el.name.text()));
                }
                return;
            }
            // An item component is a stack: it takes `count` like a vanilla item.
            if name == "count" && comp.origin == Origin::User && self.is_item_kind(&comp.kind) {
                self.tab(file)
                    .attrs
                    .insert(a.id, AttrTarget::Param("count".into()));
                self.check_attr_value(sc, a, &Ty::Int);
                return;
            }
            // Entities and spawners have no `count` (user, 2026-11-29): a spawner's children
            // are its mobs, one each.
            if name == "count"
                && comp.origin != Origin::User
                && self.env.is_kind(&comp.kind, "Entity")
            {
                self.error(
                    Diagnostic::error(
                        a.name.span,
                        format!("`<{}>` has no `count`", el.name.text()),
                    )
                    .note(
                        "each entity in a `<spawner>` is one mob: write one per mob, or a loop: \
                         `<spawner>{% for i in 0..3 %}<zombie/>{% endfor %}</spawner>`"
                            .to_string(),
                    ),
                );
                return;
            }
        }
        if let Some(t) = self.env.placements.get(name).cloned() {
            self.tab(file)
                .attrs
                .insert(a.id, AttrTarget::Placement(name.to_string()));
            self.check_attr_value(sc, a, &t);
            if let AttrValue::Expr(e) = &a.value {
                self.plain_only(e, &format!("the placement `{name}`"));
            }
            // Only what stands in the world has a place (user, 2026-12-07).
            if let Some(why) = self.not_in_world(&info.ty) {
                self.error(
                    Diagnostic::error(
                        a.name.span,
                        format!("`<{}>` takes no `{name}`: {why}", el.name.text()),
                    )
                    .note("`side`, `at`, `facing` and `weight` place an element in its parent's layout; write them on what stands in the world (a prop, an entity, a building, a container holding the items)"),
                );
            }
            return;
        }
        match self.lookup_decl(file, name, |d| matches!(d, DeclRef::Prop(_))) {
            Ok(Some(DeclRef::Prop(p))) => {
                self.tab(file).attrs.insert(a.id, AttrTarget::Property(p));
                let t = self.env.props[p.0 as usize].ty.clone();
                self.check_attr_value(sc, a, &t);
                if let AttrValue::Expr(e) = &a.value {
                    self.check_road_width(name, e);
                }
                return;
            }
            Err(c) => {
                self.report_ambiguous(a.name.span, name, &c);
                return;
            }
            _ => {}
        }
        // A param of the element the component spreads its `..rest` onto.
        if let Some(sig) = sig
            && self.env.comp(sig).rest.is_some()
        {
            let fwd = self.forwarded(sig);
            if let Some(p) = fwd.param(name).cloned() {
                given.insert(name.to_string());
                self.tab(file)
                    .attrs
                    .insert(a.id, AttrTarget::Forwarded(name.to_string()));
                self.check_attr_value(sc, a, &p.ty);
                if let Some(n) = self.forwards_not_yet(sig, name) {
                    self.error(super::not_yet::warning(n, a.name.span));
                }
                return;
            }
            if let Some((_, why)) = fwd.refused.iter().find(|(n, _)| n == name) {
                let why = why.clone();
                let note = self.params_note(sig);
                self.error(
                    Diagnostic::error(
                        a.name.span,
                        format!("`<{}>` can't take `{name}`: {why}", el.name.text()),
                    )
                    .note(note),
                );
                return;
            }
            if fwd.any {
                self.tab(file)
                    .attrs
                    .insert(a.id, AttrTarget::Forwarded(name.to_string()));
                self.check_attr_value(sc, a, &Ty::Unknown);
                return;
            }
        }
        // Unknown attribute.
        self.tab(file)
            .attrs
            .insert(a.id, AttrTarget::Placeholder(name.to_string()));
        if placeholder {
            self.check_attr_value(sc, a, &Ty::Unknown);
            return;
        }
        // Only an area has a length of road; the layout would never see it here.
        if name == "length" {
            let tag = el.name.text();
            let mut d = Diagnostic::error(
                a.name.span,
                format!(
                    "`<{tag}>` takes no `length`: only an `<area>` does (how many blocks of road it takes)"
                ),
            );
            d = if matches!(info.target, TagTarget::Component(_)) {
                d.note(format!("a component that wraps an area passes it on: `component {tag}(..rest) {{ <area {{..rest}}>...</area> }}`, or takes a `length` of its own"))
            } else {
                d.note("write it on the `<area>` around it")
            };
            self.error(d);
            return;
        }
        // `layout` is a param of the elements that offer a choice (user, 2026-12-07).
        if name == "layout" {
            let tag = el.name.text();
            let takers = self.layout_takers();
            let mut d = Diagnostic::error(a.name.span, format!("`<{tag}>` takes no `layout`"));
            d = if matches!(info.target, TagTarget::Component(_)) {
                d.note(format!("a component chooses a layout by taking a param `layout` and passing it on (`component {tag}(layout: Layout = Layout.room) {{ <group layout={{layout}}>...</group> }}`), or by spreading `..rest` on such an element"))
            } else {
                d.note(format!("its children are arranged as it does it; wrap them in a `<group layout=\"...\">` to arrange them otherwise ({} take a `layout`)", takers))
            };
            self.error(d);
            self.check_attr_value(sc, a, &Ty::Unknown);
            return;
        }
        // `share` was once written per item (user, 2026-11-30: it moved to the container).
        if name == "share" {
            self.error(
                Diagnostic::error(
                    a.name.span,
                    format!("`share` goes on the container, not on `<{}>`", el.name.text()),
                )
                .note("write it on the `<reward>`, `<drop>` or `<pickup>` holding the items: `<reward share=\"each\">...</reward>`")
                .note("`share=\"each\"`: every player gets the items; `share=\"one\"`: one player does"),
            );
            self.check_attr_value(sc, a, &Ty::Unknown);
            return;
        }
        let mut cands: Vec<String> = Vec::new();
        if let Some(sig) = sig {
            cands.extend(self.env.comp(sig).params.iter().map(|p| p.name.clone()));
            cands.extend(self.forwarded_names(sig));
        }
        cands.extend(self.env.placements.keys().cloned());
        cands.extend(FIXED_ATTRS.iter().map(|s| s.to_string()));
        cands.extend(self.visible_names(file, |d| matches!(d, DeclRef::Prop(_))));
        if let Some(near) = suggest::nearest(name, cands.iter().map(String::as_str)) {
            let mut d = Diagnostic::error(
                a.name.span,
                format!("unknown attribute `{name}` on `<{}>`", el.name.text()),
            )
            .note(format!("did you mean `{near}`?"));
            if let Some(sig) = sig {
                d = d.note(self.params_note(sig));
            }
            self.error(d);
            return;
        }
        let what = match sig {
            Some(s) if self.env.comp(s).origin == Origin::User => format!(
                "`{name}` (not a param of `<{}>`, a placement or a declared property)",
                el.name.text()
            ),
            _ => format!("property `{name}`"),
        };
        self.placeholder(format!("property `{name}`"), a.name.span, what);
        self.check_attr_value(sc, a, &Ty::Unknown);
    }

    /// The native elements with a `layout` param, for errors: "`<area>` and `<group>`".
    fn layout_takers(&self) -> String {
        let names: Vec<String> = self
            .env
            .comps
            .iter()
            .filter(|c| c.origin != Origin::User && c.param("layout").is_some())
            .map(|c| format!("`<{}>`", c.name))
            .collect();
        names.join(" and ")
    }

    /// Why an element of type `t` has no place in the world (every alternative of it), for
    /// placement attributes: items, drops, trades, lore, pages and records are data, a road
    /// design is drawn by the road, the map has no parent.
    fn not_in_world(&self, t: &Ty) -> Option<&'static str> {
        const DATA: [(&str, &str); 8] = [
            (
                "Item",
                "an item is in an inventory or a container, not in the world",
            ),
            ("Drop", "a drop is what an entity leaves when it dies"),
            ("Trade", "a trade is an offer of a villager"),
            ("Lore", "lore is lines of an item's tooltip"),
            ("Page", "a page is in a book"),
            ("Record", "a record is data and takes no place"),
            ("Road", "a road design is drawn along the road"),
            (
                "Map",
                "the map is the whole world, with no parent to place it",
            ),
        ];
        DATA.iter()
            .find(|(k, _)| self.env.is_kind(t, k))
            .map(|(_, why)| *why)
    }

    pub(super) fn is_item_kind(&self, t: &Ty) -> bool {
        self.env.is_kind(t, "Item")
    }

    /// A record (`<record>`, or a component rooted in one): accepted anywhere in markup.
    pub(super) fn is_record_kind(&self, t: &Ty) -> bool {
        self.env.is_kind(t, "Record")
    }

    /// Checks an attribute's value against `expected`: a string adapts like a string literal,
    /// a bare flag means `true`.
    fn check_attr_value(&mut self, sc: &mut Scope, a: &'a ast::Attr, expected: &Ty) {
        match &a.value {
            AttrValue::Str(s) => {
                let t = self.check_str(sc, s, Some(expected), a.id);
                self.report_mismatch(&t, expected, s.span, "this value");
            }
            AttrValue::Expr(e) => {
                self.check_expr(sc, e, Some(expected));
            }
            AttrValue::Flag => {
                if !self.env.fits(&Ty::Bool, expected) {
                    self.error(
                        Diagnostic::error(
                            a.span,
                            format!(
                                "`{}` needs a value (`{}`)",
                                a.name.text(),
                                self.env.show(expected)
                            ),
                        )
                        .note(format!(
                            "a bare attribute means `{{true}}`; write `{}={{...}}`",
                            a.name.text()
                        )),
                    );
                }
            }
        }
    }
}

/// What a template block yields for an element's slots ([`Checker::slot_yield`]).
#[derive(Default)]
struct SlotYield {
    /// Per slot, the most elements one evaluation gives.
    slots: BTreeMap<String, usize>,
    /// It yields something that fills no slot (an element for `children`, text).
    other: bool,
}

/// Where the children of one element go: what each child is expected to be.
pub(super) struct ParentSlots {
    target: TagTarget,
    /// For transparent parents (`<group>`): what *their* parent expects.
    transparent_expected: Option<Ty>,
    tag: String,
}

impl ParentSlots {
    /// The expected type for child element `el`, recording its slot.
    fn expect_for(&self, c: &mut Checker<'_>, el: &ast::Element) -> Option<Ty> {
        let file = el.name.span.file;
        let slot_attr = el
            .attrs
            .iter()
            .find(|a| a.name.prefix.is_none() && a.name.text() == "slot");
        let sig = match &self.target {
            TagTarget::Component(s) | TagTarget::Native(s) => *s,
            TagTarget::Vanilla { sig, .. } => *sig,
            TagTarget::Placeholder(_) | TagTarget::Error => return Some(Ty::Unknown),
        };
        if c.is_transparent(sig) {
            if let Some(a) = slot_attr {
                c.error(Diagnostic::error(
                    a.span,
                    format!("`slot` doesn't pass through `<{}>`; put the element directly in its parent", self.tag),
                ));
            }
            return self.transparent_expected.clone().or(Some(Ty::Unknown));
        }
        if let Some(a) = slot_attr {
            let Some(name) = plain_attr(a) else {
                return Some(Ty::Unknown);
            };
            let comp = c.env.comp(sig);
            match comp.param(&name) {
                Some(p) if p.name != "children" => {
                    let t = p.ty.slot_elem();
                    c.tab(file).child_slots.insert(el.id, name);
                    return Some(t);
                }
                _ => {
                    let cands: Vec<String> = comp
                        .params
                        .iter()
                        .filter(|p| p.name != "children")
                        .map(|p| p.name.clone())
                        .collect();
                    let mut d = Diagnostic::error(
                        a.span,
                        format!(
                            "`<{}>` has no param `{name}` for `slot=\"{name}\"`",
                            self.tag
                        ),
                    );
                    if let Some(s) = suggest::did_you_mean(&name, cands.iter().map(String::as_str))
                    {
                        d = d.note(s);
                    }
                    d = d.note(format!("its params: {}", suggest::list(&cands, 20)));
                    if comp.rest.is_some() {
                        d = d.note(format!(
                            "`..rest` forwards attributes only, not slot children: if `<{}>` forwards `{name}`, set `{name}={{...}}`",
                            self.tag
                        ));
                    }
                    c.error(d);
                    return Some(Ty::Unknown);
                }
            }
        }
        c.tab(file).child_slots.insert(el.id, "children".into());
        match c.env.comp(sig).param("children") {
            Some(p) => Some(p.ty.slot_elem()),
            None => Some(Ty::Unknown), // reported by check_element
        }
    }
}

/// `t` (an element type or a union of them) with each element type mapped by `f`.
pub(super) fn map_elements(t: &Ty, f: impl Fn(&ElemTy) -> ElemTy + Copy) -> Ty {
    match t {
        Ty::Elem(e) => Ty::Elem(f(e)),
        Ty::Union(ts) => Ty::Union(ts.iter().map(|t| map_elements(t, f)).collect()),
        other => other.clone(),
    }
}

/// An element type (or union) as the element of component `c`.
fn with_comp(t: &Ty, c: CompId) -> Ty {
    map_elements(t, |e| ElemTy {
        kind: e.kind,
        comp: Some(c),
        el: None,
        is_ref: false,
    })
}

/// Just the kinds of an element type (or union): no component, no element. Alternatives
/// that become the same kind are kept once.
fn strip_elements(t: &Ty) -> Ty {
    let plain = map_elements(t, |e| ElemTy {
        kind: e.kind,
        comp: None,
        el: None,
        is_ref: false,
    });
    match &plain {
        Ty::Union(ts) => {
            let mut v: Vec<Ty> = Vec::new();
            for t in ts {
                if !v.contains(t) {
                    v.push(t.clone());
                }
            }
            if v.len() == 1 {
                v.pop().expect("one")
            } else {
                Ty::Union(v)
            }
        }
        _ => plain,
    }
}

/// Whether a slot of type `expected` holds elements (so a record may go there too).
fn e_holds_elements(expected: Option<&Ty>) -> bool {
    expected.is_some_and(|e| {
        e.alternatives()
            .iter()
            .any(|t| matches!(t.slot_elem(), Ty::Elem(_)))
    })
}

/// The outermost expressions of a block's statements, in source order (the statements a
/// `build` may hold).
/// Every expression written in markup `n` (attribute values, `{...}`, template conditions and
/// ranges, string interpolations), the markup of its element values included.
fn node_exprs<'a>(n: &'a Node, out: &mut Vec<&'a ast::Expr>) {
    fn str_exprs<'a>(s: &'a ast::StrLit, out: &mut Vec<&'a ast::Expr>) {
        for p in &s.parts {
            if let ast::StrPart::Expr(x) = p {
                out.push(x);
            }
        }
    }
    fn expr<'a>(e: &'a ast::Expr, out: &mut Vec<&'a ast::Expr>) {
        out.push(e);
        visit_expr(e, &mut |x| {
            if let ast::ExprKind::Element(el) = &x.kind {
                element(el, out);
            }
        });
    }
    fn element<'a>(el: &'a ast::Element, out: &mut Vec<&'a ast::Expr>) {
        for a in &el.attrs {
            match &a.value {
                AttrValue::Expr(e) => expr(e, out),
                AttrValue::Str(s) => str_exprs(s, out),
                AttrValue::Flag => {}
            }
        }
        for c in &el.children {
            node_exprs(c, out);
        }
    }
    match n {
        Node::Element(el) => element(el, out),
        Node::Text(s) => str_exprs(s, out),
        Node::Expr(e) => expr(e, out),
        Node::For(f) => {
            expr(&f.iter, out);
            for c in &f.body {
                node_exprs(c, out);
            }
        }
        Node::If(i) => {
            for (c, body) in &i.branches {
                expr(c, out);
                for n in body {
                    node_exprs(n, out);
                }
            }
            for n in i.else_body.iter().flatten() {
                node_exprs(n, out);
            }
        }
        Node::Pick(p) => {
            for b in &p.branches {
                for n in &b.body {
                    node_exprs(n, out);
                }
            }
        }
    }
}

fn block_exprs<'a>(b: &'a ast::Block, out: &mut Vec<&'a ast::Expr>) {
    use ast::StmtKind::*;
    for s in &b.stmts {
        match &s.kind {
            Let { value, .. } | Assign { value, .. } => out.push(value),
            If {
                branches,
                else_body,
            } => {
                for (c, b) in branches {
                    out.push(c);
                    block_exprs(b, out);
                }
                if let Some(b) = else_body {
                    block_exprs(b, out);
                }
            }
            For { iter, body, .. } => {
                out.push(iter);
                block_exprs(body, out);
            }
            While { cond, body } => {
                out.push(cond);
                block_exprs(body, out);
            }
            Return(Some(e)) | Expr(e) => out.push(e),
            _ => {}
        }
    }
}

/// Calls `f` on `e` and every expression inside it, not looking into element values (`f` sees
/// the `Element` expression itself; its attributes and children are its own markup).
pub(super) fn visit_expr<'a>(e: &'a ast::Expr, f: &mut impl FnMut(&'a ast::Expr)) {
    use ast::ExprKind::*;
    f(e);
    match &e.kind {
        Str(s) => {
            for p in &s.parts {
                if let ast::StrPart::Expr(x) = p {
                    visit_expr(x, f);
                }
            }
        }
        List(xs) | Choice(xs) => {
            for x in xs {
                visit_expr(x, f);
            }
        }
        Paren(x) | Opt(x) | Member(x, _) | Is(x, _) | Unary(_, x) => visit_expr(x, f),
        Call(c, args) => {
            visit_expr(c, f);
            for a in args {
                visit_expr(&a.value, f);
            }
        }
        If(c, a, b) => {
            visit_expr(c, f);
            visit_expr(a, f);
            visit_expr(b, f);
        }
        Range { lo, hi, .. } => {
            visit_expr(lo, f);
            visit_expr(hi, f);
        }
        Binary(_, a, b) => {
            visit_expr(a, f);
            visit_expr(b, f);
        }
        Element(_) | Int(_) | Real(_) | Duration(_) | Size(..) | Bool(_) | None | Name(_)
        | Id(_) | Error => {}
    }
}

/// The element values written in `e` (outermost only), in source order.
pub(super) fn element_values<'a>(e: &'a ast::Expr, out: &mut Vec<&'a ast::Element>) {
    visit_expr(e, &mut |x| {
        if let ast::ExprKind::Element(el) = &x.kind {
            out.push(el);
        }
    });
}
