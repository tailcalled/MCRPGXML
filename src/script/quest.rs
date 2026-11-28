//! Quests at runtime: progress scores, and steps that complete when their `done` holds.
//!
//! Each quest has `#<quest>.started` (from `active`, or `quest.start()`) and `#<quest>.done`;
//! each step `#<step>.done`, all in `<ns>.state`. A step's `done` attribute is a value
//! expansion computed (usually a residual reading state, like `lamp_lit` or
//! `lamps_lit >= 2`). The compiler knows every assignment to state, so instead of polling,
//! each assignment to a score a `done` reads calls that quest's `<quest>.check`, which
//! completes the steps whose condition holds (once each) and then the quest when all steps
//! are done. The quest log is chat for now: a line per completed step and quest.
//!
//! Inventories change without an assignment, so a quest with a step reading them
//! (`party.has(x)`, `party.count(x) >= 5`) is polled instead: `<ns>:quests.poll` runs its check
//! every [`POLL_TICKS`] ticks while it is active. A completed quest gives its `<reward>` items
//! (`share="each"` to everyone, `"one"` to the completing player). A `done` reading something
//! the runtime can't watch yet (a field of an entity) is a warning: that step never completes
//! by itself.

use std::collections::BTreeSet;

use super::ir::{Emitter, Ir, Num};
use super::names::{self, Holder};
use super::{Compiler, UnitKey};
use crate::datapack::Function;
use crate::expand::value::Value;
use crate::expand::{Instance, Kind, Path};
use crate::version::commands::{self as cmd, TextPart};

struct Step {
    path: Path,
    text: String,
    cond: Option<Ir>,
}

/// The score holders an expression reads.
pub(super) fn reads(ir: &Ir, out: &mut BTreeSet<Holder>) {
    match ir {
        Ir::Score(h, _) => {
            out.insert(h.clone());
        }
        Ir::Const(..) | Ir::Random(..) => {}
        Ir::Widen(a) | Ir::Neg(a) | Ir::Not(a) | Ir::Chance(a) => reads(a, out),
        Ir::Arith(_, a, b, _) | Ir::Cmp(_, a, b) | Ir::And(a, b) | Ir::Or(a, b) => {
            reads(a, out);
            reads(b, out);
        }
        Ir::If(c, a, b, _) => {
            reads(c, out);
            reads(a, out);
            reads(b, out);
        }
        Ir::Call(c, _) => {
            for (_, a) in &c.args {
                reads(a, out);
            }
        }
        Ir::Inv(_) => {}
    }
}

/// Whether an expression reads inventories (which no assignment announces, so a step reading
/// them is polled).
pub(super) fn reads_items(ir: &Ir) -> bool {
    match ir {
        Ir::Inv(_) => true,
        Ir::Const(..) | Ir::Score(..) | Ir::Random(..) => false,
        Ir::Widen(a) | Ir::Neg(a) | Ir::Not(a) | Ir::Chance(a) => reads_items(a),
        Ir::Arith(_, a, b, _) | Ir::Cmp(_, a, b) | Ir::And(a, b) | Ir::Or(a, b) => {
            reads_items(a) || reads_items(b)
        }
        Ir::If(c, a, b, _) => reads_items(c) || reads_items(a) || reads_items(b),
        Ir::Call(c, _) => c.args.iter().any(|(_, a)| reads_items(a)),
    }
}

/// How often a quest whose steps read inventories is checked, in ticks, while it runs.
pub const POLL_TICKS: u32 = 20;

fn text_of(n: &Instance) -> String {
    n.children
        .iter()
        .filter_map(|c| match &c.kind {
            Kind::Text(Value::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

fn text_attr(n: &Instance, name: &str) -> Option<String> {
    match n.attr(name).map(|a| &a.value) {
        Some(Value::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

impl<'a> Compiler<'a> {
    fn quest_nodes(&self) -> Vec<&'a Instance> {
        self.tree
            .nodes
            .values()
            .copied()
            .filter(|n| n.kind == Kind::Native("quest".into()))
            .collect()
    }

    /// Every quest's check, start and complete functions; registers what each check watches.
    pub fn quests(&mut self) {
        let mut all = Vec::new();
        for q in self.quest_nodes() {
            let mut steps = Vec::new();
            for s in q.walk() {
                if s.kind != Kind::Native("step".into()) {
                    continue;
                }
                let cond = match s.attr("done").map(|a| (&a.value, a.span)) {
                    None | Some((Value::Bool(false), _)) => None,
                    Some((v, span)) => {
                        let span = span.unwrap_or(s.span);
                        match self.value_ir(v, Num::Bool, span) {
                            Ok(ir) if ir.num() == Num::Bool => Some(ir),
                            Ok(_) => None,
                            Err(u) => {
                                self.warn(
                                    u.span,
                                    format!("a quest step's `done` reading {} can't be watched at runtime yet", u.what),
                                    Some("this step never completes by itself in the compiled map".into()),
                                );
                                None
                            }
                        }
                    }
                };
                steps.push(Step {
                    path: s.path.clone(),
                    text: text_of(s),
                    cond,
                });
            }
            let check = self.names.id(&format!("{}.check", names::fn_path(&q.path)));
            if steps
                .iter()
                .any(|s| s.cond.as_ref().is_some_and(reads_items))
            {
                self.polled.push((q.path.clone(), check.clone()));
            }
            for s in &steps {
                if let Some(c) = &s.cond {
                    let mut hs = BTreeSet::new();
                    reads(c, &mut hs);
                    for h in hs {
                        self.watchers.entry(h).or_default().insert(check.clone());
                    }
                }
                self.steps
                    .push((s.path.clone(), self.names.progress(&s.path, "done")));
            }
            all.push((q, steps, check));
        }
        for (q, steps, check) in all {
            self.quest_functions(q, &steps, &check);
        }
    }

    fn quest_functions(
        &mut self,
        q: &'a Instance,
        steps: &[Step],
        check: &crate::datapack::ResourceId,
    ) {
        let qp = names::fn_path(&q.path);
        let title = text_attr(q, "title").unwrap_or_else(|| q.tag.clone());
        let started = self.names.progress(&q.path, "started");
        let done = self.names.progress(&q.path, "done");
        let names = self.names.clone();

        // check
        let mut f = Function::new();
        f.comment(&format!(
            "Quest \"{title}\" ({}): complete the steps whose `done` holds, then the quest.",
            self.loc(q.span)
        ));
        f.comment("Called after every assignment to state a step reads.");
        f.cmd(cmd::when(
            &cmd::not_matches(&started.name, &started.obj, "1"),
            &cmd::return_value(1),
        ));
        f.cmd(cmd::when(
            &cmd::matches(&done.name, &done.obj, "1"),
            &cmd::return_value(1),
        ));
        for s in steps {
            let sd = names.progress(&s.path, "done");
            let complete = names.id(&format!("{}.complete", names::fn_path(&s.path)));
            let Some(c) = &s.cond else {
                continue;
            };
            f.comment(&format!("step \"{}\"", s.text));
            let mut em = Emitter::new(&names);
            let cond = match c.as_const() {
                Some(0) => continue,
                Some(_) => String::new(),
                None => em.cond(&mut f, c) + " ",
            };
            f.cmd(format!(
                "execute {cond}{} run {}",
                cmd::not_matches(&sd.name, &sd.obj, "1"),
                cmd::call(&complete.to_string())
            ));
        }
        if !steps.is_empty() {
            let all: Vec<String> = steps
                .iter()
                .map(|s| {
                    let h = names.progress(&s.path, "done");
                    cmd::matches(&h.name, &h.obj, "1")
                })
                .collect();
            let qc = names.id(&format!("{qp}.complete"));
            f.cmd(format!(
                "execute {} run {}",
                all.join(" "),
                cmd::call(&qc.to_string())
            ));
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(check.clone(), f);

        // step complete
        for s in steps {
            let sd = names.progress(&s.path, "done");
            let mut f = Function::new();
            f.comment(&format!(
                "Quest \"{title}\": the step \"{}\" is done.",
                s.text
            ));
            f.cmd(cmd::score_set(&sd.name, &sd.obj, 1));
            f.cmd(cmd::tellraw(
                cmd::ALL_PLAYERS,
                &cmd::text_component(&[
                    TextPart::colored(&format!("[{title}] "), "gold"),
                    TextPart::colored("Done: ", "green"),
                    TextPart::plain(&s.text),
                ]),
            ));
            self.done_handlers(&names, &mut f, &s.path);
            self.watchers_of(&mut f, &sd);
            f.cmd(cmd::return_value(1));
            let id = names.id(&format!("{}.complete", names::fn_path(&s.path)));
            self.emit_fn(id, f);
        }

        // quest complete
        let mut f = Function::new();
        f.comment(&format!("Quest \"{title}\" is complete."));
        f.cmd(cmd::when(
            &cmd::matches(&done.name, &done.obj, "1"),
            &cmd::return_value(1),
        ));
        f.cmd(cmd::score_set(&done.name, &done.obj, 1));
        f.cmd(cmd::tellraw(
            cmd::ALL_PLAYERS,
            &cmd::text_component(&[
                TextPart::colored("Quest complete: ", "gold"),
                TextPart::plain(&title),
            ]),
        ));
        self.rewards(q, &mut f);
        self.done_handlers(&names, &mut f, &q.path);
        self.watchers_of(&mut f, &done);
        f.cmd(cmd::return_value(1));
        self.emit_fn(names.id(&format!("{qp}.complete")), f);

        // quest start
        let mut f = Function::new();
        f.comment(&format!("Quest \"{title}\" starts (quest.start())."));
        f.cmd(cmd::when(
            &cmd::matches(&started.name, &started.obj, "1"),
            &cmd::return_value(1),
        ));
        f.cmd(cmd::score_set(&started.name, &started.obj, 1));
        f.cmd(cmd::tellraw(
            cmd::ALL_PLAYERS,
            &cmd::text_component(&[
                TextPart::colored("New quest: ", "gold"),
                TextPart::plain(&title),
            ]),
        ));
        self.watchers_of(&mut f, &started);
        f.cmd(cmd::call(&check.to_string()));
        f.cmd(cmd::return_value(1));
        self.emit_fn(names.id(&format!("{qp}.start")), f);
    }

    /// A quest's `<reward>` items, given when it completes: `share="each"` (the default) to
    /// every online player, `share="one"` to the player who completed it, or to one random
    /// player when it completed by itself (a polled step, as the server).
    fn rewards(&mut self, q: &'a Instance, f: &mut Function) {
        let rewards: Vec<&'a Instance> = self
            .initial
            .children(q)
            .into_iter()
            .filter(|c| c.kind == Kind::Native("reward".into()))
            .collect();
        for r in rewards {
            for item in self.initial.children(r) {
                let Some(stack) = crate::items::stack(&self.initial, item) else {
                    continue;
                };
                let one = matches!(
                    item.attr("share").map(|a| &a.value),
                    Some(Value::Enum { variant, .. }) if variant == "one"
                );
                if one && self.polled.iter().any(|(p, _)| p == &q.path) {
                    let at = item.attr("share").and_then(|a| a.span).unwrap_or(item.span);
                    self.diags.push(
                        crate::syntax::diag::Diagnostic::error(
                            at,
                            "`share=\"one\"` needs a player who completed the quest, but this quest can complete by itself",
                        )
                        .note("a step that reads inventories (`party.has(...)`, `party.count(...)`) is checked once a second by the server, with no player")
                        .note("use `share=\"each\"`, or complete the quest from a handler (`#quest.complete()` when a player talks to someone)"),
                    );
                    continue;
                }
                let count = u32::from(stack.count);
                f.comment(&format!(
                    "reward: {count} x {} ({})",
                    item.tag,
                    if one {
                        "share=\"one\""
                    } else {
                        "share=\"each\""
                    }
                ));
                if one {
                    let is_player = format!("if entity {}", cmd::SELF_PLAYER);
                    let no_player = format!("unless entity {}", cmd::SELF_PLAYER);
                    f.cmd(cmd::when(&is_player, &cmd::give(cmd::SELF, &stack, count)));
                    f.cmd(cmd::when(
                        &no_player,
                        &cmd::give(cmd::RANDOM_PLAYER, &stack, count),
                    ));
                } else {
                    f.cmd(cmd::give(cmd::ALL_PLAYERS, &stack, count));
                }
            }
        }
    }

    /// The timer checking quests whose steps read inventories (`party.has(...)`): every
    /// [`POLL_TICKS`] ticks, each such quest's check runs if the quest is active. Started on
    /// load (`replace`, so a `/reload` doesn't start a second timer).
    pub fn poll_quests(&mut self) {
        if self.polled.is_empty() && self.polled_switches.is_empty() {
            return;
        }
        let id = self.names.id("quests.poll");
        let mut f = Function::new();
        f.comment(&format!(
            "Quests with steps reading inventories: checked every {POLL_TICKS} ticks while active."
        ));
        for (q, check) in &self.polled {
            let started = self.names.progress(q, "started");
            let done = self.names.progress(q, "done");
            f.cmd(format!(
                "execute {} {} run {}",
                cmd::matches(&started.name, &started.obj, "1"),
                cmd::not_matches(&done.name, &done.obj, "1"),
                cmd::call(&check.to_string())
            ));
        }
        if !self.polled_switches.is_empty() {
            f.comment("Reactive `{% if %}`s reading inventories.");
        }
        for u in &self.polled_switches {
            f.cmd(cmd::call(&u.to_string()));
        }
        f.cmd(cmd::schedule_replace(&id.to_string(), POLL_TICKS));
        f.cmd(cmd::return_value(1));
        self.load
            .comment("Start the timer for quests that watch inventories.");
        self.load
            .cmd(cmd::schedule_replace(&id.to_string(), POLL_TICKS));
        self.emit_fn(id, f);
    }

    /// `on:done={f}` on a step or quest.
    fn done_handlers(&mut self, names: &names::Names, f: &mut Function, node: &Path) {
        let Some(n) = self.tree.node(node) else {
            return;
        };
        for b in n.handlers.iter().filter(|b| b.event == "done") {
            let key = UnitKey {
                inst: b.owner.clone(),
                member: super::MemberRef::Fn(b.func.clone()),
                elems: Vec::new(),
            };
            match self.decl(&key.inst, &key.member) {
                Some(d) if d.params.is_empty() => {
                    f.comment(&format!("on:done={{{}}}  ({})", b.func, self.loc(b.span)));
                    self.start_unit(names, f, &key, &[], false);
                }
                _ => self.warn(
                    b.span,
                    "an `on:done` handler taking params isn't supported at runtime yet".into(),
                    Some("this handler never runs in the compiled map".into()),
                ),
            }
        }
    }

    /// Calls the checks that watch `h` (a step's or quest's `done`). Re-entering a check is
    /// bounded: each step completes once.
    fn watchers_of(&self, f: &mut Function, h: &Holder) {
        if let Some(ws) = self.watchers.get(h) {
            for w in ws {
                f.cmd(cmd::call(&w.to_string()));
            }
        }
    }

    /// Quest progress initialised on load, then every check once (constant-true steps).
    pub fn quest_inits(&mut self) {
        let qs = self.quest_nodes();
        if qs.is_empty() {
            return;
        }
        let mut f = Function::new();
        f.comment("Quest progress (set on first load only), then complete what already holds.");
        for q in &qs {
            let active = matches!(q.attr("active").map(|a| &a.value), Some(Value::Bool(true)));
            let s = self.names.progress(&q.path, "started");
            f.cmd(cmd::score_init(&s.name, &s.obj, i32::from(active)));
            let d = self.names.progress(&q.path, "done");
            f.cmd(cmd::score_init(&d.name, &d.obj, 0));
            for st in q.walk() {
                if st.kind == Kind::Native("step".into()) {
                    let h = self.names.progress(&st.path, "done");
                    f.cmd(cmd::score_init(&h.name, &h.obj, 0));
                }
            }
        }
        for q in &qs {
            let check = self.names.id(&format!("{}.check", names::fn_path(&q.path)));
            f.cmd(cmd::call(&check.to_string()));
        }
        self.load.extend(&f);
    }
}
