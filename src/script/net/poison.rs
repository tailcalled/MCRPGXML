//! Poison: what compiled code may rely on, checked while the simulator runs it.
//!
//! The contract with the script compiler (docs/SCRIPT.md, "The safety net", "Poison"). It speaks
//! only of names the compiler promises anyway ("Naming"), so it holds for any way of compiling:
//!
//! - A score in `<ns>.var` belongs to the function it is named after: `#<instance>/<fn>.<rest>` to
//!   that function (a `when`'s check, `<instance>/when.check`, is one of its own). `#sys.<rest>`
//!   belongs to the runtime and is never touched. Any other holder is a temporary of nobody.
//! - A *call* is running the function's own id (`<instance>/<fn>`, `<instance>/when.check`). Its
//!   other pieces (`<fn>.<anything>`) are the same call.
//! - **At a call**, and again when it returns, the temporaries become garbage, and so do all of the
//!   callee's own scores: what it left there last time, and, if it is running already (it came back
//!   to itself), what the outer call had there. *Whoever makes the call saves what it still needs.*
//! - Two things get through: going in, the params' scores (`#<fn>.<param>`, `#<fn>.<param>.<rest>`),
//!   coming back, the result (`#<fn>.ret`, `#<fn>.ret.<rest>`), until the next call.
//! - **`<fn>.resume`** runs one piece of a call that waits, as its frame. When it begins and when
//!   it ends, all of `<ns>.var` but `#sys.` is garbage: only what is on the frame survives a wait.
//! - The same when a command chain ends (a click, a tick, a console command).
//! - A score nobody has written is garbage as well.
//!
//! Garbage isn't written anywhere: reading such a score gives a wrong value, the same one every
//! time. Copying one about does no harm; computing something from it does.

use std::collections::{BTreeMap, BTreeSet};

use crate::check::Checked;
use crate::expand::{Instance, Kind};
use crate::script::names::{fn_path, segment};
use crate::script::when;
use crate::syntax::ast::{self, Member};

/// What a garbage score may read as: true, plainly wrong, and neither true nor false.
const GARBAGE: [i32; 3] = [1, -1_717_986_918, 77];

#[derive(Clone, Default)]
pub struct Poison {
    /// Which garbage a score reads as: playing a program again with another value keeps a wrong
    /// one from being right by accident.
    salt: usize,
    /// Every function (and check), and the names of its params.
    units: BTreeMap<String, BTreeSet<String>>,
    /// Counts writes and boundaries.
    now: u64,
    wrote: BTreeMap<String, u64>,
    /// The calls running, outermost first: the function, and when it was entered.
    running: Vec<(String, u64)>,
    /// When a function's scores last became garbage; if by a call of it, the call or return before
    /// that (its arguments were written since).
    killed: BTreeMap<String, (u64, Option<u64>)>,
    /// The last call or return.
    last: u64,
    /// The last time everything became garbage.
    all: u64,
    /// The function the last boundary returned from, and when it was entered.
    back: Option<(String, u64)>,
}

impl Poison {
    /// For the functions of the expanded map `root`. Every `salt` gives other garbage.
    pub fn new(ck: &Checked, root: &Instance, salt: usize) -> Poison {
        let mut units = BTreeMap::new();
        for n in root.walk() {
            let Kind::Component { comp, .. } = &n.kind else {
                continue;
            };
            let Some(members) = ck.members(*comp) else {
                continue;
            };
            let inst = fn_path(&n.path);
            let names = |ps: &[ast::Param]| ps.iter().map(|p| p.name.name.clone()).collect();
            for m in members {
                match m {
                    Member::Fn(f) => {
                        units.insert(
                            format!("{inst}/{}", segment(&f.name.name)),
                            names(&f.params),
                        );
                    }
                    Member::On(o) => {
                        let e = segment(&o.event.name);
                        units.insert(format!("{inst}/on.{e}"), names(&o.params));
                    }
                    _ => {}
                }
            }
            for i in 0..ast::whens(members).len() {
                let w = format!("{inst}/{}", when::segment(i));
                units.insert(format!("{w}.check"), BTreeSet::new());
                units.insert(w, BTreeSet::new());
            }
        }
        Poison {
            units,
            salt,
            ..Poison::default()
        }
    }

    /// The function a name belongs to (`m/go.x`, `m/on.hit.n`, `m/when.check.#t1`), and the rest.
    fn owner<'n>(&self, name: &'n str) -> Option<(&'n str, &'n str)> {
        let from = name.rfind('/')?;
        let mut best = None;
        for (i, _) in name[from..]
            .match_indices('.')
            .chain([(name.len() - from, "")])
        {
            let (head, rest) = name.split_at(from + i);
            if self.units.contains_key(head) {
                best = Some((head, rest.trim_start_matches('.')));
            }
        }
        best
    }

    /// What reading `holder` gives instead of its value, if compiled code may not read it.
    pub fn garbage(&self, holder: &str, obj: &str) -> Option<i32> {
        if !obj.ends_with(".var") || !holder.starts_with('#') || holder.starts_with("#sys.") {
            return None;
        }
        if self.good(holder) {
            return None;
        }
        let sum: usize = holder.bytes().map(usize::from).sum();
        Some(GARBAGE[(sum + self.salt) % GARBAGE.len()])
    }

    fn good(&self, holder: &str) -> bool {
        let Some(&at) = self.wrote.get(holder) else {
            return false;
        };
        if at > self.last {
            return true;
        }
        let Some((fun, rest)) = self.owner(&holder[1..]).filter(|_| at > self.all) else {
            return false;
        };
        let named = |n: &str| rest == n || rest.strip_prefix(n).is_some_and(|r| r.starts_with('.'));
        if let Some((f, entered)) = &self.back
            && f == fun
            && at > *entered
            && named("ret")
        {
            return true;
        }
        match self.killed.get(fun) {
            None => true,
            Some((killed, _)) if at > *killed => true,
            Some((_, args)) => {
                args.is_some_and(|a| at > a) && self.units[fun].iter().any(|p| named(p))
            }
        }
    }

    pub fn wrote(&mut self, holder: &str, obj: &str) {
        if obj.ends_with(".var") && holder.starts_with('#') && !holder.starts_with("#sys.") {
            self.now += 1;
            self.wrote.insert(holder.to_string(), self.now);
        }
    }

    /// Whether running this function (by its whole id) is a call, or the next piece of one.
    pub fn is_call(&self, id: &str) -> bool {
        let name = id.split_once(':').map_or(id, |x| x.1);
        name.ends_with(".resume") || self.units.contains_key(name)
    }

    /// A function (by its whole id) begins.
    pub fn enter(&mut self, id: &str) {
        let name = id.split_once(':').map_or(id, |x| x.1);
        if let Some(f) = name.strip_suffix(".resume") {
            self.kill_all();
            self.running.push((f.to_string(), self.now));
        } else if self.units.contains_key(name) {
            self.now += 1;
            self.running.push((name.to_string(), self.now));
            self.killed
                .insert(name.to_string(), (self.now, Some(self.last)));
            self.last = self.now;
            self.back = None;
        }
    }

    /// The function that began last ends.
    pub fn leave(&mut self, id: &str) {
        let name = id.split_once(':').map_or(id, |x| x.1);
        if name.ends_with(".resume") {
            self.running.pop();
            self.kill_all();
        } else if self.units.contains_key(name)
            && let Some((f, entered)) = self.running.pop()
        {
            self.now += 1;
            self.killed.insert(f.clone(), (self.now, None));
            self.last = self.now;
            self.back = Some((f, entered));
        }
    }

    fn kill_all(&mut self) {
        self.now += 1;
        self.last = self.now;
        self.all = self.now;
        self.back = None;
    }

    /// A command chain has ended.
    pub fn chain_ends(&mut self) {
        self.kill_all();
        self.running.clear();
        self.wrote.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poison() -> Poison {
        let params = |p: &[&str]| p.iter().map(|s| s.to_string()).collect();
        Poison {
            units: BTreeMap::from([
                ("m/f".into(), params(&["n"])),
                ("m/g".into(), params(&[])),
                ("m/when".into(), params(&[])),
                ("m/when.check".into(), params(&[])),
            ]),
            ..Poison::default()
        }
    }

    fn good(p: &Poison, h: &str) -> bool {
        p.garbage(h, "m.var").is_none()
    }

    #[test]
    fn a_call_keeps_the_callers_scores_the_arguments_and_the_result() {
        let mut p = poison();
        p.enter("m:m/g");
        for h in ["#m/g.x", "#t1", "#m/f.n", "#m/f.n.set", "#m/f.old"] {
            p.wrote(h, "m.var");
        }
        assert!(good(&p, "#t1") && !good(&p, "#m/g.never"));
        p.enter("m:m/f");
        // The caller's own, and what was passed; no temporaries, nothing left over.
        assert!(good(&p, "#m/g.x") && good(&p, "#m/f.n") && good(&p, "#m/f.n.set"));
        assert!(!good(&p, "#t1") && !good(&p, "#m/f.old"));
        p.wrote("#m/f.ret", "m.var");
        p.enter("m:m/f.k1");
        assert!(good(&p, "#m/f.n"), "another piece of it is the same call");
        p.leave("m:m/f.k1");
        p.leave("m:m/f");
        assert!(good(&p, "#m/f.ret") && good(&p, "#m/g.x") && !good(&p, "#m/f.n"));
        p.enter("m:m/when.check");
        assert!(!good(&p, "#m/f.ret"), "only until the next call");
        assert!(good(&p, "#m/g.x"));
    }

    #[test]
    fn coming_back_to_itself_a_function_loses_what_nobody_saved() {
        let mut p = poison();
        p.enter("m:m/f");
        p.wrote("#m/f.x", "m.var");
        p.wrote("#m/f.n", "m.var");
        p.enter("m:m/f");
        assert!(good(&p, "#m/f.n") && !good(&p, "#m/f.x"));
        p.leave("m:m/f");
        assert!(!good(&p, "#m/f.n") && !good(&p, "#m/f.x"));
        p.wrote("#m/f.x", "m.var");
        assert!(good(&p, "#m/f.x"), "written back");
    }

    #[test]
    fn only_the_frame_survives_a_wait() {
        let mut p = poison();
        p.enter("m:m/g");
        p.wrote("#m/g.x", "m.var");
        p.wrote("#sys.pc", "m.var");
        p.enter("m:m/f.resume");
        assert!(!good(&p, "#m/g.x") && good(&p, "#sys.pc"));
        p.wrote("#m/f.n", "m.var");
        p.leave("m:m/f.resume");
        assert!(!good(&p, "#m/f.n"));
        assert_eq!(p.garbage("#m/f.n", "m.state"), None, "only <ns>.var");
    }
}
