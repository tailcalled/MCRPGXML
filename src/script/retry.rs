//! Changes waiting for their chunks (docs/SCRIPT.md, "Timers"): a command can't change
//! blocks or entities in a chunk that isn't loaded, so every runtime write to the world goes
//! through one pattern. If the chunks are loaded, it writes now; else it marks itself pending
//! (a score, or a queue) and arms the retry, `<ns>:sys/reactive/retry`, which runs the pending
//! writes again every [`RETRY_TICKS`] ticks while any is pending.
//!
//! - [`when_loaded`] writes that pattern into a function ([`wait`] the "else" half alone);
//! - [`Compiler::add_retry_lines`] gives the retry its lines, by [`Part`], and
//!   [`Compiler::retry_job`] registers the retry once, after everything is compiled, its
//!   lines in [`Part`] order (so the order the parts are compiled in doesn't matter).
//!
//! Users: reactive `{% if %}`s and block units (`super::reactive`), re-applied values and
//! signs (`super::sinks`), locks (`super::locks`), doorways (`super::doors`), runtime `box`
//! writes (`super::boxes`).

use super::Compiler;
use super::names::{Holder, Names};
use super::timers::Job;
use crate::datapack::{Function, ResourceId};
use crate::version::commands as cmd;

/// How often a pending change is retried, in ticks.
pub const RETRY_TICKS: u32 = 20;

/// The retry timer's function path.
pub const RETRY: &str = "sys/reactive/retry";

/// What the retry timer's function says it does.
pub fn retry_what() -> String {
    format!(
        "Every {RETRY_TICKS} ticks while armed: changes waiting for their chunks to load (reactive `{{% if %}}`s and builds, re-applied values, locks, `box` writes, fog)."
    )
}

/// The function that starts the retry timer at its next tick (docs/SCRIPT.md, "Timers"): what
/// a change waiting for its chunks calls.
pub fn retry_arm(names: &Names) -> ResourceId {
    names.id(&format!("{RETRY}.arm"))
}

/// The command arming the retry.
pub fn arm(names: &Names) -> String {
    cmd::call(&retry_arm(names).to_string())
}

/// Which kind of write a retry line belongs to; the retry runs them in this order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Part {
    /// Reactive `{% if %}`s (their entities) and block units.
    Reactive,
    /// Re-applied values and signs.
    Sink,
    /// Container locks.
    Lock,
    /// Runtime `box` writes.
    Box,
    /// Locked doorways.
    Door,
    /// Fog that follows the state (its pieces whose chunks weren't loaded).
    Fog,
}

/// Not loaded yet: marks `pending` and arms the retry; under `cond` (an `execute`
/// condition) when given.
pub fn wait(f: &mut Function, names: &Names, pending: &Holder, cond: Option<&str>) {
    let under = |c: String| match cond {
        Some(cond) => cmd::when(cond, &c),
        None => c,
    };
    f.comment("Not loaded yet: try again later.");
    f.cmd(under(cmd::score_set(&pending.name, &pending.obj, 1)));
    f.cmd(under(arm(names)));
}

/// If every condition in `loaded` (`if loaded ...`) holds, runs `now` and returns its result;
/// else marks `pending` and arms the retry ([`wait`]). The caller ends the function (what it
/// returns when it waits).
pub fn when_loaded(
    f: &mut Function,
    names: &Names,
    loaded: &[String],
    now: &str,
    pending: &Holder,
) {
    f.cmd(format!(
        "execute {} run {}",
        loaded.join(" "),
        cmd::return_run(now)
    ));
    wait(f, names, pending, None);
}

/// The retry's line for a write pending in `pending`: run `again` while it is.
pub fn retry_line(pending: &Holder, again: &ResourceId) -> String {
    format!(
        "execute {} run {}",
        cmd::matches(&pending.name, &pending.obj, "1"),
        cmd::call(&again.to_string())
    )
}

impl Compiler<'_> {
    /// Lines the retry runs (each a pending write again).
    pub fn add_retry_lines(&mut self, part: Part, lines: impl IntoIterator<Item = String>) {
        self.retry_lines.entry(part).or_default().extend(lines);
    }

    /// Registers the retry timer with every line given ([`Self::add_retry_lines`]), if any.
    pub fn retry_job(&mut self) {
        let lines: Vec<String> = std::mem::take(&mut self.retry_lines)
            .into_values()
            .flatten()
            .collect();
        if lines.is_empty() {
            return;
        }
        self.timer_jobs.push(Job {
            path: RETRY.into(),
            period: RETRY_TICKS,
            what: retry_what(),
            entries: vec![lines],
            from_load: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::BlockPos;

    fn pending() -> Holder {
        Holder {
            name: "#m/door.lpending".into(),
            obj: "m.state".into(),
        }
    }

    #[test]
    fn when_loaded_writes_now_or_waits_for_the_retry() {
        let names = Names::new("m");
        let mut f = Function::new();
        let at = BlockPos::new(1, 64, -3);
        when_loaded(
            &mut f,
            &names,
            &[cmd::if_loaded(at)],
            "function m:m/door.lockset",
            &pending(),
        );
        assert_eq!(
            f.lines(),
            [
                "execute in minecraft:overworld if loaded 1 64 -3 run return run function m:m/door.lockset",
                "# Not loaded yet: try again later.",
                "scoreboard players set #m/door.lpending m.state 1",
                "function m:sys/reactive/retry.arm",
            ]
        );
    }

    #[test]
    fn wait_under_a_condition_and_the_retry_line() {
        let names = Names::new("m");
        let mut f = Function::new();
        let left = "if score #left m.state matches 1..";
        wait(&mut f, &names, &pending(), Some(left));
        assert_eq!(
            &f.lines()[1..],
            [
                "execute if score #left m.state matches 1.. run scoreboard players set #m/door.lpending m.state 1",
                "execute if score #left m.state matches 1.. run function m:sys/reactive/retry.arm",
            ]
        );
        assert_eq!(
            retry_line(&pending(), &names.id("m/door.lock")),
            "execute if score #m/door.lpending m.state matches 1 run function m:m/door.lock"
        );
    }
}
