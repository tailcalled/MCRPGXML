//! `box` at runtime (docs/SCRIPT.md, "`box` at runtime"): a build component's handlers and
//! functions write its blocks with the same `box` its `build` uses. `box.set(x, y, z, block)`,
//! `box.fill(...)` and `box.clear(x, y, z)` go through the element's frame
//! ([`crate::build::BuildFrame`], the mapping realize draws the build with): world position by
//! its placed corner and turn, block states turned with it.
//!
//! Every write is a compound `{x, y, z, b}` (a fill also `x2, y2, z2`) appended to the queue
//! `q` in storage `<ns>:box`, then `sys/box/drain` runs the queue in order: a write whose
//! chunk is loaded is made (`setblock`/`fill`, through the macro functions `sys/box/set` and
//! `sys/box/fill`), the others go back on the queue, and the reactive retry
//! (`sys/reactive/retry`, every second while armed) drains it again. Writes to one block keep
//! their order (they always wait in the same chunk). Coordinates computed at runtime are
//! stored into the compound from their scores; known ones are written into it directly.

use super::Compiler;
use super::reactive::{RETRY, RETRY_TICKS, retry_arm, retry_what};
use super::timers::Job;
use crate::datapack::{Function, ResourceId};
use crate::version::commands as cmd;

/// The runtime functions' paths.
const DRAIN: &str = "sys/box/drain";
const NEXT: &str = "sys/box/next";
const SET: &str = "sys/box/set";
const FILL: &str = "sys/box/fill";

impl Compiler<'_> {
    /// The storage holding the queue (`q`), the write being made (`w`) and the queue being
    /// drained (`d`).
    pub fn box_storage(&self) -> String {
        self.names.id("box").to_string()
    }

    /// The function running the queue.
    pub fn box_drain(&self) -> ResourceId {
        self.names.id(DRAIN)
    }

    /// The queue's functions, its line in the retry and the load function's (a queue left
    /// waiting when the server stopped starts the retry again). Only when some runtime code
    /// writes a box.
    pub fn box_runtime(&mut self) {
        if !self.box_used {
            return;
        }
        let st = self.box_storage();
        let names = self.names.clone();
        let arm = retry_arm(&names).to_string();
        let (drain, next) = (names.id(DRAIN), names.id(NEXT));
        let (set, fill) = (names.id(SET), names.id(FILL));

        let mut f = Function::new();
        f.comment("`box` writes from runtime code (docs/SCRIPT.md, \"`box` at runtime\"), in order: each whose chunk is loaded is made, the rest wait for the retry.");
        f.cmd(cmd::storage_copy(&st, "d", "q"));
        f.cmd(cmd::storage_set(&st, "q", "[]"));
        f.cmd(cmd::call(&next.to_string()));
        f.cmd(format!(
            "execute {} run {}",
            cmd::if_storage(&st, "q[0]"),
            cmd::call(&arm)
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(drain.clone(), f);

        let mut f = Function::new();
        f.comment("The next waiting write, then the rest.");
        f.cmd(format!(
            "execute {} run {}",
            cmd::unless_storage(&st, "d[0]"),
            cmd::return_value(0)
        ));
        f.cmd(cmd::storage_copy(&st, "w", "d[0]"));
        f.cmd(cmd::storage_remove(&st, "d[0]"));
        f.cmd(format!(
            "execute {} run {}",
            cmd::if_storage(&st, "w.x2"),
            cmd::call_with_storage(&fill.to_string(), &st, "w")
        ));
        f.cmd(format!(
            "execute {} run {}",
            cmd::unless_storage(&st, "w.x2"),
            cmd::call_with_storage(&set.to_string(), &st, "w")
        ));
        f.cmd(cmd::call(&next.to_string()));
        f.cmd(cmd::return_value(1));
        self.emit_fn(next, f);

        let a = |n: &str| cmd::macro_arg(n);
        let back = cmd::storage_append_from(&st, "q", "w");
        let mut f = Function::new();
        f.comment(
            "One block (macro: x, y, z, b), or back on the queue while its chunk isn't loaded.",
        );
        let here = cmd::if_loaded_at(&a("x"), &a("y"), &a("z"));
        f.cmd(cmd::macro_line(&format!(
            "execute {here} run {}",
            cmd::setblock_at(&a("x"), &a("y"), &a("z"), &a("b"))
        )));
        f.cmd(cmd::macro_line(&format!(
            "execute {} run {back}",
            here.replacen(" if loaded ", " unless loaded ", 1)
        )));
        f.cmd(cmd::return_value(1));
        self.emit_fn(set, f);

        let ok = names.sys("box_ok");
        let mut f = Function::new();
        f.comment("A box (macro: x, y, z, x2, y2, z2, b) once the chunks at its four corners are loaded, else back on the queue.");
        f.cmd(cmd::score_set(&ok.name, &ok.obj, 0));
        let corners = [("x", "z"), ("x2", "z"), ("x", "z2"), ("x2", "z2")]
            .iter()
            .map(|(x, z)| {
                cmd::if_loaded_at(&a(x), &a("y"), &a(z)).replacen(
                    &format!("{} ", cmd::IN_OVERWORLD),
                    "",
                    1,
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        f.cmd(cmd::macro_line(&format!(
            "execute {} {corners} run {}",
            cmd::IN_OVERWORLD,
            cmd::score_set(&ok.name, &ok.obj, 1)
        )));
        f.cmd(cmd::macro_line(&format!(
            "execute {} run {}",
            cmd::matches(&ok.name, &ok.obj, "1"),
            cmd::fill_at(
                [&a("x"), &a("y"), &a("z")],
                [&a("x2"), &a("y2"), &a("z2")],
                &a("b")
            )
        )));
        f.cmd(format!(
            "execute {} run {back}",
            cmd::matches(&ok.name, &ok.obj, "0")
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(fill, f);

        let line = format!(
            "execute {} run {}",
            cmd::if_storage(&st, "q[0]"),
            cmd::call(&drain.to_string())
        );
        match self.timer_jobs.iter_mut().find(|j| j.path == RETRY) {
            Some(j) => j.entries[0].push(line),
            None => self.timer_jobs.push(Job {
                path: RETRY.into(),
                period: RETRY_TICKS,
                what: retry_what(),
                entries: vec![vec![line]],
                from_load: false,
            }),
        }
        self.load
            .comment("`box` writes still waiting for their chunks: start the retry again.");
        self.load.cmd(format!(
            "execute {} run {}",
            cmd::if_storage(&st, "q[0]"),
            cmd::call(&arm)
        ));
    }
}
