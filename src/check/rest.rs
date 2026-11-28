//! `..rest`: attributes a component forwards to one element of its markup (LANGUAGE.md §5).
//!
//! `component workshop(weight: int = 1, ..rest) { <room weight={weight} {..rest}>...</room> }`
//! lets `<workshop door="street"/>` set `<room>`'s `door`. The rest param is opaque: it can only
//! be spread, onto exactly one element of the component's own markup (not inside a
//! `{% for %}`). Its type is the target's params minus the component's own, minus the params
//! the component already writes on the target, and never `children`, the fixed attributes
//! (`ref id slot style layout`) or placements: those apply where the component is placed. When
//! the target is another component with a `..rest`, that one's forwarded params chain through.

use std::collections::BTreeSet;

use super::Checker;
use super::TagTarget;
use super::env::{FIXED_ATTRS, Origin, ParamSig, TagTargetRef};
use super::types::*;
use crate::syntax::ast::{self, Node};
use crate::syntax::diag::Diagnostic;

/// What a component's `..rest` carries.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct Forward {
    /// The target accepts anything (a placeholder), so any attribute may be forwarded.
    pub any: bool,
    /// The params that can be forwarded, in the target's order.
    pub params: Vec<ParamSig>,
    /// The target as written (`<room>`), for messages.
    pub target: String,
    /// Params the component (or a component further down the chain) already writes on its
    /// target, with that target's tag: forwarding them too is an error.
    pub blocked: Vec<(String, String)>,
}

impl Forward {
    pub fn param(&self, name: &str) -> Option<&ParamSig> {
        self.params.iter().find(|p| p.name == name)
    }
}

/// A `{..name}` found in a component's markup.
struct Found<'a> {
    el: &'a ast::Element,
    spread: &'a ast::Spread,
    in_for: bool,
}

fn collect_spreads<'a>(node: &'a Node, in_for: bool, out: &mut Vec<Found<'a>>) {
    match node {
        Node::Element(el) => {
            for spread in &el.spreads {
                out.push(Found { el, spread, in_for });
            }
            for c in &el.children {
                collect_spreads(c, in_for, out);
            }
        }
        Node::For(f) => {
            for c in &f.body {
                collect_spreads(c, true, out);
            }
        }
        Node::If(i) => {
            for (_, body) in &i.branches {
                for c in body {
                    collect_spreads(c, in_for, out);
                }
            }
            for c in i.else_body.iter().flatten() {
                collect_spreads(c, in_for, out);
            }
        }
        Node::Pick(p) => {
            for b in &p.branches {
                for c in &b.body {
                    collect_spreads(c, in_for, out);
                }
            }
        }
        Node::Text(_) | Node::Expr(_) => {}
    }
}

impl<'a> Checker<'a> {
    /// After tag resolution: finds where each `..rest` is spread and what it targets, and
    /// reports spreads that aren't exactly one, outside a loop, of a declared rest.
    pub(super) fn resolve_rests(&mut self) {
        for c in self.user_comps() {
            let comp = self.env.comp(c);
            let file = comp.file;
            let cname = comp.name.clone();
            let is_test = comp.origin == Origin::Test;
            let rest = comp.rest.clone();
            let mut found = Vec::new();
            if let Some(m) = self.comp_markup(c) {
                collect_spreads(m, false, &mut found);
            }
            let any_spread = !found.is_empty();
            let mut first: Option<&'a ast::Element> = None;
            let mut first_span = None;
            for f in found {
                let n = &f.spread.name.name;
                let Some(rest) = &rest else {
                    let d = if is_test {
                        Diagnostic::error(
                            f.spread.span,
                            format!("`{{..{n}}}` in a test: there is no `..rest` to forward"),
                        )
                        .note("only a component's markup can spread its own `..rest` param")
                    } else {
                        Diagnostic::error(
                            f.spread.span,
                            format!("`{{..{n}}}`: component `{cname}` has no `..{n}` param"),
                        )
                        .note(format!(
                            "declare it as the last param, `component {cname}(..., ..{n})`, to forward the attributes of `<{cname}>` that it doesn't declare to this element"
                        ))
                    };
                    self.error(d);
                    continue;
                };
                if *n != rest.name {
                    let mut d = Diagnostic::error(
                        f.spread.span,
                        format!("`{{..{n}}}`: component `{cname}` has no `..{n}` param"),
                    );
                    d = d.note(format!(
                        "its rest param is `..{0}`: write `{{..{0}}}`",
                        rest.name
                    ));
                    self.error(d);
                    continue;
                }
                if f.in_for {
                    self.error(
                        Diagnostic::error(
                            f.spread.span,
                            format!("`{{..{n}}}` can't be inside a `{{% for %}}`"),
                        )
                        .note("a component forwards its attributes to exactly one element; spread them on an element outside the loop"),
                    );
                    continue;
                }
                if let Some(prev) = first_span {
                    self.error(
                        Diagnostic::error(
                            f.spread.span,
                            format!("`..{n}` is spread twice: it forwards to exactly one element"),
                        )
                        .label(prev, "first spread here"),
                    );
                    continue;
                }
                first = Some(f.el);
                first_span = Some(f.spread.span);
            }
            let Some(rest) = rest else { continue };
            let Some(el) = first else {
                if !any_spread {
                    self.error(
                        Diagnostic::error(rest.span, format!("`..{}` is never spread", rest.name))
                            .note(format!(
                                "write `{{..{}}}` among the attributes of the one element that should get the attributes `<{cname}>` doesn't declare",
                                rest.name
                            )),
                    );
                }
                continue;
            };
            let info = self.tables[file.0 as usize].elements.get(&el.id).cloned();
            let target = match info.map(|i| i.target) {
                Some(TagTarget::Component(s) | TagTarget::Native(s)) if self.is_transparent(s) => {
                    self.error(
                        Diagnostic::error(
                            first_span.unwrap_or(el.span),
                            format!("`<{}>` takes no attributes to forward", el.name.text()),
                        )
                        .note("spread `..rest` onto an element with params (a room, a vanilla block, a component)"),
                    );
                    TagTargetRef::Any
                }
                Some(TagTarget::Component(s) | TagTarget::Native(s)) => TagTargetRef::Sig(s),
                Some(TagTarget::Vanilla { sig, .. }) => TagTargetRef::Sig(sig),
                _ => TagTargetRef::Any,
            };
            let mut written: Vec<String> = el
                .attrs
                .iter()
                .filter(|a| a.name.prefix.is_none())
                .map(|a| a.name.text())
                .collect();
            for ch in &el.children {
                if let Node::Element(ce) = ch
                    && let Some(s) = self.tables[file.0 as usize].child_slots.get(&ce.id)
                    && s != "children"
                {
                    written.push(s.clone());
                }
            }
            let r = self.env.comps[c.0 as usize]
                .rest
                .as_mut()
                .expect("rest checked above");
            r.spread = Some(ElementRef { file, node: el.id });
            r.target = Some(target);
            r.target_tag = el.name.text();
            r.written = written;
        }
    }

    /// What component `c`'s `..rest` carries (empty if it has none).
    pub(super) fn forwarded(&self, c: CompId) -> Forward {
        self.forwarded_in(c, &mut BTreeSet::new())
    }

    fn forwarded_in(&self, c: CompId, visiting: &mut BTreeSet<CompId>) -> Forward {
        let comp = self.env.comp(c);
        let Some(rest) = &comp.rest else {
            return Forward::default();
        };
        let mut f = Forward {
            target: format!("<{}>", rest.target_tag),
            ..Forward::default()
        };
        let sig = match rest.target {
            Some(TagTargetRef::Sig(s)) => s,
            // Never spread (reported), or onto a placeholder: accept anything.
            _ => {
                f.any = true;
                return f;
            }
        };
        if !visiting.insert(c) {
            f.any = true; // a cycle: reported where the components place each other
            return f;
        }
        let t = self.env.comp(sig);
        let mut cands: Vec<ParamSig> = t.params.clone();
        if t.origin == Origin::User && self.is_item_kind(&t.kind) && t.param("count").is_none() {
            cands.push(ParamSig {
                name: "count".into(),
                ty: Ty::Int,
                has_default: true,
                span: None,
            });
        }
        if t.origin == Origin::User && t.rest.is_some() {
            let inner = self.forwarded_in(sig, visiting);
            f.any |= inner.any;
            f.blocked.extend(inner.blocked);
            cands.extend(inner.params);
        }
        for p in cands {
            if p.name == "children"
                || FIXED_ATTRS.contains(&p.name.as_str())
                || self.env.placements.contains_key(&p.name)
                || comp.param(&p.name).is_some()
                || f.param(&p.name).is_some()
            {
                continue;
            }
            if rest.written.contains(&p.name) {
                f.blocked.push((p.name.clone(), rest.target_tag.clone()));
                continue;
            }
            f.params.push(p);
        }
        visiting.remove(&c);
        f
    }

    /// "and forwards to its `<room>`: door: text?" for `params_note`, if `c` has a rest.
    pub(super) fn forwarded_note(&self, c: CompId) -> Option<String> {
        self.env.comp(c).rest.as_ref()?;
        let f = self.forwarded(c);
        if f.any {
            return Some(format!("forwards anything else to its `{}`", f.target));
        }
        let ps: Vec<String> = f
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, self.env.show(&p.ty)))
            .collect();
        Some(if ps.is_empty() {
            format!("its `{}` takes nothing more to forward", f.target)
        } else {
            format!("forwards to its `{}`: {}", f.target, ps.join(", "))
        })
    }

    /// Candidates for "did you mean" at a use of `c`: the params its rest forwards.
    pub(super) fn forwarded_names(&self, c: CompId) -> Vec<String> {
        self.forwarded(c)
            .params
            .into_iter()
            .map(|p| p.name)
            .collect()
    }

    /// `rest` used as a value: it is opaque.
    pub(super) fn rest_as_value(&mut self, name: &str, span: crate::syntax::source::Span) {
        self.error(
            Diagnostic::error(span, format!("`{name}` holds forwarded attributes and can only be spread"))
                .note(format!("write `{{..{name}}}` among the attributes of one element; it can't be read, passed or changed")),
        );
    }
}
