//! What `scripts/net-server.sh` runs on the real server (docs/SCRIPT.md, "The server run"): a map
//! with generated programs and the command facts in its datapack, the console lines that run them,
//! and what the simulator says comes out.
//!
//! Two rounds. In the first each program runs alone, 45 ticks after the one before; in the second
//! they all overlap. A difference only in the second is the shared frame runtime's.
//!
//! There are no players on that server, so every program is run by the server, and none of them
//! draws at random.

use std::fmt::Write;
use std::path::Path;

use super::facts::{self, FACTS, OBJECTIVE};
use super::generate;
use super::judge::{Case, FIRST_LOAD_TICKS, Load, Verdict, done, judge, loaded, with_map};
use super::program::{Act, Expr, Program, TICKS};
use crate::datapack::ResourceId;
use crate::reference::Rolls;
use crate::script::names::fn_path;
use crate::script::sim::Sim;

/// How far apart programs start in the two rounds, in ticks.
const APART: u64 = 45;
const FRAME: &str = "minecraft:marker";
/// In the second round this many start in one tick.
const AT_ONCE: u64 = 10;

/// Whether it draws at random.
fn draws(p: &Program) -> bool {
    let mut d = false;
    let mut look = |e: &Expr| e.walk(&mut |e| d |= matches!(e, Expr::Pick(_) | Expr::Bin("~", ..)));
    for c in p.comps().flat_map(|c| &c.codes) {
        c.body
            .iter()
            .for_each(|s| s.walk(&mut |s| s.exprs().iter().for_each(|e| look(e))));
    }
    d
}

/// `count` programs the server can run: what compiles whole, ends, and stays well below the command
/// limit. Whether it is compiled *rightly* doesn't matter here, the simulator and the server must
/// agree either way.
fn runnable(seed: u64, count: usize) -> Vec<Program> {
    let mut out = Vec::new();
    for batch in 0..40 {
        let mut ps: Vec<Program> = (batch * 200..(batch + 1) * 200)
            .map(|n| generate::program(seed, n))
            .collect();
        ps.retain(|p| !draws(p));
        for p in &mut ps {
            p.runs.retain(|r| r.what != Act::Leave);
            p.runs.iter_mut().for_each(|r| r.who = None);
        }
        let verdicts = judge(&ps);
        let runs = |v: &Verdict| matches!(v, Verdict::Same | Verdict::Different(_));
        let ps: Vec<Program> = ps
            .into_iter()
            .zip(verdicts)
            .filter(|(_, v)| runs(v))
            .map(|(p, _)| p)
            .collect();
        let (ends, _) = with_map(&ps, 42, |ck, ex, c, _| {
            let mut base = loaded(ck, ex, c, Rolls::Low, Load::Reload);
            base.poison = None;
            let mut rest = base.clone();
            rest.run_ticks(TICKS);
            let ends = ps.iter().enumerate().map(|(i, p)| {
                let case = Case::new(ex, &format!("p{i}"), &p.runs, TICKS);
                let (_, s) = done(&base, &case);
                // (A `wait until` that never holds would count the server's ticks.)
                !s.cut_off && s.living(FRAME).len() == rest.living(FRAME).len()
            });
            ends.collect::<Vec<bool>>()
        });
        out.extend(ps.into_iter().zip(ends).filter(|(_, e)| *e).map(|(p, _)| p));
        if out.len() >= count {
            out.truncate(count);
            break;
        }
    }
    out
}

/// Writes it all into the folder `out`: `world/`, `layout.env`, `console.txt`, `expected.txt` and
/// the programs' source.
pub fn write(out: &Path, seed: u64, count: usize) {
    let programs = runnable(seed, count);
    std::fs::create_dir_all(out).unwrap();
    with_map(&programs, 42, |ck, ex, c, _| {
        let cases: Vec<Case> = programs
            .iter()
            .enumerate()
            .map(|(i, p)| Case::new(ex, &format!("p{i}"), &p.runs, p.ticks))
            .collect();
        let id = |p: &str| ResourceId::new("facts", p).unwrap();
        let mut pack = c.pack.clone();
        let at = [
            f64::from(c.report.spawn.x) + 0.5,
            f64::from(c.report.spawn.y),
            f64::from(c.report.spawn.z) + 0.5,
        ];
        facts::install(&mut pack, "m", at);
        // A function per call, and one per round that schedules them all.
        let mut ends = Vec::new();
        for round in 1..=2 {
            let mut end = 0;
            for (i, case) in cases.iter().enumerate() {
                let start = 2 + match round {
                    1 => i as u64 * APART,
                    _ => i as u64 / AT_ONCE,
                };
                let inst = fn_path(&crate::reference::path(&case.inst));
                for (j, r) in case.runs.iter().enumerate() {
                    let Act::Call(f) = &r.what else { continue };
                    let name = format!("p{i}_{j}");
                    let g = pack.function_mut(id(&name));
                    if g.is_empty() {
                        g.cmd(format!("function m:{inst}/{f}"));
                    }
                    let t = start + r.tick;
                    pack.function_mut(id(&format!("round{round}")))
                        .cmd(format!("schedule function facts:{name} {t}t append"));
                }
                end = start + case.ticks + 5;
            }
            pack.function_mut(id(&format!("round{round}")))
                .cmd(format!("schedule function facts:done{round} {end}t append"));
            // What every state is in that very tick.
            let done = pack.function_mut(id(&format!("done{round}")));
            for (i, n) in cases.iter().flat_map(|c| &c.states) {
                done.cmd(format!(
                    "scoreboard players operation #{round}.{i}.{n} {OBJECTIVE} = #{i}.{n} m.state"
                ));
            }
            done.cmd(format!("say net:round{round}"));
            ends.push(end);
        }

        // Played in the simulator, the same way.
        let mut sim = Sim::new(&pack);
        sim.cuts_off = true;
        sim.lenient = true;
        // A true first load, as on the server; the facts are run once the chunks are there.
        sim.first_load("m:load", FIRST_LOAD_TICKS);
        sim.run_ticks(FIRST_LOAD_TICKS);
        let mut console = String::new();
        let mut expected = String::new();
        let mut read = |sim: &Sim, scores: &[(String, String)], label: &str| {
            let _ = writeln!(console, "say net:read {label}");
            for (h, o) in scores {
                let _ = writeln!(console, "scoreboard players get {h} {o}");
                let v = sim.score(h, o).map_or("unset".into(), |v| v.to_string());
                let _ = writeln!(expected, "{label} {h} {o} {v}");
            }
            let _ = writeln!(
                console,
                "say net:read_{label}_done\nWAIT net:read_{label}_done"
            );
            std::mem::take(&mut console)
        };
        let mut steps = String::new();
        for f in FACTS {
            let _ = writeln!(steps, "function facts:{}", f.name);
            sim.call(&format!("facts:{}", f.name), None);
        }
        sim.run_ticks(10);
        steps.push_str("schedule function facts:settled 10t append\nWAIT net:settled\n");
        let scores: Vec<(String, String)> = FACTS
            .iter()
            .flat_map(|f| f.scores())
            .map(|h| (h, OBJECTIVE.to_string()))
            .collect();
        steps.push_str(&read(&sim, &scores, "facts"));
        pack.function_mut(id("settled")).cmd("say net:settled");
        for (round, end) in ends.iter().enumerate() {
            let round = round + 1;
            let scores: Vec<(String, String)> = cases
                .iter()
                .flat_map(|c| &c.states)
                .map(|(i, n)| (format!("#{round}.{i}.{n}"), OBJECTIVE.to_string()))
                .collect();
            sim.call(&format!("facts:round{round}"), None);
            sim.run_ticks(*end);
            let _ = writeln!(
                steps,
                "function facts:round{round}\ntick sprint {}t\nWAIT net:round{round}",
                end + 20
            );
            steps.push_str(&read(&sim, &scores, &format!("round{round}")));
        }

        let files = crate::world::render(&c.world, &c.level, std::slice::from_ref(&pack), "world");
        files
            .unwrap()
            .replace_dir(&out.join("world"), crate::version::LEVEL_DAT_FILE)
            .unwrap();
        std::fs::write(out.join("layout.env"), c.report.env()).unwrap();
        std::fs::write(out.join("console.txt"), steps).unwrap();
        std::fs::write(out.join("expected.txt"), expected).unwrap();
        std::fs::write(
            out.join("programs.rml"),
            &ck.program.sources.get(crate::syntax::FileId(0)).text,
        )
        .unwrap();
    });
    println!(
        "{} programs, {} facts in {}",
        programs.len(),
        FACTS.len(),
        out.display()
    );
}
