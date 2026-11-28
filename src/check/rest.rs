//! `..rest`: attributes a component forwards to elements of its markup (LANGUAGE.md §5).
//!
//! `component workshop(weight: int = 1, ..rest) { <room weight={weight} {..rest}>...</room> }`
//! lets `<workshop door="street"/>` set `<room>`'s `door`. The rest param is opaque: it can only
//! be spread, onto any number of elements of the component's own markup (inside a
//! `{% for %}` too); each of them gets a copy of every forwarded value. Its type is the params
//! that **every** target accepts (with the same type), minus the component's own, and never
//! `children`, the fixed attributes (`ref id slot style layout`) or placements: those apply
//! where the component is placed. A forwarded param is required at the use when any target
//! requires it. A param the component writes on one of its targets itself can't be forwarded
//! (an error at the use). When a target is another component with a `..rest`, that one's
//! forwarded params chain through.

use std::collections::BTreeSet;

use super::Checker;
use super::TagTarget;
use super::env::{FIXED_ATTRS, Origin, ParamSig, RestSpread, TagTargetRef};
use super::types::*;
use crate::syntax::ast::{self, Node};
use crate::syntax::diag::Diagnostic;

/// What a component's `..rest` carries.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct Forward {
    /// Every target accepts anything (placeholders), so any attribute may be forwarded.
    pub any: bool,
    /// The params that can be forwarded, in the first target's order.
    pub params: Vec<ParamSig>,
    /// The targets as written (`<room>`, or `<chest>` and `<barrel>`), for messages.
    pub target: String,
    /// Params some target takes that can't be forwarded, with why ("it sets `locked` on its
    /// `<chest>` itself"): the component (or one further down the chain) writes it on a
    /// target, another target doesn't take it, or the targets take it as different types.
    /// Giving one at the use is an error saying why.
    pub refused: Vec<(String, String)>,
}

impl Forward {
    fn refuse(&mut self, name: &str, why: String) {
        if !self.refused.iter().any(|(n, _)| n == name) {
            self.refused.push((name.to_string(), why));
        }
    }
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
}

fn collect_spreads<'a>(node: &'a Node, out: &mut Vec<Found<'a>>) {
    match node {
        Node::Element(el) => {
            for spread in &el.spreads {
                out.push(Found { el, spread });
            }
            for c in &el.children {
                collect_spreads(c, out);
            }
        }
        Node::For(f) => {
            for c in &f.body {
                collect_spreads(c, out);
            }
        }
        Node::If(i) => {
            for (_, body) in &i.branches {
                for c in body {
                    collect_spreads(c, out);
                }
            }
            for c in i.else_body.iter().flatten() {
                collect_spreads(c, out);
            }
        }
        Node::Pick(p) => {
            for b in &p.branches {
                for c in &b.body {
                    collect_spreads(c, out);
                }
            }
        }
        Node::Text(_) | Node::Expr(_) => {}
    }
}

impl<'a> Checker<'a> {
    /// After tag resolution: finds every element each `..rest` is spread onto and what it
    /// targets, and reports spreads of a rest the component doesn't declare.
    pub(super) fn resolve_rests(&mut self) {
        for c in self.user_comps() {
            let comp = self.env.comp(c);
            let file = comp.file;
            let cname = comp.name.clone();
            let is_test = comp.origin == Origin::Test;
            let rest = comp.rest.clone();
            let mut found = Vec::new();
            if let Some(m) = self.comp_markup(c) {
                collect_spreads(m, &mut found);
            }
            let any_spread = !found.is_empty();
            let mut spreads: Vec<RestSpread> = Vec::new();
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
                let el = f.el;
                if spreads.iter().any(|s| s.el.node == el.id) {
                    // `{..rest}` twice on one element: the second adds nothing.
                    continue;
                }
                let info = self.tables[file.0 as usize].elements.get(&el.id).cloned();
                let target = match info.map(|i| i.target) {
                    Some(TagTarget::Component(s) | TagTarget::Native(s))
                        if self.is_transparent(s) =>
                    {
                        self.error(
                            Diagnostic::error(
                                f.spread.span,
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
                spreads.push(RestSpread {
                    el: ElementRef { file, node: el.id },
                    target,
                    tag: el.name.text(),
                    written,
                });
            }
            let Some(rest) = rest else { continue };
            if !any_spread {
                self.error(
                    Diagnostic::error(rest.span, format!("`..{}` is never spread", rest.name))
                        .note(format!(
                            "write `{{..{}}}` among the attributes of each element that should get the attributes `<{cname}>` doesn't declare",
                            rest.name
                        )),
                );
            }
            self.env.comps[c.0 as usize]
                .rest
                .as_mut()
                .expect("rest checked above")
                .spreads = spreads;
        }
    }

    /// Whether `el` is an element component `c` spreads its `..rest` onto.
    pub(super) fn spreads_onto(&self, c: CompId, el: ElementRef) -> bool {
        self.env
            .comp(c)
            .rest
            .as_ref()
            .is_some_and(|r| r.spreads.iter().any(|s| s.el == el))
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
        let mut tags: Vec<String> = Vec::new();
        for s in &rest.spreads {
            let t = format!("`<{}>`", s.tag);
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        let mut f = Forward {
            target: match tags.len() {
                0 => "element".to_string(),
                1 => tags[0].clone(),
                n => format!("{} and {}", tags[..n - 1].join(", "), tags[n - 1]),
            },
            ..Forward::default()
        };
        if !visiting.insert(c) {
            f.any = true; // a cycle: reported where the components place each other
            return f;
        }
        // Each target's candidates: its params (and what its own rest forwards), minus
        // what never forwards. A placeholder target (or an error) accepts anything.
        let mut per_target: Vec<(&str, Vec<ParamSig>)> = Vec::new();
        for s in &rest.spreads {
            let TagTargetRef::Sig(sig) = s.target else {
                continue;
            };
            let t = self.env.comp(sig);
            let mut cands: Vec<ParamSig> = t.params.clone();
            if t.origin == Origin::User && self.is_item_kind(&t.kind) && t.param("count").is_none()
            {
                cands.push(ParamSig {
                    name: "count".into(),
                    ty: Ty::Int,
                    has_default: true,
                    span: None,
                });
            }
            if t.origin == Origin::User && t.rest.is_some() {
                let inner = self.forwarded_in(sig, visiting);
                for (n, why) in inner.refused {
                    f.refuse(&n, why);
                }
                if inner.any {
                    // Onto placeholders only: this target accepts anything forwarded.
                    continue;
                }
                cands.extend(inner.params);
            }
            let mut mine: Vec<ParamSig> = Vec::new();
            for p in cands {
                if p.name == "children"
                    || FIXED_ATTRS.contains(&p.name.as_str())
                    || self.env.placements.contains_key(&p.name)
                    || comp.param(&p.name).is_some()
                    || mine.iter().any(|q| q.name == p.name)
                {
                    continue;
                }
                if s.written.contains(&p.name) {
                    let why = format!("it sets `{0}` on its `<{1}>` itself", p.name, s.tag);
                    f.refuse(&p.name, why);
                    continue;
                }
                mine.push(p);
            }
            per_target.push((&s.tag, mine));
        }
        visiting.remove(&c);
        if per_target.is_empty() {
            f.any = true;
            return f;
        }
        // Every name some target takes, in order of first appearance.
        let mut names: Vec<&str> = Vec::new();
        for (_, ps) in &per_target {
            for p in ps {
                if !names.contains(&p.name.as_str()) {
                    names.push(&p.name);
                }
            }
        }
        for name in names {
            if f.refused.iter().any(|(n, _)| n == name) {
                continue;
            }
            let mut q: Option<ParamSig> = None;
            let mut lacking: Vec<String> = Vec::new();
            let mut types: Vec<&Ty> = Vec::new();
            for (tag, ps) in &per_target {
                match ps.iter().find(|x| x.name == name) {
                    Some(x) => {
                        if !types.contains(&&x.ty) {
                            types.push(&x.ty);
                        }
                        match &mut q {
                            Some(q) => q.has_default &= x.has_default,
                            None => q = Some(x.clone()),
                        }
                    }
                    None => {
                        let t = format!("`<{tag}>`");
                        if !lacking.contains(&t) {
                            lacking.push(t);
                        }
                    }
                }
            }
            if !lacking.is_empty() {
                let why = format!(
                    "it forwards its attributes to {} too, which {} no `{name}`",
                    lacking.join(", "),
                    if lacking.len() == 1 { "takes" } else { "take" }
                );
                f.refuse(name, why);
                continue;
            }
            if types.len() > 1 {
                let shown: Vec<String> = types
                    .iter()
                    .map(|t| format!("`{}`", self.env.show(t)))
                    .collect();
                let why = format!(
                    "its targets take `{name}` as different types ({})",
                    shown.join(", ")
                );
                f.refuse(name, why);
                continue;
            }
            f.params.extend(q);
        }
        f
    }

    /// "and forwards to its `<room>`: door: text?" for `params_note`, if `c` has a rest.
    pub(super) fn forwarded_note(&self, c: CompId) -> Option<String> {
        self.env.comp(c).rest.as_ref()?;
        let f = self.forwarded(c);
        if f.any {
            return Some(format!("forwards anything else to its {}", f.target));
        }
        let ps: Vec<String> = f
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, self.env.show(&p.ty)))
            .collect();
        Some(if ps.is_empty() {
            format!("its {} takes nothing more to forward", f.target)
        } else {
            format!("forwards to its {}: {}", f.target, ps.join(", "))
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
