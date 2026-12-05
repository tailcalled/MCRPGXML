//! Policies of functions that never wait but come back to themselves while they run (recursion,
//! or through a `when` or an `emit`; docs/proposals/script-ir.md, "Decisions"): a wrapper is the
//! public function, the body starts at a block.
//!
//! - `exclusive`: a call while one runs is ignored (`#sys.run.<fn>` says one runs).
//! - `queued`: a call while one runs puts its arguments in line (`<ns>:rt q.u<n>`); when the
//!   running call ends, the ones in line run, oldest first, before its caller goes on.
//! - `restarting`: a new call stops the running one there and then, with the calls it waits for
//!   (the functions it called, not what it only started): the new call sets `#sys.cut` to the
//!   running call's number and `#sys.cutchain` to its chain, runs, and on the way back every
//!   function of that chain returns at once ([`super::print`]'s cut checks); the stopped call ends
//!   the cut. `#sys.chain` numbers chains: a start (`fork`, `emit`, a `when`) begins a new one, so
//!   what was only started goes on.
//! - `concurrent`: every call has its own variables (the stack keeps the caller's).

use crate::datapack::Function;
use crate::script::{Compiler, Slot, UnitKey};
use crate::syntax::ast::Policy;
use crate::version::commands as cmd;

impl<'a> Compiler<'a> {
    /// The wrapper of a function that never waits, comes back to itself and has a policy that
    /// isn't `concurrent`; `true` if it has one.
    pub fn policy_wrapper(&mut self, key: &UnitKey) -> bool {
        let Some(u) = self.units.get(key).cloned() else {
            return false;
        };
        let policy = match u.declared {
            Some(p @ (Policy::Exclusive | Policy::Queued | Policy::Restarting)) if !u.is_async => p,
            _ => return false,
        };
        if !self.link.reentrant(key) {
            return false;
        }
        if u.ret.is_some() {
            // An ignored, queued or stopped call would have no result to give back.
            if let Some(d) = self.decl(&key.inst, &key.member) {
                self.diags.push(
                    crate::syntax::diag::Diagnostic::error(
                        d.span,
                        format!(
                            "`{}` comes back to itself while it runs and has a result, so it can only be `concurrent`",
                            match &key.member {
                                crate::script::MemberRef::Fn(n) => n.as_str(),
                                _ => u.what.as_str(),
                            }
                        ),
                    )
                    .note("an `exclusive`, `queued` or `restarting` call made while one runs would have no result to give back"),
                );
            }
            return false;
        }
        let var = self.names.var_obj.clone();
        let p = u.path.clone();
        let run = format!("#sys.run.{}", u.scope);
        let body = self.names.id(&format!("{p}.b0")).to_string();
        let mut f = Function::new();
        f.comment(&format!(
            "{} of <{}>: comes back to itself while it runs; `{}` says what a call meanwhile does.",
            u.what,
            key.inst,
            match policy {
                Policy::Exclusive => "exclusive",
                Policy::Queued => "queued",
                _ => "restarting",
            }
        ));
        match policy {
            Policy::Exclusive => {
                f.comment("`exclusive`: ignored while a call runs.");
                f.cmd(format!(
                    "execute if score {run} {var} matches 1.. run return 0"
                ));
                f.cmd(cmd::score_set(&run, &var, 1));
                f.cmd(cmd::call(&body));
                f.cmd(cmd::score_set(&run, &var, 0));
            }
            Policy::Queued => {
                let n = self.value_count.entry("#queues".into()).or_insert(0);
                *n += 1;
                let q = format!("q.u{n}");
                let st = format!("{}:rt", self.names.ns);
                let params: Vec<String> = u
                    .params
                    .iter()
                    .flat_map(|(name, s)| match s {
                        Slot::Var(..) | Slot::AnyEnt(_) | Slot::Ent(_) => vec![match s {
                            Slot::Var(h, _) | Slot::AnyEnt(h) | Slot::Ent(h) => h.name.clone(),
                            _ => unreachable!(),
                        }],
                        Slot::OptVar(h, set, _) => vec![h.name.clone(), set.name.clone()],
                        _ => {
                            let _ = name;
                            Vec::new()
                        }
                    })
                    .collect();
                f.comment("`queued`: waits in line while a call runs; the line runs when it ends.");
                f.cmd(format!(
                    "execute if score {run} {var} matches 1.. run return run function {}",
                    self.names.id(&format!("{p}.enq"))
                ));
                f.cmd(cmd::score_set(&run, &var, 1));
                f.cmd(cmd::call(&body));
                f.cmd(cmd::call(&self.names.id(&format!("{p}.deq")).to_string()));
                f.cmd(cmd::score_set(&run, &var, 0));
                let mut g = Function::new();
                g.comment("A call while one runs: its arguments wait in line.");
                g.cmd(cmd::storage_append(&st, &q, "{}"));
                for (i, h) in params.iter().enumerate() {
                    g.cmd(cmd::store_in_storage(
                        &st,
                        &format!("{q}[-1].p{i}"),
                        &cmd::score_get(h, &var),
                    ));
                }
                g.cmd(cmd::return_value(0));
                self.emit_fn(self.names.id(&format!("{p}.enq")), g);
                let mut g = Function::new();
                g.comment("The calls in line, oldest first.");
                g.cmd(format!(
                    "execute unless data storage {st} {q}[0] run return 0"
                ));
                for (i, h) in params.iter().enumerate() {
                    g.cmd(cmd::store_result(
                        h,
                        &var,
                        &format!("data get storage {st} {q}[0].p{i}"),
                    ));
                }
                g.cmd(cmd::storage_remove(&st, &format!("{q}[0]")));
                g.cmd(cmd::call(&body));
                g.cmd(cmd::return_run(&cmd::call(
                    &self.names.id(&format!("{p}.deq")).to_string(),
                )));
                self.emit_fn(self.names.id(&format!("{p}.deq")), g);
            }
            _ => {
                let me = self.names.var(&p, "#me");
                let st = format!("{}:rt", self.names.ns);
                let runc = format!("#sys.runc.{}", u.scope);
                f.comment("`restarting`: a call while one runs stops it there and then, once this one has run.");
                f.cmd(cmd::storage_append(&st, "stack", "{}"));
                f.cmd(format!(
                    "execute if score {run} {var} matches 1.. run {}",
                    cmd::store_in_storage(&st, "stack[-1].s", &cmd::score_get(&run, &var))
                ));
                f.cmd(format!(
                    "execute if score {run} {var} matches 1.. run {}",
                    cmd::store_in_storage(&st, "stack[-1].c", &cmd::score_get(&runc, &var))
                ));
                f.cmd(cmd::score_add("#sys.calls", &var, 1));
                f.cmd(cmd::score_op(&me.name, &me.obj, "=", "#sys.calls", &var));
                f.cmd(cmd::score_op(&run, &var, "=", "#sys.calls", &var));
                f.cmd(cmd::score_op(&runc, &var, "=", "#sys.chain", &var));
                f.cmd(cmd::call(&body));
                f.cmd(cmd::score_set(&run, &var, 0));
                f.cmd(format!(
                    "execute if score #sys.cut {var} = {} {} run function {}",
                    me.name,
                    me.obj,
                    self.names.id("sys/cut/end")
                ));
                f.cmd(format!(
                    "execute if data storage {st} stack[-1].s run function {}",
                    self.names.id(&format!("{p}.stop"))
                ));
                f.cmd(cmd::storage_remove(&st, "stack[-1]"));
                let mut g = Function::new();
                g.comment("The call this one replaced stops: every function of its chain returns at once.");
                g.cmd(cmd::store_result(
                    "#sys.ncut",
                    &var,
                    &format!("data get storage {st} stack[-1].s"),
                ));
                g.cmd(cmd::store_result(
                    "#sys.ncutchain",
                    &var,
                    &format!("data get storage {st} stack[-1].c"),
                ));
                g.cmd(cmd::return_run(&cmd::call(
                    &self.names.id("sys/cut/set").to_string(),
                )));
                self.emit_fn(self.names.id(&format!("{p}.stop")), g);
                let mut g = Function::new();
                g.comment("This call was stopped: the cut ends here.");
                g.cmd(cmd::call(&self.names.id("sys/cut/end").to_string()));
                g.cmd(cmd::return_value(0));
                self.emit_fn(self.names.id(&format!("{p}.cut")), g);
            }
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(u.id.clone(), f);
        true
    }
}
