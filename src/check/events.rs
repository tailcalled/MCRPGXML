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
/// 2026-11-29): `hurt(by: ref Entity?, amount: real)`, `death(by: ref Entity?)`. `by` is whoever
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
    /// `ref Entity?`.
    Attacker,
    /// `real`.
    Real,
    /// `bool`.
    Bool,
}

/// The kinds whose elements send a built-in element event (user, 2026-12-07: a handler for an
/// event its element never sends is an error). `pickup` goes outward from a `<pickup>` through
/// what holds it; `use` on an item is a right-click with it in hand.
fn builtin_senders(event: &str) -> &'static [&'static str] {
    const PLACES: [&str; 5] = ["Region", "Building", "Floor", "Room", "Prop"];
    match event {
        "talk" => &["Entity", "Region", "Building", "Floor", "Room", "Prop"],
        "use" => &[
            "Entity", "Region", "Building", "Floor", "Room", "Prop", "Item",
        ],
        "enter" | "leave" => &PLACES,
        "pickup" => &["Region", "Building", "Floor", "Room", "Prop", "Map"],
        "spawn" | "hurt" | "death" | "tick" => &["Entity"],
        _ => &[],
    }
}

/// Why an element doesn't send a built-in event, for the error.
fn builtin_why(event: &str) -> Option<&'static str> {
    Some(match event {
        "talk" | "use" => {
            "`talk` and `use` are a right-click on something in the world (`use` also on an item component's root item, held)"
        }
        "enter" | "leave" => {
            "`enter` and `leave` are a player coming into or leaving a place: an area, a room, a floor, a building or a prop's block"
        }
        "pickup" => "`pickup` comes from a `<pickup>`, and goes outward through what holds it",
        "spawn" | "hurt" | "death" | "tick" => {
            "`spawn`, `hurt`, `death` and `tick` are events of entities"
        }
        _ => return None,
    })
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
    /// The components written inside the element: their custom events pass it on their way
    /// out (LANGUAGE.md, `emit`), so it may bind them too.
    pub inside: Vec<CompId>,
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

    /// The elements a built-in event can come from when it arrives at `c`'s members (`on
    /// talk`): each element of its markup with an `on:talk` binding (the event fires there and
    /// bubbles out), each `<pickup>` for `pickup` (it fires without one), and what components
    /// placed in it pass on with `bubble talk;`.
    fn builtin_firers(
        &self,
        c: CompId,
        bound: &BTreeMap<CompId, BTreeMap<String, Vec<Ty>>>,
        memo: &mut BTreeMap<CompId, BTreeMap<String, Vec<Ty>>>,
        visiting: &mut BTreeSet<CompId>,
    ) -> BTreeMap<String, Vec<Ty>> {
        if let Some(m) = memo.get(&c) {
            return m.clone();
        }
        if !visiting.insert(c) {
            return BTreeMap::new();
        }
        let mut out = bound.get(&c).cloned().unwrap_or_default();
        let mut placed: BTreeSet<CompId> = BTreeSet::new();
        for t in &self.tables {
            for i in t.elements.values().filter(|i| i.owner == c) {
                match i.target {
                    TagTarget::Component(d) => {
                        placed.insert(d);
                    }
                    TagTarget::Native(n) if self.env.comp(n).name == "pickup" => {
                        out.entry("pickup".into()).or_default().push(i.ty.clone());
                    }
                    _ => {}
                }
            }
        }
        for d in placed {
            let bubbles: Vec<String> = self
                .env
                .comp(d)
                .bubbles
                .iter()
                .map(|(b, _)| b.clone())
                .collect();
            if bubbles.iter().all(|b| !is_builtin_event(b)) {
                continue;
            }
            let inside = self.builtin_firers(d, bound, memo, visiting);
            for b in bubbles {
                if let Some(ts) = inside.get(&b) {
                    out.entry(b).or_default().extend(ts.iter().cloned());
                }
            }
        }
        visiting.remove(&c);
        memo.insert(c, out.clone());
        out
    }

    pub(super) fn check_events(&mut self) {
        let mut memo = BTreeMap::new();
        let comps = self.user_comps();
        // Built-in events bound in markup (`on:talk`), by the component whose markup it is.
        let mut bound: BTreeMap<CompId, BTreeMap<String, Vec<Ty>>> = BTreeMap::new();
        for h in &self.pending_handlers {
            if is_builtin_event(&h.event) {
                bound
                    .entry(h.element.owner)
                    .or_default()
                    .entry(h.event.clone())
                    .or_default()
                    .push(h.element.ty.clone());
            }
        }
        let mut firer_memo = BTreeMap::new();
        for &c in &comps {
            let sent = self.sent_out(c, &mut memo, &mut BTreeSet::new());
            self.sends.insert(c, sent.into_keys().collect());
        }
        for &c in &comps {
            let arr = self.arriving(c, &mut memo, &mut BTreeSet::new());
            let firers = self.builtin_firers(c, &bound, &mut firer_memo, &mut BTreeSet::new());
            let comp = self.env.comp(c).clone();
            for on in &comp.ons {
                // An element's own event runs only what is bound on the element (user,
                // 2026-12-07: a member that is never called is an error). `pickup` goes outward.
                // (One a component sends with `emit talk;` arrives like any custom event.)
                let custom = arr.contains_key(&on.event);
                if ELEMENT_EVENTS.contains(&on.event.as_str()) && on.event != "pickup" && !custom {
                    self.error(
                        Diagnostic::error(
                            on.span,
                            format!("`on {}` as a member never runs", on.event),
                        )
                        .note(format!(
                            "`{0}` happens to one element and runs only what is bound there: `<lever on:{0}={{f}}/>`",
                            on.event
                        ))
                        .note("members catch custom events (`emit`), `pickup`, and the broadcasts `start` and `join`"),
                    );
                    continue;
                }
                if is_builtin_event(&on.event) && !custom {
                    let values = self.builtin_tys(&on.event);
                    // The element param: every element the event can come from must fit it
                    // (when none can, the handler never runs; any element type is accepted).
                    // The elements that fire it are in the world: the param is a `ref T`.
                    let from: Vec<Ty> = firers
                        .get(&on.event)
                        .map(|ts| {
                            ts.iter()
                                .map(|t| super::types::with_refs(t, true))
                                .collect()
                        })
                        .unwrap_or_default();
                    let elem_first = |q: &ParamSig| {
                        !matches!(q.ty, Ty::Opt(_))
                            && q.ty.alternatives().iter().all(|a| matches!(a, Ty::Elem(_)))
                            && from.iter().all(|t| self.env.fits(t, &q.ty))
                    };
                    if !Self::takes(&self.env, &on.params, Some(&elem_first), &values) {
                        let element = match self.env.kind_tree.union_of(&from) {
                            Some(t) => format!(
                                "the element that fired it (here a `{}`)",
                                self.env.show(&super::markup::map_elements(&t, |e| ElemTy {
                                    el: None,
                                    ..e.clone()
                                }))
                            ),
                            None => "the element that fired it".to_string(),
                        };
                        let mut d = Diagnostic::error(
                            on.span,
                            format!("`on {}` doesn't take these params", on.event),
                        )
                        .note(self.allowed_note(&on.event, &element, &values));
                        if let Some(q) = on.params.first()
                            && let Some(n) = self.should_be_ref(q, &from)
                        {
                            d = d.note(n);
                        }
                        self.error(d);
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
                            if !Self::params_fit(&self.env, &on.params, args) {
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
                if ELEMENT_EVENTS.contains(&b.as_str()) && b != "pickup" && !arr.contains_key(b) {
                    self.error(
                        Diagnostic::error(*span, format!("`bubble {b}` does nothing"))
                            .note(format!("`{b}` happens to one element and runs only what is bound there; only custom events and `pickup` go outward")),
                    );
                    continue;
                }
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
    fn params_fit(env: &super::env::Env, params: &[ParamSig], args: &[Ty]) -> bool {
        params.len() <= args.len() && params.iter().zip(args).all(|(p, a)| env.fits(a, &p.ty))
    }

    /// Handler params for an event: optionally the element first (a param `el` accepts),
    /// then a prefix of the event's values.
    fn takes(
        env: &super::env::Env,
        params: &[ParamSig],
        el: Option<&dyn Fn(&ParamSig) -> bool>,
        values: &[Ty],
    ) -> bool {
        if Self::params_fit(env, params, values) {
            return true;
        }
        match (params.first(), el) {
            (Some(q), Some(is_element)) => {
                is_element(q) && Self::params_fit(env, &params[1..], values)
            }
            _ => false,
        }
    }

    /// The built-in element events an element of type `t` may send: those of any of its kinds
    /// (every one for an unknown type or a plain `Element`).
    fn builtin_events_of(&self, t: &Ty) -> Vec<&'static str> {
        let alts = t.alternatives();
        let generic = self.env.kind_id("Element");
        let any = alts.is_empty()
            || alts.iter().any(|a| match a {
                Ty::Elem(e) => Some(e.kind) == generic,
                _ => true,
            });
        ELEMENT_EVENTS
            .iter()
            .copied()
            .filter(|ev| {
                any || alts.iter().any(|a| {
                    matches!(a, Ty::Elem(e) if builtin_senders(ev).iter().any(|k| {
                        self.env.kind_id(k).is_some_and(|k| self.env.kind_tree.is_sub(e.kind, k))
                    }))
                })
            })
            .collect()
    }

    /// The types of a built-in event's values.
    fn builtin_tys(&self, event: &str) -> Vec<Ty> {
        let entity = self
            .env
            .kind_id("Entity")
            .map(Ty::kind)
            .unwrap_or(Ty::Unknown);
        // Whoever attacked is an entity in the world.
        let entity = super::types::with_refs(&entity, true);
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
        // The element a handler takes is the one in the world: `fn try_light(lamp: ref Prop)`.
        let el_ty = super::types::with_refs(&h.element.ty, true);
        let mut custom: Option<Vec<(Vec<Ty>, Span)>> = None;
        let lenient = matches!(
            h.element.target,
            TagTarget::Placeholder(_) | TagTarget::Error
        );
        if !lenient {
            let mut sent = match h.element.target {
                TagTarget::Component(d) => self.sent_out(d, memo, &mut BTreeSet::new()),
                _ => Events::new(),
            };
            for d in &h.inside {
                for (ev, s) in self.sent_out(*d, memo, &mut BTreeSet::new()) {
                    sent.entry(ev).or_default().extend(s);
                }
            }
            let builtin = self.builtin_events_of(&h.element.ty);
            let fires = if is_builtin_event(&h.event) {
                builtin.contains(&h.event.as_str())
            } else {
                custom = sent.get(&h.event).cloned();
                custom.is_some()
            };
            if !fires {
                let mut known: Vec<String> = builtin.iter().map(|s| s.to_string()).collect();
                known.extend(sent.keys().cloned());
                let mut d = Diagnostic::error(
                    h.event_span,
                    format!("`<{}>` never sends `{}`", h.tag, h.event),
                );
                if BROADCAST_EVENTS.contains(&h.event.as_str()) {
                    d = d.note(format!(
                        "`{}` is sent to every component with an `on {}` member, not to an element",
                        h.event, h.event
                    ));
                } else if !known.contains(&h.event)
                    && let Some(s) =
                        suggest::did_you_mean(&h.event, known.iter().map(String::as_str))
                {
                    d = d.note(s);
                }
                d = d.note(if known.is_empty() {
                    "it sends no events".to_string()
                } else {
                    format!("events it sends: {}", suggest::list(&known, 20))
                });
                if let Some(why) = builtin_why(&h.event) {
                    d = d.note(why);
                }
                self.error(d);
                return;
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
        let elem_first = |q: &ParamSig| !matches!(q.ty, Ty::Opt(_)) && self.env.fits(&el_ty, &q.ty);
        let el = Some(&elem_first as &dyn Fn(&ParamSig) -> bool);
        let builtin = self.builtin_tys(&h.event);
        let ok = match &custom {
            None => Self::takes(&self.env, p, el, &builtin),
            Some(sends) => sends
                .iter()
                .all(|(args, _)| Self::takes(&self.env, p, el, args)),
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
        let mut d = Diagnostic::error(
            h.span,
            format!(
                "handler `{name}` doesn't fit `on:{}` on `<{}>`",
                h.event, h.tag
            ),
        )
        .note(format!("it is `{}`", self.show_sig(&name, &sig)))
        .note(format!("a handler takes {allowed}"));
        if let Some(q) = p.first()
            && let Some(n) = self.should_be_ref(q, std::slice::from_ref(&el_ty))
        {
            d = d.note(n);
        }
        self.error(d);
    }

    /// `fn try_light(lamp: Prop)`, where `from` are the elements in the world it may get: how
    /// to declare the param, if that is all that is wrong with it.
    fn should_be_ref(&self, q: &ParamSig, from: &[Ty]) -> Option<String> {
        let as_ref = super::types::with_refs(&q.ty, true);
        let only_ref =
            super::types::may_be(&q.ty, false) && from.iter().all(|t| self.env.fits(t, &as_ref));
        only_ref.then(|| {
            format!(
                "the element is one in the world: declare `{}: {}`",
                q.name,
                self.written_ref(&q.ty)
            )
        })
    }

    /// The root file holds at most one map component (`build` also needs one; a library file
    /// checked alone has none).
    pub(super) fn check_one_map(&mut self) {
        let maps: Vec<CompId> = self
            .user_comps()
            .into_iter()
            .filter(|c| {
                let comp = self.env.comp(*c);
                comp.file == FileId(0)
                    && comp.origin == Origin::User
                    && self.env.is_kind(&comp.kind, "Map")
            })
            .collect();
        if let [first, rest @ ..] = maps.as_slice() {
            for c in rest {
                let (name, span) = (self.env.comp(*c).name.clone(), self.env.comp(*c).span);
                let first = self.env.comp(*first);
                self.error(
                    Diagnostic::error(
                        span,
                        format!("a second map component, `{name}`: a map has exactly one"),
                    )
                    .label(first.span, format!("`{}` is the map", first.name))
                    .note("make the others areas (`<area>` at their root), or put them in files of their own"),
                );
            }
        }
    }

    // ===================== #id placement =====================

    /// A component that sets an `id` inside itself may be placed only once per world (the map,
    /// or one test's world).
    pub(super) fn check_placements(&mut self) {
        let roots: Vec<CompId> = self
            .user_comps()
            .into_iter()
            .filter(|c| {
                let comp = self.env.comp(*c);
                comp.origin == Origin::Test || self.env.is_kind(&comp.kind, "Map")
            })
            .collect();
        let mut reported: BTreeSet<CompId> = BTreeSet::new();
        let mut cycles: BTreeSet<CompId> = BTreeSet::new();
        let mut cache = ParamCounts::new();
        let mut memo: BTreeMap<CompId, Tally> = BTreeMap::new();
        self.check_duplicate_ids(&mut cache);
        self.check_local_ids(&mut cache);
        for r in roots {
            let mut stack = vec![r];
            let world = self.tally(r, &mut stack, &mut memo, &mut cycles, &mut cache);
            self.check_world_ids(r, &world);
            for (what, count) in &world.0 {
                let Placed::Comp(c) = *what else {
                    continue;
                };
                let comp = self.env.comp(c);
                if comp.ids.is_empty() || count.n < 2 || reported.contains(&c) {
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
                for site in count.sites.iter().take(2) {
                    let many = site.local_many
                        || (site.owner != r && world.count(Placed::Comp(site.owner)) > 1);
                    d = d.label(
                        site.span,
                        if many {
                            format!("`<{name}>` placed in a loop here")
                        } else {
                            format!("`<{name}>` placed here")
                        },
                    );
                }
                self.error(d.note("`#id`s are global, so each names one element; set the id where the component is placed instead (`<x id=\"...\"/>`)"));
            }
            self.check_one_spawn(r, &world);
        }
        for c in self.user_comps() {
            for (el, _) in self.native_tags(c, "turn", &mut cache) {
                self.check_turn(el);
            }
        }
    }

    /// A world has at most one `<spawn/>` (the players' start): counting every placement of
    /// the components that hold one, the busiest branch of an `{% if %}` or `{% pick %}`.
    fn check_one_spawn(&mut self, root: CompId, world: &Tally) {
        let Some(count) = world.0.get(&Placed::Spawn).filter(|c| c.n > 1) else {
            return;
        };
        let primary = count.sites.get(1).unwrap_or(&count.sites[0]).span;
        let mut d = Diagnostic::error(
            primary,
            "a map has one player spawn, but there is more than one `<spawn/>` here",
        );
        for site in &count.sites {
            let name = self.env.comp(site.owner).name.clone();
            let label = if site.local_many {
                "a `<spawn/>` in a loop".to_string()
            } else if site.owner != root && world.count(Placed::Comp(site.owner)) > 1 {
                format!("a `<spawn/>` in `<{name}>`, which is placed more than once")
            } else {
                "a `<spawn/>`".to_string()
            };
            d = d.label(site.span, label);
        }
        self.error(d.note(
            "keep one `<spawn/>` where the players should start (without one, they start at the beginning of the road)",
        ));
    }

    /// `<turn>` takes `dir` (and `angle`), a signed `angle` alone, or `align`, not both.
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
        } else if dir.is_none() && angle.is_none() {
            self.error(
                Diagnostic::error(el.name.span, "`<turn>` needs a direction: `dir=\"left\"` or `dir=\"right\"` (with `angle`, 90 if left out), a signed `angle` (negative: left), or `align`")
                    .note("`<turn dir=\"left\"/>` turns a quarter left; `<turn angle={30}/>` turns 30 degrees right, `<turn angle={-30}/>` left; `<turn align=\"nearest\"/>` lines the road up with the block grid"),
            );
        }
    }

    /// The native elements named `name` in a component's markup (and its element values), each
    /// with whether it may be placed more than once per placement of the component.
    fn native_tags(
        &self,
        c: CompId,
        name: &str,
        cache: &mut ParamCounts,
    ) -> Vec<(&'a ast::Element, bool)> {
        let file = self.env.comp(c).file;
        self.markup_seen(c, false, cache)
            .into_iter()
            .filter(|s| {
                matches!(
                    self.tables[file.0 as usize].elements.get(&s.el.id),
                    Some(ElementInfo { target: TagTarget::Native(d), .. }) if self.env.comp(*d).name == name
                )
            })
            .map(|s| (s.el, s.why.is_some()))
            .collect()
    }

    /// Every `#id` used in a world (the root's own markup and script, and every component placed
    /// in it) must be declared in that world, or at run time it names nothing. In the map, and in
    /// a test's own markup and script, that is an error. A component placed in a test may use ids
    /// the test's world doesn't place (Emberwick's gate watches the main quest): a warning, since
    /// the simulator can't run that code but the test may never reach it.
    fn check_world_ids(&mut self, root: CompId, placed: &Tally) {
        let world: Vec<CompId> = std::iter::once(root)
            .chain(placed.0.keys().filter_map(|p| match p {
                Placed::Comp(c) if *c != root => Some(*c),
                _ => None,
            }))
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
                    if let Some(site) = placed.0.get(&Placed::Comp(c)).and_then(|n| n.sites.first())
                    {
                        d = d.label(site.span, format!("`<{user}>` placed here"));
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

    /// What one placement of `c` places, transitively (memoized in `memo`). Element values
    /// given to attributes count like children (`post={<lamppost/>}` places a lamppost
    /// wherever the param is placed), and so does how often the receiving component places
    /// that param; an `{% if %}` or `{% pick %}` counts its busiest branch. `stack`: the
    /// components being walked, to report one placing itself.
    fn tally(
        &mut self,
        c: CompId,
        stack: &mut Vec<CompId>,
        memo: &mut BTreeMap<CompId, Tally>,
        cycles: &mut BTreeSet<CompId>,
        cache: &mut ParamCounts,
    ) -> Tally {
        if let Some(t) = memo.get(&c) {
            return t.clone();
        }
        let file = self.env.comp(c).file;
        let seen = self.markup_seen(c, false, cache);
        let built = self.build_seen(c, cache);
        let in_markup = seen.len();
        let seen: Vec<Seen<'_>> = seen.into_iter().chain(built).collect();
        let mut items: Vec<(&Branches, Tally)> = Vec::new();
        for (k, s) in seen.iter().enumerate() {
            let site = Site {
                span: s.el.name.span,
                local_many: s.why.is_some(),
                owner: c,
            };
            let times = if s.why.is_some() { 2 } else { 1 };
            let mut t = Tally::default();
            match self.tables[file.0 as usize].elements.get(&s.el.id).cloned() {
                Some(ElementInfo {
                    target: TagTarget::Component(d),
                    ..
                }) => {
                    if stack.contains(&d) {
                        // (A `build` may place its own component under a condition; late
                        // placement's caps stop one that never ends.)
                        if k < in_markup && cycles.insert(d) {
                            let name = self.env.comp(d).name.clone();
                            self.error(
                                Diagnostic::error(
                                    s.el.name.span,
                                    format!("`<{name}>` places itself (through its own markup)"),
                                )
                                .note(
                                    "a component can't contain itself: expansion would never end",
                                ),
                            );
                        }
                        continue;
                    }
                    let mut one = Tally::one(Placed::Comp(d), site);
                    stack.push(d);
                    let inner = self.tally(d, stack, memo, cycles, cache);
                    stack.pop();
                    one.add(&inner, 1);
                    t.add(&one, times);
                }
                Some(ElementInfo {
                    target: TagTarget::Native(n),
                    ..
                }) if self.env.comp(n).name == "spawn" => {
                    t.add(&Tally::one(Placed::Spawn, site), times);
                }
                _ => continue,
            }
            items.push((&s.path, t));
        }
        let t = Tally::fold(&items, 0);
        memo.insert(c, t.clone());
        t
    }

    /// An `#id` declared twice is an error, unless the two are the same tag in different
    /// branches of one `{% if %}` or `{% pick %}` (only one of them is placed: the busiest-branch
    /// rule). One in a loop is then reported by [`Self::check_local_ids`].
    fn check_duplicate_ids(&mut self, cache: &mut ParamCounts) {
        let dups = std::mem::take(&mut self.dup_ids);
        let mut paths: BTreeMap<CompId, BTreeMap<ElementRef, Branches>> = BTreeMap::new();
        for (k, (id, r, span)) in dups.iter().enumerate() {
            let Some(&(first, first_span)) = self.ids.get(id) else {
                continue;
            };
            let earlier = std::iter::once((first, first_span)).chain(
                dups[..k]
                    .iter()
                    .filter(|(i, _, _)| i == id)
                    .map(|(_, r, s)| (*r, *s)),
            );
            let mut clash = None;
            for (e, e_span) in earlier {
                let info = |r: ElementRef| self.tables[r.file.0 as usize].elements.get(&r.node);
                let (Some(a), Some(b)) = (info(e).cloned(), info(*r).cloned()) else {
                    clash = Some((e_span, false));
                    break;
                };
                let apart = a.owner == b.owner && {
                    let owner = a.owner;
                    if let std::collections::btree_map::Entry::Vacant(v) = paths.entry(owner) {
                        let file = self.env.comp(owner).file;
                        v.insert(
                            self.markup_seen(owner, false, cache)
                                .into_iter()
                                .map(|s| {
                                    (
                                        ElementRef {
                                            file,
                                            node: s.el.id,
                                        },
                                        s.path,
                                    )
                                })
                                .collect(),
                        );
                    }
                    let p = &paths[&owner];
                    matches!((p.get(&e), p.get(r)), (Some(x), Some(y)) if exclusive(x, y))
                };
                if !apart || a.target != b.target {
                    clash = Some((e_span, apart));
                    break;
                }
            }
            let Some((prev, apart)) = clash else {
                continue;
            };
            let mut d = Diagnostic::error(*span, format!("duplicate id `#{id}`"))
                .label(prev, "first declared here")
                .note("`#id` names are global: each must be unique in the whole map");
            if apart {
                d = d.note(
                    "in different branches of an `{% if %}`, an id may be set on the same tag only",
                );
            }
            self.error(d);
        }
    }

    /// An `id` on an element that one placement of its component places more than once: in a
    /// `{% for %}`, or as a slot child or element value given to a param that the receiving
    /// component places more than once. (A component placed more than once is reported by
    /// [`Self::check_placements`].)
    fn check_local_ids(&mut self, cache: &mut ParamCounts) {
        for c in self.user_comps() {
            let file = self.env.comp(c).file;
            // One report per id (both branches of an `{% if %}` in a loop set it twice).
            let mut reported: BTreeSet<String> = BTreeSet::new();
            let seen = self.markup_seen(c, false, cache);
            for s in seen.into_iter().chain(self.build_seen(c, cache)) {
                let Seen {
                    el, why: Some(why), ..
                } = s
                else {
                    continue;
                };
                for a in &el.attrs {
                    let Some(super::AttrTarget::Id(id)) =
                        self.tables[file.0 as usize].attrs.get(&a.id).cloned()
                    else {
                        continue;
                    };
                    if !reported.insert(id.clone()) {
                        continue;
                    }
                    let mut d = Diagnostic::error(
                        a.span,
                        format!("`id=\"{id}\"` is on an element that is placed more than once"),
                    );
                    d = match &why {
                        Why::Loop(span) => d.label(*span, "inside this loop"),
                        Why::Param(p, q) => {
                            let p = self.env.comp(*p).name.clone();
                            let what = if q == "children" {
                                "its children".to_string()
                            } else {
                                format!("its `{q}`")
                            };
                            d.note(format!("`<{p}>` places {what} more than once"))
                        }
                        Why::Outer => d,
                    };
                    self.error(d.note("`#id`s are global, so each names one element; set the id on an element placed once"));
                }
            }
        }
    }

    /// Every element `c`'s markup places, in source order, for one placement of `c` (`many`:
    /// `c` itself is placed more than once): elements of the markup and element values in its
    /// expressions, each with why it may be placed more than once.
    fn markup_seen(&self, c: CompId, many: bool, cache: &mut ParamCounts) -> Vec<Seen<'a>> {
        let Some(root) = self.comp_markup(c) else {
            return Vec::new();
        };
        let outer = many.then_some(Why::Outer);
        self.seen_from(c, vec![(Work::Node(root), outer, None, Vec::new())], cache)
    }

    /// [`Self::markup_seen`] for what `c`'s `build` may place: the element values in it, each
    /// counted once, wherever the call is (how often a loop in it runs is known only when it
    /// runs: late placement finds an `#id` placed twice, [`crate::late`]).
    fn build_seen(&self, c: CompId, cache: &mut ParamCounts) -> Vec<Seen<'a>> {
        let mut els = Vec::new();
        for e in self.build_exprs(c) {
            super::markup::element_values(e, &mut els);
        }
        let todo = els
            .into_iter()
            .rev()
            .map(|el| (Work::Elem(el), None, None, Vec::new()))
            .collect();
        self.seen_from(c, todo, cache)
    }

    /// The elements `todo` (a stack: what, why it repeats, the component whose params the
    /// children of the enclosing element fill, the branches it is in) places.
    #[allow(clippy::type_complexity)]
    fn seen_from(
        &self,
        c: CompId,
        mut todo: Vec<(Work<'a>, Option<Why>, Option<CompId>, Branches)>,
        cache: &mut ParamCounts,
    ) -> Vec<Seen<'a>> {
        let mut out = Vec::new();
        let file = self.env.comp(c).file;
        let tab = &self.tables[file.0 as usize];
        while let Some((w, why, slots, path)) = todo.pop() {
            match w {
                Work::Elem(el) => {
                    let slot = tab
                        .child_slots
                        .get(&el.id)
                        .map(String::as_str)
                        .unwrap_or("children");
                    let why = why.or_else(|| {
                        let d = slots?;
                        (self.param_count(d, slot, cache) > 1)
                            .then(|| Why::Param(d, slot.to_string()))
                    });
                    out.push(Seen {
                        el,
                        why: why.clone(),
                        path: path.clone(),
                    });
                    let target = tab.elements.get(&el.id).map(|i| &i.target);
                    let comp = match target {
                        Some(TagTarget::Component(d)) => Some(*d),
                        _ => None,
                    };
                    let mut more: Vec<(Work<'a>, Option<Why>, Option<CompId>, Branches)> =
                        Vec::new();
                    for a in &el.attrs {
                        let ast::AttrValue::Expr(e) = &a.value else {
                            continue;
                        };
                        if a.name.prefix.is_some() {
                            continue; // `on:x={f}`
                        }
                        let param = a.name.text();
                        let given = comp.filter(|_| a.name.path.len() == 1);
                        let mut vwhy = why.clone();
                        if let Some(d) = given
                            && vwhy.is_none()
                            && self.param_count(d, &param, cache) > 1
                        {
                            vwhy = Some(Why::Param(d, param.clone()));
                        }
                        let mut vals = Vec::new();
                        super::markup::element_values(e, &mut vals);
                        more.extend(
                            vals.into_iter()
                                .map(|v| (Work::Elem(v), vwhy.clone(), None, path.clone())),
                        );
                    }
                    // Children fill a component's params; a group passes its parent's slot
                    // on (already in `why`); other natives place their children once.
                    for ch in &el.children {
                        more.push((Work::Node(ch), why.clone(), comp, path.clone()));
                    }
                    todo.extend(more.into_iter().rev());
                }
                Work::Node(n) => match n {
                    Node::Element(el) => todo.push((Work::Elem(el), why, slots, path)),
                    Node::Expr(e) => {
                        let why = why.or_else(|| {
                            let d = slots?;
                            (self.param_count(d, "children", cache) > 1)
                                .then(|| Why::Param(d, "children".to_string()))
                        });
                        let mut vals = Vec::new();
                        super::markup::element_values(e, &mut vals);
                        todo.extend(
                            vals.into_iter()
                                .rev()
                                .map(|v| (Work::Elem(v), why.clone(), None, path.clone())),
                        );
                    }
                    Node::For(f) => {
                        let w = why.or(Some(Why::Loop(f.span)));
                        todo.extend(
                            f.body
                                .iter()
                                .rev()
                                .map(|ch| (Work::Node(ch), w.clone(), slots, path.clone())),
                        );
                    }
                    // Each branch extends the path with (this node, its index), so placements
                    // in different branches of one node are known to exclude each other.
                    Node::If(i) => {
                        let mut more: Vec<(&'a Node, usize)> = Vec::new();
                        for (k, (_, b)) in i.branches.iter().enumerate() {
                            more.extend(b.iter().map(|ch| (ch, k)));
                        }
                        let k = i.branches.len();
                        more.extend(i.else_body.iter().flatten().map(|ch| (ch, k)));
                        todo.extend(more.into_iter().rev().map(|(ch, k)| {
                            let mut p = path.clone();
                            p.push((i.id, k));
                            (Work::Node(ch), why.clone(), slots, p)
                        }));
                    }
                    Node::Pick(pk) => {
                        let more: Vec<(&'a Node, usize)> = pk
                            .branches
                            .iter()
                            .enumerate()
                            .flat_map(|(k, b)| b.body.iter().map(move |ch| (ch, k)))
                            .collect();
                        todo.extend(more.into_iter().rev().map(|(ch, k)| {
                            let mut p = path.clone();
                            p.push((pk.id, k));
                            (Work::Node(ch), why.clone(), slots, p)
                        }));
                    }
                    Node::Text(_) => {}
                },
            }
        }
        out
    }

    /// How many times one placement of `d` places what it is given as `q` (a param, slot or
    /// `children`, or an attribute its `..rest` forwards), from the source: each use in its
    /// markup (`{q}`, `q` passed on to another component, a `{..rest}` spread) counts as often
    /// as what receives it places it; inside a `{% for %}` it counts as many; an `{% if %}`
    /// or `{% pick %}` counts its busiest branch. 2 means "more than once". A sound
    /// over-approximation: a use anywhere in an expression counts. Natives place theirs once;
    /// a cycle counts 0 (reported as a component placing itself).
    fn param_count(&self, d: CompId, q: &str, cache: &mut ParamCounts) -> usize {
        let Some(root) = self.comp_markup(d) else {
            return 1;
        };
        let comp = self.env.comp(d);
        let rest = if comp.param(q).is_some() {
            None
        } else {
            match &comp.rest {
                Some(r) => Some(r.name.clone()),
                None => return 1, // not a param of `d`: reported elsewhere
            }
        };
        let key = (d, q.to_string());
        if let Some(n) = cache.get(&key) {
            return n.unwrap_or(0);
        }
        cache.insert(key.clone(), None);
        let u = Uses {
            d,
            q,
            rest: rest.as_deref(),
            file: comp.file,
        };
        let n = self.uses_in(&u, root, cache);
        cache.insert(key, Some(n));
        n
    }

    /// [`Self::param_count`]'s uses in one markup node (at most 2).
    fn uses_in(&self, u: &Uses<'_>, n: &'a Node, cache: &mut ParamCounts) -> usize {
        let sum = |this: &Self, body: &'a [Node], cache: &mut ParamCounts| {
            body.iter()
                .fold(0, |acc, ch| sat(acc + this.uses_in(u, ch, cache)))
        };
        match n {
            Node::Element(el) => self.uses_el(u, el, cache),
            Node::Expr(e) => {
                let mut k = usize::from(self.mentions(u, e));
                let mut vals = Vec::new();
                super::markup::element_values(e, &mut vals);
                for v in vals {
                    k = sat(k + self.uses_el(u, v, cache));
                }
                k
            }
            Node::For(f) => {
                let body = sum(self, &f.body, cache);
                sat(usize::from(self.mentions(u, &f.iter)) + 2 * body)
            }
            Node::If(i) => {
                let mut k = 0;
                for (_, b) in &i.branches {
                    k = k.max(sum(self, b, cache));
                }
                if let Some(b) = &i.else_body {
                    k = k.max(sum(self, b, cache));
                }
                k
            }
            Node::Pick(p) => p
                .branches
                .iter()
                .map(|b| sum(self, &b.body, cache))
                .max()
                .unwrap_or(0),
            Node::Text(_) => 0,
        }
    }

    /// [`Self::uses_in`] for one element: its attributes (and the element values in them), its
    /// `{..rest}` and its children, each times how often the element's component places them.
    fn uses_el(&self, u: &Uses<'_>, el: &'a ast::Element, cache: &mut ParamCounts) -> usize {
        let tab = &self.tables[u.file.0 as usize];
        let target = match tab.elements.get(&el.id).map(|i| &i.target) {
            Some(TagTarget::Component(e)) => Some(*e),
            _ => None,
        };
        let times = |this: &Self, name: &str, cache: &mut ParamCounts| match target {
            Some(e) => this.param_count(e, name, cache),
            None => 1,
        };
        let mut k = 0;
        for a in &el.attrs {
            let ast::AttrValue::Expr(e) = &a.value else {
                continue;
            };
            if a.name.prefix.is_some() {
                continue;
            }
            let name = a.name.text();
            let t = times(self, &name, cache);
            if self.mentions(u, e) {
                k = sat(k + t);
            }
            let mut vals = Vec::new();
            super::markup::element_values(e, &mut vals);
            for v in vals {
                k = sat(k + t * self.uses_el(u, v, cache));
            }
        }
        if let Some(r) = u.rest
            && el.spreads.iter().any(|sp| sp.name.name == r)
        {
            k = sat(k + times(self, u.q, cache));
        }
        let transparent = matches!(
            tab.elements.get(&el.id).map(|i| &i.target),
            Some(TagTarget::Native(n)) if self.is_transparent(*n)
        );
        for ch in &el.children {
            let inner = self.uses_in(u, ch, cache);
            if inner == 0 {
                continue;
            }
            let slot = match ch {
                Node::Element(c) => tab
                    .child_slots
                    .get(&c.id)
                    .map(String::as_str)
                    .unwrap_or("children"),
                _ => "children",
            };
            let t = if transparent {
                1
            } else {
                times(self, slot, cache)
            };
            k = sat(k + inner * t);
        }
        k
    }

    /// Whether `e` reads `u`'s param (a `{..rest}` is a spread, not a name).
    fn mentions(&self, u: &Uses<'_>, e: &'a ast::Expr) -> bool {
        let names = &self.tables[u.file.0 as usize].names;
        let mut found = false;
        super::markup::visit_expr(e, &mut |x| {
            if matches!(names.get(&x.id), Some(super::NameRef::Param(p, n)) if *p == u.d && n == u.q)
            {
                found = true;
            }
        });
        found
    }
}

/// What [`Checker::param_count`] looks for: uses of `q` in `d`'s markup (`rest`: `q` isn't a
/// param, so its uses are the spreads of `d`'s `..rest`).
struct Uses<'q> {
    d: CompId,
    q: &'q str,
    rest: Option<&'q str>,
    file: FileId,
}

/// Counts saturate at 2 ("more than once").
fn sat(n: usize) -> usize {
    n.min(2)
}

/// [`Checker::param_count`]'s memo: `None` while being computed.
type ParamCounts = BTreeMap<(CompId, String), Option<usize>>;

/// Why an element may be placed more than once per placement of its component.
#[derive(Clone)]
enum Why {
    /// The component itself is placed more than once.
    Outer,
    /// Inside this `{% for %}`.
    Loop(Span),
    /// Given to this param of this component, which places it more than once.
    Param(CompId, String),
}

/// One element a component's markup places ([`Checker::markup_seen`]): an element of the
/// markup or an element value, why it may be placed more than once, and the branches of
/// `{% if %}`s and `{% pick %}`s it is in.
struct Seen<'a> {
    el: &'a ast::Element,
    why: Option<Why>,
    path: Branches,
}

/// Where an element sits among the `{% if %}`s and `{% pick %}`s of its component's markup,
/// outermost first: (the `if`/`pick` node, the index of the branch; `else` is last).
type Branches = Vec<(NodeId, usize)>;

/// Whether two elements of one markup are in different branches of one `{% if %}` or
/// `{% pick %}`, so at most one of them is placed.
fn exclusive(a: &Branches, b: &Branches) -> bool {
    a.iter()
        .zip(b)
        .find(|(x, y)| x != y)
        .is_some_and(|(x, y)| x.0 == y.0)
}

/// What one placement of a component places, transitively ([`Checker::tally`]): how often
/// each component and `<spawn/>`, saturating at 2, with the first few places it is written.
/// Sequences add; the branches of an `{% if %}` or `{% pick %}` count their busiest.
#[derive(Clone, Default)]
struct Tally(BTreeMap<Placed, Count>);

/// [`Tally::fold`]'s items of one `{% if %}`/`{% pick %}`, by branch.
type BranchItems<'p> = BTreeMap<usize, Vec<(&'p Branches, Tally)>>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Placed {
    Comp(CompId),
    Spawn,
}

#[derive(Clone)]
struct Count {
    n: usize,
    /// Distinct places it is written (at most [`SITES`]), for labels.
    sites: Vec<Site>,
}

/// Where a component or `<spawn/>` is written: its tag, whether its own markup may place it
/// more than once (a loop, a param used twice), and the component whose markup that is.
#[derive(Clone, Copy, PartialEq)]
struct Site {
    span: Span,
    local_many: bool,
    owner: CompId,
}

const SITES: usize = 3;

impl Tally {
    fn one(what: Placed, site: Site) -> Tally {
        Tally(BTreeMap::from([(
            what,
            Count {
                n: 1,
                sites: vec![site],
            },
        )]))
    }

    fn count(&self, what: Placed) -> usize {
        self.0.get(&what).map_or(0, |c| c.n)
    }

    /// `self` followed by `times` copies of `other`.
    fn add(&mut self, other: &Tally, times: usize) {
        for (k, c) in &other.0 {
            let e = self.0.entry(*k).or_insert(Count {
                n: 0,
                sites: Vec::new(),
            });
            e.n = sat(e.n + times * c.n);
            for s in &c.sites {
                if e.sites.len() < SITES && !e.sites.contains(s) {
                    e.sites.push(*s);
                }
            }
        }
    }

    /// Either `self` or `other` (the busiest of two branches), per entry.
    fn max(&mut self, other: Tally) {
        for (k, c) in other.0 {
            match self.0.get(&k) {
                Some(mine) if mine.n >= c.n => {}
                _ => {
                    self.0.insert(k, c);
                }
            }
        }
    }

    /// Combines what each element places (`items`, each with its branches) at depth `depth`:
    /// the ones outside any further branch add up, and each `{% if %}`/`{% pick %}` adds its
    /// busiest branch.
    fn fold(items: &[(&Branches, Tally)], depth: usize) -> Tally {
        let mut out = Tally::default();
        let mut groups: BTreeMap<NodeId, BranchItems<'_>> = BTreeMap::new();
        for (path, t) in items {
            match path.get(depth) {
                None => out.add(t, 1),
                Some((node, k)) => groups
                    .entry(*node)
                    .or_default()
                    .entry(*k)
                    .or_default()
                    .push((*path, t.clone())),
            }
        }
        for branches in groups.into_values() {
            let mut busiest = Tally::default();
            for b in branches.into_values() {
                busiest.max(Tally::fold(&b, depth + 1));
            }
            out.add(&busiest, 1);
        }
        out
    }
}

enum Work<'a> {
    Node(&'a Node),
    Elem(&'a ast::Element),
}
