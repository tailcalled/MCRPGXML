//! Periodic work (docs/SCRIPT.md, "Timers"): the region poll, spawners, entity checks, the
//! `on:tick` loops and the retry of changes waiting for chunks are self-renewing `schedule`
//! loops. Started together, they would all run on the same ticks, so the cost would come in
//! spikes. Instead:
//!
//! - **Buckets.** A job's list (one entry per region, spawner, watched element...) is split
//!   into buckets of about [`BUCKET_COST`] commands, at most one per tick of its period; each
//!   bucket is its own timer (`<job>/<i>`; a job of one bucket keeps its plain name). Each
//!   entry still runs once per period.
//! - **Offsets.** Each timer runs when the game time is its *phase* modulo its period. A job's
//!   buckets take successive phases from its *base*; bases are chosen job by job (the most
//!   frequent first, then the costliest) so that no two jobs' first buckets ever run on the
//!   same tick, and among those the one whose busiest tick (in the cycle of every period) is
//!   least busy ([`place`]).
//! - **Arming.** A timer is started by `<timer>.arm`-like lines: `sys/timer/delay` turns
//!   (`#sys.tphase`, `#sys.tperiod`) into the delay to the next tick of that phase (from
//!   `time query gametime`, so phases don't depend on when the pack loaded), and the timer's
//!   `.at` macro schedules it then. Load arms every timer; one that runs only on demand (the
//!   reactive retry) is armed by whoever needs it, through its `.arm` function. Once running,
//!   a timer renews itself `period` ticks later, which keeps its phase.
//!
//! Follow-ups of a player's action one tick later (the inventory poll, bound items, item
//! uses) are not periodic and keep their `1t` schedules.

use crate::datapack::{Function, ResourceId};
use crate::version::commands as cmd;

use super::Compiler;

/// About how many commands one bucket runs (a job is split until its buckets are about this
/// big, or it has one per tick of its period).
pub const BUCKET_COST: usize = 24;

/// The longest cycle the placement looks at (the least common multiple of the periods, if
/// smaller).
const CYCLE_CAP: u64 = 2400;

/// How many calls deep [`Compiler::entry_cost`] looks.
const COST_DEPTH: u32 = 3;

/// The storage the delay goes through to the `.at` macros: `<ns>:timers`, compound `at`.
const STORAGE: &str = "timers";

/// A periodic job, collected while compiling and placed at the end ([`Compiler::timers`]).
#[derive(Debug, Clone)]
pub struct Job {
    /// Function path (`sys/regions`); buckets are `<path>/<i>`.
    pub path: String,
    pub period: u32,
    /// The comment at the top of each bucket.
    pub what: String,
    /// The work, one entry per thing checked (lines that stay together, in one bucket).
    pub entries: Vec<Vec<String>>,
    /// Started by load (`false`: only when something arms it; one bucket).
    pub from_load: bool,
}

/// A placed timer: one bucket of a job.
#[derive(Debug, Clone, PartialEq)]
pub struct Timer {
    pub id: ResourceId,
    pub period: u32,
    /// The game time modulo `period` when it runs.
    pub phase: u32,
    pub from_load: bool,
}

/// Splits entries with these costs into at most `period` buckets of about [`BUCKET_COST`]
/// each, keeping their order: the entry indices of each bucket (none empty).
pub fn split(costs: &[usize], period: u32) -> Vec<Vec<usize>> {
    let total: usize = costs.iter().sum();
    let n = total
        .div_ceil(BUCKET_COST)
        .clamp(1, (period as usize).max(1))
        .min(costs.len().max(1));
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut before = 0usize;
    for (i, &c) in costs.iter().enumerate() {
        // The bucket the entry's middle falls in.
        let mid = 2 * before + c;
        let b = if total == 0 {
            i * n / costs.len().max(1)
        } else {
            (mid * n / (2 * total)).min(n - 1)
        };
        out[b].push(i);
        before += c;
    }
    out.retain(|b| !b.is_empty());
    out
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The cycle the placement looks at: the periods' least common multiple, at most
/// [`CYCLE_CAP`] (then an approximation for the periods that don't divide it).
fn cycle(periods: &[u32]) -> u64 {
    let mut l = 1u64;
    for &p in periods {
        let p = u64::from(p.max(1));
        l = l / gcd(l, p) * p;
        if l >= CYCLE_CAP {
            return CYCLE_CAP;
        }
    }
    l
}

/// Chooses each job's base phase: its buckets run at phases `base`, `base + 1`, ... (modulo
/// its period). `jobs` are (period, each bucket's cost). Jobs are placed the most frequent
/// first, then the costliest, then in the order given; each takes a base whose first tick no
/// other job's first bucket shares (if there is one left), and among those the one that
/// keeps the busiest tick of the cycle least busy (then the least busy ticks in all, then the
/// smallest base). Returns the bases in the order given.
pub fn place(jobs: &[(u32, Vec<usize>)]) -> Vec<u32> {
    let periods: Vec<u32> = jobs.iter().map(|(p, _)| (*p).max(1)).collect();
    let len = cycle(&periods);
    let mut load = vec![0usize; len as usize];
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by_key(|&j| {
        (
            periods[j],
            std::cmp::Reverse(jobs[j].1.iter().sum::<usize>()),
            j,
        )
    });
    let mut bases = vec![0u32; jobs.len()];
    let mut placed: Vec<(u64, u64)> = Vec::new();
    for j in order {
        let p = u64::from(periods[j]);
        let costs = &jobs[j].1;
        let free: Vec<u64> = (0..p)
            .filter(|&c| placed.iter().all(|&(q, b)| c % gcd(p, q) != b % gcd(p, q)))
            .collect();
        let candidates = if free.is_empty() {
            (0..p).collect()
        } else {
            free
        };
        let score = |c: u64| {
            let (mut peak, mut sum) = (0usize, 0usize);
            for (i, &w) in costs.iter().enumerate() {
                let phase = (c + i as u64) % p;
                let mut t = phase;
                while t < len {
                    peak = peak.max(load[t as usize] + w);
                    sum += load[t as usize];
                    t += p;
                }
            }
            (peak, sum, c)
        };
        let best = candidates
            .into_iter()
            .min_by_key(|&c| score(c))
            .unwrap_or(0);
        for (i, &w) in costs.iter().enumerate() {
            let mut t = (best + i as u64) % p;
            while t < len {
                load[t as usize] += w;
                t += p;
            }
        }
        placed.push((p, best));
        bases[j] = best as u32;
    }
    bases
}

impl Compiler<'_> {
    /// Adds a periodic job started by load.
    pub fn add_timer(&mut self, path: &str, period: u32, what: &str, entries: Vec<Vec<String>>) {
        if entries.is_empty() {
            return;
        }
        self.timer_jobs.push(Job {
            path: path.into(),
            period: period.max(1),
            what: what.into(),
            entries,
            from_load: true,
        });
    }

    /// Adds a job that runs only once something arms it (`<path>.arm`, see [`Self::arm_id`]),
    /// and then every `period` ticks while it arms itself again.
    pub fn add_armed_timer(&mut self, path: &str, period: u32, what: &str, lines: Vec<String>) {
        self.timer_jobs.push(Job {
            path: path.into(),
            period: period.max(1),
            what: what.into(),
            entries: vec![lines],
            from_load: false,
        });
    }

    /// The function that starts the on-demand timer at `path` at its next tick (it replaces
    /// an earlier schedule, so arming it again changes nothing).
    pub fn arm_id(&self, path: &str) -> ResourceId {
        self.names.id(&format!("{path}.arm"))
    }

    /// What an entry costs, roughly: its commands, and those of the functions they call (a
    /// few levels deep; every branch counted).
    fn entry_cost(&self, lines: &[String]) -> usize {
        lines.iter().map(|l| self.line_cost(l, COST_DEPTH)).sum()
    }

    fn line_cost(&self, line: &str, depth: u32) -> usize {
        let called = if depth == 0 {
            0
        } else {
            line.split_whitespace()
                .skip_while(|w| *w != "function")
                .nth(1)
                .and_then(|id| ResourceId::parse(id).ok())
                .and_then(|id| self.out.get(&id))
                .map_or(0, |f| {
                    f.lines()
                        .iter()
                        .filter(|l| !l.is_empty() && !l.starts_with('#'))
                        .map(|l| self.line_cost(l, depth - 1))
                        .sum()
                })
        };
        1 + called
    }

    /// Places every job ([`place`]) and emits the timers, their `.at` macros, the delay
    /// function and the load lines that start them.
    pub fn timers(&mut self) {
        let jobs = std::mem::take(&mut self.timer_jobs);
        if jobs.is_empty() {
            return;
        }
        let names = self.names.clone();
        let mut split_jobs: Vec<(u32, Vec<usize>)> = Vec::new();
        let mut buckets: Vec<Vec<Vec<usize>>> = Vec::new();
        for j in &jobs {
            let costs: Vec<usize> = j.entries.iter().map(|e| self.entry_cost(e)).collect();
            let b = if j.from_load {
                split(&costs, j.period)
            } else {
                vec![(0..j.entries.len()).collect()]
            };
            split_jobs.push((
                j.period,
                b.iter()
                    .map(|ix| ix.iter().map(|&i| costs[i]).sum())
                    .collect(),
            ));
            buckets.push(b);
        }
        let bases = place(&split_jobs);

        // The delay to a phase: (phase - now) mod period, 1..period ticks.
        let (now, phase, period) = (names.sys("tnow"), names.sys("tphase"), names.sys("tperiod"));
        let storage = names.id(STORAGE).to_string();
        let mut d = Function::new();
        d.comment("A timer's next run: the delay (1 to #sys.tperiod ticks) until the game time is #sys.tphase modulo #sys.tperiod.");
        d.cmd(cmd::store_result(&now.name, &now.obj, &cmd::gametime()));
        d.cmd(cmd::score_op(
            &now.name,
            &now.obj,
            "-=",
            &phase.name,
            &phase.obj,
        ));
        d.cmd(cmd::score_op(
            &now.name,
            &now.obj,
            "%=",
            &period.name,
            &period.obj,
        ));
        d.cmd(cmd::score_op(
            &period.name,
            &period.obj,
            "-=",
            &now.name,
            &now.obj,
        ));
        d.cmd(cmd::store_in_storage(
            &storage,
            "at.d",
            &cmd::score_get(&period.name, &period.obj),
        ));
        d.cmd(cmd::return_value(1));
        let delay = names.id("sys/timer/delay");
        self.emit_fn(delay.clone(), d);
        let arm_lines = |id: &ResourceId, t: &Timer| {
            vec![
                cmd::score_set(&phase.name, &phase.obj, t.phase as i32),
                cmd::score_set(&period.name, &period.obj, t.period as i32),
                cmd::call(&delay.to_string()),
                cmd::call_with_storage(
                    &names.id(&format!("{}.at", id.path)).to_string(),
                    &storage,
                    "at",
                ),
            ]
        };

        let mut load = Function::new();
        if jobs.iter().any(|j| j.from_load) {
            load.comment("Periodic work (docs/SCRIPT.md, \"Timers\"): each timer at its own tick.");
        }
        for ((j, b), base) in jobs.iter().zip(&buckets).zip(&bases) {
            let n = b.len();
            for (i, ix) in b.iter().enumerate() {
                let path = if n == 1 {
                    j.path.clone()
                } else {
                    format!("{}/{i}", j.path)
                };
                let id = names.id(&path);
                let t = Timer {
                    id: id.clone(),
                    period: j.period,
                    phase: (base + i as u32) % j.period,
                    from_load: j.from_load,
                };
                let mut f = Function::new();
                f.comment(&j.what);
                if n > 1 {
                    f.comment(&format!(
                        "Bucket {} of {n}: when the game time is {} modulo {}.",
                        i + 1,
                        t.phase,
                        t.period
                    ));
                }
                for &e in ix {
                    for l in &j.entries[e] {
                        f.cmd(l.clone());
                    }
                }
                if j.from_load {
                    f.cmd(cmd::schedule_replace(&id.to_string(), j.period));
                }
                f.cmd(cmd::return_value(1));
                self.emit_fn(id.clone(), f);
                let mut at = Function::new();
                at.comment(&format!("Runs {id} in `d` ticks (from sys/timer/delay)."));
                at.cmd(cmd::schedule_replace_macro(&id.to_string(), "d"));
                self.emit_fn(names.id(&format!("{path}.at")), at);
                if j.from_load {
                    for l in arm_lines(&id, &t) {
                        load.cmd(l);
                    }
                } else {
                    let mut a = Function::new();
                    a.comment(&format!(
                        "Starts {id} at its next tick ({} modulo {}).",
                        t.phase, t.period
                    ));
                    for l in arm_lines(&id, &t) {
                        a.cmd(l);
                    }
                    a.cmd(cmd::return_value(1));
                    self.emit_fn(self.arm_id(&path), a);
                }
            }
        }
        // Armed once the world is there, with the rest the load starts (docs/SCRIPT.md, "The
        // first load"): a timer's job may start a call.
        self.boot.extend(&load);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_keeps_order_and_balances() {
        // 100 commands over a period of 20: five buckets of about 24 (the target).
        let b = split(&[10; 10], 20);
        assert_eq!(
            b,
            vec![vec![0, 1], vec![2, 3], vec![4, 5], vec![6, 7], vec![8, 9]]
        );
        // At most one per tick of the period.
        assert_eq!(split(&[30; 8], 5).len(), 5);
        // Small lists stay whole.
        assert_eq!(split(&[3, 4], 20), vec![vec![0, 1]]);
        // A heavy entry doesn't leave an empty bucket behind.
        let b = split(&[100, 1, 1], 20);
        assert!(b.iter().all(|x| !x.is_empty()));
        assert_eq!(b.iter().map(Vec::len).sum::<usize>(), 3);
        assert!(split(&[], 20).is_empty());
    }

    #[test]
    fn place_gives_each_job_its_own_first_tick() {
        // A 5-tick job of five buckets, two 10-tick jobs, three 20-tick jobs and a 200-tick one.
        let jobs = vec![
            (5, vec![20; 5]),
            (10, vec![4]),
            (10, vec![2]),
            (20, vec![10, 10, 10]),
            (20, vec![8]),
            (20, vec![12, 12]),
            (200, vec![3]),
        ];
        let bases = place(&jobs);
        for a in 0..jobs.len() {
            for b in a + 1..jobs.len() {
                let g = gcd(u64::from(jobs[a].0), u64::from(jobs[b].0));
                assert_ne!(
                    u64::from(bases[a]) % g,
                    u64::from(bases[b]) % g,
                    "jobs {a} and {b} start on the same tick: {bases:?}"
                );
            }
        }
        // The peak is well below everything on one tick.
        let len = 200u64;
        let mut load = vec![0usize; len as usize];
        for ((p, costs), base) in jobs.iter().zip(&bases) {
            for (i, w) in costs.iter().enumerate() {
                let mut t = (u64::from(*base) + i as u64) % u64::from(*p);
                while t < len {
                    load[t as usize] += w;
                    t += u64::from(*p);
                }
            }
        }
        let peak = *load.iter().max().unwrap();
        assert!(peak <= 20 + 12 + 4, "peak {peak}: {load:?}");
        // Deterministic.
        assert_eq!(place(&jobs), bases);
    }

    #[test]
    fn cycle_is_the_lcm_up_to_the_cap() {
        assert_eq!(cycle(&[5, 10, 20, 200]), 200);
        assert_eq!(cycle(&[7, 11]), 77);
        assert_eq!(cycle(&[997, 991, 983]), CYCLE_CAP);
    }
}
