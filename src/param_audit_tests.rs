//! The param audit (docs/CHECKER.md, "Unread params"): every param the prelude declares for a
//! built-in element, and every placement property, must be read by the compiler somewhere,
//! or it would be accepted, type-checked and silently ignored (`layout=` on `<map>` was).
//!
//! **How reads are counted.** Under `cfg(test)`, [`Instance::attr`](crate::expand::Instance::attr) (the one way the
//! compiler reads an attribute of an expanded element: layout's `Attrs`, realize, items,
//! entities, spawners, terrain) and [`Instance::slot_in`](crate::expand::Instance::slot_in) (a child filling a param with
//! `slot=`, `<emerald slot="cost"/>`) record (element, attribute) per thread
//! (`expand::reads`). This test builds every example map and every `tests/maps/*.rml` probe
//! on its real terrain, with the datapack, and compares.
//!
//! **What counts as read without a record.** `children`: every element's children are walked
//! by layout and realize (the tree itself), never read by name. The fixed attributes (`ref`,
//! `id`, `slot`, `style`, `layout`, `on:*`) aren't params: the checker handles them (and
//! `native_layouts` already ties `layout=` to the layouts each element implements). Nothing
//! else is exempt: a param the checker or expansion consumes would have to be listed in
//! [`ALLOWED`] with the reason.
//!
//! [`ALLOWED`] lists params known to be unread, each with why and the BACKLOG item. An entry
//! that has since become read fails the test too, so the list can't rot. A param read only
//! on a branch no map takes is a missing probe: add a use of it to a probe map instead.

use std::collections::BTreeSet;

use crate::check::Origin;

/// Built-in params that no compiler code reads yet: (element, param, why). Placements are
/// listed under `placement`.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "block",
        "locked",
        "a locked container needs its lock written (minecraft-tech.md §15.6) together with `Prop.lock()`/`unlock()` at runtime, or Oswin's chest could never open (BACKLOG, \"Locked and looted containers\")",
    ),
    (
        "block",
        "loot",
        "`loot=\"marsh_trinkets\"` names loot the map would define; the language has no loot tables yet (BACKLOG, \"Locked and looted containers\")",
    ),
    (
        "placement",
        "approach",
        "styling the road into an area (`approach=\"boardwalk\"`, LANGUAGE.md §8) waits on road styles in the terrain (docs/TERRAIN.md: \"`approach` and `path` are ignored\"; BACKLOG, Terrain)",
    ),
];

/// Every map the audit builds, relative to the crate root.
fn maps() -> Vec<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out: Vec<_> = std::fs::read_dir(root.join("examples"))
        .unwrap()
        .map(|e| e.unwrap().path().join("map.rml"))
        .filter(|p| p.exists())
        .collect();
    out.sort();
    let mut probes: Vec<_> = std::fs::read_dir(root.join("tests/maps"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rml"))
        .collect();
    probes.sort();
    out.extend(probes);
    out
}

/// What the prelude declares: (element, param) for every native element and vanilla
/// signature, and (`placement`, name) for every placement property.
fn declared() -> BTreeSet<(String, String)> {
    let ck = crate::check::check_str("");
    let mut out = BTreeSet::new();
    for c in &ck.env.comps {
        let el = match c.origin {
            Origin::Native => c.name.clone(),
            Origin::Vanilla(r) => r.prefix().to_string(),
            _ => continue,
        };
        for p in &c.params {
            if p.name != "children" {
                out.insert((el.clone(), p.name.clone()));
            }
        }
    }
    for name in ck.env.placements.keys() {
        out.insert(("placement".into(), name.clone()));
    }
    out
}

/// Builds every map, recording what the compiler reads.
fn reads() -> BTreeSet<(String, String)> {
    crate::expand::reads::start();
    for path in maps() {
        let ck = crate::check::check_path(&path);
        assert_eq!(ck.errors(), 0, "{} doesn't check", path.display());
        if let Err(d) = crate::compile::compile(&ck, 0) {
            let errs: Vec<_> = d
                .iter()
                .filter(|d| d.is_error())
                .map(|d| &d.message)
                .collect();
            panic!("{} doesn't build: {errs:?}", path.display());
        }
    }
    crate::expand::reads::take()
}

#[test]
fn every_built_in_param_is_read() {
    let declared = declared();
    let reads = reads();
    let placements: BTreeSet<&str> = declared
        .iter()
        .filter(|(e, _)| e == "placement")
        .map(|(_, n)| n.as_str())
        .collect();
    let is_read = |el: &str, param: &str| {
        if el == "placement" {
            // A placement is read on whatever element carries it.
            reads
                .iter()
                .any(|(_, n)| n == param && placements.contains(param))
        } else {
            reads.contains(&(el.to_string(), param.to_string()))
        }
    };
    let allowed: BTreeSet<(&str, &str)> = ALLOWED.iter().map(|(e, p, _)| (*e, *p)).collect();
    let mut unread = Vec::new();
    for (el, p) in &declared {
        if !is_read(el, p) && !allowed.contains(&(el.as_str(), p.as_str())) {
            unread.push(format!("<{el}> `{p}`"));
        }
    }
    let mut stale = Vec::new();
    for (el, p, _) in ALLOWED {
        if is_read(el, p) {
            stale.push(format!("<{el}> `{p}` is read now: take it off ALLOWED"));
        }
        if !declared.contains(&(el.to_string(), p.to_string())) {
            stale.push(format!(
                "<{el}> `{p}` is no longer declared: take it off ALLOWED"
            ));
        }
    }
    assert!(
        unread.is_empty(),
        "declared in the prelude but read by no compiler code while building every example and probe (implement it, remove it, or add a probe that takes the branch reading it): {unread:#?}"
    );
    assert!(stale.is_empty(), "{stale:#?}");
}

/// The recorder only counts reads on the thread that started it, and `slot_in` counts the
/// parent's param.
#[test]
fn reads_are_recorded_per_element() {
    use crate::expand::Kind;
    crate::expand::reads::start();
    let ck =
        crate::check::check_str("component m() { <map title=\"t\"><area><chest/></area></map> }");
    assert_eq!(ck.errors(), 0);
    let root = crate::expand::expand_map(&ck, 0).root.unwrap();
    let chest = root
        .walk()
        .into_iter()
        .find(|n| matches!(&n.kind, Kind::Vanilla { id, .. } if id == "chest"))
        .unwrap()
        .clone();
    let _ = chest.attr("locked");
    let mut child = chest.clone();
    child.slot = Some("head".into());
    let _ = child.slot_in(&root);
    let got = crate::expand::reads::take();
    assert!(got.contains(&("block".into(), "locked".into())), "{got:?}");
    assert!(
        got.contains(&("component".into(), "head".into())),
        "{got:?}"
    );
    let _ = chest.attr("loot");
    assert!(crate::expand::reads::take().is_empty());
}
