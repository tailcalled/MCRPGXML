//! Frames: every call of a function that can wait runs on a frame of its own, so calls run
//! truly concurrently, like coroutines (docs/SCRIPT.md, "Frames"; LANGUAGE.md §10).
//!
//! A frame is a `marker` entity at the spawn block (the load function force-loads its chunk),
//! tagged `<ns>.frame`. Its scores (objectives `<ns>.<field>`) hold the call's state:
//! `fid` (its id), `pid` (the id of the player who started it: `player` still means them
//! after a wait), `caller` (the frame waiting for it, 0 for none), `pc` (where it resumes),
//! `wake` (the game time it is due; unset while it waits for other frames), `unit` (which
//! function), `join` (how many frames it waits for), and its variables in `<ns>.r1`,
//! `<ns>.r2`...
//!
//! While a piece of a call runs, its variables are the function's own scores
//! (`#<function>.<name>`, as in a function that never waits); the frame keeps them while the
//! call waits. The pieces ([`super::stmt`]) end by *yielding*: `#sys.status` says why
//! ([`FINISHED`], [`SLEEP`], [`RETRY`], [`CALL`], [`PARALLEL`]) and `#sys.pc` where to go on.
//! Everything else here runs *as the frame*:
//!
//! - `<fn>.resume`: copies the saved variables in, runs the piece at `pc` as the player who
//!   started the call (`<fn>.go`; as the frame itself if they left), then `<fn>.after` saves
//!   them back and sets `wake`, or starts the callee or the `parallel` branches, or ends the
//!   frame.
//! - **Starting a call** (`<fn>.new`, after its arguments are put in `#<fn>.<param>.arg`):
//!   applies the policy, then summons the frame and runs its first piece there and then (docs/
//!   proposals/script-ir.md, "Rulings": starts run in place). The code that started it saved
//!   what it still needs ([`super::flow::print`]): the piece runs with the function's scores.
//! - **Ready frames** (callers whose callee ended, the next in a `queued` line, `parallel`
//!   branches; tag `<ns>.new`) run after the outermost piece, oldest first
//!   (`sys/frame/drain`): the dispatcher drains after each frame, so do the functions run from
//!   outside any call (a click, `on start`, the public `<fn>`).
//! - **The dispatcher** (`sys/frames`, every tick while `#sys.frames` > 0) resumes every frame
//!   whose `wake` has come, once: one selector over the frames.
//! - **Ending**: the frame is removed, and its caller (if any) counts one frame less to wait
//!   for; at zero it is due.
//! - **Policies**, per function of a component instance (frames tagged `<ns>.u.<function>`):
//!   `exclusive` ignores a call while one runs (a caller waiting for it goes on at once);
//!   `queued` parks the new frame (tag `<ns>.q`, no `wake`) and the oldest parked one is
//!   made due when the running call ends; `restarting` cancels the running call, and every
//!   frame it waits for, before the new one starts (a caller waiting for the cancelled call
//!   goes on as if it had ended). A cancelled call whose piece is running stops there and then:
//!   its chain (`<ns>.chain` on the frame) is cut ([`super::flow::policy`]). A frame of an
//!   `exclusive` or `queued` function, and every frame it waits for, is tagged `<ns>.lock`: a
//!   question asked there is shown again to whoever calls the locking function meanwhile.

use std::collections::BTreeMap;

use super::names::{Holder, Names};
use super::{Compiler, Unit, UnitKey};
use crate::datapack::{Function, ResourceId};
use crate::syntax::ast::Policy;
use crate::version::commands as cmd;

/// `#sys.status` after a piece: the call ended.
pub const FINISHED: i32 = 0;
/// It sleeps `#sys.ticks` ticks, then resumes at `#sys.pc`.
pub const SLEEP: i32 = 1;
/// A `wait until` check failed: check again next tick (nothing to save).
pub const RETRY: i32 = 2;
/// It calls a function that waits and resumes at `#sys.pc` when that ends.
pub const CALL: i32 = 3;
/// It runs the branches of a `parallel` and resumes at `#sys.pc` when all have ended.
pub const PARALLEL: i32 = 4;

/// Captures who is starting a call (`#sys.spid`; no caller).
pub const HERE: &str = "sys/frame/here";

/// A dispatch function tests at most this many cases before splitting them by range.
const DISPATCH_FAN: usize = 8;

/// What the frame runtime needs to know about one unit that waits, filled while compiling it.
#[derive(Clone, Debug, Default)]
pub struct UnitFrame {
    /// The variables a frame saves (params first, in order, then `let`s and loop counters).
    pub regs: Vec<Holder>,
    /// Resume points: number and the piece it runs (1 is the body).
    pub pcs: Vec<(i32, ResourceId)>,
    /// Calls of functions that wait: the resume point after it, and the callee.
    pub calls: Vec<(i32, UnitKey)>,
    /// `parallel` statements: the resume point after it, and each branch's resume point.
    pub pars: Vec<(i32, Vec<i32>)>,
    /// Whether it sleeps (`wait`, dialogue, `wait until`) and polls (`wait until`).
    pub sleeps: bool,
    pub polls: bool,
    /// Whether it has a `choose` (its pieces need the frame's id, `#<fn>.#fid`).
    pub chooses: bool,
}

/// Spells the runtime's names and selectors.
struct Rt<'n> {
    names: &'n Names,
    at: [f64; 3],
}

impl Rt<'_> {
    fn obj(&self, field: &str) -> String {
        self.names.frame_obj(field)
    }

    fn var(&self) -> &str {
        &self.names.var_obj
    }

    /// A runtime variable's holder (`#sys.<name>`).
    fn sys(&self, name: &str) -> String {
        self.names.sys(name).name
    }

    fn tag(&self, what: &str) -> String {
        self.names.frame_tag(what)
    }

    fn id(&self, path: &str) -> String {
        self.names.id(path).to_string()
    }

    fn call(&self, path: &str) -> String {
        cmd::call(&self.id(path))
    }

    /// The frames carrying every tag in `tags`.
    fn frames(&self, tags: &[&str]) -> String {
        cmd::markers_at(self.at, tags)
    }

    /// `execute in overworld as <frames> <rest>`.
    fn as_frames(&self, tags: &[&str], rest: &str) -> String {
        format!(
            "execute {} as {} {rest}",
            cmd::IN_OVERWORLD,
            self.frames(tags)
        )
    }

    /// `execute in overworld if entity <frames> <rest>`.
    fn if_frames(&self, tags: &[&str], rest: &str) -> String {
        format!(
            "execute {} if entity {} {rest}",
            cmd::IN_OVERWORLD,
            self.frames(tags)
        )
    }

    /// `@s <field> = #sys.<v>`.
    fn put(&self, field: &str, v: &str) -> String {
        cmd::score_op("@s", &self.obj(field), "=", &self.sys(v), self.var())
    }

    /// `#sys.<v> = @s <field>`.
    fn take(&self, v: &str, field: &str) -> String {
        cmd::score_op(&self.sys(v), self.var(), "=", "@s", &self.obj(field))
    }

    /// The condition "this frame was removed" (a removed frame's scores are reset).
    fn dead(&self) -> String {
        cmd::not_matches("@s", &self.obj("fid"), "1..")
    }

    /// Saves a unit's variables on the frame.
    fn save(&self, f: &mut Function, regs: &[Holder]) {
        for (i, h) in regs.iter().enumerate() {
            f.cmd(cmd::score_op(
                "@s",
                &self.names.reg_obj(i + 1),
                "=",
                &h.name,
                &h.obj,
            ));
        }
    }

    /// Copies a unit's variables from the frame.
    fn load(&self, f: &mut Function, regs: &[Holder]) {
        for (i, h) in regs.iter().enumerate() {
            f.cmd(cmd::score_op(
                &h.name,
                &h.obj,
                "=",
                "@s",
                &self.names.reg_obj(i + 1),
            ));
        }
    }

    /// As a new frame: tagged `<ns>.lock` if the frame waiting for it (`#sys.caller`) is.
    fn inherit_lock(&self) -> Vec<String> {
        let lk = self.sys("lk");
        vec![
            cmd::score_set(&lk, self.var(), 0),
            self.as_frames(
                &[&self.tag("lock")],
                &format!(
                    "{} run {}",
                    cmd::compare("@s", &self.obj("fid"), "=", &self.sys("caller"), self.var()),
                    cmd::score_set(&lk, self.var(), 1)
                ),
            ),
            cmd::when(
                &cmd::matches(&lk, self.var(), "1"),
                &cmd::tag_add("@s", &self.tag("lock")),
            ),
        ]
    }

    /// Runs the frames that became ready (oldest first).
    fn drain(&self) -> String {
        self.call("sys/frame/drain")
    }
}

impl<'a> Compiler<'a> {
    /// The frame runtime for every unit that waits (nothing when none does).
    pub fn frames(&mut self) {
        let units: Vec<(UnitKey, Unit)> = self
            .units
            .iter()
            .filter(|(_, u)| u.is_async)
            .map(|(k, u)| (k.clone(), u.clone()))
            .collect();
        if units.is_empty() {
            return;
        }
        let names = self.names.clone();
        let rt = Rt {
            names: &names,
            at: self.frame_at,
        };
        let index: BTreeMap<UnitKey, i32> = units
            .iter()
            .enumerate()
            .map(|(i, (k, _))| (k.clone(), i as i32 + 1))
            .collect();
        // Queued scopes, numbered for their `#sys.deq.<n>` flags.
        let mut queued: BTreeMap<String, usize> = BTreeMap::new();
        for (_, u) in &units {
            if u.policy == Some(Policy::Queued) {
                let n = queued.len() + 1;
                queued.entry(u.scope.clone()).or_insert(n);
            }
        }
        let has = |p: Policy| units.iter().any(|(_, u)| u.policy == Some(p));
        let nregs = units
            .iter()
            .map(|(_, u)| u.frame.regs.len())
            .max()
            .unwrap_or(0);

        self.frame_setup(&rt, nregs);
        self.frame_system(&rt, &units, &index, &queued, &has);
        for (key, u) in &units {
            self.frame_unit(&rt, key, u, &index, &queued);
        }
        for (scope, n) in &queued {
            self.frame_dequeue(&rt, scope, *n);
        }
        // Functions run from outside any frame run the calls that became ready before they end.
        for id in std::mem::take(&mut self.top_level) {
            if let Some(f) = self.out.get_mut(&id) {
                let mut lines = f.lines().to_vec();
                let last = lines.pop();
                let mut g = Function::new();
                for l in lines {
                    g.cmd(l);
                }
                g.comment("Run the calls of waiting functions started above (docs/SCRIPT.md, \"Frames\").");
                g.cmd(rt.drain());
                if let Some(l) = last {
                    g.cmd(l);
                }
                *f = g;
            }
        }
    }

    /// Objectives, the frames' chunk, and the dispatcher in the tick function.
    fn frame_setup(&mut self, rt: &Rt<'_>, nregs: usize) {
        // Before anything else on load: a `when` that holds from the start runs its block then.
        let load = &mut self.load_first;
        load.comment(
            "Frames (docs/SCRIPT.md, \"Frames\"): calls of functions that wait, one marker each.",
        );
        for field in [
            "fid", "pid", "caller", "pc", "wake", "unit", "join", "chain",
        ] {
            load.cmd(cmd::objective_add(&rt.obj(field)));
        }
        for i in 1..=nregs {
            load.cmd(cmd::objective_add(&rt.names.reg_obj(i)));
        }
        load.comment("The frames live at the spawn block: keep its chunk loaded.");
        let at = rt.at.map(|v| v.floor() as i32);
        load.cmd(cmd::forceload(at[0], at[2]));
        self.boot_at = Some(at);
        self.tick.comment(
            "Resume the calls that are due (one selector over the frames, only while there are any).",
        );
        self.tick.cmd(cmd::when(
            &cmd::matches(&rt.sys("frames"), rt.var(), "1.."),
            &rt.call("sys/frames"),
        ));
    }

    /// What the load starts ([`Compiler::boot`]: the `when` checks, the inventory poll, the
    /// timers), run on load once the world is there (docs/SCRIPT.md, "The first load"). With
    /// frames, that is once the frames' chunk is loaded: on a world's first load (and when the
    /// server starts) the load function runs before any chunk is, and `@e` wouldn't find a
    /// frame summoned then, so a policy would miss the call it started (minecraft-tech.md,
    /// "A world's very first load"). `sys/boot/try` runs it at once if the chunk is there (a
    /// `/reload`), else it tries again each tick, as a scheduled function (between ticks, as a
    /// `/reload` runs); until then the runtime's part of the tick function does nothing.
    /// Without frames nothing needs the chunk: it runs at the end of the load.
    pub fn first_load(&mut self) {
        let boot = std::mem::take(&mut self.boot);
        let Some([x, y, z]) = self.boot_at else {
            self.load.extend(&boot);
            return;
        };
        let names = self.names.clone();
        let flag = names.sys("boot");
        let (h, o) = (flag.name.as_str(), flag.obj.as_str());
        let run = names.id("sys/boot");
        let try_id = names.id("sys/boot/try");

        let mut f = Function::new();
        f.comment("On load, once the world is there (docs/SCRIPT.md, \"The first load\").");
        f.extend(&boot);
        f.cmd(cmd::return_value(1));
        self.emit_fn(run.clone(), f);

        let mut t = Function::new();
        t.comment("Runs sys/boot once the frames' chunk is loaded (at once on a /reload; on a new world 14 ticks later, on a server start 2).");
        t.cmd(cmd::when(
            &cmd::not_matches(h, o, "1"),
            &cmd::return_value(0),
        ));
        t.cmd(cmd::when(
            &cmd::unless_loaded(crate::world::BlockPos { x, y, z }),
            &cmd::return_run(&cmd::schedule_replace(&try_id.to_string(), 1)),
        ));
        t.cmd(cmd::score_set(h, o, 0));
        t.cmd(cmd::call(&run.to_string()));
        t.cmd(cmd::return_value(1));
        self.emit_fn(try_id.clone(), t);

        self.load.comment("What the load starts waits until the frames' chunk is loaded (docs/SCRIPT.md, \"The first load\").");
        self.load.cmd(cmd::score_set(h, o, 1));
        self.load.cmd(cmd::call(&try_id.to_string()));

        let mut tick = Function::new();
        tick.comment("Until the load's start has run (sys/boot/try), nothing of the runtime runs.");
        tick.cmd(cmd::when(&cmd::matches(h, o, "1"), &cmd::return_value(0)));
        tick.extend(&self.tick);
        self.tick = tick;
    }

    /// The functions every frame shares.
    fn frame_system(
        &mut self,
        rt: &Rt<'_>,
        units: &[(UnitKey, Unit)],
        index: &BTreeMap<UnitKey, i32>,
        queued: &BTreeMap<String, usize>,
        has: &dyn Fn(Policy) -> bool,
    ) {
        let frame = rt.tag("frame");
        let new = rt.tag("new");
        let fns: &mut Vec<(String, Function)> = &mut Vec::new();
        let mut add = |path: &str, lines: &[String], comment: &str| {
            let mut f = Function::new();
            f.comment(comment);
            for l in lines {
                f.cmd(l.clone());
            }
            fns.push((path.to_string(), f));
        };
        let ret1 = cmd::return_value(1);
        let ret0 = cmd::return_value(0);

        add(
            "sys/frames",
            &[
                cmd::store_result(&rt.sys("now"), rt.var(), &cmd::gametime()),
                rt.as_frames(
                    &[&frame],
                    &format!(
                        "{} run {}",
                        cmd::compare("@s", &rt.obj("wake"), "<=", &rt.sys("now"), rt.var()),
                        rt.call("sys/frame/wake")
                    ),
                ),
                ret1.clone(),
            ],
            "Every tick while frames exist: resume each frame whose wake time has come.",
        );
        add(
            "sys/frame/wake",
            &[
                format!(
                    "execute unless score @s {} <= {} {} run {ret0}",
                    rt.obj("wake"),
                    rt.sys("now"),
                    rt.var()
                ),
                rt.call("sys/frame/run"),
                cmd::return_run(&rt.call("sys/frame/drain")),
            ],
            "As a frame the dispatcher picked: still due? (an earlier one may have changed it) Then the frames that became ready.",
        );
        add(
            "sys/frame/drain",
            &[
                format!(
                    "execute {} unless entity {} run {ret0}",
                    cmd::IN_OVERWORLD,
                    rt.frames(&[&new])
                ),
                cmd::score_set(&rt.sys("min"), rt.var(), i32::MAX),
                rt.as_frames(
                    &[&new],
                    &format!(
                        "run {}",
                        cmd::score_op(&rt.sys("min"), rt.var(), "<", "@s", &rt.obj("fid"))
                    ),
                ),
                rt.as_frames(
                    &[&new],
                    &format!(
                        "{} run {}",
                        cmd::compare("@s", &rt.obj("fid"), "=", &rt.sys("min"), rt.var()),
                        rt.call("sys/frame/fresh")
                    ),
                ),
                cmd::return_run(&rt.call("sys/frame/drain")),
            ],
            "Runs the frames that became ready (callers whose callees ended, the next in a line, branches), oldest first.",
        );
        add(
            "sys/frame/fresh",
            &[
                format!("execute unless entity @s[tag={new}] run {ret0}"),
                cmd::return_run(&rt.call("sys/frame/run")),
            ],
            "As a frame the drain picked: not run since?",
        );
        // `run`: dispatch on the unit.
        let cases: Vec<(i32, String)> = units
            .iter()
            .map(|(k, u)| (index[k], rt.call(&format!("{}.resume", u.path))))
            .collect();
        let run = self.dispatch(
            "sys/frame/run",
            "@s",
            &rt.obj("unit"),
            &cases,
            &[cmd::when(&rt.dead(), &ret0), cmd::tag_remove("@s", &new)],
            &[
                // A frame of a function this datapack doesn't have (an older version of it).
                rt.call("sys/frame/free"),
                ret0.clone(),
            ],
            "As a frame: resume its call (by the function it belongs to).",
        );
        self.emit_fn(rt.names.id("sys/frame/run"), run);
        if self.chooses > 0 {
            let cases: Vec<(i32, String)> = units
                .iter()
                .filter(|(_, u)| u.frame.chooses)
                .map(|(k, u)| (index[k], rt.call(&format!("{}.again", u.path))))
                .collect();
            let again = self.dispatch(
                "sys/frame/again",
                "@s",
                &rt.obj("unit"),
                &cases,
                &[],
                std::slice::from_ref(&ret0),
                "As a frame waiting for an answer: its question again (by the function it belongs to).",
            );
            self.emit_fn(rt.names.id("sys/frame/again"), again);
        }
        add(
            HERE,
            &[
                cmd::score_set(&rt.sys("caller"), rt.var(), 0),
                cmd::score_set(&rt.sys("spid"), rt.var(), 0),
                format!(
                    "execute if entity {} {} run {}",
                    cmd::SELF_PLAYER,
                    cmd::not_matches("@s", &rt.obj("pid"), "1.."),
                    rt.call("sys/frame/pid")
                ),
                format!(
                    "execute if entity {} run {}",
                    cmd::SELF_PLAYER,
                    cmd::score_op(&rt.sys("spid"), rt.var(), "=", "@s", &rt.obj("pid"))
                ),
                ret1.clone(),
            ],
            "Who starts a call: the player running this (#sys.spid; 0 for the server). No caller.",
        );
        add(
            "sys/frame/pid",
            &[
                cmd::score_add(&rt.sys("pids"), rt.var(), 1),
                cmd::score_op("@s", &rt.obj("pid"), "=", &rt.sys("pids"), rt.var()),
                ret1.clone(),
            ],
            "As a player starting their first call: give them an id.",
        );
        add(
            "sys/frame/init",
            &[
                cmd::tag_add("@s", &frame),
                cmd::score_add(&rt.sys("fids"), rt.var(), 1),
                rt.put("fid", "fids"),
                rt.put("pid", "spid"),
                rt.put("caller", "caller"),
                cmd::score_add(&rt.sys("frames"), rt.var(), 1),
                ret1.clone(),
            ],
            "As a new frame: its id, who started it and who waits for it.",
        );
        add(
            "sys/frame/ready",
            &[
                cmd::score_set("@s", &rt.obj("wake"), 0),
                cmd::tag_add("@s", &new),
                cmd::score_add(&rt.sys("new"), rt.var(), 1),
                ret1.clone(),
            ],
            "As a frame: due at once (the next drain or dispatcher run resumes it).",
        );
        add(
            "sys/frame/poll",
            &[
                cmd::store_result("@s", &rt.obj("wake"), &cmd::gametime()),
                cmd::score_add("@s", &rt.obj("wake"), 1),
                ret1.clone(),
            ],
            "As a frame whose `wait until` doesn't hold yet: check again next tick.",
        );
        let mut free = Vec::new();
        if self.chooses > 0 {
            // Its open question, if any: nobody may answer it any more.
            free.push(cmd::score_op(
                &rt.sys("qf"),
                rt.var(),
                "=",
                "@s",
                &rt.obj("fid"),
            ));
            free.push(format!(
                "execute {} as {} if score @s {} = {} {} run {}",
                cmd::IN_OVERWORLD,
                rt.frames(&[&rt.tag("asked")]),
                rt.obj("fid"),
                rt.sys("qf"),
                rt.var(),
                rt.call("sys/q/drop")
            ));
        }
        free.extend([
            cmd::reset_all("@s"),
            cmd::kill_self(),
            cmd::score_add(&rt.sys("frames"), rt.var(), -1),
            ret1.clone(),
        ]);
        add("sys/frame/free", &free, "As a frame: remove it.");
        add(
            "sys/frame/done",
            &[
                rt.take("ret", "caller"),
                rt.call("sys/frame/free"),
                cmd::when(
                    &cmd::matches(&rt.sys("ret"), rt.var(), "1.."),
                    &rt.call("sys/frame/return"),
                ),
                ret1.clone(),
            ],
            "As a frame whose call ended: remove it, and tell its caller.",
        );
        add(
            "sys/frame/return",
            &[
                rt.as_frames(
                    &[&frame],
                    &format!(
                        "{} run {}",
                        cmd::compare("@s", &rt.obj("fid"), "=", &rt.sys("ret"), rt.var()),
                        rt.call("sys/frame/joined")
                    ),
                ),
                ret1.clone(),
            ],
            "A frame the caller #sys.ret waited for has ended.",
        );
        add(
            "sys/frame/joined",
            &[
                cmd::score_add("@s", &rt.obj("join"), -1),
                cmd::when(&cmd::matches("@s", &rt.obj("join"), "1.."), &ret0),
                cmd::return_run(&rt.call("sys/frame/ready")),
            ],
            "As a caller: one frame less to wait for; at none, it goes on.",
        );
        if has(Policy::Exclusive) {
            add(
                "sys/frame/ignored",
                &[
                    cmd::score_op(&rt.sys("ret"), rt.var(), "=", &rt.sys("caller"), rt.var()),
                    cmd::when(
                        &cmd::matches(&rt.sys("ret"), rt.var(), "1.."),
                        &rt.call("sys/frame/return"),
                    ),
                    ret0.clone(),
                ],
                "An `exclusive` call while one runs is ignored: a caller waiting for it goes on.",
            );
        }
        if has(Policy::Restarting) {
            add(
                "sys/frame/replace",
                &[
                    cmd::when(&rt.dead(), &ret0),
                    rt.take("ret", "caller"),
                    rt.call("sys/frame/cancel"),
                    cmd::when(
                        &cmd::matches(&rt.sys("ret"), rt.var(), "1.."),
                        &rt.call("sys/frame/return"),
                    ),
                    ret1.clone(),
                ],
                "As the running call of a `restarting` function a new call replaces: cancel it; its caller goes on.",
            );
            let mut lines = vec![cmd::when(&rt.dead(), &ret0), rt.take("cancel", "fid")];
            if self.link.cuts {
                // Its piece is running: it stops there and then (its chain is cut).
                lines.push(format!(
                    "execute if score @s {} matches 1.. run {}",
                    rt.obj("chain"),
                    rt.call("sys/frame/cut")
                ));
            }
            for (scope, n) in queued {
                lines.push(format!(
                    "execute if entity @s[tag={},tag=!{}] run {}",
                    rt.names.scope_tag(scope),
                    rt.tag("q"),
                    cmd::score_set(&rt.sys(&format!("deq.{n}")), rt.var(), 1)
                ));
            }
            lines.push(rt.call("sys/frame/free"));
            lines.push(rt.as_frames(
                &[&frame],
                &format!(
                    "{} run {}",
                    cmd::compare("@s", &rt.obj("caller"), "=", &rt.sys("cancel"), rt.var()),
                    rt.call("sys/frame/cancel")
                ),
            ));
            for (scope, n) in queued {
                lines.push(cmd::when(
                    &cmd::matches(&rt.sys(&format!("deq.{n}")), rt.var(), "1"),
                    &rt.call(&format!("{scope}.dequeue")),
                ));
            }
            lines.push(ret1.clone());
            add(
                "sys/frame/cancel",
                &lines,
                "As a frame being cancelled: remove it and every frame it waits for.",
            );
            add(
                "sys/frame/cut",
                &[
                    cmd::score_set(&rt.sys("ncut"), rt.var(), -1),
                    cmd::score_op(&rt.sys("ncutchain"), rt.var(), "=", "@s", &rt.obj("chain")),
                    cmd::return_run(&rt.call("sys/cut/set")),
                ],
                "As a cancelled frame whose piece is running: every function of its chain returns at once.",
            );
        }
        if has(Policy::Queued) {
            add(
                "sys/frame/hold",
                &[cmd::tag_add("@s", &rt.tag("q")), ret1.clone()],
                "As a new frame of a `queued` function that is busy: wait in line (no wake time).",
            );
            add(
                "sys/frame/dequeued",
                &[
                    cmd::tag_remove("@s", &rt.tag("q")),
                    cmd::return_run(&rt.call("sys/frame/ready")),
                ],
                "As the oldest frame in a `queued` function's line: its turn.",
            );
        }
        for (path, f) in std::mem::take(fns) {
            self.emit_fn(rt.names.id(&path), f);
        }
    }

    /// The functions of one unit that waits.
    fn frame_unit(
        &mut self,
        rt: &Rt<'_>,
        key: &UnitKey,
        u: &Unit,
        index: &BTreeMap<UnitKey, i32>,
        queued: &BTreeMap<String, usize>,
    ) {
        let p = &u.path;
        let fr = &u.frame;
        let ret1 = cmd::return_value(1);
        let ret0 = cmd::return_value(0);
        let scope_tag = rt.names.scope_tag(&u.scope);

        // The public function: start a call from here, and run it at once.
        let mut f = Function::new();
        f.comment(&format!(
            "{} of <{}>: starts a call (on a frame of its own), runs it up to its first wait, then the calls that became ready.",
            u.what, key.inst
        ));
        f.comment("For starts from outside any call: an event, `on start`, or /function by hand.");
        f.cmd(rt.call(HERE));
        f.cmd(rt.call(&format!("{p}.new")));
        f.cmd(rt.drain());
        f.cmd(ret1.clone());
        self.emit_fn(u.id.clone(), f);

        // `.new`: the policy, then the frame.
        let mut f = Function::new();
        f.comment(&format!(
            "{}: a new call (its arguments are in the `.arg` scores; #sys.spid, #sys.caller set).",
            u.what
        ));
        let locks = matches!(u.policy, Some(Policy::Exclusive | Policy::Queued));
        if locks && self.chooses > 0 {
            f.comment("A question the running call waits for is shown to the caller too.");
            f.cmd(format!(
                "execute if score {} {} matches 1.. {} as {} run {}",
                rt.sys("spid"),
                rt.var(),
                cmd::IN_OVERWORLD,
                rt.frames(&[&scope_tag]),
                rt.call("sys/q/again")
            ));
        }
        match u.policy {
            Some(Policy::Exclusive) => {
                f.comment("`exclusive`: ignored while a call runs.");
                f.cmd(rt.if_frames(
                    &[&scope_tag],
                    &format!("run {}", cmd::return_run(&rt.call("sys/frame/ignored"))),
                ));
            }
            Some(Policy::Restarting) => {
                f.comment("`restarting`: the running call is cancelled.");
                f.cmd(rt.as_frames(
                    &[&scope_tag],
                    &format!("run {}", rt.call("sys/frame/replace")),
                ));
            }
            Some(Policy::Queued) => {
                f.comment("`queued`: waits in line while a call runs.");
                f.cmd(cmd::score_set(&rt.sys("q"), rt.var(), 0));
                f.cmd(rt.if_frames(
                    &[&scope_tag],
                    &format!("run {}", cmd::score_set(&rt.sys("q"), rt.var(), 1)),
                ));
            }
            Some(Policy::Concurrent) | None => {}
        }
        f.cmd(cmd::summon_marker_run(rt.at, &rt.id(&format!("{p}.frame"))));
        f.cmd(ret1.clone());
        self.emit_fn(rt.names.id(&format!("{p}.new")), f);

        // `.frame`: as the new marker.
        let mut f = Function::new();
        f.comment(&format!("{}: as the new frame of a call.", u.what));
        f.cmd(rt.call("sys/frame/init"));
        if u.policy.is_some() {
            f.cmd(cmd::tag_add("@s", &scope_tag));
        }
        let lock = rt.tag("lock");
        if self.chooses > 0 {
            if locks {
                f.cmd(cmd::tag_add("@s", &lock));
            } else {
                // A call a locking one waits for is inside the lock too.
                for l in rt.inherit_lock() {
                    f.cmd(l);
                }
            }
        }
        f.cmd(cmd::score_set("@s", &rt.obj("unit"), index[key]));
        f.cmd(cmd::score_set("@s", &rt.obj("pc"), 1));
        // The params, as far as the body reads them: into their places on the frame.
        for (name, slot) in &u.params {
            let args = match slot {
                super::Slot::Var(h, _) | super::Slot::Ent(h) | super::Slot::AnyEnt(h) => {
                    vec![(name.clone(), h.clone())]
                }
                super::Slot::OptVar(h, set, _) => {
                    vec![
                        (name.clone(), h.clone()),
                        (format!("{name}.set"), set.clone()),
                    ]
                }
                super::Slot::Elem | super::Slot::Player | super::Slot::Other(_) => vec![],
            };
            for (arg, h) in args {
                let Some(i) = fr.regs.iter().position(|r| *r == h) else {
                    continue;
                };
                let a = rt.names.arg(p, &arg);
                f.cmd(cmd::score_op(
                    "@s",
                    &rt.names.reg_obj(i + 1),
                    "=",
                    &a.name,
                    &a.obj,
                ));
            }
        }
        if u.policy == Some(Policy::Queued) {
            f.cmd(cmd::when(
                &cmd::matches(&rt.sys("q"), rt.var(), "1"),
                &cmd::return_run(&rt.call("sys/frame/hold")),
            ));
        }
        f.comment("Runs at once, up to its first wait.");
        f.cmd(cmd::return_run(&rt.call(&format!("{p}.resume"))));
        self.emit_fn(rt.names.id(&format!("{p}.frame")), f);

        // `.resume`: as the frame.
        let mut f = Function::new();
        f.comment(&format!(
            "{}: resumes a call, as its frame: its variables in, the piece, then what it waits for.",
            u.what
        ));
        let cuts = self.link.cuts;
        let st = format!("{}:rt", rt.names.ns);
        if cuts {
            // A chain of its own: a cut of the code that started it doesn't stop this piece.
            f.cmd(cmd::storage_append(&st, "stack", "{}"));
            f.cmd(cmd::store_in_storage(
                &st,
                "stack[-1].chain",
                &cmd::score_get(&rt.sys("chain"), rt.var()),
            ));
            f.cmd(cmd::score_add(&rt.sys("chains"), rt.var(), 1));
            f.cmd(cmd::score_op(
                &rt.sys("chain"),
                rt.var(),
                "=",
                &rt.sys("chains"),
                rt.var(),
            ));
            f.cmd(rt.put("chain", "chain"));
        }
        rt.load(&mut f, &fr.regs);
        f.cmd(rt.take("pid", "pid"));
        f.cmd(rt.take("pc", "pc"));
        if fr.chooses {
            let h = rt.names.var(p, "#fid");
            f.cmd(cmd::score_op(&h.name, &h.obj, "=", "@s", &rt.obj("fid")));
        }
        f.cmd(rt.call(&format!("{p}.go")));
        if cuts {
            f.cmd(format!(
                "execute unless score {} {v} matches 0 if score {} {v} = {} {v} run {}",
                rt.sys("cut"),
                rt.sys("cutchain"),
                rt.sys("chain"),
                rt.call("sys/cut/end"),
                v = rt.var()
            ));
            f.cmd(cmd::score_reset("@s", &rt.obj("chain")));
        }
        f.cmd(rt.call(&format!("{p}.after")));
        if cuts {
            f.cmd(cmd::store_result(
                &rt.sys("chain"),
                rt.var(),
                &format!("data get storage {st} stack[-1].chain"),
            ));
            f.cmd(cmd::storage_remove(&st, "stack[-1]"));
        }
        f.cmd(ret1.clone());
        self.emit_fn(rt.names.id(&format!("{p}.resume")), f);

        // `.again`: its question shown again to the caller of a locking function.
        let shows: Vec<(crate::script::flow::Blk, crate::script::flow::Blk)> = self
            .question_shows
            .iter()
            .filter(|(path, ..)| path == p)
            .map(|(_, poll, show)| (*poll, *show))
            .collect();
        if !shows.is_empty() {
            let mut f = Function::new();
            f.comment(&format!(
                "{}: as a frame waiting for an answer, its question again for the caller #sys.spid.",
                u.what
            ));
            rt.load(&mut f, &fr.regs);
            let h = rt.names.var(p, "#fid");
            f.cmd(cmd::score_op(&h.name, &h.obj, "=", "@s", &rt.obj("fid")));
            f.cmd(rt.take("qf", "fid"));
            f.cmd(rt.take("qpc", "pc"));
            f.cmd(format!(
                "execute as {} {} run {}",
                cmd::ALL_PLAYERS,
                cmd::compare("@s", &rt.obj("pid"), "=", &rt.sys("spid"), rt.var()),
                rt.call(&format!("{p}.again2"))
            ));
            f.cmd(ret1.clone());
            self.emit_fn(rt.names.id(&format!("{p}.again")), f);
            let mut f = Function::new();
            f.comment(&format!(
                "{}: as the caller: the question, unless they were shown it in the last second.",
                u.what
            ));
            f.cmd(rt.call("sys/q/fresh"));
            for (poll, show) in shows {
                let pc = fr
                    .pcs
                    .iter()
                    .find(|(_, id)| id.path == format!("{p}.b{poll}"))
                    .map(|(pc, _)| *pc);
                let Some(pc) = pc else { continue };
                f.cmd(format!(
                    "execute if score {} {v} matches 1 if score {} {v} matches {pc} run {}",
                    rt.sys("qok"),
                    rt.sys("qpc"),
                    rt.call(&format!("{p}.b{show}")),
                    v = rt.var()
                ));
            }
            f.cmd(ret1.clone());
            self.emit_fn(rt.names.id(&format!("{p}.again2")), f);
        }

        // `.go`: the piece, as the player who started the call (as the frame if they left).
        let mut f = Function::new();
        f.comment(&format!(
            "{}: the piece runs as the player who started the call, if still online.",
            u.what
        ));
        f.cmd(format!(
            "execute as {} {} at @s run {}",
            cmd::ALL_PLAYERS,
            cmd::compare("@s", &rt.obj("pid"), "=", &rt.sys("pid"), rt.var()),
            cmd::return_run(&rt.call(&format!("{p}.pcs")))
        ));
        f.cmd(cmd::return_run(&rt.call(&format!("{p}.pcs"))));
        self.emit_fn(rt.names.id(&format!("{p}.go")), f);

        // `.pcs`: the piece at #sys.pc.
        let cases: Vec<(i32, String)> = fr
            .pcs
            .iter()
            .map(|(pc, id)| (*pc, cmd::call(&id.to_string())))
            .collect();
        let pcs = self.dispatch(
            &format!("{p}.pcs"),
            &rt.sys("pc"),
            rt.var(),
            &cases,
            &[],
            &[
                // A resume point this version of the datapack doesn't have: end the call.
                cmd::score_set(&rt.sys("status"), rt.var(), FINISHED),
                ret0.clone(),
            ],
            &format!("{}: the piece at the call's resume point.", u.what),
        );
        self.emit_fn(rt.names.id(&format!("{p}.pcs")), pcs);

        // `.after`: what the piece yielded for.
        let mut f = Function::new();
        f.comment(&format!(
            "{}: as the frame, after a piece: what does the call wait for?",
            u.what
        ));
        f.cmd(cmd::when(&rt.dead(), &ret0));
        let status = |s: i32, what: &str| {
            cmd::when(
                &cmd::matches(&rt.sys("status"), rt.var(), &s.to_string()),
                &cmd::return_run(&rt.call(what)),
            )
        };
        if fr.sleeps {
            f.cmd(status(SLEEP, &format!("{p}.sleep")));
        }
        if fr.polls {
            f.cmd(status(RETRY, "sys/frame/poll"));
        }
        if !fr.calls.is_empty() {
            f.cmd(status(CALL, &format!("{p}.call")));
        }
        if !fr.pars.is_empty() {
            f.cmd(status(PARALLEL, &format!("{p}.par")));
        }
        let done = if u.policy == Some(Policy::Queued) {
            format!("{p}.done")
        } else {
            "sys/frame/done".into()
        };
        f.cmd(cmd::return_run(&rt.call(&done)));
        self.emit_fn(rt.names.id(&format!("{p}.after")), f);

        // `.sleep`: `wait`, dialogue lines, the first check of a `wait until`.
        let mut f = Function::new();
        f.comment(&format!(
            "{}: the call sleeps #sys.ticks ticks, then resumes at #sys.pc.",
            u.what
        ));
        rt.save(&mut f, &fr.regs);
        f.cmd(rt.put("pc", "pc"));
        f.cmd(cmd::store_result("@s", &rt.obj("wake"), &cmd::gametime()));
        f.cmd(cmd::score_op(
            "@s",
            &rt.obj("wake"),
            "+=",
            &rt.sys("ticks"),
            rt.var(),
        ));
        f.cmd(ret1.clone());
        if fr.sleeps {
            self.emit_fn(rt.names.id(&format!("{p}.sleep")), f);
        }

        // `.call`: wait for a callee on a frame of its own.
        if !fr.calls.is_empty() {
            let mut pre = Vec::new();
            let mut g = Function::new();
            rt.save(&mut g, &fr.regs);
            pre.extend(g.lines().iter().cloned());
            pre.push(rt.put("pc", "pc"));
            pre.push(cmd::score_reset("@s", &rt.obj("wake")));
            pre.push(cmd::score_set("@s", &rt.obj("join"), 1));
            pre.push(rt.take("spid", "pid"));
            pre.push(rt.take("caller", "fid"));
            let cases: Vec<(i32, String)> = fr
                .calls
                .iter()
                .filter_map(|(pc, callee)| {
                    let cu = self.units.get(callee)?;
                    Some((*pc, rt.call(&format!("{}.new", cu.path))))
                })
                .collect();
            let f = self.dispatch(
                &format!("{p}.call"),
                &rt.sys("pc"),
                rt.var(),
                &cases,
                &pre,
                std::slice::from_ref(&ret0),
                &format!(
                    "{}: as the frame, calls a function that waits and waits for it (the callee's arguments are set).",
                    u.what
                ),
            );
            self.emit_fn(rt.names.id(&format!("{p}.call")), f);
        }

        // `.par`: the branches of a `parallel`, each on a frame of its own.
        if !fr.pars.is_empty() {
            let mut pre = Vec::new();
            let mut g = Function::new();
            rt.save(&mut g, &fr.regs);
            pre.extend(g.lines().iter().cloned());
            pre.push(rt.put("pc", "pc"));
            pre.push(cmd::score_reset("@s", &rt.obj("wake")));
            pre.push(rt.take("spid", "pid"));
            pre.push(rt.take("caller", "fid"));
            let mut cases = Vec::new();
            for (n, (pc, branches)) in fr.pars.iter().enumerate() {
                let id = format!("{p}.par{}", n + 1);
                let mut g = Function::new();
                g.comment(&format!(
                    "{}: start the {} branches.",
                    u.what,
                    branches.len()
                ));
                g.cmd(cmd::score_set("@s", &rt.obj("join"), branches.len() as i32));
                for b in branches {
                    g.cmd(cmd::score_set(&rt.sys("bpc"), rt.var(), *b));
                    g.cmd(cmd::summon_marker_run(
                        rt.at,
                        &rt.id(&format!("{p}.newbranch")),
                    ));
                }
                g.cmd(ret1.clone());
                self.emit_fn(rt.names.id(&id), g);
                cases.push((*pc, rt.call(&id)));
            }
            let f = self.dispatch(
                &format!("{p}.par"),
                &rt.sys("pc"),
                rt.var(),
                &cases,
                &pre,
                std::slice::from_ref(&ret0),
                &format!(
                    "{}: as the frame, runs the branches of a `parallel` and waits for all.",
                    u.what
                ),
            );
            self.emit_fn(rt.names.id(&format!("{p}.par")), f);
            let mut f = Function::new();
            f.comment(&format!(
                "{}: as the new frame of a `parallel` branch, with a copy of the call's variables.",
                u.what
            ));
            f.cmd(rt.call("sys/frame/init"));
            if self.chooses > 0 {
                // A branch of a call inside a lock is inside it too.
                for l in rt.inherit_lock() {
                    f.cmd(l);
                }
            }
            f.cmd(cmd::score_set("@s", &rt.obj("unit"), index[key]));
            f.cmd(rt.put("pc", "bpc"));
            rt.save(&mut f, &fr.regs);
            f.cmd(cmd::return_run(&rt.call("sys/frame/ready")));
            self.emit_fn(rt.names.id(&format!("{p}.newbranch")), f);
        }

        // `.done` of a queued function: the next call in line.
        if u.policy == Some(Policy::Queued) {
            let n = queued[&u.scope];
            let deq = rt.sys(&format!("deq.{n}"));
            let mut f = Function::new();
            f.comment(&format!(
                "{}: as a frame whose call ended: remove it, tell its caller, and start the next call in line.",
                u.what
            ));
            f.cmd(rt.take("ret", "caller"));
            f.cmd(cmd::score_set(&deq, rt.var(), 0));
            f.cmd(format!(
                "execute if entity @s[tag={scope_tag}] run {}",
                cmd::score_set(&deq, rt.var(), 1)
            ));
            f.cmd(rt.call("sys/frame/free"));
            f.cmd(cmd::when(
                &cmd::matches(&rt.sys("ret"), rt.var(), "1.."),
                &rt.call("sys/frame/return"),
            ));
            f.cmd(cmd::when(
                &cmd::matches(&deq, rt.var(), "1"),
                &rt.call(&format!("{}.dequeue", u.scope)),
            ));
            f.cmd(ret1);
            self.emit_fn(rt.names.id(&format!("{p}.done")), f);
        }
    }

    /// `<scope>.dequeue`: the oldest frame waiting in a queued function's line gets its turn.
    fn frame_dequeue(&mut self, rt: &Rt<'_>, scope: &str, n: usize) {
        let tag = rt.names.scope_tag(scope);
        let q = rt.tag("q");
        let min = rt.sys("min");
        let mut f = Function::new();
        f.comment(
            "A call of this `queued` function ended: the oldest one in line (lowest id) runs.",
        );
        f.cmd(cmd::score_set(&rt.sys(&format!("deq.{n}")), rt.var(), 0));
        f.cmd(cmd::score_set(&min, rt.var(), i32::MAX));
        f.cmd(rt.as_frames(
            &[&tag, &q],
            &format!(
                "run {}",
                cmd::score_op(&min, rt.var(), "<", "@s", &rt.obj("fid"))
            ),
        ));
        f.cmd(rt.as_frames(
            &[&tag, &q],
            &format!(
                "{} run {}",
                cmd::compare("@s", &rt.obj("fid"), "=", &min, rt.var()),
                rt.call("sys/frame/dequeued")
            ),
        ));
        f.cmd(cmd::return_value(1));
        self.emit_fn(rt.names.id(&format!("{scope}.dequeue")), f);
    }

    /// A function running `return run <command>` for the case of `holder obj` that matches;
    /// `pre` first, `fallback` when none does. More than [`DISPATCH_FAN`] cases split by range
    /// into functions `<path>.d<lo>-<hi>`, so a lookup costs a few tests per level.
    #[allow(clippy::too_many_arguments)]
    fn dispatch(
        &mut self,
        path: &str,
        holder: &str,
        obj: &str,
        cases: &[(i32, String)],
        pre: &[String],
        fallback: &[String],
        comment: &str,
    ) -> Function {
        let mut f = Function::new();
        f.comment(comment);
        for l in pre {
            f.cmd(l.clone());
        }
        let mut cases = cases.to_vec();
        cases.sort_by_key(|(v, _)| *v);
        if cases.len() <= DISPATCH_FAN {
            for (v, c) in &cases {
                f.cmd(cmd::when(
                    &cmd::matches(holder, obj, &v.to_string()),
                    &cmd::return_run(c),
                ));
            }
        } else {
            let per = cases.len().div_ceil(DISPATCH_FAN);
            for group in cases.chunks(per) {
                let (lo, hi) = (group[0].0, group[group.len() - 1].0);
                let sub = format!("{path}.d{lo}-{hi}");
                let g = self.dispatch(&sub, holder, obj, group, &[], fallback, comment);
                self.emit_fn(self.names.id(&sub), g);
                f.cmd(cmd::when(
                    &cmd::matches(holder, obj, &format!("{lo}..{hi}")),
                    &cmd::return_run(&cmd::call(&self.names.id(&sub).to_string())),
                ));
            }
        }
        for l in fallback {
            f.cmd(l.clone());
        }
        f
    }
}
