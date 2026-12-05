//! `choose { "Option" => stmt, "Other" if cond => { ... }, }` (LANGUAGE.md §10, §11; the
//! decision "A question inside a function that locks", docs/proposals/script-ir.md).
//!
//! - **Shown** to the player the call runs as: clickable chat lines (the default), or with
//!   `rmlc build --choices dialog` a dialog screen with a "Later" button (also Escape) that puts
//!   the options in chat instead. An option whose `if` doesn't hold for that player isn't shown.
//!   Without a player, or with no option shown, nothing is chosen and the call goes on.
//! - **Who was shown it** is a record: a marker at the frames' spot (tag `<ns>.asked`) with the
//!   question's frame id and the player's id ([`Compiler::question_runtime`]). Showing a question
//!   to a player drops their records of other questions *outside a lock*: a newer question takes
//!   their place; inside a lock (the frame, or one waiting for it, belongs to an `exclusive` or
//!   `queued` function: tag `<ns>.lock`) it doesn't.
//! - **Calling a locking function while it waits for an answer** shows the question again to the
//!   caller (`<fn>.again`, from the frame runtime), the same player at most once in
//!   [`crate::reference::AGAIN`] ticks.
//! - **Answers** come back through `/trigger <ns>.choice set <n*100+i>` (`n` numbers the `choose`
//!   statements of the map, `i` the option, 0 "Later"). Every tick the waiting call looks at the
//!   players with a record and an answer, in player order (two answers between the same two ticks
//!   can't be told apart by a datapack): the first whose option holds for them counts. From then
//!   on the call runs as whoever answered, and the answer is shown to everyone like a line they
//!   spoke.
//! - When nobody who was shown it is in the game, nothing is chosen.

use super::{Arg, End, Fb, Num, Op, Part, Wake};
use crate::script::{Compiler, Unsup};
use crate::syntax::ast::{ChooseOption, Stmt};
use crate::version::commands::{self as cmd, TextPart};

/// The most options with an `if` a dialog `choose` can have (one dialog per combination).
pub const MAX_CONDITIONAL: usize = 4;

/// Answers per `choose`: option numbers stay below this.
const PER_CHOOSE: i32 = 100;

/// The trigger objective choices come back through.
pub fn choice_objective(ns: &str) -> String {
    format!("{ns}.choice")
}

struct Opt<'s> {
    text: String,
    rich: Option<Vec<crate::syntax::rich::Rich>>,
    o: &'s ChooseOption,
}

fn lit(s: String) -> Vec<Part> {
    vec![Part::Lit(s)]
}

impl<'a> Compiler<'a> {
    /// `choose { ... }`.
    pub(super) fn choose(
        &mut self,
        b: &mut Fb,
        s: &Stmt,
        opts: &[ChooseOption],
        reached: &mut Vec<bool>,
    ) -> Result<(), Unsup> {
        if !b.f.waits {
            return Err(Unsup::new(s.span, "`choose` here"));
        }
        let mut options = Vec::new();
        for o in opts {
            let rich = match &o.styled {
                None => None,
                Some(el) => {
                    let pieces = self.text_nodes(b, &el.children)?;
                    match super::Piece::rich(&pieces) {
                        Some(r) => Some(r),
                        None => {
                            return Err(Unsup::new(
                                el.span,
                                "an option text that changes at runtime",
                            ));
                        }
                    }
                }
            };
            let plain = match &rich {
                Some(r) => Some(crate::syntax::rich::plain(r)),
                None => o.text.as_plain(),
            };
            let Some(text) = plain else {
                return Err(Unsup::new(o.text.span, "an option text with `{...}` in it"));
            };
            options.push(Opt { text, rich, o });
        }
        if options.len() >= PER_CHOOSE as usize {
            return Err(Unsup::new(s.span, "a `choose` with this many options"));
        }
        self.chooses += 1;
        let n = self.chooses;
        let value = |i: usize| n * PER_CHOOSE + i as i32;
        let ns = self.names.ns.clone();
        let choice = choice_objective(&ns);
        let var = self.names.var_obj.clone();
        let fid = match b.fid {
            Some(r) => r,
            None => {
                let h = self.names.var(&b.f.path, "#fid");
                let r = b.fixed_reg(h, Num::Int, true);
                b.fid = Some(r);
                r
            }
        };
        let after = b.new_block();
        let frames = cmd::markers_at(self.frame_at, &[&self.names.frame_tag("frame")]);
        let fid_obj = self.names.frame_obj("fid");
        let this_frame = |what: &str| {
            vec![
                Part::Lit(format!(
                    "execute {} as {frames} if score @s {fid_obj} = ",
                    cmd::IN_OVERWORLD
                )),
                Part::Score(Arg::Reg(fid)),
                Part::Lit(format!(" run {what}")),
            ]
        };
        let qf = |n: &str| -> Vec<Part> {
            vec![
                Part::Lit(format!("scoreboard players operation #sys.{n} {var} = ")),
                Part::Score(Arg::Reg(fid)),
            ]
        };

        // The question: to the player the call runs as (without one, nothing is chosen).
        let show = b.new_block();
        let isp = b.emit(Num::Bool, |r| {
            Op::Test(
                r,
                cmd::self_is_player(),
                super::Seen::Not(crate::check::fields::Unseen::PlayerThere),
            )
        });
        let ask = b.new_block();
        b.end_to(End::Branch(isp, ask, after), ask);
        b.op(Op::Each(String::new(), show));
        let here = b.cur;
        // The options shown to `@s`: a sub-routine, also run when the question is shown again.
        b.cur = show;
        let mut conds = Vec::new();
        for o in &options {
            conds.push(match &o.o.cond {
                None => Arg::Const(1),
                Some(c) => self.cond(b, c)?,
            });
        }
        let any = conds.iter().fold(Arg::Const(0), |acc, c| b.or(acc, *c));
        let dialog = self.choices == crate::compile::Choices::Dialog
            && conds.iter().filter(|c| c.reg().is_some()).count() <= MAX_CONDITIONAL;
        let when = |c: Arg, line: String| -> Vec<Part> {
            match c {
                Arg::Const(0) => Vec::new(),
                Arg::Const(_) => lit(line),
                c => vec![
                    Part::Lit("execute if score ".into()),
                    Part::Score(c),
                    Part::Lit(format!(" matches 1 run {line}")),
                ],
            }
        };
        let mut lines = Vec::new();
        lines.push(qf("qf"));
        lines.push(lit(format!("scoreboard players set #sys.qok {var} 0")));
        lines.push(when(
            any,
            format!("scoreboard players set #sys.qok {var} 1"),
        ));
        let chat = self.chat_lines(&options, &conds, &choice, &value);
        if dialog {
            lines.extend(self.dialog_lines(b, &options, &conds, &choice, &value));
        } else {
            lines.extend(chat.clone());
        }
        // Who was shown it: a record, and their trigger enabled.
        lines.push(lit(format!("scoreboard players set #sys.ql {var} 0")));
        let lock_tag = self.names.frame_tag("lock");
        lines.push(this_frame(&format!(
            "execute if entity @s[tag={lock_tag}] run scoreboard players set #sys.ql {var} 1"
        )));
        lines.push(when(
            any,
            cmd::call(&self.names.id("sys/q/ask").to_string()),
        ));
        lines.retain(|l| !l.is_empty());
        b.op(Op::Run(lines, false));
        b.end(End::Leave);

        // Shown to them: wait for an answer.
        b.cur = here;
        let ok = b.emit(Num::Bool, |r| Op::Load(r, self.names.sys("qok")));
        let wait = b.new_block();
        b.end_to(End::Branch(ok, wait, after), wait);
        let ask_tag = self.names.frame_tag("ask");
        b.op(Op::Run(
            vec![this_frame(&cmd::tag_add("@s", &ask_tag))],
            false,
        ));
        let poll = b.new_block();
        b.end_to(End::Wait(Wake::Ticks(Arg::Const(1)), poll), poll);
        self.question_shows.push((b.f.path.clone(), poll, show));

        // Every tick: is anybody who was shown it still there; did one of them answer?
        b.op(Op::Comment(format!(
            "waits for an answer to `choose` {n} (checked every tick)."
        )));
        let pick = b.new_block();
        let records = self.records_sel();
        b.op(Op::Run(
            vec![
                qf("qf"),
                lit(format!("scoreboard players set #sys.qa {var} 0")),
                lit(format!("scoreboard players set #sys.qn {var} 0")),
                lit(format!(
                    "execute {} as {records} if score @s {} = #sys.qf {var} run function {}",
                    cmd::IN_OVERWORLD,
                    self.names.frame_obj("fid"),
                    self.names.id("sys/q/online")
                )),
            ],
            false,
        ));
        b.op(Op::Each(
            format!("as @a if score @s {choice} matches 1.."),
            pick,
        ));
        let a = b.emit(Num::Int, |r| Op::Load(r, self.names.sys("qa")));
        let mut picked = Vec::new();
        for (i, o) in options.iter().enumerate() {
            let is = b.cmp(super::Cmp::Eq, a, Arg::Const(i as i32 + 1));
            let (yes, no) = (b.new_block(), b.new_block());
            b.end_to(End::Branch(is, yes, no), yes);
            picked.push((yes, o));
            b.cur = no;
        }
        // No answer: wait on while anybody who was shown it is there.
        let qn = b.emit(Num::Int, |r| Op::Load(r, self.names.sys("qn")));
        let (still, gone) = (b.new_block(), b.new_block());
        let left = b.cmp(super::Cmp::Gt, qn, Arg::Const(0));
        b.end_to(End::Branch(left, still, gone), still);
        b.end(End::Wait(Wake::Retry, poll));
        b.cur = gone;
        b.op(Op::Comment(
            "Nobody who was shown it is in the game: nothing is chosen.".into(),
        ));
        b.op(Op::Run(self.question_end(&this_frame, &qf), false));
        b.jump_to(after);
        // An answer: the call goes on as whoever answered.
        let as_them = format!(
            "as @a if score @s {} = #sys.qpid {var} at @s",
            self.names.frame_obj("pid")
        );
        for (blk, o) in picked {
            b.cur = blk;
            b.op(Op::Comment(format!(
                "the option \"{}\" was chosen.",
                o.text
            )));
            let mut lines = self.question_end(&this_frame, &qf);
            lines.push(this_frame(&format!(
                "scoreboard players operation @s {} = #sys.qpid {var}",
                self.names.frame_obj("pid")
            )));
            if dialog {
                lines.push(lit(format!(
                    "execute {as_them} run {}",
                    cmd::dialog_clear(cmd::SELF)
                )));
            }
            lines.push(lit(format!(
                "execute {as_them} run tellraw @a {}",
                cmd::said_by_self(&o.text)
            )));
            b.op(Op::Run(lines, false));
            let body = b.new_block();
            b.end_to(End::JumpAs(as_them.clone(), body), body);
            self.stmts(b, &o.o.body.stmts, reached);
            b.jump_to(after);
        }

        // As each player with an answer: is it one to this question, whose option holds for them?
        b.cur = pick;
        let done = b.emit(Num::Int, |r| Op::Load(r, self.names.sys("qa")));
        let (look, leave) = (b.new_block(), b.new_block());
        let done = b.cmp(super::Cmp::Ne, done, Arg::Const(0));
        b.end_to(End::Branch(done, leave, look), look);
        b.op(Op::Run(
            vec![
                lit(format!(
                    "scoreboard players operation #sys.qp {var} = @s {}",
                    self.names.frame_obj("pid")
                )),
                lit(format!("scoreboard players set #sys.qh {var} 0")),
                lit(format!(
                    "execute {} as {records} if score @s {} = #sys.qf {var} if score @s {} = #sys.qp {var} run scoreboard players set #sys.qh {var} 1",
                    cmd::IN_OVERWORLD,
                    self.names.frame_obj("fid"),
                    self.names.frame_obj("pid")
                )),
            ],
            false,
        ));
        let shown = b.emit(Num::Bool, |r| Op::Load(r, self.names.sys("qh")));
        let opts_b = b.new_block();
        b.end_to(End::Branch(shown, opts_b, leave), opts_b);
        for (i, o) in options.iter().enumerate() {
            let sel = b.emit(Num::Bool, |r| {
                Op::Test(
                    r,
                    format!("if score @s {choice} matches {}", value(i + 1)),
                    super::Seen::Not(crate::check::fields::Unseen::PlayerThere),
                )
            });
            let (yes, no) = (b.new_block(), b.new_block());
            b.end_to(End::Branch(sel, yes, no), yes);
            let holds = match &o.o.cond {
                None => Arg::Const(1),
                Some(c) => self.cond(b, c)?,
            };
            let take = b.new_block();
            b.end_to(End::Branch(holds, take, no), take);
            b.op(Op::Run(
                vec![
                    lit(format!("scoreboard players set #sys.qa {var} {}", i + 1)),
                    lit(format!(
                        "scoreboard players operation #sys.qpid {var} = #sys.qp {var}"
                    )),
                    lit(format!("scoreboard players set @s {choice} 0")),
                ],
                false,
            ));
            b.jump_to(leave);
            b.cur = no;
        }
        // "Later" from a dialog: the options in chat. Anything else of this question (an option
        // that no longer holds): asked again.
        let mut rest = Vec::new();
        if dialog {
            for l in &chat {
                let mut l2 = vec![Part::Lit(format!(
                    "execute if score @s {choice} matches {} run ",
                    value(0)
                ))];
                l2.extend(l.iter().cloned());
                rest.push(l2);
            }
        }
        rest.push(lit(format!(
            "execute if score @s {choice} matches {}..{} run scoreboard players set @s {choice} 0",
            value(0),
            value(PER_CHOOSE as usize - 1)
        )));
        rest.push(lit(cmd::trigger_enable(cmd::SELF, &choice)));
        b.op(Op::Run(rest, false));
        b.jump_to(leave);
        b.end(End::Leave);

        b.cur = after;
        Ok(())
    }

    /// The question is over: the frame stops asking, and its records go.
    fn question_end(
        &self,
        this_frame: &dyn Fn(&str) -> Vec<Part>,
        qf: &dyn Fn(&str) -> Vec<Part>,
    ) -> Vec<Vec<Part>> {
        let var = &self.names.var_obj;
        vec![
            this_frame(&cmd::tag_remove("@s", &self.names.frame_tag("ask"))),
            qf("qf"),
            lit(format!(
                "execute {} as {} if score @s {} = #sys.qf {var} run function {}",
                cmd::IN_OVERWORLD,
                self.records_sel(),
                self.names.frame_obj("fid"),
                self.names.id("sys/q/drop")
            )),
        ]
    }

    /// The question's records.
    fn records_sel(&self) -> String {
        cmd::markers_at(self.frame_at, &[&self.names.frame_tag("asked")])
    }

    /// The options as clickable chat lines for `@s` (each under its condition).
    fn chat_lines(
        &self,
        options: &[Opt<'_>],
        conds: &[Arg],
        choice: &str,
        value: &dyn Fn(usize) -> i32,
    ) -> Vec<Vec<Part>> {
        let any = conds.iter().any(|c| *c != Arg::Const(0));
        let mut out = Vec::new();
        let when = |c: Arg, line: String| -> Vec<Part> {
            match c {
                Arg::Const(0) => Vec::new(),
                Arg::Const(_) => lit(line),
                c => vec![
                    Part::Lit("execute if score ".into()),
                    Part::Score(c),
                    Part::Lit(format!(" matches 1 run {line}")),
                ],
            }
        };
        if any {
            // "Choose:" only when some option is shown.
            let all = conds.iter().all(|c| matches!(c, Arg::Const(x) if *x != 0));
            let header = cmd::tellraw(
                cmd::SELF,
                &cmd::text_component(&[TextPart::colored("Choose:", "gray")]),
            );
            if all {
                out.push(lit(header));
            } else {
                out.push(lit(format!(
                    "execute if score #sys.qok {} matches 1 run {header}",
                    self.names.var_obj
                )));
            }
        }
        for (i, o) in options.iter().enumerate() {
            let run = cmd::trigger_set_typed(choice, value(i + 1));
            let link = match &o.rich {
                None => cmd::link_component(&format!("  [{}]", o.text), "aqua", &run),
                Some(r) => cmd::rich_link_component(r, "aqua", &run),
            };
            out.push(when(conds[i], cmd::tellraw(cmd::SELF, &link)));
        }
        out.retain(|l| !l.is_empty());
        out
    }

    /// The dialog: one per combination of the conditional options that hold.
    fn dialog_lines(
        &self,
        b: &Fb,
        options: &[Opt<'_>],
        conds: &[Arg],
        choice: &str,
        value: &dyn Fn(usize) -> i32,
    ) -> Vec<Vec<Part>> {
        let (title, body) = match &b.last_line {
            Some((who, line)) => (who.clone(), line.clone()),
            None => ("Choose".to_string(), None),
        };
        let title = cmd::text_component(&[TextPart::plain(&title)]);
        let body = body.map(|x| cmd::text_component(&[TextPart::plain(&x)]));
        let exit = cmd::DialogButton {
            label: cmd::text_component(&[TextPart::plain("Later")]),
            command: cmd::trigger_set(choice, value(0)),
        };
        let bits: Vec<(usize, Arg)> = conds
            .iter()
            .enumerate()
            .filter(|(_, c)| c.reg().is_some())
            .map(|(i, c)| (i, *c))
            .collect();
        let mut out = Vec::new();
        for mask in 0..(1usize << bits.len()) {
            let shown = |i: usize| match bits.iter().position(|(j, _)| *j == i) {
                None => conds[i] != Arg::Const(0),
                Some(k) => mask & (1 << k) != 0,
            };
            let buttons: Vec<cmd::DialogButton> = options
                .iter()
                .enumerate()
                .filter(|(i, _)| shown(*i))
                .map(|(i, o)| cmd::DialogButton {
                    label: match &o.rich {
                        Some(r) => cmd::rich_component(r),
                        None => cmd::text_component(&[TextPart::plain(&o.text)]),
                    },
                    command: cmd::trigger_set(choice, value(i + 1)),
                })
                .collect();
            if buttons.is_empty() {
                continue;
            }
            let show = cmd::dialog_show(cmd::SELF, &title, body.as_deref(), &buttons, Some(&exit));
            let mut line = Vec::new();
            if !bits.is_empty() {
                line.push(Part::Lit("execute".into()));
                for (k, (_, c)) in bits.iter().enumerate() {
                    let on = if mask & (1 << k) != 0 { "1" } else { "0" };
                    line.push(Part::Lit(" if score ".into()));
                    line.push(Part::Score(*c));
                    line.push(Part::Lit(format!(" matches {on}")));
                }
                line.push(Part::Lit(" run ".into()));
            }
            line.push(Part::Lit(show));
            out.push(line);
        }
        out
    }

    /// The runtime of questions (once, when the map has a `choose`): who was shown which.
    pub fn question_runtime(&mut self) {
        if self.chooses == 0 {
            return;
        }
        let ns = self.names.ns.clone();
        let choice = choice_objective(&ns);
        let var = self.names.var_obj.clone();
        let fid = self.names.frame_obj("fid");
        let pid = self.names.frame_obj("pid");
        let wake = self.names.frame_obj("wake");
        let asked = self.names.frame_tag("asked");
        let free = self.names.frame_tag("free");
        let records = self.records_sel();
        self.load_first.comment(
            "`choose` (docs/SCRIPT.md, \"Choices\"): answers come back through a trigger.",
        );
        self.load_first.cmd(cmd::objective_add_named(
            &choice,
            "trigger",
            &cmd::text_component(&[TextPart::plain("Choice")]),
        ));
        let mut fns: Vec<(&str, Vec<String>, &str)> = Vec::new();
        fns.push((
            "sys/q/ask",
            vec![
                format!(
                    "execute unless score @s {pid} matches 1.. run function {}",
                    self.names.id("sys/frame/pid")
                ),
                format!("scoreboard players operation #sys.qp {var} = @s {pid}"),
                format!(
                    "execute {} as {records} if score @s {pid} = #sys.qp {var} unless score @s {fid} = #sys.qf {var} if entity @s[tag={free}] run function {}",
                    cmd::IN_OVERWORLD,
                    self.names.id("sys/q/drop")
                ),
                format!(
                    "execute {} as {records} if score @s {pid} = #sys.qp {var} if score @s {fid} = #sys.qf {var} run function {}",
                    cmd::IN_OVERWORLD,
                    self.names.id("sys/q/drop")
                ),
                cmd::summon_marker_run(self.frame_at, &self.names.id("sys/q/record").to_string()),
                cmd::trigger_enable(cmd::SELF, &choice),
                cmd::score_set(cmd::SELF, &choice, 0),
                cmd::return_value(1),
            ],
            "As a player shown a question (#sys.qf): their record of it; a question outside a lock they were shown before is given up.",
        ));
        fns.push((
            "sys/q/record",
            vec![
                cmd::tag_add("@s", &asked),
                format!("scoreboard players operation @s {fid} = #sys.qf {var}"),
                format!("scoreboard players operation @s {pid} = #sys.qp {var}"),
                cmd::store_result("@s", &wake, &cmd::gametime()),
                format!("execute if score #sys.ql {var} matches 0 run tag @s add {free}"),
                cmd::return_value(1),
            ],
            "As a new record: which question, which player, when.",
        ));
        fns.push((
            "sys/q/drop",
            vec![cmd::reset_all("@s"), cmd::kill_self(), cmd::return_value(1)],
            "As a record: gone.",
        ));
        fns.push((
            "sys/q/online",
            vec![
                format!("scoreboard players operation #sys.qp {var} = @s {pid}"),
                format!(
                    "execute as @a if score @s {pid} = #sys.qp {var} run function {}",
                    self.names.id("sys/q/here")
                ),
                cmd::return_value(1),
            ],
            "As a record of the question being looked at: is its player in the game?",
        ));
        fns.push((
            "sys/q/here",
            vec![
                format!("scoreboard players add #sys.qn {var} 1"),
                cmd::trigger_enable(cmd::SELF, &choice),
                cmd::return_value(1),
            ],
            "As a player who was shown the question: there; they may answer.",
        ));
        // Showing it again (a locking function called while it waits for an answer).
        fns.push((
            "sys/q/again",
            vec![
                format!(
                    "execute if entity @s[tag={}] run function {}",
                    self.names.frame_tag("ask"),
                    self.names.id("sys/frame/again")
                ),
                format!("scoreboard players operation #sys.qc {var} = @s {fid}"),
                format!(
                    "execute {} as {} if score @s {} = #sys.qc {var} run tag @s add {}",
                    cmd::IN_OVERWORLD,
                    cmd::markers_at(self.frame_at, &[&self.names.frame_tag("frame")]),
                    self.names.frame_obj("caller"),
                    self.names.frame_tag("qnext")
                ),
                format!(
                    "execute {} as {} run function {}",
                    cmd::IN_OVERWORLD,
                    cmd::markers_at(self.frame_at, &[&self.names.frame_tag("qnext")]),
                    self.names.id("sys/q/again1")
                ),
                cmd::return_value(1),
            ],
            "As a frame of a locking call (or one it waits for): its question again for the caller #sys.spid, and those of the calls it waits for.",
        ));
        fns.push((
            "sys/q/again1",
            vec![
                cmd::tag_remove("@s", &self.names.frame_tag("qnext")),
                format!("return run function {}", self.names.id("sys/q/again")),
            ],
            "As a frame a locking call waits for.",
        ));
        fns.push((
            "sys/q/fresh",
            vec![
                format!("scoreboard players set #sys.qok {var} 1"),
                cmd::store_result("#sys.qt", &var, &cmd::gametime()),
                format!("scoreboard players remove #sys.qt {var} {}", crate::reference::AGAIN),
                format!("scoreboard players operation #sys.qp {var} = @s {pid}"),
                format!(
                    "execute {} as {records} if score @s {pid} = #sys.qp {var} if score @s {fid} = #sys.qf {var} if score @s {wake} > #sys.qt {var} run scoreboard players set #sys.qok {var} 0",
                    cmd::IN_OVERWORLD
                ),
                cmd::return_value(1),
            ],
            "As the caller: not shown this question (#sys.qf) in the last second?",
        ));
        for (path, lines, comment) in fns {
            let mut f = crate::datapack::Function::new();
            f.comment(comment);
            for l in lines {
                f.cmd(l);
            }
            self.emit_fn(self.names.id(path), f);
        }
    }
}
