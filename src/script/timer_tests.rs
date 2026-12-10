//! Periodic work (docs/SCRIPT.md, "Timers"): every timer has its own tick offset, long lists
//! are split into buckets on successive ticks, and the most commands any one tick runs stays
//! low (measured on the lamplighter).

use super::sim::Sim;
use crate::compile::{Compiled, compile};
use crate::world::Entity;

fn entities(c: &Compiled) -> Vec<&Entity> {
    c.world
        .chunks()
        .flat_map(|(_, ch)| ch.entities().iter())
        .collect()
}

/// Every timer the pack starts (from load or an `.arm` function): (timer function, period,
/// phase), read from the lines that arm it.
fn timers(c: &Compiled) -> Vec<(String, u32, u32)> {
    let mut out = Vec::new();
    for (_, f) in c.pack.functions() {
        let l = f.lines();
        for i in 0..l.len().saturating_sub(3) {
            let num = |line: &str, what: &str| -> Option<u32> {
                line.strip_prefix("scoreboard players set #sys.")?
                    .strip_prefix(what)?
                    .rsplit(' ')
                    .next()?
                    .parse()
                    .ok()
            };
            let (Some(phase), Some(period)) = (num(&l[i], "tphase "), num(&l[i + 1], "tperiod "))
            else {
                continue;
            };
            let at = l[i + 3]
                .strip_prefix("function ")
                .and_then(|r| r.split(".at with").next())
                .expect("the timer's .at")
                .to_string();
            out.push((at, period, phase));
        }
    }
    out.sort();
    out
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The job a timer belongs to: its function path without the bucket number.
fn job(timer: &str) -> &str {
    match timer.rsplit_once('/') {
        Some((j, b)) if b.parse::<u32>().is_ok() => j,
        _ => timer,
    }
}

/// The lamplighter in the interpreter with its entities and one player, its load run and
/// `warm` ticks passed (the player placed, regions entered, the start handlers done); the
/// commands run on each of the next `n` ticks (the tick function and every timer).
fn lamplighter_costs(c: &Compiled, warm: u64, n: u64) -> Vec<usize> {
    let mut s = Sim::new(&c.pack);
    for e in entities(c) {
        let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
        s.add_entity(&e.id, &e.tags, &data);
    }
    let ns = "last_lamplighter";
    s.tick_fns = vec![format!("{ns}:tick")];
    s.call(&format!("{ns}:load"), None);
    s.join("alex");
    s.run_ticks(warm);
    s.tick_cost.clear();
    for _ in 0..n {
        let due: Vec<String> = s
            .scheduled
            .iter()
            .filter(|(t, _)| *t <= s.tick + 1)
            .map(|(_, f)| f.clone())
            .collect();
        s.run_ticks(1);
        if std::env::var("TIMER_DEBUG").is_ok() {
            eprintln!("{} {} {due:?}", s.tick, s.tick_cost.last().unwrap());
        }
    }
    s.tick_cost.clone()
}

#[test]
fn lamplighter_timers_each_start_on_their_own_tick_and_spread_the_work() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let checked = crate::check::check_path(&path);
    let c = compile(&checked, 0).unwrap_or_else(|d| panic!("{d:?}"));

    // Every periodic job is armed, and no two jobs' first buckets run on the same tick.
    let ts = timers(&c);
    let ns = "last_lamplighter";
    for want in [
        "sys/regions",
        "sys/spawners",
        "sys/ent/watch",
        "sys/ent/init",
        "sys/ent/tick5",
        "sys/ent/tick200",
        "sys/reactive/retry",
    ] {
        assert!(
            ts.iter().any(|(t, ..)| job(t) == format!("{ns}:{want}")),
            "{want} has no timer: {ts:?}"
        );
    }
    let mut firsts: Vec<(&str, u32, u32)> = Vec::new();
    for (t, period, phase) in &ts {
        if !firsts.iter().any(|(j, ..)| *j == job(t)) {
            firsts.push((job(t), *period, *phase));
        }
    }
    for (i, a) in firsts.iter().enumerate() {
        for b in &firsts[i + 1..] {
            let g = gcd(a.1, b.1);
            assert_ne!(a.2 % g, b.2 % g, "{a:?} and {b:?} start on the same tick");
        }
    }
    // No periodic `schedule` outside the timers: every other one is a next-tick follow-up or
    // a particle wave's later step (once, `append`: docs/SCRIPT.md, "Particles").
    for (id, f) in c.pack.functions() {
        for l in f.lines() {
            if let Some(i) = l.find("schedule function ") {
                let rest = &l[i..];
                let ok = rest.ends_with(" 1t replace")
                    || (rest.contains(".wave") && rest.ends_with("t append"))
                    || l.starts_with('$')
                    || ts
                        .iter()
                        .any(|(t, ..)| rest.starts_with(&format!("schedule function {t} ")));
                assert!(ok, "{id}: a schedule outside the timers: {l}");
            }
        }
    }

    // The most commands on any one tick of a 200-tick cycle, with every spawner, watched
    // mob and region running (the interpreter's selectors find everything): before the
    // timers were staggered, the 20-tick ticks ran 535 (559 with tick200).
    let costs = lamplighter_costs(&c, 400, 200);
    let peak = costs.iter().max().copied().unwrap_or(0);
    let total: usize = costs.iter().sum();
    eprintln!(
        "lamplighter, 200 ticks: peak {peak} commands on one tick, {total} in all ({:.1} a tick)",
        total as f64 / 200.0
    );
    // The budget is 400 (user, 2026-12-10): the shades' particles every 5 ticks need room, and
    // a server manages far more commands a tick than this.
    assert!(peak < 400, "peak {peak}: {costs:?}");
    // Most ticks are close to the average.
    let mut sorted = costs.clone();
    sorted.sort_unstable();
    let p95 = sorted[sorted.len() * 95 / 100];
    assert!(
        p95 <= 2 * total / costs.len(),
        "95th percentile {p95}: {costs:?}"
    );
}
