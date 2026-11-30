//! `choose { "Option" => stmt, "Other" if cond => { ... }, }` (LANGUAGE.md §10, §11): the
//! options go to the player who started the call (the chooser) only, and the call waits
//! until they pick one.
//!
//! - **How they are shown**: clickable chat lines (the default since the second play-test),
//!   or with `rmlc build --choices dialog` a dialog screen (`dialog show`, inline, so no
//!   registry content; research rpg-runtime.md §2). A dialog has one button per option and
//!   a "Later" footer button (also run by Escape) that closes the screen and puts the options
//!   in the chooser's chat instead, where they stay clickable. Options whose `if` doesn't hold aren't shown: a dialog is emitted per
//!   combination of conditional options (at most [`MAX_CONDITIONAL`] of them; with more, the
//!   options go to chat).
//! - **How a choice comes back**: every button and link runs `/trigger <ns>.choice set V`,
//!   which any player may run once it is enabled for them. `V` is `n * 100 + i`, `n` this
//!   `choose`'s number in the map and `i` the option (1-based; 0 is "Later"), so a click on
//!   an old link of another `choose` is ignored. The call checks the chooser's score every
//!   tick (like a `wait until`, on its frame); an option counts only if its `if` still holds.
//! - **Whose choice**: the chooser's `<ns>.chooser` score holds the id of the frame waiting
//!   for them; a newer `choose` for the same player takes them over.
//! - **When there is no choice to wait for** (decided here, see docs/SCRIPT.md "Choices"): if
//!   the call has no player (it runs as the server, or its player left), if the chooser
//!   leaves while it waits, if a newer `choose` takes the chooser over, or if no option is
//!   shown, `choose` picks nothing and the call goes on after it. There is no timeout: a
//!   chooser who is online can always still choose.

use super::frames;
use super::*;
use crate::syntax::ast::ChooseOption;

/// The most options with an `if` a dialog `choose` can have (one dialog per combination).
pub const MAX_CONDITIONAL: usize = 4;

/// Answers per `choose`: option numbers stay below this.
const PER_CHOOSE: i32 = 100;

/// The trigger objective choices come back through.
pub fn choice_objective(ns: &str) -> String {
    format!("{ns}.choice")
}

/// The objective holding, on a player, the frame waiting for their choice.
pub fn chooser_objective(ns: &str) -> String {
    format!("{ns}.chooser")
}

struct Opt<'a> {
    /// The label's plain text (for comments and the "> label" echo).
    text: String,
    /// A styled label (`<text>...</text> => ...`), known when compiled.
    rich: Option<Vec<crate::syntax::rich::Rich>>,
    cond: Option<Ir>,
    body: &'a Block,
}

impl<'g, 'a> Gen<'g, 'a> {
    /// `choose { ... }; REST`. `true`: the block was split (it always is, unless the
    /// statement is left out).
    pub(super) fn choose(
        &mut self,
        s: &'a Stmt,
        opts: &'a [ChooseOption],
        rest: &'a [Stmt],
        f: &mut Function,
        k: &Cont,
    ) -> bool {
        if !self.unit.is_async {
            self.skip(f, &Unsup::new(s.span, "`choose` here"));
            return false;
        }
        let mut options = Vec::new();
        for o in opts {
            let rich = match &o.styled {
                None => None,
                Some(el) => {
                    let pieces = match self.c.text_nodes(&lx!(self), &el.children) {
                        Ok(p) => p,
                        Err(u) => {
                            self.skip(f, &u);
                            return false;
                        }
                    };
                    match super::text::Piece::rich(&pieces) {
                        Some(r) => Some(r),
                        None => {
                            self.skip(
                                f,
                                &Unsup::new(el.span, "an option text that changes at runtime"),
                            );
                            return false;
                        }
                    }
                }
            };
            let plain = match &rich {
                Some(r) => Some(crate::syntax::rich::plain(r)),
                None => o.text.as_plain(),
            };
            let Some(text) = plain else {
                self.skip(
                    f,
                    &Unsup::new(o.text.span, "an option text with `{...}` in it"),
                );
                return false;
            };
            let cond = match &o.cond {
                None => None,
                Some(c) => match self.c.num(&lx!(self), c) {
                    Ok(ir) => match ir.as_const() {
                        Some(0) => continue,
                        Some(_) => None,
                        None => Some(ir),
                    },
                    Err(u) => {
                        self.skip(f, &u);
                        return false;
                    }
                },
            };
            options.push(Opt {
                text,
                rich,
                cond,
                body: &o.body,
            });
        }
        if options.len() >= PER_CHOOSE as usize {
            self.skip(f, &Unsup::new(s.span, "a `choose` with this many options"));
            return false;
        }
        let ns = self.names.ns.clone();
        let choice = choice_objective(&ns);
        let chooser = chooser_objective(&ns);
        if self.c.chooses == 0 {
            self.c.load.comment(
                "`choose` (docs/SCRIPT.md, \"Choices\"): answers come back through a trigger.",
            );
            self.c.load.cmd(cmd::objective_add_named(
                &choice,
                "trigger",
                &cmd::text_component(&[TextPart::plain("Choice")]),
            ));
            self.c.load.cmd(cmd::objective_add(&chooser));
        }
        self.c.chooses += 1;
        let n = self.c.chooses;
        let value = |i: usize| n * PER_CHOOSE + i as i32;
        let fid = self.names.sys("fid");
        self.fr.sleeps = true;
        self.fr.polls = true;
        self.fr.chooses = true;

        let kr = self.rest_cont(rest, k, "after the `choose`");
        let after = self.target(&kr);
        let go_after = cmd::return_run(&cmd::call(&after.to_string()));
        let no_player = format!("unless entity {}", cmd::SELF_PLAYER);
        let dialog = self.c.choices == crate::compile::Choices::Dialog
            && options.iter().filter(|o| o.cond.is_some()).count() <= MAX_CONDITIONAL;

        // Each option's body, entered once it is chosen.
        let mut entries = Vec::new();
        for o in &options {
            let id = self.new_block("option");
            let mut fo = Function::new();
            fo.comment(&format!(
                "{}: the option \"{}\" was chosen.",
                self.unit.what, o.text
            ));
            fo.cmd(cmd::score_reset(cmd::SELF, &chooser));
            if dialog {
                fo.cmd(cmd::dialog_clear(cmd::SELF));
            }
            fo.cmd(cmd::tellraw(
                cmd::SELF,
                &cmd::text_component(&[TextPart::colored(&format!("> {}", o.text), "gray")]),
            ));
            self.block(&o.body.stmts, &mut fo, &kr);
            self.blocks.push((id.clone(), fo));
            entries.push(id);
        }

        // The options in chat (the `chat` mode, and a dialog closed with "Later").
        let chat_id = self.new_block("choices");
        let mut fc = Function::new();
        fc.comment(&format!(
            "{}: the options of a `choose` as clickable chat lines, for the chooser.",
            self.unit.what
        ));
        fc.cmd(cmd::tellraw(
            cmd::SELF,
            &cmd::text_component(&[TextPart::colored("Choose:", "gray")]),
        ));
        for (i, o) in options.iter().enumerate() {
            let run = cmd::trigger_set_typed(&choice, value(i + 1));
            let link = match &o.rich {
                None => cmd::link_component(&format!("  [{}]", o.text), "aqua", &run),
                Some(r) => cmd::rich_link_component(r, "aqua", &run),
            };
            let line = cmd::tellraw(cmd::SELF, &link);
            match &o.cond {
                None => fc.cmd(line),
                Some(c) => {
                    let mut em = self.emitter(c.has_call());
                    let cs = em.cond(&mut fc, c);
                    fc.cmd(cmd::when(&cs, &line))
                }
            };
        }
        fc.cmd(cmd::return_value(1));
        self.blocks.push((chat_id.clone(), fc));

        // Show: the piece the `choose` is in.
        f.comment("No chooser (the server, or a player who left): nothing is chosen.");
        f.cmd(cmd::when(&no_player, &go_after));
        f.cmd(cmd::trigger_enable(cmd::SELF, &choice));
        f.cmd(cmd::score_set(cmd::SELF, &choice, 0));
        f.cmd(cmd::score_op(cmd::SELF, &chooser, "=", &fid.name, &fid.obj));
        if options.iter().all(|o| o.cond.is_some()) {
            // Nothing to choose from: go on. (A temporary above the ones expressions use, so
            // computing a condition keeps it.)
            let t = self.names.temp(None, 89);
            f.cmd(cmd::score_set(&t.name, &t.obj, 0));
            for o in &options {
                if let Some(c) = &o.cond {
                    let mut em = self.emitter(c.has_call());
                    let cs = em.cond(f, c);
                    f.cmd(cmd::when(&cs, &cmd::score_set(&t.name, &t.obj, 1)));
                }
            }
            f.comment("No option is shown: nothing is chosen.");
            f.cmd(cmd::when(&cmd::matches(&t.name, &t.obj, "0"), &go_after));
        }
        if dialog {
            self.show_dialog(f, &options, &choice, &value);
        } else {
            f.cmd(cmd::call(&chat_id.to_string()));
        }

        // Wait: checked every tick.
        let pid = self.new_block("choice");
        let pc = self.new_pc(&pid);
        self.yield_(f, frames::SLEEP, Some(pc), Some(1));
        let mut fp = Function::new();
        fp.comment(&format!(
            "{}: waits for the chooser's answer (checked every tick).",
            self.unit.what
        ));
        fp.comment("The chooser left, or a newer `choose` took them over: nothing is chosen.");
        fp.cmd(cmd::when(&no_player, &go_after));
        fp.cmd(format!(
            "execute unless score @s {chooser} = {} {} run {go_after}",
            fid.name, fid.obj
        ));
        for (i, o) in options.iter().enumerate() {
            let picked = cmd::matches(cmd::SELF, &choice, &value(i + 1).to_string());
            let cs = match &o.cond {
                None => picked,
                Some(c) => {
                    let mut em = self.emitter(c.has_call());
                    let cs = em.cond(&mut fp, c);
                    format!("{picked} {cs}")
                }
            };
            fp.cmd(cmd::when(
                &cs,
                &cmd::return_run(&cmd::call(&entries[i].to_string())),
            ));
        }
        if dialog {
            fp.comment("\"Later\" (or Escape): the options go to chat.");
            fp.cmd(cmd::when(
                &cmd::matches(cmd::SELF, &choice, &value(0).to_string()),
                &cmd::call(&chat_id.to_string()),
            ));
        }
        fp.comment("Anything else (an old link, an option no longer shown): ask again.");
        fp.cmd(cmd::when(
            &cmd::not_matches(cmd::SELF, &choice, "0"),
            &cmd::score_set(cmd::SELF, &choice, 0),
        ));
        fp.cmd(cmd::trigger_enable(cmd::SELF, &choice));
        self.yield_(&mut fp, frames::RETRY, None, None);
        self.blocks.push((pid, fp));
        true
    }

    /// The dialog: one per combination of the conditional options that hold.
    fn show_dialog(
        &mut self,
        f: &mut Function,
        options: &[Opt<'a>],
        choice: &str,
        value: &dyn Fn(usize) -> i32,
    ) {
        let (title, body) = match &self.last_line {
            Some((who, line)) => (who.clone(), line.clone()),
            None => ("Choose".to_string(), None),
        };
        let title = cmd::text_component(&[TextPart::plain(&title)]);
        let body = body.map(|b| cmd::text_component(&[TextPart::plain(&b)]));
        let exit = cmd::DialogButton {
            label: cmd::text_component(&[TextPart::plain("Later")]),
            command: cmd::trigger_set(choice, value(0)),
        };
        // The conditional options, each computed once into a temporary.
        let mut bits = Vec::new();
        for (i, o) in options.iter().enumerate() {
            if let Some(c) = &o.cond {
                let mut em = self.emitter(c.has_call());
                let cs = em.cond(f, c);
                let t = self.names.temp(None, 90 + bits.len());
                f.cmd(cmd::store_success(&t.name, &t.obj, &cs));
                bits.push((i, t));
            }
        }
        for mask in 0..(1usize << bits.len()) {
            let shown = |i: usize| match bits.iter().position(|(j, _)| *j == i) {
                None => true,
                Some(b) => mask & (1 << b) != 0,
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
            if bits.is_empty() {
                f.cmd(show);
            } else {
                let conds: Vec<String> = bits
                    .iter()
                    .enumerate()
                    .map(|(b, (_, t))| {
                        let on = if mask & (1 << b) != 0 { "1" } else { "0" };
                        cmd::matches(&t.name, &t.obj, on)
                    })
                    .collect();
                f.cmd(cmd::when(&conds.join(" "), &show));
            }
        }
    }
}
