//! After expansion: values that depend on runtime state, judged by the sink of the place they
//! are written to ([`crate::check::places`]; docs/SCRIPT.md, "Where reactive `{% if %}`
//! works"). The checker reports the ones that read state directly; this pass sees every value
//! as expansion left it, so it also finds the ones that came in through a param
//! (`<named label={<text>{% if lit %}...</text>}/>` reaching an entity's `name`, `<gem
//! shine={lit}/>` given by a script), with the same words:
//!
//! - in a fixed place (an item stack written once, a trade, an entity's `health`...), a
//!   reactive `{% if %}` or a runtime value is an error;
//! - in a re-applied or decided place, a value must choose between values known when compiled
//!   (`{% if %}`, `if`, a `bool`), or show a whole number where the sink takes one (a name, a
//!   sign, an item in a container or equipment); anything else is a "not yet" error.

use super::value::{Residual, Value};
use super::{Instance, Kind};
use crate::check::places::{self, Ctx, Elem, Sink};
use crate::reactive::{Decisions, Initial};
use crate::syntax::ast::Registry;
use crate::syntax::diag::Diagnostic;

/// Errors for every runtime value under `root` written where it can't follow the state.
pub fn check(root: &Instance) -> Vec<Diagnostic> {
    let init = Initial::new(root);
    let mut w = Walk {
        init: &init,
        out: Vec::new(),
    };
    w.node(root, Ctx::World, "map", None);
    w.out
}

/// What an instance is for the places it makes, and whether it is a use of a user component
/// (whose params aren't places).
pub fn elem_of(n: &Instance) -> (Elem<'static>, bool) {
    match &n.kind {
        Kind::Vanilla { registry, .. } => (
            match registry {
                Registry::Item => Elem::Item {
                    slot: n.slot.is_some(),
                },
                Registry::Entity => Elem::Entity,
                Registry::Block => Elem::Block,
            },
            false,
        ),
        Kind::Native(name) => (Elem::Native(places::native(name, n.slot.is_some())), false),
        // A component's use counts as its root (an item component in a chest is an item).
        Kind::Component { .. } => {
            let root = n
                .children
                .iter()
                .find(|c| !matches!(c.kind, Kind::Text(_)))
                .map(elem_of);
            let e = match root {
                Some((Elem::Item { .. }, _)) => Elem::Item {
                    slot: n.slot.is_some(),
                },
                Some((Elem::Entity, _)) => Elem::Entity,
                _ => Elem::Other,
            };
            (e, true)
        }
        _ => (Elem::Other, true),
    }
}

/// The reads of a runtime value, in words.
fn reads(r: &Residual) -> String {
    super::markup::reads_text(r)
}

struct Walk<'i> {
    init: &'i Initial,
    out: Vec<Diagnostic>,
}

impl Walk<'_> {
    /// `n` sitting in `here`, inside the element tagged `owner`; `entity_if`: the reactive
    /// `{% if %}` among an entity's children `n` is in (its node).
    fn node(&mut self, n: &Instance, here: Ctx, owner: &str, entity_if: Option<&Instance>) {
        match &n.kind {
            Kind::Switch => return self.switch(n, here, owner),
            Kind::Case { .. } => {
                for c in &n.children {
                    self.node(c, here, owner, entity_if);
                }
                return;
            }
            Kind::Text(_) => return,
            _ => {}
        }
        let (elem, is_use) = elem_of(n);
        if let Some(sw) = entity_if
            && let Sink::Fixed(f) = here.presence(elem)
        {
            let r = switch_reads(sw);
            self.out
                .push(places::fixed(f, &format!("`<{}>`", n.tag), sw.span, &r));
            return;
        }
        if !is_use {
            for a in &n.attrs {
                // Params and placements are places; a property's value flows on to where it
                // is read.
                let Value::Runtime(r) = &a.value else {
                    continue;
                };
                if !matches!(a.role, super::Role::Param | super::Role::Placement) {
                    continue;
                }
                let Some(sink) = here.attr(elem, &a.name) else {
                    continue;
                };
                let what = format!("`<{}>`'s `{}`", n.tag, a.name);
                self.value(sink, &what, &a.value, r, a.span.unwrap_or(n.span));
            }
        }
        let inner = if is_use { here } else { here.inner(elem) };
        let text = matches!(elem, Elem::Native("lore" | "page"));
        for c in &n.children {
            if text && let Kind::Text(v @ Value::Runtime(r)) = &c.kind {
                self.value(inner.text(), &format!("`<{}>`", n.tag), v, r, c.span);
            }
            self.node(c, inner, &n.tag, None);
        }
        for (_, s) in &n.script_items {
            // An item a script gives is an item stack made once; an element it spawns is
            // decided when it is spawned (its entities are entities).
            self.node(s, Ctx::World, &s.tag, None);
        }
    }

    /// A runtime value `v` written to a place with `sink`.
    fn value(
        &mut self,
        sink: Sink,
        what: &str,
        v: &Value,
        r: &Residual,
        at: crate::syntax::source::Span,
    ) {
        match sink {
            Sink::Fixed(f) => self.out.push(places::fixed(f, what, at, &reads(r))),
            _ => {
                let mut d = Decisions::default();
                match d.value(v, self.init) {
                    Err(e) => self.out.push(places::not_yet(what, at, &e.0.to_string())),
                    Ok(()) if !sink.takes_numbers() => {
                        if let Some(n) = d.numbers.first() {
                            self.out
                                .push(places::no_numbers(what, at, &reads(&n.residual())));
                        }
                    }
                    Ok(()) => {}
                }
            }
        }
    }

    /// A reactive `{% if %}` sitting in `here`.
    fn switch(&mut self, sw: &Instance, here: Ctx, owner: &str) {
        if here == Ctx::Entity {
            // Each element in it is judged by its own sink.
            for case in &sw.children {
                for c in &case.children {
                    self.node(c, here, owner, Some(sw));
                }
            }
            return;
        }
        if let Sink::Fixed(f) = here.content() {
            self.out.push(places::fixed(
                f,
                &format!("`<{owner}>`"),
                sw.span,
                &switch_reads(sw),
            ));
            // One error per `{% if %}`: what is inside it is the same mistake.
            return;
        }
        for case in &sw.children {
            for c in &case.children {
                self.node(c, here, owner, None);
            }
        }
    }
}

/// What a switch's conditions read, in words.
fn switch_reads(sw: &Instance) -> String {
    sw.children
        .iter()
        .find_map(|c| match &c.kind {
            Kind::Case {
                cond: Some(Value::Runtime(r)),
            } => Some(reads(r)),
            _ => None,
        })
        .unwrap_or_else(|| "runtime values".into())
}
