//! Quests at runtime: progress scores, steps done one after another, and the quest log.
//!
//! Each quest has `#<quest>.started` (from `active`, or `quest.start()`) and `#<quest>.done`;
//! each step `#<step>.done`, all in `<ns>.state`. **Steps are sequential**: only the first
//! step that isn't done is *active*, and a step's `done` condition is only checked while its
//! step is active (LANGUAGE.md decision log, first full play-test). `quest.advance()`
//! completes the active step; `quest.complete()` finishes the quest.
//!
//! A step's `done` attribute is a value expansion computed (usually a residual reading state,
//! like `lamp_lit` or `lamps_lit >= 2`). The compiler knows every assignment to state, so
//! instead of polling, each assignment to a score a `done` reads calls that quest's
//! `<quest>.check`, which completes the active step if its condition holds (and then the next
//! one, if its condition holds too), and the quest once its last step is done.
//!
//! Inventories change without an assignment, so a quest with a step reading them
//! (`party.has(x)`, `party.count(x) >= 5`) is polled instead: `<ns>:quests.poll` runs its check
//! every [`POLL_TICKS`] ticks while it is active. A completed quest gives its `<reward>` items
//! (`share="each"` to everyone, `"one"` to the completing player). A `done` reading something
//! the runtime can't watch yet (a field of an entity) is a warning: that step never completes
//! by itself.
//!
//! **The quest log** is shared, like all quest state: a sidebar listing every running quest and
//! its active step (`<ns>:quests/log` redraws it after every change), chat lines when a quest
//! starts, a step is done and a quest completes, and `/trigger quests`, which shows the player
//! every quest started so far with its steps (`<ns>:quests/show`).

use std::collections::BTreeSet;

use super::ir::{Emitter, Ir, Num};
use super::names::{self, Holder};
use super::{Compiler, UnitKey};
use crate::datapack::{Function, ResourceId};
use crate::expand::value::Value;
use crate::expand::{Instance, Kind, Path};
use crate::version::commands::{self as cmd, TextPart};

struct Step {
    path: Path,
    text: String,
    cond: Option<Ir>,
}

/// The objective behind the sidebar quest log (`<ns>.log`).
pub fn log_objective(ns: &str) -> String {
    format!("{ns}.log")
}

/// The trigger players run to see their quests: `/trigger quests`. Not namespaced: players
/// type it, and a map's world holds only its own datapack.
pub const QUESTS_TRIGGER: &str = "quests";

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

/// The `execute` conditions "step `i` of `steps` is the active one", given that its quest
/// runs: the step before it is done (none for the first) and it isn't.
fn active_conds(names: &names::Names, steps: &[Step], i: usize) -> String {
    let sd = names.progress(&steps[i].path, "done");
    let own = cmd::not_matches(&sd.name, &sd.obj, "1");
    match i.checked_sub(1) {
        Some(p) => {
            let pd = names.progress(&steps[p].path, "done");
            format!("{} {own}", cmd::matches(&pd.name, &pd.obj, "1"))
        }
        None => own,
    }
}

/// One quest, for the log.
struct LogQuest {
    path: Path,
    title: String,
    steps: Vec<(Path, String)>,
}

impl<'a> Compiler<'a> {
    /// Every quest: `main` ones first, then in source order (the quest log's order).
    fn quest_nodes(&self) -> Vec<&'a Instance> {
        let mut qs: Vec<&'a Instance> = self
            .tree
            .nodes
            .values()
            .copied()
            .filter(|n| n.kind == Kind::Native("quest".into()))
            .collect();
        let main =
            |n: &Instance| matches!(n.attr("main").map(|a| &a.value), Some(Value::Bool(true)));
        // Stable: quests written once but placed twice keep their path order.
        qs.sort_by_key(|n| (!main(n), n.span.file.0, n.span.start));
        qs
    }

    /// Every quest's check, start, advance and complete functions, and the quest log;
    /// registers what each check watches.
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
        let mut log = Vec::new();
        for (q, steps, check) in &all {
            self.quest_functions(q, steps, check);
            log.push(LogQuest {
                path: q.path.clone(),
                title: text_attr(q, "title").unwrap_or_else(|| q.tag.clone()),
                steps: steps
                    .iter()
                    .map(|s| (s.path.clone(), s.text.clone()))
                    .collect(),
            });
        }
        if !log.is_empty() {
            self.quest_log(&log);
        }
    }

    fn quest_functions(&mut self, q: &'a Instance, steps: &[Step], check: &ResourceId) {
        let qp = names::fn_path(&q.path);
        let title = text_attr(q, "title").unwrap_or_else(|| q.tag.clone());
        let started = self.names.progress(&q.path, "started");
        let done = self.names.progress(&q.path, "done");
        let names = self.names.clone();
        let log = names.id("quests/log");

        // check
        let mut f = Function::new();
        f.comment(&format!(
            "Quest \"{title}\" ({}): complete the active step if its `done` holds; the quest once all are.",
            self.loc(q.span)
        ));
        f.comment("Called after every assignment to state a step reads. Steps are done in order: only the active one is checked.");
        f.cmd(cmd::when(
            &cmd::not_matches(&started.name, &started.obj, "1"),
            &cmd::return_value(1),
        ));
        f.cmd(cmd::when(
            &cmd::matches(&done.name, &done.obj, "1"),
            &cmd::return_value(1),
        ));
        for (i, s) in steps.iter().enumerate() {
            let complete = names.id(&format!("{}.complete", names::fn_path(&s.path)));
            let Some(c) = &s.cond else {
                continue;
            };
            let active = active_conds(&names, steps, i);
            f.comment(&format!("step \"{}\"", s.text));
            let mut em = Emitter::new(&names);
            match c.as_const() {
                Some(0) => continue,
                Some(_) => f.cmd(cmd::when(&active, &cmd::call(&complete.to_string()))),
                None => {
                    // The condition is computed only while the step is active: a condition
                    // that needs commands of its own (an item count) goes in `<step>.try`.
                    let mut g = Function::new();
                    let cond = em.cond(&mut g, c);
                    if g.is_empty() {
                        f.cmd(cmd::when(
                            &format!("{active} {cond}"),
                            &cmd::call(&complete.to_string()),
                        ))
                    } else {
                        let try_id = names.id(&format!("{}.try", names::fn_path(&s.path)));
                        let mut t = Function::new();
                        t.comment(&format!(
                            "Quest \"{title}\": the active step \"{}\": does its `done` hold?",
                            s.text
                        ));
                        t.extend(&g);
                        t.cmd(cmd::when(&cond, &cmd::call(&complete.to_string())));
                        t.cmd(cmd::return_value(1));
                        self.emit_fn(try_id.clone(), t);
                        f.cmd(cmd::when(&active, &cmd::call(&try_id.to_string())))
                    }
                }
            };
        }
        if let Some(last) = steps.last() {
            let h = names.progress(&last.path, "done");
            let qc = names.id(&format!("{qp}.complete"));
            f.comment("The last step is done: so is the quest.");
            f.cmd(cmd::when(
                &cmd::matches(&h.name, &h.obj, "1"),
                &cmd::call(&qc.to_string()),
            ));
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(check.clone(), f);

        // step complete
        for (i, s) in steps.iter().enumerate() {
            let sd = names.progress(&s.path, "done");
            let mut f = Function::new();
            f.comment(&format!(
                "Quest \"{title}\": the step \"{}\" is done (from its check or `advance()`).",
                s.text
            ));
            f.cmd(cmd::when(
                &cmd::matches(&sd.name, &sd.obj, "1"),
                &cmd::return_value(1),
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
            if let Some(next) = steps.get(i + 1) {
                f.cmd(cmd::tellraw(
                    cmd::ALL_PLAYERS,
                    &cmd::text_component(&[
                        TextPart::colored(&format!("[{title}] "), "gold"),
                        TextPart::colored("Next: ", "yellow"),
                        TextPart::plain(&next.text),
                    ]),
                ));
            }
            self.done_handlers(&names, &mut f, &s.path);
            self.watchers_of(&mut f, &sd);
            f.comment("The next step may already hold; the quest may be done.");
            f.cmd(cmd::call(&check.to_string()));
            f.cmd(cmd::call(&log.to_string()));
            f.cmd(cmd::return_value(1));
            let id = names.id(&format!("{}.complete", names::fn_path(&s.path)));
            self.emit_fn(id, f);
        }

        // advance
        let mut f = Function::new();
        f.comment(&format!(
            "Quest \"{title}\": `advance()` completes the active step (nothing if it isn't running)."
        ));
        f.cmd(cmd::when(
            &cmd::not_matches(&started.name, &started.obj, "1"),
            &cmd::return_value(0),
        ));
        f.cmd(cmd::when(
            &cmd::matches(&done.name, &done.obj, "1"),
            &cmd::return_value(0),
        ));
        for (i, s) in steps.iter().enumerate() {
            let complete = names.id(&format!("{}.complete", names::fn_path(&s.path)));
            f.cmd(cmd::when(
                &active_conds(&names, steps, i),
                &cmd::return_run(&cmd::call(&complete.to_string())),
            ));
        }
        f.cmd(cmd::return_value(0));
        self.emit_fn(names.id(&format!("{qp}.advance")), f);

        // quest complete
        let mut f = Function::new();
        f.comment(&format!(
            "Quest \"{title}\" is complete (its last step, or `complete()`; steps not done stay so)."
        ));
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
        f.cmd(cmd::call(&log.to_string()));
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
                TextPart::colored(&format!("  (/trigger {QUESTS_TRIGGER})"), "gray"),
            ]),
        ));
        if let Some(first) = steps.first() {
            f.cmd(cmd::tellraw(
                cmd::ALL_PLAYERS,
                &cmd::text_component(&[
                    TextPart::colored(&format!("[{title}] "), "gold"),
                    TextPart::colored("Next: ", "yellow"),
                    TextPart::plain(&first.text),
                ]),
            ));
        }
        self.watchers_of(&mut f, &started);
        f.cmd(cmd::call(&check.to_string()));
        f.cmd(cmd::call(&log.to_string()));
        f.cmd(cmd::return_value(1));
        self.emit_fn(names.id(&format!("{qp}.start")), f);
    }

    /// The quest log: the sidebar (`quests/log`, redrawn after every change and on load) and
    /// `/trigger quests` (`quests/show`, as the player who ran it).
    fn quest_log(&mut self, quests: &[LogQuest]) {
        let names = self.names.clone();
        let obj = log_objective(&names.ns);
        let log = names.id("quests/log");
        let show = names.id("quests/show");

        self.load
            .comment("The quest log (docs/SCRIPT.md, \"Quests\"): a sidebar everyone sees, and /trigger quests.");
        self.load.cmd(cmd::objective_add_named(
            &obj,
            "dummy",
            &cmd::text_component(&[TextPart::colored("Quests", "gold")]),
        ));
        self.load.cmd(cmd::numberformat_blank(&obj));
        self.load.cmd(cmd::sidebar(&obj));
        self.load.cmd(cmd::objective_add_named(
            QUESTS_TRIGGER,
            "trigger",
            &cmd::text_component(&[TextPart::plain("Quests")]),
        ));
        self.tick
            .comment("`/trigger quests`: every player may run it; it shows them their quests.");
        self.tick
            .cmd(cmd::trigger_enable(cmd::ALL_PLAYERS, QUESTS_TRIGGER));
        self.tick.cmd(format!(
            "execute as {} run {}",
            cmd::players_with_score(QUESTS_TRIGGER, "1.."),
            cmd::call(&show.to_string())
        ));

        // The sidebar: two lines per running quest, its title and its active step, in source
        // order (a higher score is higher up; the numbers are hidden).
        let mut f = Function::new();
        f.comment("Redraws the sidebar: each running quest's title and active step.");
        f.cmd(cmd::reset_objective(&obj));
        let n = quests.len() as i32;
        for (i, q) in quests.iter().enumerate() {
            let started = names.progress(&q.path, "started");
            let done = names.progress(&q.path, "done");
            let line = names.id(&format!("{}.log", names::fn_path(&q.path)));
            f.cmd(format!(
                "execute {} {} run {}",
                cmd::matches(&started.name, &started.obj, "1"),
                cmd::not_matches(&done.name, &done.obj, "1"),
                cmd::call(&line.to_string())
            ));
            let title_h = q.path.to_string();
            let step_h = format!("{}/step", q.path);
            let score = 2 * (n - i as i32);
            let mut g = Function::new();
            g.comment(&format!(
                "The sidebar lines of the running quest \"{}\".",
                q.title
            ));
            g.cmd(cmd::score_set(&title_h, &obj, score + 1));
            g.cmd(cmd::display_name(
                &title_h,
                &obj,
                &cmd::text_component(&[TextPart::colored(&q.title, "gold")]),
            ));
            let steps: Vec<Step> = q
                .steps
                .iter()
                .map(|(p, t)| Step {
                    path: p.clone(),
                    text: t.clone(),
                    cond: None,
                })
                .collect();
            for (j, s) in steps.iter().enumerate() {
                g.cmd(cmd::when(
                    &active_conds(&names, &steps, j),
                    &cmd::score_set(&step_h, &obj, score),
                ));
                g.cmd(cmd::when(
                    &active_conds(&names, &steps, j),
                    &cmd::display_name(
                        &step_h,
                        &obj,
                        &cmd::text_component(&[TextPart::plain(&format!(" - {}", s.text))]),
                    ),
                ));
            }
            g.cmd(cmd::return_value(1));
            self.emit_fn(line, g);
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(log, f);

        // `/trigger quests`: every quest started so far, its steps done and the active one.
        let mut f = Function::new();
        f.comment("As a player who ran /trigger quests: their quests in chat.");
        f.cmd(cmd::score_set(cmd::SELF, QUESTS_TRIGGER, 0));
        f.cmd(cmd::tellraw(
            cmd::SELF,
            &cmd::text_component(&[TextPart::colored("== Quests ==", "gold")]),
        ));
        let none: Vec<String> = quests
            .iter()
            .map(|q| {
                let s = names.progress(&q.path, "started");
                cmd::not_matches(&s.name, &s.obj, "1")
            })
            .collect();
        f.cmd(cmd::when(
            &none.join(" "),
            &cmd::tellraw(
                cmd::SELF,
                &cmd::text_component(&[TextPart::colored("No quests yet.", "gray")]),
            ),
        ));
        for q in quests {
            let started = names.progress(&q.path, "started");
            let done = names.progress(&q.path, "done");
            let is_started = cmd::matches(&started.name, &started.obj, "1");
            f.cmd(cmd::when(
                &format!("{is_started} {}", cmd::matches(&done.name, &done.obj, "1")),
                &cmd::tellraw(
                    cmd::SELF,
                    &cmd::text_component(&[
                        TextPart::colored(&q.title, "green"),
                        TextPart::colored(" (complete)", "gray"),
                    ]),
                ),
            ));
            f.cmd(cmd::when(
                &format!(
                    "{is_started} {}",
                    cmd::not_matches(&done.name, &done.obj, "1")
                ),
                &cmd::tellraw(
                    cmd::SELF,
                    &cmd::text_component(&[TextPart::colored(&q.title, "gold")]),
                ),
            ));
            let steps: Vec<Step> = q
                .steps
                .iter()
                .map(|(p, t)| Step {
                    path: p.clone(),
                    text: t.clone(),
                    cond: None,
                })
                .collect();
            for (j, s) in steps.iter().enumerate() {
                let sd = names.progress(&s.path, "done");
                f.cmd(cmd::when(
                    &format!("{is_started} {}", cmd::matches(&sd.name, &sd.obj, "1")),
                    &cmd::tellraw(
                        cmd::SELF,
                        &cmd::text_component(&[TextPart::colored(
                            &format!("  [x] {}", s.text),
                            "gray",
                        )]),
                    ),
                ));
                f.cmd(cmd::when(
                    &format!(
                        "{is_started} {} {}",
                        cmd::not_matches(&done.name, &done.obj, "1"),
                        active_conds(&names, &steps, j)
                    ),
                    &cmd::tellraw(
                        cmd::SELF,
                        &cmd::text_component(&[TextPart::plain(&format!("  [ ] {}", s.text))]),
                    ),
                ));
            }
        }
        f.cmd(cmd::return_value(1));
        self.emit_fn(show, f);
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
                self.give_shared(f, &stack, count, one);
            }
        }
    }

    /// Gives `count` of `stack`: to every online player, or with `one` to the player running
    /// this (one random player when it runs as the server).
    pub fn give_shared(
        &self,
        f: &mut Function,
        stack: &crate::world::ItemStack,
        count: u32,
        one: bool,
    ) {
        if one {
            let is_player = format!("if entity {}", cmd::SELF_PLAYER);
            let no_player = format!("unless entity {}", cmd::SELF_PLAYER);
            f.cmd(cmd::when(&is_player, &cmd::give(cmd::SELF, stack, count)));
            f.cmd(cmd::when(
                &no_player,
                &cmd::give(cmd::RANDOM_PLAYER, stack, count),
            ));
        } else {
            f.cmd(cmd::give(cmd::ALL_PLAYERS, stack, count));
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

    /// Quest progress initialised on load, then every check once (constant-true steps), then
    /// the sidebar drawn.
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
        f.cmd(cmd::call(&self.names.id("quests/log").to_string()));
        self.load.extend(&f);
    }
}
