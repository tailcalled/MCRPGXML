//! Fog (docs/SCRIPT.md, "Fog"; [`super::fog`], [`crate::fog`]): small maps through the whole
//! pipeline, the repaint run in the interpreter.

use std::collections::BTreeSet;

use super::retry::RETRY_TICKS;
use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};

fn try_build(src: &str) -> Result<Compiled, Vec<String>> {
    let checked = check_str(src);
    if checked.errors() > 0 {
        return Err(checked
            .program
            .diagnostics
            .iter()
            .map(|d| d.message.clone())
            .collect());
    }
    compile(&checked, 0).map_err(|d| d.into_iter().map(|d| d.message).collect())
}

fn build(src: &str) -> Compiled {
    let c = try_build(src).unwrap_or_else(|e| panic!("{e:#?}"));
    assert!(c.diagnostics.is_empty(), "{:#?}", c.diagnostics);
    c
}

/// A map `m` with two areas (`lane` with the attributes given, then a plain one), and `members`.
fn map(attrs: &str, members: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\" biome=\"plains\">
        <area ref=\"lane\" length={{40}} {attrs}><oak_sign side=\"left\"/></area>
        <area length={{20}}/>
    </map>
    {members}
}}
"
    )
}

const MURK: &str = "state murk: int = 0;
    fn thicken() { murk = 6; }
    fn deepen() { murk = 8; }
    fn lift() { murk = 0; }";

/// The boxes `fillbiome` paints for the area `lane` (from its pieces' `.base` functions), by
/// piece.
fn pieces(c: &Compiled) -> Vec<Vec<[i32; 6]>> {
    let mut out = Vec::new();
    for i in 0.. {
        let Some((_, f)) = c
            .pack
            .functions()
            .find(|(id, _)| id.to_string() == format!("m:m/map/lane.fog.p{i}.base"))
        else {
            break;
        };
        let boxes = f
            .lines()
            .iter()
            .filter(|l| l.starts_with("fillbiome "))
            .map(|l| {
                let n: Vec<i32> = l
                    .split(' ')
                    .skip(1)
                    .take(6)
                    .map(|v| v.parse().unwrap())
                    .collect();
                [n[0], n[1], n[2], n[3], n[4], n[5]]
            })
            .collect();
        out.push(boxes);
    }
    out
}

/// The biome every cell of `boxes` has in the interpreter, if they all have the same.
fn painted(s: &Sim, boxes: &[[i32; 6]]) -> Option<String> {
    let mut seen = BTreeSet::new();
    for b in boxes {
        for x in b[0].div_euclid(4)..=b[3].div_euclid(4) {
            for y in b[1].div_euclid(4)..=b[4].div_euclid(4) {
                for z in b[2].div_euclid(4)..=b[5].div_euclid(4) {
                    seen.insert(s.biomes.get(&(x, y, z)).cloned().unwrap_or_default());
                }
            }
        }
    }
    (seen.len() == 1).then(|| seen.into_iter().next().unwrap())
}

fn sim(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    s.call("m:load", None);
    s.run_ticks(2);
    s
}

fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m/map/lane.fog.{name}"), "m.state")
}

#[test]
fn a_map_without_fog_has_no_biomes() {
    for attrs in ["", "fog={0.0} dark={0.06}"] {
        let c = build(&map(attrs, ""));
        assert_eq!(c.pack.biomes().count(), 0, "{attrs}");
        assert_eq!(c.pack.biome_tags().count(), 0, "{attrs}");
        assert!(c.report.notes.is_empty(), "{attrs}");
        assert!(!c.report.summary().contains("note:"));
        assert!(!c.report.env().contains("FOG"));
        assert!(c.pack.functions().all(|(id, _)| !id.path.contains(".fog.")));
        let files = c.files("w").unwrap();
        assert!(files.paths().all(|p| !p.contains("worldgen")), "{attrs}");
    }
}

#[test]
fn a_fixed_fog_is_painted_when_built() {
    let c = build(&map("fog={0.5} dark={0.25}", ""));
    // One biome per base and pair of steps: 0.5 is step 4, 0.25 step 2.
    let ids: Vec<String> = c.pack.biomes().map(|(id, _)| id.to_string()).collect();
    assert!(!ids.is_empty());
    assert!(
        ids.iter()
            .all(|i| i.starts_with("m:fog/") && i.ends_with("/f4_d2")),
        "{ids:?}"
    );
    let (_, at, base) = &c.report.fog[0];
    let painted = c.world.biome_name(c.world.get_biome(*at));
    assert_eq!(
        painted,
        format!("m:fog/{}/f4_d2", base.trim_start_matches("minecraft:"))
    );
    // The plain area beside it isn't.
    let (_, lo, _) = c.report.areas.last().unwrap().clone();
    let beside = c.world.biome_name(c.world.get_biome(lo.offset(2, 1, 2)));
    assert!(!beside.contains("fog"), "{beside}");
    // The note, once; nothing to do at runtime.
    assert_eq!(c.report.notes, [crate::fog::NOTE]);
    assert_eq!(
        c.report
            .summary()
            .matches("note: this map defines biomes (for fog)")
            .count(),
        1
    );
    assert!(c.pack.functions().all(|(id, _)| !id.path.contains(".fog.")));
    // Its tag holds the base and the variant.
    let (_, values) = c.pack.biome_tags().next().unwrap();
    assert_eq!(values.len(), 2);
    assert!(values[0].starts_with("minecraft:"));
}

#[test]
fn a_constant_outside_zero_to_one_is_an_error() {
    let e = try_build(&map("fog={1.5}", "")).unwrap_err();
    assert!(
        e.iter()
            .any(|m| m.contains("`<area>`'s `fog` is 1.50; it goes from 0.0 (clear) to 1.0")),
        "{e:#?}"
    );
}

#[test]
fn fog_that_follows_the_state_is_repainted_a_few_chunks_a_tick() {
    let c = build(&map("fog={murk / 8.0} dark={murk / 16.0}", MURK));
    // Every pair of steps but (0, 0), per base: 80.
    let per_base = c.pack.biomes().count() / c.pack.biome_tags().count();
    assert_eq!(per_base, 80);
    let ps = pieces(&c);
    assert!(ps.len() > 3, "{} pieces", ps.len());
    let all: Vec<[i32; 6]> = ps.iter().flatten().copied().collect();
    let base = c.report.fog[0]
        .2
        .trim_start_matches("minecraft:")
        .to_string();
    let v = |f: u8, d: u8| format!("m:fog/{base}/f{f}_d{d}");

    let mut s = sim(&c);
    // Built clear: nothing repainted on load.
    assert_eq!(st(&s, "gen"), Some(0));
    assert!(s.biomes.is_empty());
    // 6/8 is step 6, 6/16 step 3; the repaint starts the next tick, two chunks a tick.
    s.call("m:m/thicken", None);
    assert_eq!(
        (st(&s, "f"), st(&s, "d"), st(&s, "gen")),
        (Some(6), Some(3), Some(1))
    );
    s.run_ticks(1);
    let done = ps
        .iter()
        .filter(|b| painted(&s, b) == Some(v(6, 3)))
        .count();
    assert_eq!(done, 2);
    // A later change while it runs wins: every piece ends with the latest steps.
    s.call("m:m/deepen", None);
    s.run_ticks(ps.len() as u64);
    assert_eq!(painted(&s, &all), Some(v(8, 4)));
    assert_eq!(st(&s, "pending"), Some(0));
    // Back to clear: the base biome.
    s.call("m:m/lift", None);
    s.run_ticks(ps.len() as u64);
    assert_eq!(painted(&s, &all), Some(format!("minecraft:{base}")));
}

#[test]
fn a_chunk_that_isnt_loaded_is_repainted_once_it_is() {
    let c = build(&map("fog={murk / 8.0}", MURK));
    let ps = pieces(&c);
    let base = c.report.fog[0]
        .2
        .trim_start_matches("minecraft:")
        .to_string();
    let mut s = sim(&c);
    let far = ps.last().unwrap()[0];
    let chunk = (far[0].div_euclid(16), far[2].div_euclid(16));
    s.unloaded_chunks.insert(chunk);
    s.call("m:m/thicken", None);
    s.run_ticks(ps.len() as u64);
    let want = format!("m:fog/{base}/f6_d0");
    assert_eq!(painted(&s, &ps[0]), Some(want.clone()));
    assert_ne!(painted(&s, ps.last().unwrap()), Some(want.clone()));
    assert_eq!(st(&s, "pending"), Some(1));
    // The retry finds it loaded.
    s.unloaded_chunks.clear();
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert_eq!(painted(&s, ps.last().unwrap()), Some(want));
    assert_eq!(st(&s, "pending"), Some(0));
}

#[test]
fn an_area_inside_keeps_its_own_fog() {
    let src = "component m() {
    <map title=\"T\" biome=\"plains\">
        <area ref=\"outer\" length={60} fog={0.5}>
            <area ref=\"inner\" side=\"right\" length={12} fog={1.0}><oak_sign/></area>
        </area>
    </map>
}
";
    let c = build(src);
    let at = |name: &str| {
        c.report
            .fog
            .iter()
            .find(|(p, ..)| p.ends_with(name))
            .map(|(_, at, _)| *at)
            .unwrap()
    };
    let name = |p| c.world.biome_name(c.world.get_biome(p)).to_string();
    assert!(
        name(at("/inner")).ends_with("/f8_d0"),
        "{}",
        name(at("/inner"))
    );
    assert!(
        name(at("/outer")).ends_with("/f4_d0"),
        "{}",
        name(at("/outer"))
    );
}

#[test]
fn a_fog_that_chooses_between_values_gets_only_their_biomes() {
    // Both read `lit`: two pairs of steps, (6, 4) and (0, 0), so one biome per base.
    let c = build(&map(
        "fog={if lit { 0.0 } else { 0.75 }} dark={if lit { 0.0 } else { 0.5 }}",
        "state lit: bool = false;\n    fn light() { lit = true; }",
    ));
    let ids: Vec<String> = c.pack.biomes().map(|(id, _)| id.to_string()).collect();
    assert_eq!(ids.len(), c.pack.biome_tags().count(), "{ids:?}");
    assert!(ids.iter().all(|i| i.ends_with("/f6_d4")), "{ids:?}");
    // Built in the gloom, and lifted by the state.
    let base = c.report.fog[0]
        .2
        .trim_start_matches("minecraft:")
        .to_string();
    let ps = pieces(&c);
    let all: Vec<[i32; 6]> = ps.iter().flatten().copied().collect();
    let mut s = sim(&c);
    s.call("m:m/light", None);
    s.run_ticks(ps.len() as u64);
    assert_eq!(painted(&s, &all), Some(format!("minecraft:{base}")));
}
