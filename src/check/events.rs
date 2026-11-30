//! Events and placement: what each `on`, `bubble` and `on:x={f}` can receive, and `#id`s in
//! components placed more than once, and every `#id` a world uses being placed in that world.
//!
//! Which events can arrive at a component's markup (LANGUAGE.md §9): an explicit `emit` leaves
//! its component and arrives at the element where it was placed; events from inside a
//! component stop at its boundary unless it says `bubble name;`. So the custom events a placed
//! `<d>` sends into its parent's markup are d's own `emit`s plus those it bubbles (if they can
//! arrive inside d). Slotted children belong to whoever wrote them, which the markup tables
//! already record (an element's owner is the component whose source it is written in).
//! Built-in events (`talk`, `use`, ...) can come from any element; `start` is broadcast.

use std::collections::{BTreeMap, BTreeSet};

use super::env::{Origin, ParamSig};
use super::suggest;
use super::types::*;
use super::{Checker, ElementInfo, Handler, TagTarget};
use crate::syntax::ast::{self, Node, NodeId};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::{FileId, Span};

/// Events every element can fire.
pub const ELEMENT_EVENTS: [&str; 9] = [
    "talk", "use", "enter", "leave", "spawn", "hurt", "death", "tick", "pickup",
];
/// Broadcast to every component with an `on start` (once per world), or an `on join` (as a
/// player joining the map: their first join, `first` true, and each time they come back).
pub const BROADCAST_EVENTS: [&str; 2] = ["start", "join"];

/// The values a built-in event sends after the element it happened to, in order (user,
/// 2026-11-29): `hurt(by: Entity?, amount: real)`, `death(by: Entity?)`. `by` is whoever
/// attacked (a player or not; `none` if nobody did), `amount` the health lost. A handler may
/// take the element, then any prefix of these, like the values of a custom event.
pub fn builtin_values(event: &str) -> &'static [(&'static str, BuiltinValue)] {
    match event {
        "hurt" => &[
            ("by", BuiltinValue::Attacker),
            ("amount", BuiltinValue::Real),
        ],
        "death" => &[("by", BuiltinValue::Attacker)],
        "join" => &[("first", BuiltinValue::Bool)],
        _ => &[],
    }
}

/// The type of a value a built-in event sends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BuiltinValue {
    /// `Entity?`.
    Attacker,
    /// `real`.
    Real,
    /// `bool`.
    Bool,
}

fn is_builtin_event(e: &str) -> bool {
    ELEMENT_EVENTS.contains(&e) || BROADCAST_EVENTS.contains(&e)
}

/// An `on:x={f}` binding waiting for every `emit` to be known.
#[derive(Clone, Debug)]
pub(super) struct PendingHandler {
    pub file: FileId,
    pub attr: NodeId,
    pub span: Span,
    pub event: String,
    pub event_span: Span,
    pub func: FnRef,
    pub element: ElementInfo,
    pub tag: String,
}

/// Custom events and the argument types of each place that sends them.
type Events = BTreeMap<String, Vec<(Vec<Ty>, Span)>>;

impl<'a> Checker<'a> {
    /// The custom events that can arrive at `c`'s markup, from the components placed in it.
    fn arriving(
        &self,
        c: CompId,
        memo: &mut BTreeMap<CompId, Events>,
        visiting: &mut BTreeSet<CompId>,
    ) -> Events {
        if let Some(e) = memo.get(&c) {
            return e.clone();
        }
        if !visiting.insert(c) {
            return Events::new();
        }
        let mut out = Events::new();
        let placed: Vec<CompId> = self
            .tables
            .iter()
            .flat_map(|t| t.elements.values())
            .filter(|i| i.owner == c)
            .filter_map(|i| match i.target {
                TagTarget::Component(d) => Some(d),
                _ => None,
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for d in placed {
            for (ev, sends) in self.sent_out(d, memo, visiting) {
                out.entry(ev).or_default().extend(sends);
            }
        }
        visiting.remove(&c);
        memo.insert(c, out.clone());
        out
    }

    /// The custom events a placed `<d>` sends to its parent: its `emit`s and what it bubbles.
    fn sent_out(
        &self,
        d: CompId,
        memo: &mut BTreeMap<CompId, Events>,
        visiting: &mut BTreeSet<CompId>,
    ) -> Events {
        let comp = self.env.comp(d);
        let mut out = Events::new();
        for e in &comp.emits {
            out.entry(e.event.clone())
                .or_default()
                .push((e.args.clone(), e.span));
        }
        let bubbles: Vec<String> = comp.bubbles.iter().map(|(b, _)| b.clone()).collect();
        if !bubbles.is_empty() {
            let inside = self.arriving(d, memo, visiting);
            for b in bubbles {
                if let Some(s) = inside.get(&b) {
                    out.entry(b).or_default().extend(s.iter().cloned());
                }
            }
        }
        out
    }

    pub(super) fn check_events(&mut self) {
        let mut memo = BTreeMap::new();
        let comps = self.user_comps();
        for &c in &comps {
            let arr = self.arriving(c, &mut memo, &mut BTreeSet::new());
            let comp = self.env.comp(c).clone();
            for on in &comp.ons {
                if is_builtin_event(&on.event) {
                    let values = self.builtin_tys(&on.event);
                    let elem_first = |q: &ParamSig| matches!(q.ty, Ty::Elem(_));
                    if !Self::takes(&on.params, Some(&elem_first), &values) {
                        self.error(
                            Diagnostic::error(
                                on.span,
                                format!("`on {}` doesn't take these params", on.event),
                            )
                            .note(self.allowed_note(
                                &on.event,
                                "the element that fired it",
                                &values,
                            )),
                        );
                    }
                    continue;
                }
                match arr.get(&on.event) {
                    Some(sends) => {
                        // One emit can arrive along several paths; report it once.
                        let mut seen: BTreeSet<(u32, u32, u32)> = BTreeSet::new();
                        for (args, span) in sends {
                            if !seen.insert((span.file.0, span.start, span.end)) {
                                continue;
                            }
                            if !Self::params_fit(&on.params, args) {
                                let got = self.show_types(args);
                                let want = self.show_params(&on.params);
                                self.error(
                                    Diagnostic::error(on.span, format!("`on {}({want})` doesn't match what is emitted: `{}({got})`", on.event, on.event))
                                        .label(*span, "emitted here"),
                                );
                            }
                        }
                    }
                    None => {
                        let known: Vec<String> = arr.keys().cloned().collect();
                        let mut d = Diagnostic::error(
                            on.span,
                            format!(
                                "no `{}` event can arrive at the markup of `{}`",
                                on.event, comp.name
                            ),
                        );
                        let mut all = known.clone();
                        all.extend(
                            ELEMENT_EVENTS
                                .iter()
                                .chain(&BROADCAST_EVENTS)
                                .map(|s| s.to_string()),
                        );
                        if let Some(s) =
                            suggest::did_you_mean(&on.event, all.iter().map(String::as_str))
                        {
                            d = d.note(s);
                        }
                        d = d.note(format!(
                            "custom events that can arrive here: {}; an `emit` arrives where its component is placed, and passes further out only with `bubble`",
                            suggest::list(&known, 20)
                        ));
                        self.error(d);
                    }
                }
            }
            for (b, span) in &comp.bubbles {
                if !arr.contains_key(b) && !is_builtin_event(b) {
                    let known: Vec<String> = arr.keys().cloned().collect();
                    let mut d = Diagnostic::error(
                        *span,
                        format!(
                            "`bubble {b}`: no `{b}` event can arrive from inside `{}`",
                            comp.name
                        ),
                    );
                    if let Some(s) = suggest::did_you_mean(b, known.iter().map(String::as_str)) {
                        d = d.note(s);
                    }
                    self.error(d.note(format!(
                        "events that can arrive here: {}",
                        suggest::list(&known, 20)
                    )));
                }
            }
        }
        // on:x={f} bindings.
        let pending = std::mem::take(&mut self.pending_handlers);
        for h in pending {
            self.check_handler(&h, &mut memo);
        }
        // Event names written as strings.
        let mut known: BTreeSet<String> = self
            .env
            .comps
            .iter()
            .flat_map(|c| c.emits.iter().map(|e| e.event.clone()))
            .collect();
        known.extend(
            ELEMENT_EVENTS
                .iter()
                .chain(&BROADCAST_EVENTS)
                .map(|s| s.to_string()),
        );
        for (ev, span) in std::mem::take(&mut self.pending_events) {
            if !known.contains(&ev) {
                let mut d = Diagnostic::error(span, format!("no component emits an event `{ev}`"));
                if let Some(s) = suggest::did_you_mean(&ev, known.iter().map(String::as_str)) {
                    d = d.note(s);
                }
                self.error(d);
            }
        }
    }

    /// Params taking an event's values: any prefix of them, in order (a handler may ignore
    /// the values it doesn't need).
    fn params_fit(params: &[ParamSig], args: &[Ty]) -> bool {
        params.len() <= args.len() && params.iter().zip(args).all(|(p, a)| fits(a, &p.ty))
    }

    /// Handler params for an event: optionally the element first (a param `el` accepts),
    /// then a prefix of the event's values.
    fn takes(params: &[ParamSig], el: Option<&dyn Fn(&ParamSig) -> bool>, values: &[Ty]) -> bool {
        if Self::params_fit(params, values) {
            return true;
        }
        match (params.first(), el) {
            (Some(q), Some(is_element)) => is_element(q) && Self::params_fit(&params[1..], values),
            _ => false,
        }
    }

    /// The types of a built-in event's values.
    fn builtin_tys(&self, event: &str) -> Vec<Ty> {
        let entity = self
            .env
            .kind_id("Entity")
            .map(Ty::kind)
            .unwrap_or(Ty::Unknown);
        builtin_values(event)
            .iter()
            .map(|(_, v)| match v {
                BuiltinValue::Attacker => Ty::opt(entity.clone()),
                BuiltinValue::Real => Ty::Real,
                BuiltinValue::Bool => Ty::Bool,
            })
            .collect()
    }

    /// "a handler takes ..." for a built-in event.
    fn allowed_note(&self, event: &str, element: &str, values: &[Ty]) -> String {
        let mut s = format!("it takes no params, or {element} first");
        if !values.is_empty() {
            let shown: Vec<String> = builtin_values(event)
                .iter()
                .zip(values)
                .map(|((n, _), t)| format!("{n}: {}", self.env.show(t)))
                .collect();
            s.push_str(&format!(
                ", then any of `{event}`'s values from the start, in order: ({})",
                shown.join(", ")
            ));
        }
        s
    }

    fn show_types(&self, ts: &[Ty]) -> String {
        ts.iter()
            .map(|t| self.env.show(t))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn show_params(&self, ps: &[ParamSig]) -> String {
        ps.iter()
            .map(|p| format!("{}: {}", p.name, self.env.show(&p.ty)))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn check_handler(&mut self, h: &PendingHandler, memo: &mut BTreeMap<CompId, Events>) {
        let el_ty = h.element.ty.clone();
        let mut custom: Option<Vec<(Vec<Ty>, Span)>> = None;
        let lenient = matches!(
            h.element.target,
            TagTarget::Placeholder(_) | TagTarget::Error
        );
        if !lenient && !is_builtin_event(&h.event) {
            let sent = match h.element.target {
                TagTarget::Component(d) => self.sent_out(d, memo, &mut BTreeSet::new()),
                _ => Events::new(),
            };
            match sent.get(&h.event) {
                Some(s) => custom = Some(s.clone()),
                None => {
                    let known: Vec<String> = sent.keys().cloned().collect();
                    let mut all = known.clone();
                    all.extend(ELEMENT_EVENTS.iter().map(|s| s.to_string()));
                    let mut d = Diagnostic::error(
                        h.event_span,
                        format!("`<{}>` never fires `{}`", h.tag, h.event),
                    );
                    if let Some(s) = suggest::did_you_mean(&h.event, all.iter().map(String::as_str))
                    {
                        d = d.note(s);
                    }
                    d = d.note(format!(
                        "events it can fire: the built-in {}{}",
                        suggest::list(&ELEMENT_EVENTS.map(String::from), 10),
                        if known.is_empty() {
                            String::new()
                        } else {
                            format!(", and {}", suggest::list(&known, 10))
                        }
                    ));
                    self.error(d);
                    return;
                }
            }
        }
        self.tab(h.file).handlers.insert(
            h.attr,
            Handler {
                event: h.event.clone(),
                func: h.func.clone(),
            },
        );
        let Some(sig) = self.sig_of(&h.func) else {
            return;
        };
        let p = &sig.params;
        // The element param is never optional (`by: Entity?` is a value of `hurt`).
        let elem_first = |q: &ParamSig| !matches!(q.ty, Ty::Opt(_)) && fits(&el_ty, &q.ty);
        let el = Some(&elem_first as &dyn Fn(&ParamSig) -> bool);
        let builtin = self.builtin_tys(&h.event);
        let ok = match &custom {
            None => Self::takes(p, el, &builtin),
            Some(sends) => sends.iter().all(|(args, _)| Self::takes(p, el, args)),
        };
        if ok {
            return;
        }
        let name = self.fn_name(&h.func);
        let el_shown = self.env.show(&el_ty);
        let mut allowed = format!(
            "no params, or one param that `<{}>` ({el_shown}) fits",
            h.tag
        );
        if let Some(sends) = &custom
            && let Some((args, _)) = sends.first()
            && !args.is_empty()
        {
            allowed.push_str(&format!(
                ", or the event's values ({}) from the start, optionally after the element",
                self.show_types(args)
            ));
        }
        if custom.is_none() && !builtin.is_empty() {
            allowed = self.allowed_note(
                &h.event,
                &format!("one param that `<{}>` ({el_shown}) fits", h.tag),
                &builtin,
            );
            allowed = allowed.trim_start_matches("it takes ").to_string();
        }
        self.error(
            Diagnostic::error(
                h.span,
                format!(
                    "handler `{name}` doesn't fit `on:{}` on `<{}>`",
                    h.event, h.tag
                ),
            )
            .note(format!("it is `{}`", self.show_sig(&name, &sig)))
            .note(format!("a handler takes {allowed}")),
        );
    }

    // ===================== #id placement =====================

    /// A component that sets an `id` inside itself may be placed only once per world (the map,
    /// or one test's world).
    pub(super) fn check_placements(&mut self) {
        let map_kind = self.env.kind_id("Map");
        let roots: Vec<CompId> = self
            .user_comps()
            .into_iter()
            .filter(|c| {
                let comp = self.env.comp(*c);
                comp.origin == Origin::Test
                    || matches!(&comp.kind, Ty::Elem(e) if Some(e.kind) == map_kind)
            })
            .collect();
        let mut reported: BTreeSet<CompId> = BTreeSet::new();
        let mut cycles: BTreeSet<CompId> = BTreeSet::new();
        for r in roots {
            let mut sites: BTreeMap<CompId, Vec<(Span, bool)>> = BTreeMap::new();
            let mut stack = vec![r];
            self.walk_placements(r, false, &mut stack, &mut sites, &mut cycles);
            self.check_world_ids(r, &sites);
            for (c, s) in sites.clone() {
                let comp = self.env.comp(c);
                if comp.ids.is_empty() || reported.contains(&c) {
                    continue;
                }
                let many = s.len() > 1 || s.iter().any(|(_, m)| *m);
                if !many {
                    continue;
                }
                reported.insert(c);
                let (id, id_span) = comp.ids[0].clone();
                let name = comp.name.clone();
                let mut d = Diagnostic::error(
                    id_span,
                    format!(
                        "`id=\"{id}\"` is inside component `{name}`, which is placed more than once"
                    ),
                );
                for (span, in_loop) in s.iter().take(2) {
                    d = d.label(
                        *span,
                        if *in_loop {
                            format!("`<{name}>` placed in a loop here")
                        } else {
                            format!("`<{name}>` placed here")
                        },
                    );
                }
                self.error(d.note("`#id`s are global, so each names one element; set the id where the component is placed instead (`<x id=\"...\"/>`)"));
            }
            self.check_one_spawn(r, &sites);
        }
        for c in self.user_comps() {
            for (el, _) in self.native_tags(c, "turn") {
                self.check_turn(el);
            }
        }
    }

    /// A world has at most one `<spawn/>` (the players' start): counting every placement of
    /// the components that hold one.
    fn check_one_spawn(&mut self, root: CompId, sites: &BTreeMap<CompId, Vec<(Span, bool)>>) {
        let mut found: Vec<(Span, String)> = Vec::new();
        let world: Vec<CompId> = std::iter::once(root)
            .chain(sites.keys().copied().filter(|c| *c != root))
            .collect();
        for c in world {
            let placed = if c == root {
                vec![]
            } else {
                sites.get(&c).cloned().unwrap_or_default()
            };
            let name = self.env.comp(c).name.clone();
            for (el, in_loop) in self.native_tags(c, "spawn") {
                let many = in_loop || placed.len() > 1 || placed.iter().any(|p| p.1);
                let how = if in_loop {
                    "in a loop".to_string()
                } else if many {
                    format!("in `<{name}>`, which is placed more than once")
                } else {
                    String::new()
                };
                found.push((el.name.span, how.clone()));
                if many {
                    found.push((el.name.span, how));
                }
            }
        }
        if found.len() <= 1 {
            return;
        }
        let mut d = Diagnostic::error(
            found[1].0,
            "a map has one player spawn, but there is more than one `<spawn/>` here",
        );
        for (span, how) in found.iter().take(3) {
            let label = if how.is_empty() {
                "a `<spawn/>`".to_string()
            } else {
                format!("a `<spawn/>` {how}")
            };
            d = d.label(*span, label);
        }
        self.error(d.note(
            "keep one `<spawn/>` where the players should start (without one, they start at the beginning of the road)",
        ));
    }

    /// `<turn>` takes `dir` (and `angle`) or `align`, not both.
    fn check_turn(&mut self, el: &ast::Element) {
        let has = |n: &str| el.attrs.iter().find(|a| a.name.text() == n).map(|a| a.span);
        let (dir, angle, align) = (has("dir"), has("angle"), has("align"));
        if let Some(a) = align {
            if let Some(other) = dir.or(angle) {
                self.error(
                    Diagnostic::error(other, "`<turn>` takes `align` or `dir`/`angle`, not both")
                        .label(a, "`align` turns until the road lines up with the block grid")
                        .note("`align=\"left|nearest|right\"` straightens the road onto the grid; `dir=\"left|right\" angle={...}` turns by an angle (90 if left out)"),
                );
            }
        } else if dir.is_none() {
            self.error(
                Diagnostic::error(el.name.span, "`<turn>` needs a direction: `dir=\"left\"` or `dir=\"right\"` (with `angle`, 90 if left out), or `align`")
                    .note("`<turn dir=\"left\"/>` turns a quarter left; `<turn dir=\"right\" angle={30}/>`; `<turn align=\"nearest\"/>` lines the road up with the block grid"),
            );
        }
    }

    /// The native elements named `name` in a component's markup, each with whether it is
    /// inside a loop.
    fn native_tags(&self, c: CompId, name: &str) -> Vec<(&'a ast::Element, bool)> {
        let mut out = Vec::new();
        let Some(root) = self.comp_markup(c) else {
            return out;
        };
        let file = self.env.comp(c).file;
        let mut todo: Vec<(&'a Node, bool)> = vec![(root, false)];
        while let Some((n, m)) = todo.pop() {
            match n {
                Node::Element(el) => {
                    if let Some(ElementInfo {
                        target: TagTarget::Native(d),
                        ..
                    }) = self.tables[file.0 as usize].elements.get(&el.id)
                        && self.env.comp(*d).name == name
                    {
                        out.push((el, m));
                    }
                    todo.extend(el.children.iter().rev().map(|ch| (ch, m)));
                }
                Node::For(f) => todo.extend(f.body.iter().rev().map(|ch| (ch, true))),
                Node::If(i) => {
                    for (_, b) in &i.branches {
                        todo.extend(b.iter().rev().map(|ch| (ch, m)));
                    }
                    todo.extend(i.else_body.iter().flatten().map(|ch| (ch, m)));
                }
                Node::Pick(p) => {
                    for b in &p.branches {
                        todo.extend(b.body.iter().rev().map(|ch| (ch, m)));
                    }
                }
                Node::Text(_) | Node::Expr(_) => {}
            }
        }
        out
    }

    /// Every `#id` used in a world (the root's own markup and script, and every component placed
    /// in it) must be declared in that world, or at run time it names nothing. In the map, and in
    /// a test's own markup and script, that is an error. A component placed in a test may use ids
    /// the test's world doesn't place (Emberwick's gate watches the main quest): a warning, since
    /// the simulator can't run that code but the test may never reach it.
    fn check_world_ids(&mut self, root: CompId, sites: &BTreeMap<CompId, Vec<(Span, bool)>>) {
        let world: Vec<CompId> = std::iter::once(root)
            .chain(sites.keys().copied().filter(|c| *c != root))
            .collect();
        let declared: BTreeSet<String> = world
            .iter()
            .flat_map(|c| self.env.comp(*c).ids.iter().map(|(n, _)| n.clone()))
            .collect();
        let is_test = self.env.comp(root).origin == Origin::Test;
        let root_name = self.env.comp(root).name.clone();
        let mut reported: BTreeSet<String> = BTreeSet::new();
        for c in world {
            let uses = self.env.comp(c).id_uses.clone();
            for (id, use_span) in uses {
                if declared.contains(&id) || !reported.insert(id.clone()) {
                    continue;
                }
                let Some(&(decl, decl_span)) = self.ids.get(&id) else {
                    continue;
                };
                let decl_owner = self.tables[decl.file.0 as usize]
                    .elements
                    .get(&decl.node)
                    .map(|i| self.env.comp(i.owner).name.clone())
                    .unwrap_or_default();
                let user = self.env.comp(c).name.clone();
                let world_name = if is_test {
                    format!("test \"{root_name}\"")
                } else {
                    format!("the map `<{root_name}>`")
                };
                let mut d = if c == root {
                    Diagnostic::error(
                        use_span,
                        format!("`#{id}` is not placed in {world_name}, so it names nothing here"),
                    )
                } else {
                    let mut d = Diagnostic::error(
                        use_span,
                        format!("`<{user}>` uses `#{id}`, which {world_name} doesn't place"),
                    );
                    if is_test {
                        d.severity = crate::syntax::diag::Severity::Warning;
                    }
                    if let Some((span, _)) = sites.get(&c).and_then(|s| s.first()) {
                        d = d.label(*span, format!("`<{user}>` placed here"));
                    }
                    d
                };
                d = d.label(decl_span, format!("declared here, in `<{decl_owner}>`"));
                d = d.note(format!(
                    "place `<{decl_owner}/>` in {world_name} too, so the id exists there"
                ));
                self.error(d);
            }
        }
    }

    fn walk_placements(
        &mut self,
        c: CompId,
        many: bool,
        stack: &mut Vec<CompId>,
        sites: &mut BTreeMap<CompId, Vec<(Span, bool)>>,
        cycles: &mut BTreeSet<CompId>,
    ) {
        let Some(root) = self.comp_markup(c) else {
            return;
        };
        let file = self.env.comp(c).file;
        let mut todo: Vec<(&'a Node, bool)> = vec![(root, many)];
        while let Some((n, m)) = todo.pop() {
            match n {
                Node::Element(el) => {
                    if let Some(ElementInfo {
                        target: TagTarget::Component(d),
                        ..
                    }) = self.tables[file.0 as usize].elements.get(&el.id).cloned()
                    {
                        if stack.contains(&d) {
                            if cycles.insert(d) {
                                let name = self.env.comp(d).name.clone();
                                self.error(
                                    Diagnostic::error(el.name.span, format!("`<{name}>` places itself (through its own markup)"))
                                        .note("a component can't contain itself: expansion would never end"),
                                );
                            }
                        } else {
                            let entry = sites.entry(d).or_default();
                            entry.push((el.name.span, m));
                            // Two placements are enough to know; don't walk further copies.
                            if entry.len() <= 2 {
                                stack.push(d);
                                self.walk_placements(d, m, stack, sites, cycles);
                                stack.pop();
                            }
                        }
                    }
                    for ch in el.children.iter().rev() {
                        todo.push((ch, m));
                    }
                }
                Node::For(f) => {
                    for ch in f.body.iter().rev() {
                        todo.push((ch, true));
                    }
                }
                Node::If(i) => {
                    for (_, b) in &i.branches {
                        for ch in b.iter().rev() {
                            todo.push((ch, m));
                        }
                    }
                    for ch in i.else_body.iter().flatten() {
                        todo.push((ch, m));
                    }
                }
                Node::Pick(p) => {
                    for b in &p.branches {
                        for ch in b.body.iter().rev() {
                            todo.push((ch, m));
                        }
                    }
                }
                Node::Text(_) | Node::Expr(_) => {}
            }
        }
    }
}
