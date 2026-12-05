//! The call graph, read off the IR once every unit is built: which calls can come back to the
//! function that makes them, which run a call that waits in place (and with it the frame runtime,
//! after which only what is saved survives), and which can start over a `restarting` function
//! that is running.
//!
//! An edge goes from a unit to what it runs *in place*: a call, a start (`fork`, `emit`), and the
//! `when` blocks a store wakes. A call of a function that waits isn't one: the caller yields and
//! its frame keeps its variables.

use std::collections::{BTreeMap, BTreeSet};

use super::{End, Func, Op, Wake};
use crate::script::names::Holder;
use crate::script::{Compiler, UnitKey};
use crate::syntax::ast::Policy;

#[derive(Default, Debug)]
pub struct Link {
    /// What each unit runs in place.
    edges: BTreeMap<UnitKey, BTreeSet<UnitKey>>,
    /// The same, through calls only (what a call waits for).
    calls: BTreeMap<UnitKey, BTreeSet<UnitKey>>,
    /// Units that start a call that waits in place, or run any function (spawning), by
    /// themselves.
    own_frames: BTreeSet<UnitKey>,
    /// Units that can wait.
    waits: BTreeSet<UnitKey>,
    /// `restarting` units that can come back to themselves: a new call can stop a running one.
    pub restarting: BTreeSet<UnitKey>,
    /// Whether a running call can be stopped by one it runs (some unit in [`Link::restarting`]).
    pub cuts: bool,
    /// Memo: units that may run a call that waits in place.
    frames: BTreeMap<UnitKey, bool>,
    /// Memo: what each unit reaches through edges.
    reach: BTreeMap<UnitKey, BTreeSet<UnitKey>>,
    /// Units that can run as part of a `restarting` call's chain (it, and what it calls).
    pub in_chain: BTreeSet<UnitKey>,
    /// Units whose running can start a `restarting` unit.
    pub to_restart: BTreeSet<UnitKey>,
}

impl Link {
    /// Every unit a unit reaches (itself only if it comes back to itself).
    pub fn reach(&mut self, u: &UnitKey) -> BTreeSet<UnitKey> {
        if let Some(r) = self.reach.get(u) {
            return r.clone();
        }
        let mut seen = BTreeSet::new();
        let mut todo: Vec<UnitKey> = self.edges.get(u).into_iter().flatten().cloned().collect();
        while let Some(k) = todo.pop() {
            if seen.insert(k.clone()) {
                todo.extend(self.edges.get(&k).into_iter().flatten().cloned());
            }
        }
        self.reach.insert(u.clone(), seen.clone());
        seen
    }

    /// Whether running `t` in place can come back to `me`.
    pub fn reaches(&mut self, t: &UnitKey, me: &UnitKey) -> bool {
        t == me || self.reach(t).contains(me)
    }

    pub fn waits(&self, u: &UnitKey) -> bool {
        self.waits.contains(u)
    }

    /// Whether running `t` in place may run a piece of a call that waits (and with it the frame
    /// runtime, after which only what is saved survives).
    pub fn runs_frames(&mut self, t: &UnitKey) -> bool {
        if self.waits.contains(t) {
            return true;
        }
        if let Some(v) = self.frames.get(t) {
            return *v;
        }
        let mut all = self.reach(t);
        all.insert(t.clone());
        let v = all
            .iter()
            .any(|u| self.own_frames.contains(u) || self.waits.contains(u));
        self.frames.insert(t.clone(), v);
        v
    }

    /// Whether `u` comes back to itself while it runs.
    pub fn reentrant(&mut self, u: &UnitKey) -> bool {
        self.reach(u).contains(u)
    }
}

impl<'a> Compiler<'a> {
    /// The `when` blocks a store to `h` wakes (in place).
    pub fn woken(&self, h: &Holder) -> Vec<UnitKey> {
        self.when_watch.get(h).cloned().unwrap_or_default()
    }

    /// Reads the call graph off every built unit.
    pub fn link(&mut self) {
        let mut l = Link::default();
        let funcs: Vec<(UnitKey, std::rc::Rc<Func>)> = self
            .funcs
            .iter()
            .map(|(k, f)| (k.clone(), f.clone()))
            .collect();
        for (k, f) in &funcs {
            if f.waits {
                l.waits.insert(k.clone());
            }
            let mut out = BTreeSet::new();
            let mut calls = BTreeSet::new();
            for blk in &f.blocks {
                for (op, _) in &blk.ops {
                    match op {
                        Op::Call { key, .. } => {
                            out.insert(key.clone());
                            calls.insert(key.clone());
                        }
                        Op::Start { key, waits, .. } => {
                            out.insert(key.clone());
                            if *waits {
                                l.own_frames.insert(k.clone());
                            }
                        }
                        Op::Store(h, _) => out.extend(self.woken(h)),
                        Op::Run(_, true) => {
                            l.own_frames.insert(k.clone());
                        }
                        _ => {}
                    }
                }
                // A callee that waits runs in place too, from the frame runtime, once this call
                // has saved its variables: what it starts can still restart this one.
                if let Some(End::Wait(Wake::Call { key, .. }, _)) = &blk.end {
                    out.insert(key.clone());
                }
            }
            l.edges.insert(k.clone(), out);
            l.calls.insert(k.clone(), calls);
        }
        // `restarting` units that can come back to themselves.
        for (k, _) in &funcs {
            let policy = self.units.get(k).and_then(|u| u.declared);
            if policy == Some(Policy::Restarting) && l.reentrant(k) {
                l.restarting.insert(k.clone());
            }
        }
        l.cuts = !l.restarting.is_empty();
        if l.cuts {
            // What runs as part of a restarting call's chain: it, and what it calls.
            let mut todo: Vec<UnitKey> = l.restarting.iter().cloned().collect();
            while let Some(k) = todo.pop() {
                if l.in_chain.insert(k.clone()) {
                    todo.extend(l.calls.get(&k).into_iter().flatten().cloned());
                }
            }
            for (k, _) in &funcs {
                let mut all = l.reach(k);
                all.insert(k.clone());
                if all.iter().any(|u| l.restarting.contains(u)) {
                    l.to_restart.insert(k.clone());
                }
            }
        }
        self.link = l;
    }
}
