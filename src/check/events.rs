//! Events and placement: what each `on`, `bubble` and `on:x={f}` can receive, and `#id`s in
//! components placed more than once, and every `#id` a world uses being placed in that world.
//!
//! Every event takes one way out (LANGUAGE.md §9, docs/reference.md §11.7): from the element
//! it fires at, up through the markup of the component that element is written in, past each
//! `on:x={f}` there, to that component's `on x` members; it leaves the component only with
//! `bubble x;`, and goes on from the component's own placement. Nothing stops it before the
//! boundary. Where it fires:
//! - a custom `emit` fires at the element where its component was placed;
//! - a built-in event (`talk`, `use`, ...) fires at the element it happened to. That is also the
//!   event of each component the element is the root of (`on talk` in an NPC component whose
//!   root is the villager): their members hear it, and it goes on from the outermost one's
//!   placement. An item is used in a hand, not where it was placed: its `use` leaves the item
//!   only with `bubble use;`.
//!
//! An element sends a built-in event when something listens to it: a binding on it, or an `on`
//! member its event reaches (a member listens to every element of its markup). So the custom
//! events a placed `<d>` sends into its parent's markup are d's own `emit`s plus what it
//! bubbles (if it can arrive inside d), and the built-in events that arrive at a component's
//! members come from every element of its markup that sends them, and from the components
//! placed in it that bubble them. Slotted children belong to whoever wrote them, which the
//! markup tables already record (an element's owner is the component whose source it is
//! written in). `start` and `join` are broadcast.

use std::collections::{BTreeMap, BTreeSet};

use super::env::{Env, Origin, ParamSig};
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

/// How deep the checks follow components' roots (a component rooted in a component...).
const MAX_ROOTS: usize = 64;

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

/// What an element is to its own built-in events.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Firer {
    /// A `<pickup>`: taking it is its `use` and its `pickup`.
    Pickup,
    /// An item: it is used in a player's hand (an item component's root item).
    Item,
    /// Anything else: what its kinds send.
    World,
}

/// Whether an element sends built-in element event `event` itself (not passed on from
/// inside it): a `<pickup>` its `use` and `pickup`, an item its `use`, anything else what its
/// kinds send ([`builtin_senders`]). `unknown`: whether an element of an unknown type, or a
/// plain `Element`, may send any (the checker's leniency; the runtime says no).
pub fn sends_own(env: &Env, firer: Firer, t: &Ty, event: &str, unknown: bool) -> bool {
    match firer {
        Firer::Pickup => event == "pickup" || event == "use",
        Firer::Item => event == "use",
        Firer::World => event != "pickup" && kinds_send(env, t, event, unknown),
    }
}

/// Kinds whose right-click (`use`, `talk`) is noticed only where it is bound on them: an `on`
/// member doesn't make them send it, since a click box over a whole place would catch every
/// click inside it.
const BOUND_CLICKS_ONLY: [&str; 4] = ["Region", "Building", "Floor", "Room"];

/// Whether an element sends built-in `event` because an `on` member hears it (not because it
/// is bound on the element): what it sends ([`sends_own`]), except a right-click on a place
/// ([`BOUND_CLICKS_ONLY`]).
pub fn sends_unbound(env: &Env, firer: Firer, t: &Ty, event: &str, unknown: bool) -> bool {
    let place = || {
        let alts = t.alternatives();
        !alts.is_empty()
            && alts.iter().all(|a| {
                matches!(a, Ty::Elem(e) if BOUND_CLICKS_ONLY.iter().any(|k| {
                    env.kind_id(k).is_some_and(|k| env.kind_tree.is_sub(e.kind, k))
                }))
            })
    };
    sends_own(env, firer, t, event, unknown)
        && !(firer == Firer::World && (event == "use" || event == "talk") && place())
}

/// Whether an element of type `t` may send built-in element event `event` by its kinds.
fn kinds_send(env: &Env, t: &Ty, event: &str, unknown: bool) -> bool {
    let alts = t.alternatives();
    let generic = env.kind_id("Element");
    let any = alts.is_empty()
        || alts.iter().any(|a| match a {
            Ty::Elem(e) => Some(e.kind) == generic,
            _ => true,
        });
    if any {
        return unknown && ELEMENT_EVENTS.contains(&event);
    }
    alts.iter().any(|a| {
        matches!(a, Ty::Elem(e) if builtin_senders(event).iter().any(|k| {
            env.kind_id(k).is_some_and(|k| env.kind_tree.is_sub(e.kind, k))
        }))
    })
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
    /// The element it is bound on.
    pub node: NodeId,
    pub tag: String,
    /// The elements written inside the element, in the same markup (children, slots, values
    /// given to it): their events pass it on their way out (LANGUAGE.md, `emit`), so it may
    /// bind them too.
    pub inside: Vec<NodeId>,
}

/// One way an event arrives at a handler: the element it comes from as the handler's markup
/// sees it (a `ref`), the values it carries, where it is sent (an `emit`, or the `bubble`
/// passing a built-in event on), and whether it is a built-in event passed on.
#[derive(Clone, Debug)]
struct Send {
    from: Ty,
    args: Vec<Ty>,
    at: Span,
    builtin: bool,
}

/// The events a placed component sends to its parent's markup: for each, the values, where
/// it is sent, and whether it is a built-in event passed on with `bubble`.
type Sent = BTreeMap<String, Vec<(Vec<Ty>, Span, bool)>>;
/// The events that arrive at a component's markup from the components placed in it.
type Arriving = BTreeMap<String, Vec<Send>>;

/// What the event checks read about the markup, collected once.
#[derive(Default)]
struct Markups {
    /// Each component's elements, in file and node order.
    owned: BTreeMap<CompId, Vec<(FileId, NodeId, ElementInfo)>>,
    /// The events bound on each element (`<lever on:use={f}/>`).
    bound: BTreeSet<(FileId, NodeId, String)>,
}

impl<'a> Checker<'a> {
    fn markups(&self) -> Markups {
        let mut m = Markups::default();
        for (i, t) in self.tables.iter().enumerate() {
            let file = FileId(i as u32);
            for (node, info) in &t.elements {
                m.owned
                    .entry(info.owner)
                    .or_default()
                    .push((file, *node, info.clone()));
            }
        }
        for h in &self.pending_handlers {
            m.bound.insert((h.file, h.node, h.event.clone()));
        }
        m
    }

    /// The root elements of component `c`'s markup: one, or one per branch of a root
    /// `{% if %}`.
    fn markup_roots(&self, c: CompId) -> Vec<(FileId, NodeId)> {
        fn roots(n: &Node, out: &mut Vec<NodeId>) {
            match n {
                Node::Element(e) => out.push(e.id),
                Node::If(i) => {
                    for body in i.branches.iter().map(|(_, b)| b).chain(&i.else_body) {
                        if let Some(n) = body
                            .iter()
                            .find(|n| matches!(n, Node::Element(_) | Node::If(_)))
                        {
                            roots(n, out);
                        }
                    }
                }
                _ => {}
            }
        }
        let Some((file, decl)) = self.comp_decl(c) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(m) = &decl.markup {
            roots(m, &mut out);
        }
        out.into_iter().map(|n| (file, n)).collect()
    }

    fn element_info(&self, file: FileId, node: NodeId) -> Option<&ElementInfo> {
        self.tables.get(file.0 as usize)?.elements.get(&node)
    }

    /// What an element is to its own built-in events; a component instance is what its root is.
    fn firer(&self, info: &ElementInfo) -> Firer {
        let mut at = info.clone();
        for _ in 0..MAX_ROOTS {
            match at.target {
                TagTarget::Native(n)
                    if self.env.comp(n).origin == Origin::Native
                        && self.env.comp(n).name == "pickup" =>
                {
                    return Firer::Pickup;
                }
                TagTarget::Component(d) => {
                    match self
                        .markup_roots(d)
                        .first()
                        .and_then(|(f, n)| self.element_info(*f, *n))
                    {
                        Some(i) => at = i.clone(),
                        None => break,
                    }
                }
                _ => break,
            }
        }
        if self.env.is_kind(&at.ty, "Item") {
            Firer::Item
        } else {
            Firer::World
        }
    }

    /// The elements of `c`'s markup whose own built-in `event` reaches `c`'s `on event`
    /// members (or its `bubble event;`), as `ref` types: every element that sends it, since a
    /// member listens to them all ([`sends_unbound`]), and those bound on that send it anyway;
    /// an item only as `c`'s root (an item placed in the markup is used in a hand: its `use`
    /// leaves it only with `bubble use;`).
    fn own_sources(&self, m: &Markups, c: CompId, event: &str) -> Vec<Ty> {
        let roots = self.markup_roots(c);
        let mut out = Vec::new();
        for (file, node, info) in m.owned.get(&c).into_iter().flatten() {
            let group = matches!(info.target, TagTarget::Native(n) if self.is_transparent(n));
            if group || info.target == TagTarget::Error {
                continue;
            }
            let firer = self.firer(info);
            let sends = match firer {
                Firer::Item => event == "use" && roots.contains(&(*file, *node)),
                _ => {
                    sends_unbound(&self.env, firer, &info.ty, event, true)
                        || (self.listens_own(m, (*file, *node), info, event).0
                            && sends_own(&self.env, firer, &info.ty, event, true))
                }
            };
            let t = with_refs(&info.ty, true);
            if sends && !out.contains(&t) {
                out.push(t);
            }
        }
        out
    }

    /// Whether an element written inside a binding of built-in `event` sends it, so the
    /// binding hears it: a binding makes only its own element send, but the event of one that
    /// sends goes out past every binding around it. An element of `c`'s markup sends when
    /// something listens: a binding on it, or on what it is the root of ([`sends_own`]); an
    /// `on event` member of a component it is the root of, or of `c`, or `c` passes it on,
    /// perhaps to a member further out ([`sends_unbound`]). A `<pickup>` always does; an item
    /// doesn't (it is used in a hand).
    fn fires_inside(
        &self,
        m: &Markups,
        c: CompId,
        (file, node): (FileId, NodeId),
        info: &ElementInfo,
        event: &str,
    ) -> bool {
        let firer = self.firer(info);
        match firer {
            Firer::Item => false,
            Firer::Pickup => sends_own(&self.env, firer, &info.ty, event, true),
            Firer::World => {
                let comp = self.env.comp(c);
                let (bound, member) = self.listens_own(m, (file, node), info, event);
                let heard = member
                    || comp.ons.iter().any(|o| o.event == event)
                    || comp.bubbles.iter().any(|(b, _)| b == event);
                (bound && sends_own(&self.env, firer, &info.ty, event, true))
                    || (heard && sends_unbound(&self.env, firer, &info.ty, event, true))
            }
        }
    }

    /// What listens to an element's own built-in event: (a binding on it or on the root of a
    /// component it is an instance of, down through roots; an `on` member of such a
    /// component).
    fn listens_own(
        &self,
        m: &Markups,
        (file, node): (FileId, NodeId),
        info: &ElementInfo,
        event: &str,
    ) -> (bool, bool) {
        let (mut bound, mut member) = (false, false);
        let mut todo = vec![(file, node, info.clone())];
        for _ in 0..MAX_ROOTS {
            let Some((file, node, info)) = todo.pop() else {
                break;
            };
            bound |= m.bound.contains(&(file, node, event.to_string()));
            let TagTarget::Component(d) = info.target else {
                continue;
            };
            member |= self.env.comp(d).ons.iter().any(|o| o.event == event);
            for (f, n) in self.markup_roots(d) {
                if let Some(i) = self.element_info(f, n) {
                    todo.push((f, n, i.clone()));
                }
            }
        }
        (bound, member)
    }

    /// The events that arrive at `c`'s markup from the components placed in it.
    fn arriving(
        &self,
        m: &Markups,
        c: CompId,
        memo: &mut BTreeMap<CompId, Arriving>,
        visiting: &mut BTreeSet<CompId>,
    ) -> Arriving {
        if let Some(e) = memo.get(&c) {
            return e.clone();
        }
        if !visiting.insert(c) {
            return Arriving::new();
        }
        let mut placed: Vec<(CompId, Ty)> = Vec::new();
        for (_, _, i) in m.owned.get(&c).into_iter().flatten() {
            if let TagTarget::Component(d) = i.target {
                let p = (d, with_refs(&i.ty, true));
                if !placed.contains(&p) {
                    placed.push(p);
                }
            }
        }
        let mut out = Arriving::new();
        for (d, from) in placed {
            for (ev, sends) in self.sent_out(m, d, memo, visiting) {
                let to = out.entry(ev).or_default();
                for (args, at, builtin) in sends {
                    to.push(Send {
                        from: from.clone(),
                        args,
                        at,
                        builtin,
                    });
                }
            }
        }
        visiting.remove(&c);
        memo.insert(c, out.clone());
        out
    }

    /// The events a placed `<d>` sends to its parent: its `emit`s, and what it bubbles (custom
    /// events, and built-in ones, that arrive inside it).
    fn sent_out(
        &self,
        m: &Markups,
        d: CompId,
        memo: &mut BTreeMap<CompId, Arriving>,
        visiting: &mut BTreeSet<CompId>,
    ) -> Sent {
        let comp = self.env.comp(d);
        let mut out = Sent::new();
        for e in &comp.emits {
            out.entry(e.event.clone())
                .or_default()
                .push((e.args.clone(), e.span, false));
        }
        let bubbles = comp.bubbles.clone();
        if !bubbles.is_empty() {
            let inside = self.arriving(m, d, memo, visiting);
            for (b, span) in bubbles {
                if let Some(s) = inside.get(&b) {
                    out.entry(b.clone())
                        .or_default()
                        .extend(s.iter().map(|s| (s.args.clone(), s.at, s.builtin)));
                }
                if ELEMENT_EVENTS.contains(&b.as_str()) && !self.own_sources(m, d, &b).is_empty() {
                    let values = self.builtin_tys(&b);
                    out.entry(b).or_default().push((values, span, true));
                }
            }
        }
        out
    }

    pub(super) fn check_events(&mut self) {
        let m = self.markups();
        let mut memo = BTreeMap::new();
        let comps = self.user_comps();
        for &c in &comps {
            let sent = self.sent_out(&m, c, &mut memo, &mut BTreeSet::new());
            self.sends.insert(c, sent.into_keys().collect());
        }
        for &c in &comps {
            let arr = self.arriving(&m, c, &mut memo, &mut BTreeSet::new());
            let comp = self.env.comp(c).clone();
            for on in &comp.ons {
                self.check_on(&m, c, &arr, on);
            }
            for (b, span) in &comp.bubbles {
                if BROADCAST_EVENTS.contains(&b.as_str())
                    || arr.contains_key(b)
                    || (ELEMENT_EVENTS.contains(&b.as_str())
                        && !self.own_sources(&m, c, b).is_empty())
                {
                    continue;
                }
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
                d = d.note(format!(
                    "events that can arrive here: {}",
                    suggest::list(&known, 20)
                ));
                if let Some(why) = builtin_why(b) {
                    d = d.note(format!("nothing in its markup sends `{b}`: {why}"));
                }
                self.error(d);
            }
        }
        // on:x={f} bindings.
        let pending = std::mem::take(&mut self.pending_handlers);
        for h in pending {
            self.check_handler(&m, &h, &mut memo);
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

    /// An `on event` member of `c`: something must send the event to it, and its params must
    /// fit every way it arrives: the element first if it takes one (the element the event
    /// comes from, as `c`'s markup sees it), then a prefix of the event's values.
    fn check_on(&mut self, m: &Markups, c: CompId, arr: &Arriving, on: &super::env::OnInfo) {
        let ev = on.event.as_str();
        let sends: &[Send] = arr.get(ev).map(Vec::as_slice).unwrap_or_default();
        if BROADCAST_EVENTS.contains(&ev) && sends.is_empty() {
            // Broadcasts come from no element: any element param is accepted.
            let values = self.builtin_tys(ev);
            let elem_first = |q: &ParamSig| {
                !matches!(q.ty, Ty::Opt(_))
                    && q.ty.alternatives().iter().all(|a| matches!(a, Ty::Elem(_)))
            };
            if !Self::takes(&self.env, &on.params, Some(&elem_first), &values) {
                let d = Diagnostic::error(on.span, format!("`on {ev}` doesn't take these params"))
                    .note(self.allowed_note(ev, "the element that fired it", &values));
                self.error(d);
            }
            return;
        }
        let own = if ELEMENT_EVENTS.contains(&ev) {
            self.own_sources(m, c, ev)
        } else {
            Vec::new()
        };
        let name = self.env.comp(c).name.clone();
        if sends.is_empty() && own.is_empty() {
            let known: Vec<String> = arr.keys().cloned().collect();
            let mut d = Diagnostic::error(
                on.span,
                format!("no `{ev}` event can arrive at the markup of `{name}`"),
            );
            let mut all = known.clone();
            all.extend(
                ELEMENT_EVENTS
                    .iter()
                    .chain(&BROADCAST_EVENTS)
                    .map(|s| s.to_string()),
            );
            if !ELEMENT_EVENTS.contains(&ev)
                && let Some(s) = suggest::did_you_mean(ev, all.iter().map(String::as_str))
            {
                d = d.note(s);
            }
            d = d.note(format!(
                "custom events that can arrive here: {}; an `emit` arrives where its component is placed, and passes further out only with `bubble`",
                suggest::list(&known, 20)
            ));
            if let Some(why) = builtin_why(ev) {
                d = d.note(format!("nothing in its markup sends `{ev}`: {why}"));
            }
            self.error(d);
            return;
        }
        if !own.is_empty() {
            let values = self.builtin_tys(ev);
            let elem_first = |q: &ParamSig| {
                !matches!(q.ty, Ty::Opt(_))
                    && q.ty.alternatives().iter().all(|a| matches!(a, Ty::Elem(_)))
                    && own.iter().all(|t| self.env.fits(t, &q.ty))
            };
            if !Self::takes(&self.env, &on.params, Some(&elem_first), &values) {
                let element = match self.env.kind_tree.union_of(&own) {
                    Some(t) => format!(
                        "the element that fired it (here a `{}`)",
                        self.env.show(&super::markup::map_elements(&t, |e| ElemTy {
                            el: None,
                            ..e.clone()
                        }))
                    ),
                    None => "the element that fired it".to_string(),
                };
                let mut d =
                    Diagnostic::error(on.span, format!("`on {ev}` doesn't take these params"))
                        .note(self.allowed_note(ev, &element, &values));
                if let Some(q) = on.params.first()
                    && let Some(n) = self.should_be_ref(q, &own)
                {
                    d = d.note(n);
                }
                self.error(d);
            }
        }
        // One emit can arrive along several paths; report it once.
        let mut seen: BTreeSet<(u32, u32, u32)> = BTreeSet::new();
        for s in sends {
            let elem_first = |q: &ParamSig| {
                !matches!(q.ty, Ty::Opt(_))
                    && q.ty.alternatives().iter().all(|a| matches!(a, Ty::Elem(_)))
                    && self.env.fits(&s.from, &q.ty)
            };
            if Self::takes(&self.env, &on.params, Some(&elem_first), &s.args)
                || !seen.insert((s.at.file.0, s.at.start, s.at.end))
            {
                continue;
            }
            let got = self.show_types(&s.args);
            let want = self.show_params(&on.params);
            let (what, label) = if s.builtin {
                ("passed on", "passed on here")
            } else {
                ("emitted", "emitted here")
            };
            self.error(
                Diagnostic::error(
                    on.span,
                    format!("`on {ev}({want})` doesn't match what is {what}: `{ev}({got})`"),
                )
                .label(s.at, label)
                .note(format!(
                    "a handler takes the element it comes from (here a `{}`) or not, then any of the values from the start, in order",
                    self.env.show(&s.from)
                )),
            );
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
        ELEMENT_EVENTS
            .iter()
            .copied()
            .filter(|ev| kinds_send(&self.env, t, ev, true))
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
                .map(|(n, t)| format!("{}: {}", n.0, self.env.show(t)))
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

    /// An `on:x={f}` binding: the element (or what is written inside it) must send `x`, and
    /// `f` must take every way it arrives: the element it comes from first if it takes one
    /// (the bound element, or one inside it whose event passes it), then a prefix of the
    /// values.
    fn check_handler(
        &mut self,
        m: &Markups,
        h: &PendingHandler,
        memo: &mut BTreeMap<CompId, Arriving>,
    ) {
        // The element a handler takes is the one in the world: `fn try_light(lamp: ref Prop)`.
        let el_ty = super::types::with_refs(&h.element.ty, true);
        // Custom events, and built-in ones passed on, from components: the element itself
        // and those inside it.
        let mut sends: Vec<Send> = Vec::new();
        // The elements whose own built-in event reaches it.
        let mut own: Vec<Ty> = Vec::new();
        let lenient = matches!(
            h.element.target,
            TagTarget::Placeholder(_) | TagTarget::Error
        );
        let ev = h.event.as_str();
        if !lenient {
            let inside: Vec<(NodeId, ElementInfo)> = h
                .inside
                .iter()
                .filter_map(|n| self.element_info(h.file, *n).map(|i| (*n, i.clone())))
                .collect();
            for info in std::iter::once(&h.element).chain(inside.iter().map(|(_, i)| i)) {
                if let TagTarget::Component(d) = info.target {
                    let from = with_refs(&info.ty, true);
                    for (args, at, builtin) in self
                        .sent_out(m, d, memo, &mut BTreeSet::new())
                        .remove(ev)
                        .unwrap_or_default()
                    {
                        sends.push(Send {
                            from: from.clone(),
                            args,
                            at,
                            builtin,
                        });
                    }
                }
            }
            if ELEMENT_EVENTS.contains(&ev) {
                let firer = self.firer(&h.element);
                if sends_own(&self.env, firer, &h.element.ty, ev, true) {
                    own.push(el_ty.clone());
                }
                for (n, info) in &inside {
                    let t = with_refs(&info.ty, true);
                    if !own.contains(&t)
                        && self.fires_inside(m, h.element.owner, (h.file, *n), info, ev)
                    {
                        own.push(t);
                    }
                }
            }
            let builtin = self.builtin_events_of(&h.element.ty);
            // A kind that holds what sends it (an area around a `<pickup>`) may bind it with
            // nothing inside yet: the handler is checked against the element.
            if own.is_empty() && builtin.contains(&ev) {
                own.push(el_ty.clone());
            }
            if sends.is_empty() && own.is_empty() {
                let mut known: Vec<String> = builtin.iter().map(|s| s.to_string()).collect();
                for (_, info) in std::iter::once((h.node, h.element.clone())).chain(inside) {
                    if let TagTarget::Component(d) = info.target {
                        for e in self.sent_out(m, d, memo, &mut BTreeSet::new()).into_keys() {
                            if !known.contains(&e) {
                                known.push(e);
                            }
                        }
                    }
                }
                let mut d = Diagnostic::error(
                    h.event_span,
                    format!("`<{}>` never sends `{}`", h.tag, h.event),
                );
                if BROADCAST_EVENTS.contains(&ev) {
                    d = d.note(format!(
                        "`{ev}` is sent to every component with an `on {ev}` member, not to an element"
                    ));
                } else if !known.contains(&h.event)
                    && let Some(s) = suggest::did_you_mean(ev, known.iter().map(String::as_str))
                {
                    d = d.note(s);
                }
                d = d.note(if known.is_empty() {
                    "it sends no events".to_string()
                } else {
                    format!("events it sends: {}", suggest::list(&known, 20))
                });
                if let Some(why) = builtin_why(ev) {
                    d = d.note(why);
                }
                self.error(d);
                return;
            }
        } else {
            own.push(el_ty.clone());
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
        let env = &self.env;
        let fits_all = |from: &[Ty], q: &ParamSig| {
            !matches!(q.ty, Ty::Opt(_)) && from.iter().all(|t| env.fits(t, &q.ty))
        };
        let builtin = self.builtin_tys(ev);
        let own_ok = own.is_empty() || {
            let el = |q: &ParamSig| fits_all(&own, q);
            Self::takes(env, p, Some(&el), &builtin)
        };
        let sends_ok = sends.iter().all(|s| {
            let el = |q: &ParamSig| fits_all(std::slice::from_ref(&s.from), q);
            Self::takes(env, p, Some(&el), &s.args)
        });
        if own_ok && sends_ok {
            return;
        }
        let name = self.fn_name(&h.func);
        let from: Vec<Ty> =
            own.iter()
                .chain(sends.iter().map(|s| &s.from))
                .fold(Vec::new(), |mut v, t| {
                    if !v.contains(t) {
                        v.push(t.clone());
                    }
                    v
                });
        let el_shown = match self.env.kind_tree.union_of(&from) {
            Some(t) => self.env.show(&t),
            None => self.env.show(&el_ty),
        };
        let element = if from.len() == 1 && from[0] == el_ty {
            format!("one param that `<{}>` ({el_shown}) fits", h.tag)
        } else {
            format!("one param that the element it comes from ({el_shown}) fits")
        };
        let mut allowed = format!("no params, or {element}");
        if let Some(s) = sends.first()
            && !s.args.is_empty()
        {
            allowed.push_str(&format!(
                ", or the event's values ({}) from the start, optionally after the element",
                self.show_types(&s.args)
            ));
        }
        if sends.is_empty() && !builtin.is_empty() {
            allowed = self.allowed_note(ev, &element, &builtin);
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
            && let Some(n) = self.should_be_ref(q, &from)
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
