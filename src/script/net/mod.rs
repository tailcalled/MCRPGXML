//! The safety net of the script compiler (docs/SCRIPT.md, "The safety net"): small programs, run by
//! the reference interpreter (`crate::reference`) and, compiled, by the simulator
//! ([`super::sim`]), have to do the same. It knows nothing of how the compiler works, only the
//! names it promises ([`poison`]).
//!
//! - Random programs ([`generate`]), compared by [`judge`], made small by [`shrink`].
//! - Kept programs ([`kept`]): `tests/scripts/*.rml`.
//! - Hand-written tests of what programs can't say ([`by_hand`]).
//! - The real server ([`server`], [`facts`]): `scripts/net-server.sh`.

mod by_hand;
mod facts;
mod generate;
mod judge;
mod kept;
pub mod poison;
mod program;
mod server;
mod shrink;

use std::collections::BTreeMap;

use judge::{Verdict, judge};

/// **The switch.** The decided semantics (docs/proposals/script-ir.md, "Decisions") need the new
/// compiler. Until it is there, programs the compiler gets wrong don't fail the suite; the tests
/// say how many there are (`cargo test net:: -- --nocapture`). The rewrite sets this to `true`:
/// then everything in this folder has to pass, the files with a `// todo:` line too.
pub const REWRITTEN: bool = false;

/// Runs `test` with room for deep recursion.
fn roomy<T: Send + 'static>(test: impl FnOnce() -> T + Send + 'static) -> T {
    let t = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(test);
    match t.unwrap().join() {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e),
    }
}

/// A test the current compiler can't pass: it counts once [`REWRITTEN`] is set.
fn once_rewritten(what: &str, test: impl FnOnce() + Send + 'static) {
    if REWRITTEN {
        return roomy(test);
    }
    let t = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(test);
    let passed = t.unwrap().join().is_ok();
    println!(
        "{what}: {}",
        if passed {
            "passes already"
        } else {
            "fails for now"
        }
    );
}

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |s| s.parse().unwrap())
}

/// Programs per map.
const BATCH: u64 = 200;

/// `RML_NET_COUNT` random programs (200) from the stream `RML_NET_SEED` (1). What fails is made
/// small and shown, `RML_NET_SHRINK` (3) of them. `RML_NET_AVOID` is a list of texts (`wait;&&`):
/// programs whose source has one of them are left out.
#[test]
fn generated_programs_do_what_they_mean() {
    roomy(|| {
        let (count, seed) = (env("RML_NET_COUNT", 200), env("RML_NET_SEED", 1));
        let avoid = std::env::var("RML_NET_AVOID").unwrap_or_default();
        let avoid: Vec<&str> = avoid.split(';').filter(|w| !w.is_empty()).collect();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
        let mut failed = Vec::new();
        for first in (0..count).step_by(BATCH as usize) {
            let mut numbers: Vec<u64> = (first..count.min(first + BATCH)).collect();
            numbers.retain(|n| {
                let s = generate::program(seed, *n).source("p");
                !avoid.iter().any(|w| s.contains(w))
            });
            let programs: Vec<_> = numbers
                .iter()
                .map(|n| generate::program(seed, *n))
                .collect();
            for ((p, v), n) in programs.iter().zip(judge(&programs)).zip(numbers) {
                *counts.entry(v.kind()).or_default() += 1;
                if let Verdict::Invalid(w) = &v {
                    println!("not a program ({n} of stream {seed}): {w}");
                }
                if let Verdict::Unsupported(w) = &v {
                    let first = w.lines().next().unwrap_or("");
                    let reason = first.rsplit("warning: ").next().unwrap_or(first);
                    *reasons.entry(reason.to_string()).or_default() += 1;
                }
                if v.fails() {
                    failed.push((n, p.clone(), v));
                }
            }
        }
        println!("{count} programs of stream {seed}: {counts:?}");
        for (r, n) in &reasons {
            println!("  left out {n} times: {r}");
        }
        let show = std::env::var("RML_NET_SHRINK").is_ok() || REWRITTEN;
        let show = if show { env("RML_NET_SHRINK", 3) } else { 0 };
        // What is wrong rather than missing first.
        failed.sort_by_key(|(_, _, v)| matches!(v, Verdict::Unsupported(_)));
        for (n, p, v) in failed.iter().take(show as usize) {
            let (p, v) = shrink::shrink(p, v);
            let text = match &v {
                Verdict::Different(w) | Verdict::Unsupported(w) | Verdict::Crashed(w) => w,
                _ => unreachable!(),
            };
            println!(
                "--- program {n} of stream {seed}, shrunk ({}): {text}\n{}{}{}",
                v.kind(),
                p.script(),
                program::MOOD,
                p.source("p")
            );
        }
        assert!(
            !REWRITTEN || failed.is_empty(),
            "{} of {count} programs fail (shrunk ones above)",
            failed.len()
        );
        // The net itself works: some pass, few can't be judged.
        assert!(counts.get("same").copied().unwrap_or(0) > 0);
        let of = |k: &str| counts.get(k).copied().unwrap_or(0) as u64;
        assert!(of("skipped") * 10 < count, "too many can't be judged");
        // (The checker knows what a test made of an optional value, the generator doesn't.)
        assert!(of("invalid") * 50 < count, "too many aren't programs");
    });
}

/// Every program in `tests/scripts` (docs/SCRIPT.md, "Kept programs").
#[test]
fn kept_programs_do_what_they_say() {
    roomy(|| {
        let kept = kept::all();
        let mut bad = Vec::new();
        let mut later = Vec::new();
        for (k, v) in kept.iter().zip(kept::judge_all(&kept)) {
            match (v == Verdict::Same, &k.todo) {
                (true, None) => {}
                (true, Some(_)) if REWRITTEN => {}
                (true, Some(t)) => bad.push(format!("{} passes: no longer todo: {t}", k.name)),
                (false, Some(_)) if !REWRITTEN => later.push(format!("{}: {v:?}", k.name)),
                (false, _) => bad.push(format!("{}: {v:?}", k.name)),
            }
        }
        println!(
            "{} kept programs, {} fail for now:",
            kept.len(),
            later.len()
        );
        later.iter().for_each(|l| println!("  {l}"));
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    });
}

/// Writes what `scripts/net-server.sh` runs into `RML_NET_OUT`.
#[test]
#[ignore = "run by scripts/net-server.sh"]
fn write_server_run() {
    roomy(|| {
        let out = std::env::var("RML_NET_OUT").expect("RML_NET_OUT: the folder to write");
        let (count, seed) = (env("RML_NET_COUNT", 300), env("RML_NET_SEED", 1));
        server::write(std::path::Path::new(&out), seed, count as usize);
    });
}
