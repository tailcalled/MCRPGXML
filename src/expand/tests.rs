//! Expansion tests: the evaluator (reference values), property precedence, provenance,
//! seeded randomness (determinism and stability under edits), templating and reactivity.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path as FsPath, PathBuf};

use super::value::{Fixed, Read, Value};
use super::*;
use crate::check::{Checked, check};
use crate::syntax::load_with;

pub(super) fn checked(main: &str) -> Checked {
    let files: BTreeMap<PathBuf, String> = [("main.rml", main)]
        .iter()
        .map(|(p, t)| (PathBuf::from(p), t.to_string()))
        .collect();
    let std_dir = crate::syntax::loader::normalize(&crate::syntax::loader::std_dir());
    let mut read = move |p: &FsPath| {
        if p.starts_with(&std_dir) {
            return std::fs::read_to_string(p);
        }
        files
            .get(p)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found"))
    };
    let c = check(load_with(FsPath::new("main.rml"), &mut read));
    assert_eq!(
        c.errors(),
        0,
        "check errors:\n{}",
        c.program.render_diagnostics()
    );
    c
}

/// Expands the map component of `main` with `seed`; no expansion errors allowed.
pub(super) fn expand_seed(main: &str, seed: u64) -> Instance {
    let c = checked(main);
    let e = expand_map(&c, seed);
    let errs: Vec<String> = e
        .diagnostics
        .iter()
        .map(|d| d.render(&c.program.sources))
        .collect();
    assert!(errs.is_empty(), "expansion errors:\n{}", errs.join("\n"));
    e.root.expect("a root")
}

pub(super) fn expand(main: &str) -> Instance {
    expand_seed(main, 0)
}

/// The expansion errors of `main`, rendered.
pub(super) fn expand_errors(main: &str) -> Vec<String> {
    let c = checked(main);
    let e = expand_map(&c, 0);
    e.diagnostics
        .iter()
        .map(|d| d.render(&c.program.sources))
        .collect()
}

pub(super) fn node<'t>(root: &'t Instance, path: &str) -> &'t Instance {
    let p = Path(path.split('/').map(String::from).collect());
    root.find(&p).unwrap_or_else(|| {
        let all: Vec<String> = root.walk().iter().map(|n| n.path.to_string()).collect();
        panic!("no node `{path}`; have:\n{}", all.join("\n"))
    })
}

pub(super) fn attr(n: &Instance, name: &str) -> Value {
    n.attr(name)
        .unwrap_or_else(|| panic!("no attr `{name}` on {}", n.path))
        .value
        .clone()
}

fn real(s: &str) -> Value {
    Value::Real(Fixed::parse(s).expect("real"))
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

/// A map placing `body` inside an area, plus extra declarations.
pub(super) fn map_with(decls: &str, body: &str) -> String {
    format!(
        "{decls}\ncomponent m() {{\n<map title=\"T\">\n<area>\n{body}\n</area>\n</map>\nstate on_: bool = false;\n}}\n"
    )
}

// ===================== the evaluator =====================

#[test]
fn evaluator_reference_values() {
    let decls = r#"
enum Mood { calm, grim }
inherit property gloom: real = 0.25;
component probe(
    a: real = 0.33 * 0.5,
    b: int = -7 / 2,
    c: int = -7 % 3,
    d: real = 1 + 0.5,
    e: text = "n={7 % 3}, g={gloom}",
    f: bool = 3 > 2 && !false,
    g: duration = (2 + 1) * 1s,
    h: real = if gloom > 0.2 { 1.0 } else { 0.0 },
    i: Mood = "grim",
    j: Block = palette.wall,
    k: [int] = [1, 2 * 3],
    l: real = 1.0 / 3.0,
    m: bool = Mood.calm == "calm",
    n: duration = 1m30s / 4,
) -> Prop {
    fn build(box: Box) { }
}
"#;
    let root = expand(&map_with(decls, "<probe/>"));
    let p = node(&root, "m/map/area/probe");
    assert_eq!(attr(p, "a"), real("0.16")); // 0.165 rounds down
    assert_eq!(attr(p, "b"), Value::Int(-4)); // floor, like scoreboards
    assert_eq!(attr(p, "c"), Value::Int(2));
    assert_eq!(attr(p, "d"), real("1.5"));
    assert_eq!(attr(p, "e"), text("n=1, g=0.25"));
    assert_eq!(attr(p, "f"), Value::Bool(true));
    assert_eq!(attr(p, "g"), Value::Duration(60));
    assert_eq!(attr(p, "h"), real("1.0"));
    assert_eq!(
        attr(p, "i"),
        Value::Enum {
            ty: "Mood".into(),
            variant: "grim".into()
        }
    );
    assert_eq!(
        attr(p, "j"),
        Value::Id {
            kind: crate::version::registries::RegistryKind::Block,
            id: "oak_planks".into()
        }
    );
    assert_eq!(
        attr(p, "k"),
        Value::List(vec![Value::Int(1), Value::Int(6)])
    );
    assert_eq!(attr(p, "l"), real("0.33"));
    assert_eq!(attr(p, "m"), Value::Bool(true));
    assert_eq!(attr(p, "n"), Value::Duration(450));
}

#[test]
fn sines_and_cosines_in_degrees() {
    let decls = r#"
component probe(
    a: real = sin(30.0),
    b: real = cos(60),
    c: real = sin(45.0),
    d: real = cos(-90.0),
    e: real = sin(1000.5),
    f: real = 24.0 * cos(22.5),
) -> Prop {
    fn build(box: Box) { }
}
"#;
    let root = expand(&map_with(decls, "<probe/>"));
    let p = node(&root, "m/map/area/probe");
    assert_eq!(attr(p, "a"), real("0.5"));
    assert_eq!(attr(p, "b"), real("0.5"));
    assert_eq!(attr(p, "c"), real("0.71"));
    assert_eq!(attr(p, "d"), real("0"));
    // 1000.5 degrees is 280.5: sin = -0.98329...
    assert_eq!(attr(p, "e"), real("-0.98"));
    // 24 * 0.92 (cos 22.5 = 0.92388, in hundredths).
    assert_eq!(attr(p, "f"), real("22.08"));
    // The same in runtime code, folded when the map is compiled.
    assert_eq!(Fixed::sin_cos(Fixed(-3000), false), Fixed(-50));
    assert_eq!(Fixed::sin_cos(Fixed(18000), true), Fixed(-100));
}

#[test]
fn text_is_verbatim_and_adjacent_strings_join_with_nothing() {
    let decls = r#"
component note(n: int, children: text) {
    <written_book title="Page {n},  of {n + 1}"><page>{children}</page></written_book>
}
"#;
    let body = r#"<chest><note n={2}>
            "The fog "
            "came in.\nIt  stayed."
        </note><book><lore>"Find "  "it."</lore></book></chest>"#;
    let root = expand(&map_with(decls, body));
    let book = node(&root, "m/map/area/chest/note/written_book");
    assert_eq!(attr(book, "title"), text("Page 2,  of 3"));
    let page = node(&root, "m/map/area/chest/note/written_book/page");
    assert_eq!(
        page.children[0].kind,
        Kind::Text(text("The fog came in.\nIt  stayed."))
    );
    // Text children of a native element join into one text node.
    let lore = node(&root, "m/map/area/chest/book/lore");
    assert_eq!(lore.children.len(), 1);
    assert_eq!(lore.children[0].kind, Kind::Text(text("Find it.")));
}

#[test]
fn division_by_zero_is_an_error() {
    let decls = "component z(n: int = 1 / 0) -> Prop { fn build(box: Box) { } }";
    let errs = expand_errors(&map_with(decls, "<z/>"));
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(
        errs[0].contains("division by zero in `1 / 0`"),
        "{}",
        errs[0]
    );
}

// ===================== properties =====================

const STYLES: &str = r#"
inherit property gloom: real = 0.0;
style base { wear: 0.1, moss: 0.1, clutter: 0.1 }
style derived extends base { moss: 0.2 }
style other { clutter: 0.3, wear: 0.3 }
component reader(seen: real = wear) -> Prop { fn build(box: Box) { } }
"#;

#[test]
fn property_precedence_own_attrs_then_later_styles_then_extends() {
    // wear: base 0.1, other 0.3 (later style wins), own attribute 0.9 wins over both.
    // moss: derived overrides its base. clutter: other wins over base.
    let body = r#"<group style={[derived, other]} wear={0.9}><reader/></group>"#;
    let root = expand(&map_with(STYLES, body));
    let g = node(&root, "m/map/area/group");
    let p = |n: &str| g.prop(n).unwrap_or_else(|| panic!("no prop {n}")).clone();
    assert_eq!(p("wear").value, real("0.9"));
    assert_eq!(p("wear").how, Provenance::Written);
    assert_eq!(p("moss").value, real("0.2"));
    assert_eq!(
        p("moss").how,
        Provenance::Style {
            style: "derived".into(),
            declared_in: "derived".into()
        }
    );
    assert_eq!(p("clutter").value, real("0.3"));
    assert_eq!(
        p("clutter").how,
        Provenance::Style {
            style: "other".into(),
            declared_in: "other".into()
        }
    );
}

#[test]
fn styles_through_extends_name_the_declaring_style() {
    let body = r#"<group style={derived}><reader/></group>"#;
    let root = expand(&map_with(STYLES, body));
    let g = node(&root, "m/map/area/group");
    assert_eq!(
        g.attr("wear").map(|a| a.from.clone()),
        Some(Provenance::Style {
            style: "derived".into(),
            declared_in: "base".into()
        })
    );
}

#[test]
fn inherited_properties_reach_inside_components_and_closer_wins() {
    let body = r#"
        <group wear={0.5}>
            <reader/>
            <group wear={0.7}><reader/></group>
        </group>"#;
    let root = expand(&map_with(STYLES, body));
    let outer = node(&root, "m/map/area/group/reader");
    assert_eq!(attr(outer, "seen"), real("0.5"));
    let inner = node(&root, "m/map/area/group/group/reader");
    assert_eq!(attr(inner, "seen"), real("0.7"));
    // Provenance of the inherited value, as seen from the reader.
    let w = inner.prop("wear").expect("wear");
    assert_eq!(
        w.provenance_at(&inner.path),
        Provenance::Inherited {
            from: Path(
                "m/map/area/group/group"
                    .split('/')
                    .map(String::from)
                    .collect()
            ),
            how: Box::new(Provenance::Written)
        }
    );
    // Untouched properties keep their declared default.
    let g = inner.prop("gloom").expect("gloom");
    assert_eq!(g.provenance_at(&inner.path), Provenance::PropertyDefault);
}

#[test]
fn children_inherit_where_placed_but_belong_to_their_author() {
    // `<reader/>` is written in m's markup but placed inside `box_`'s group (wear 0.6).
    let decls = format!(
        "{STYLES}\ncomponent box_(children: [Prop] = []) {{ <group wear={{0.6}}>{{children}}</group> }}"
    );
    let root = expand(&map_with(&decls, "<box_><reader/></box_>"));
    let r = node(&root, "m/map/area/box_/group/reader");
    assert_eq!(attr(r, "seen"), real("0.6"));
    assert_eq!(r.owner.to_string(), "m");
    let g = node(&root, "m/map/area/box_/group");
    assert_eq!(g.owner.to_string(), "m/map/area/box_");
}

#[test]
fn property_names_read_the_components_own_value() {
    // The example from docs/EXPANSION.md, Q1: inside `c`, `wear` means c's own value where it
    // was placed (0.1), whatever its inner elements and their styles set.
    let decls = format!(
        "{STYLES}\nstyle worn {{ wear: 0.9 }}\ncomponent c() {{ <group wear={{0.5}}><group style={{worn}} moss={{wear}} clutter={{wear + 0.01}}><reader/></group></group> }}"
    );
    let root = expand(&map_with(&decls, "<c wear={0.1}/>"));
    let inner = node(&root, "m/map/area/c/group/group");
    assert_eq!(attr(inner, "moss"), real("0.1"));
    assert_eq!(attr(inner, "clutter"), real("0.11"));
    // What flows down is unchanged: the inner group's own wear (from its style) reaches the
    // reader, whose param default reads the reader's own instance properties (Q2).
    assert_eq!(
        inner.prop("wear").map(|p| p.value.clone()),
        Some(real("0.9"))
    );
    let r = node(&root, "m/map/area/c/group/group/reader");
    assert_eq!(attr(r, "seen"), real("0.9"));
    // A style entry reads the applying component's value too.
    let decls = format!(
        "{STYLES}\nstyle follow {{ moss: wear }}\ncomponent c() {{ <group wear={{0.7}}><group style={{follow}}/></group> }}"
    );
    let root = expand(&map_with(&decls, "<c wear={0.2}/>"));
    let g = node(&root, "m/map/area/c/group/group");
    assert_eq!(attr(g, "moss"), real("0.2"));
    // Template conditions read it as well.
    let decls = format!(
        "{STYLES}\ncomponent c() {{ <group wear={{0.9}}>{{% if wear > 0.5 %}}<barrel/>{{% else %}}<chest/>{{% endif %}}</group> }}"
    );
    let root = expand(&map_with(&decls, "<c/>"));
    assert!(node(&root, "m/map/area/c/group/chest").kind != Kind::Switch);
}

// ===================== provenance =====================

#[test]
fn param_provenance_written_default_slot_children() {
    let decls = r#"
component sign_post(label: text = "Road", sign: Prop, children: [Prop] = []) {
    <group>{sign}{children}</group>
}
"#;
    let body = r#"<sign_post label="North"><oak_sign slot="sign"/><barrel/><barrel/></sign_post>
                  <sign_post><oak_sign slot="sign"/></sign_post>"#;
    let root = expand(&map_with(decls, body));
    let a = node(&root, "m/map/area/sign_post");
    let from = |n: &Instance, k: &str| n.attr(k).map(|a| a.from.clone());
    assert_eq!(from(a, "label"), Some(Provenance::Written));
    assert_eq!(from(a, "sign"), Some(Provenance::Slot));
    assert_eq!(from(a, "children"), Some(Provenance::Children));
    assert!(matches!(attr(a, "children"), Value::Markup(b) if b.n == 2));
    let b = node(&root, "m/map/area/sign_post#2");
    assert_eq!(from(b, "label"), Some(Provenance::Default));
    assert_eq!(attr(b, "label"), text("Road"));
    assert!(
        b.attr("children").is_none(),
        "an empty default isn't listed"
    );
    // The slotted sign is placed by `{sign}` and no longer names a slot.
    let s = node(&root, "m/map/area/sign_post/group/oak_sign");
    assert_eq!(s.slot, None);
    let barrels: Vec<String> = node(&root, "m/map/area/sign_post/group")
        .children
        .iter()
        .map(|c| c.path.0.last().cloned().unwrap_or_default())
        .collect();
    assert_eq!(barrels, ["oak_sign", "barrel", "barrel#2"]);
}

#[test]
fn a_slot_filled_inside_an_if_is_the_params_value() {
    let decls = r#"
component sign_post(sign: Prop, children: [Prop] = []) {
    <group>{sign}{children}</group>
}
"#;
    // Reactive: the param is the `{% if %}` (a switch where the param is placed), the barrel
    // stays a child.
    let body = r#"<sign_post>{% if on_ %}<oak_sign slot="sign"/>{% else %}<birch_sign slot="sign"/>{% endif %}<barrel/></sign_post>"#;
    let root = expand(&map_with(decls, body));
    let a = node(&root, "m/map/area/sign_post");
    assert_eq!(
        a.attr("sign").map(|x| x.from.clone()),
        Some(Provenance::Slot)
    );
    let g = node(&root, "m/map/area/sign_post/group");
    let kids: Vec<String> = g
        .children
        .iter()
        .map(|c| c.path.0.last().cloned().unwrap_or_default())
        .collect();
    assert_eq!(kids, ["if", "barrel"]);
    assert_eq!(g.children[0].kind, Kind::Switch);
    node(&root, "m/map/area/sign_post/group/if/case1/oak_sign");
    // Known when compiled: just the chosen element.
    let body = r#"<sign_post>{% if 1 > 2 %}<oak_sign slot="sign"/>{% else %}<birch_sign slot="sign"/>{% endif %}</sign_post>"#;
    let root = expand(&map_with(decls, body));
    node(&root, "m/map/area/sign_post/group/birch_sign");
}

#[test]
fn random_picks_are_recorded() {
    let decls =
        "component r(h: int = 3~5, s: text = \"a\" | \"b\") -> Prop { fn build(box: Box) { } }";
    let root = expand(&map_with(decls, "<r/>"));
    let r = node(&root, "m/map/area/r");
    let h = r.attr("h").expect("h");
    assert_eq!(h.from, Provenance::Default);
    assert_eq!(h.picks.len(), 1);
    assert_eq!(h.picks[0].expr, "3~5");
    assert_eq!(h.picks[0].result, h.value.to_string());
    let s = r.attr("s").expect("s");
    assert_eq!(s.picks[0].expr, "\"a\" | \"b\"");
}

// ===================== randomness =====================

const RANDOM: &str = r#"
component rock(size: int = 1~1000, kind: text = "a" | "b" | "c" | "d") -> Prop {
    fn build(box: Box) { }
}
"#;

fn picks_of(root: &Instance) -> BTreeMap<String, (Value, Value)> {
    rocks(root).into_iter().collect()
}

/// Every rock's (size, kind), in traversal order, with its path.
fn rocks(root: &Instance) -> Vec<(String, (Value, Value))> {
    root.walk()
        .into_iter()
        .filter(|n| matches!(&n.kind, Kind::Component { name, .. } if name == "rock"))
        .map(|n| (n.path.to_string(), (attr(n, "size"), attr(n, "kind"))))
        .collect()
}

/// The rocks' (size, kind) in traversal order.
fn rock_draws(root: &Instance) -> Vec<(Value, Value)> {
    rocks(root).into_iter().map(|(_, v)| v).collect()
}

#[test]
fn same_sources_and_seed_give_identical_trees() {
    let src = map_with(
        RANDOM,
        "<rock/><rock/><rock/>{% for i in 0..2~6 %}<rock/>{% endfor %}",
    );
    assert_eq!(expand_seed(&src, 7), expand_seed(&src, 7));
    let a = picks_of(&expand_seed(&src, 7));
    let b = picks_of(&expand_seed(&src, 8));
    assert_ne!(a, b, "the seed changes the picks");
}

// Shuffle bags (docs/EXPANSION.md, "Randomness"): one bag per expression for the whole map,
// drawn in traversal order. These replace the old per-path tests ("editing one rock keeps the
// others' picks", "reordering named siblings keeps their picks"): under bags, the rocks share
// their params' bags, so a rock that stops drawing (or moves) shifts the later rocks' draws of
// that expression, and only those.

#[test]
fn editing_one_use_shifts_only_that_expressions_later_draws() {
    let before = map_with(RANDOM, "<rock/><barrel/><rock/><group><rock/></group>");
    // The first rock is now given a size (so it doesn't draw the default), and a sibling's
    // attribute changes.
    let after = map_with(
        RANDOM,
        "<rock size={5}/><barrel weight={2}/><rock/><group><rock/></group>",
    );
    let a = picks_of(&expand(&before));
    let b = picks_of(&expand(&after));
    assert_eq!(b["m/map/area/rock"].0, Value::Int(5));
    // `size`'s draws move up one rock: the next rock gets what the first one had.
    assert_eq!(b["m/map/area/rock#2"].0, a["m/map/area/rock"].0);
    assert_eq!(b["m/map/area/group/rock"].0, a["m/map/area/rock#2"].0);
    // `kind` is another expression: every rock keeps its kind.
    for (path, (_, kind)) in &a {
        assert_eq!(&b[path].1, kind, "{path}'s kind was redrawn");
    }
}

#[test]
fn editing_unrelated_elements_keeps_every_draw() {
    let body = "{% for i in 0..4 %}<rock/><barrel weight={1~20}/>{% endfor %}";
    let base = expand(&map_with(RANDOM, body));
    let counts = |root: &Instance| -> Vec<Value> {
        root.walk()
            .into_iter()
            .filter(|n| n.tag == "barrel")
            .map(|n| attr(n, "weight"))
            .collect()
    };
    // A changed barrel expression, an element added before everything, and a declaration
    // added above (moving every byte offset in the file) leave the rocks' draws alone.
    let edits = [
        map_with(RANDOM, &body.replace("1~20", "1~30")),
        map_with(RANDOM, &format!("<chest/>{body}")),
        map_with(&format!("style unused {{ wear: 0.5 }}\n{RANDOM}"), body),
    ];
    for (i, src) in edits.iter().enumerate() {
        let r = expand(src);
        assert_eq!(rocks(&r), rocks(&base), "edit {i} moved the rocks' draws");
        if i > 0 {
            assert_eq!(
                counts(&r),
                counts(&base),
                "edit {i} moved the barrels' draws"
            );
        }
    }
    // One more rock before the loop: the barrels keep their counts; the rocks' sequence of
    // draws is the same, each loop rock now getting the one after.
    let more = expand(&map_with(RANDOM, &format!("<rock/>{body}")));
    assert_eq!(counts(&more), counts(&base));
    assert_eq!(rock_draws(&more)[..4], rock_draws(&base)[..4]);
}

#[test]
fn draws_follow_traversal_order() {
    let a = rocks(&expand(&map_with(
        RANDOM,
        r#"<rock ref="big"/><rock/><rock id="tall"/>"#,
    )));
    let b = rocks(&expand(&map_with(
        RANDOM,
        r#"<rock id="tall"/><rock/><rock ref="big"/>"#,
    )));
    // Swapping the named rocks swaps their draws: the n-th rock placed gets the n-th draw.
    let names = |v: &[(String, (Value, Value))]| -> Vec<String> {
        v.iter().map(|(p, _)| p.clone()).collect()
    };
    assert_eq!(
        names(&a),
        ["m/map/area/big", "m/map/area/rock", "m/map/area/tall"]
    );
    assert_eq!(
        names(&b),
        ["m/map/area/tall", "m/map/area/rock", "m/map/area/big"]
    );
    let draws = |v: &[(String, (Value, Value))]| -> Vec<(Value, Value)> {
        v.iter().map(|(_, d)| d.clone()).collect()
    };
    assert_eq!(draws(&a), draws(&b));
}

#[test]
fn adding_a_loop_iteration_keeps_the_earlier_draws() {
    let src = |n: u32| {
        map_with(
            RANDOM,
            &format!("{{% for i in 0..{n} %}}<rock/><rock/>{{% endfor %}}<rock/>"),
        )
    };
    let a = rocks(&expand(&src(3)));
    let b = rocks(&expand(&src(4)));
    assert_eq!(a.len() + 2, b.len());
    // The six rocks of the first three iterations draw first, the same way; the rock after
    // the loop draws later in `b`, so it may differ.
    assert_eq!(a[..6], b[..6]);
    // Iterations are path levels of their own.
    let paths: Vec<&str> = a.iter().map(|(p, _)| p.as_str()).collect();
    assert!(paths.contains(&"m/map/area/i=2/rock#2"), "{paths:?}");
    assert!(paths.contains(&"m/map/area/rock"));
    // A second loop over the same variable gets its own level name.
    let c = picks_of(&expand(&map_with(
        RANDOM,
        "{% for i in 0..1 %}<rock/>{% endfor %}{% for i in 0..1 %}<rock/>{% endfor %}",
    )));
    let keys: Vec<&String> = c.keys().collect();
    assert_eq!(keys, ["m/map/area/i#2=0/rock", "m/map/area/i=0/rock"]);
}

#[test]
fn instances_share_a_bag_and_never_repeat_within_a_round() {
    let body = "{% for i in 0..20 %}<rock/>{% endfor %}";
    let draws = rock_draws(&expand(&map_with(RANDOM, body)));
    assert_eq!(draws.len(), 20);
    // `kind` has four alternatives: every round of four uses each once.
    for round in draws.chunks(4) {
        let mut kinds: Vec<String> = round.iter().map(|(_, k)| k.to_string()).collect();
        kinds.sort();
        assert_eq!(kinds, ["\"a\"", "\"b\"", "\"c\"", "\"d\""], "{draws:?}");
    }
    // `size` (1~1000) is banded: the first 16 rocks land in 16 different bands.
    let mut bands: Vec<i32> = draws[..16]
        .iter()
        .map(|(s, _)| match s {
            Value::Int(n) => (n - 1) * 16 / 1000,
            v => panic!("{v}"),
        })
        .collect();
    bands.sort();
    assert_eq!(bands, (0..16).collect::<Vec<i32>>());
}

#[test]
fn chance_in_a_loop_draws_independently() {
    // An independent draw per iteration: about half hit (mean 100, sd 7; bounds over 4 sd),
    // the same for the same seed, and another seed gives other hits.
    let body = "{% for i in 0..200 %}{% if chance(0.5) %}<barrel/>{% endif %}{% endfor %}";
    let src = map_with("", body);
    let paths = |seed| -> Vec<String> {
        node(&expand_seed(&src, seed), "m/map/area")
            .children
            .iter()
            .map(|c| c.path.to_string())
            .collect()
    };
    let a = paths(0);
    assert!((70..=130).contains(&a.len()), "{} hits of 200", a.len());
    assert_eq!(a, paths(0));
    assert_ne!(a, paths(1));
}

// ===================== templating =====================

#[test]
fn for_and_compile_time_if_expand_inline() {
    let body = r#"{% for i in 1..=3 %}
            {% if i == 2 %}<barrel/>{% elif i == 3 %}<chest/>{% else %}<composter/>{% endif %}
        {% endfor %}"#;
    let root = expand(&map_with("", body));
    let kids: Vec<String> = node(&root, "m/map/area")
        .children
        .iter()
        .map(|c| c.path.to_string())
        .collect();
    assert_eq!(
        kids,
        [
            "m/map/area/i=1/composter",
            "m/map/area/i=2/barrel",
            "m/map/area/i=3/chest"
        ]
    );
}

#[test]
fn pick_keeps_one_branch_by_weight_and_leaves_no_node() {
    let body = "{% for i in 0..400 %}{% pick %}<barrel/>{% or weight 3 %}<chest/><chest/>{% or %}<composter/>{% endpick %}{% endfor %}";
    let root = expand(&map_with("", body));
    let area = node(&root, "m/map/area");
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for c in &area.children {
        // The pick vanished: its branch's nodes sit in the area, under a `pick` path level.
        assert_eq!(c.path.0[c.path.0.len() - 2], "pick", "{}", c.path);
        let note = c.note.as_deref().unwrap_or("");
        assert!(note.starts_with("from `{% pick %}` at main.rml:"), "{note}");
        *count.entry(c.tag.clone()).or_default() += 1;
    }
    // One bag of 5 tickets for every iteration: exactly 1/5, 3/5 and 1/5 of 400 picks (the
    // weight-3 branch has two chests).
    let (b, ch, co) = (count["barrel"], count["chest"], count["composter"]);
    assert_eq!((b, ch, co), (80, 480, 80), "{count:?}");
    let chest = area
        .children
        .iter()
        .find(|c| c.tag == "chest")
        .expect("a chest");
    assert!(
        chest
            .note
            .as_deref()
            .is_some_and(|n| n.ends_with("branch 2 of 3, weight 3 of 5")),
        "{:?}",
        chest.note
    );
}

#[test]
fn for_over_runtime_state_is_an_error() {
    // Read directly, it is a checker error; through a param, an expansion one.
    let src = r#"
component row(k: int) { <group>{% for i in 0..k %}<barrel/>{% endfor %}</group> }
component m() {
    <map title="T"><area><row k={n}/></area></map>
    state n: int = 2;
}
"#;
    let errs = expand_errors(src);
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].contains("runs at compile time"), "{}", errs[0]);
    assert!(errs[0].contains("state `n` of m"), "{}", errs[0]);
}

// ===================== reactivity =====================

#[test]
fn runtime_if_becomes_a_switch_with_every_branch() {
    let body = r#"{% if on_ %}<barrel/>{% elif false %}<chest/>{% else %}<composter/>{% endif %}"#;
    let root = expand(&map_with("", body));
    let sw = node(&root, "m/map/area/if");
    assert_eq!(sw.kind, Kind::Switch);
    let cases: Vec<(String, usize)> = sw
        .children
        .iter()
        .map(|c| {
            (
                c.path.0.last().cloned().unwrap_or_default(),
                c.children.len(),
            )
        })
        .collect();
    assert_eq!(cases, [("case1".into(), 1), ("else".into(), 1)]);
    let Kind::Case {
        cond: Some(Value::Runtime(r)),
    } = &sw.children[0].kind
    else {
        panic!("first case has a runtime condition");
    };
    assert_eq!(
        r.reads(),
        vec![Read::State {
            owner: "m".into(),
            name: "on_".into()
        }]
    );
}

#[test]
fn chance_and_ranges_with_runtime_arguments_draw_once_and_compare_at_runtime() {
    // Each element keeps a draw `u` made now (hundredths); the runtime compares the level
    // with it, or places the value between runtime bounds (docs/SCRIPT.md, "Reactive sources").
    let decls = "component lit_up() { <group>{% if chance(level) %}<barrel/>{% endif %}</group> state level: real = 0.3; }";
    let body = "{% for i in 0..4 %}<lit_up/>{% endfor %}<chest><emerald count={1~n}/></chest>";
    let src = map_with(decls, body).replace(
        "state on_: bool = false;",
        "state on_: bool = false;\nstate n: int = 5;",
    );
    let root = expand(&src);
    let mut us = Vec::new();
    for k in ["i=0/lit_up", "i=1/lit_up", "i=2/lit_up", "i=3/lit_up"] {
        let sw = node(&root, &format!("m/map/area/{k}/group/if"));
        let Kind::Case {
            cond: Some(Value::Runtime(r)),
        } = &sw.children[0].kind
        else {
            panic!("a reactive case");
        };
        let shown = r.to_string();
        let u = shown
            .strip_prefix("level > ")
            .unwrap_or_else(|| panic!("{shown}"))
            .to_string();
        us.push(u);
        // Monotone in the level: a level above the draw shows it, one below doesn't.
        let at = |lv: i32| move |_: &Read| Some(Value::Real(Fixed(lv)));
        assert_eq!(r.eval(&at(100)), Some(Value::Bool(true)));
        assert_eq!(r.eval(&at(0)), Some(Value::Bool(false)));
    }
    // Reference values (seed 0): one independent draw per element.
    assert_eq!(us, ["0.62", "0.01", "0.71", "0.68"]);
    let count = attr(node(&root, "m/map/area/chest/emerald"), "count");
    let Value::Runtime(r) = count else {
        panic!("a runtime count: {count}");
    };
    assert_eq!(r.to_string(), "1 + ((((n - 1) + 1) * 51) / 100)");
    let n = |v: i32| move |_: &Read| Some(Value::Int(v));
    assert_eq!(r.eval(&n(1)), Some(Value::Int(1)));
    assert_eq!(r.eval(&n(5)), Some(Value::Int(3)));
    assert_eq!(r.eval(&n(100)), Some(Value::Int(52)));
}

#[test]
fn reactivity_flows_through_inherited_properties() {
    let decls = r#"
inherit property gloom: real = 0.0;
component shade() { {% if gloom > 0.5 %}<zombie/>{% endif %} }
component fog() -> Prop { fn build(box: Box) { } }
"#;
    let body = r#"<group gloom={if on_ { 0.0 } else { 1.0 }}><shade/><fog leaves={1.0 - gloom}/></group>
                  <group gloom={0.9}><shade/></group>"#;
    let root = expand(&map_with(decls, body));
    let sw = node(&root, "m/map/area/group/shade/if");
    let Kind::Case {
        cond: Some(Value::Runtime(r)),
    } = &sw.children[0].kind
    else {
        panic!("reactive case");
    };
    assert_eq!(r.to_string(), "gloom > 0.50");
    let state = |v: bool| move |_: &Read| Some(Value::Bool(v));
    assert_eq!(r.eval(&state(true)), Some(Value::Bool(false)));
    assert_eq!(r.eval(&state(false)), Some(Value::Bool(true)));
    // A compile-time gloom expands the if inline.
    let z = node(&root, "m/map/area/group#2/shade/zombie");
    assert!(matches!(z.kind, Kind::Vanilla { .. }));
}

#[test]
fn quest_flags_and_runtime_calls_are_reactive_reads() {
    let src = r#"import "std/quests.rml";
component m() {
    <map title="T">
        <quest id="q" title="Q"><step ref="s" done={party.has(emerald)}>"Find it."</step></quest>
        <area><villager ai={false} invulnerable silent={!#q.s.completed}/></area>
    </map>
}
"#;
    let root = expand(src);
    let chest = node(&root, "m/map/area/villager");
    let Value::Runtime(r) = attr(chest, "silent") else {
        panic!("runtime");
    };
    assert_eq!(r.to_string(), "!#q.s.completed");
    assert_eq!(
        r.reads(),
        vec![Read::Field {
            of: value::Target::Inner {
                of: Box::new(value::Target::Id("q".into())),
                name: "s".into()
            },
            field: "completed".into()
        }]
    );
    let step = node(&root, "m/map/q/parts/s");
    let Value::Runtime(d) = attr(step, "done") else {
        panic!("runtime");
    };
    assert_eq!(d.to_string(), "party.has(emerald)");
}

#[test]
fn pure_functions_run_at_compile_time_and_others_stay_runtime() {
    let decls = r#"
component post(h: int = 0, lit: bool = false, size: int = 0) -> Prop {
    fn twice(n: int) -> int { return n * 2; }
    fn build(box: Box) { box.set(0, twice(h), 0, "stone"); }
}
component tower(floors: int = 3) {
    <group wear={0.9}>
        <post h={steps(floors)} lit={glowing()} size={roll()}/>
    </group>
    state shining: bool = false;
    fn steps(n: int) -> int {
        let t = 0;
        for i in 0..n { t += i; }
        if wear > 0.5 { t += 100; }
        return t * 2;
    }
    fn glowing() -> bool { return shining; }
    fn roll() -> int { return 1~1000; }
}
"#;
    let src = map_with(decls, "<tower floors={4}/><tower/>");
    let root = expand(&src);
    let p = node(&root, "m/map/area/tower/group/post");
    // 0+1+2+3 = 6; the tower's own wear (0.0, not the inner group's 0.9) adds nothing.
    assert_eq!(attr(p, "h"), Value::Int(12));
    let Value::Runtime(r) = attr(p, "lit") else {
        panic!("a function reading state stays runtime");
    };
    assert_eq!(r.to_string(), "glowing()");
    // A random draw in a compile-time function has one bag for every call; the same sources
    // and seed give the same value.
    let p2 = node(&root, "m/map/area/tower#2/group/post");
    assert_eq!(attr(p2, "h"), Value::Int(6));
    assert!(matches!(attr(p, "size"), Value::Int(1..=1000)));
    assert_eq!(
        attr(p, "size"),
        attr(node(&expand(&src), "m/map/area/tower/group/post"), "size")
    );
    // `build` calls the component's own pure functions too.
    let c = checked(&src);
    let (bx, errs) = interp::Builder::new(&c, 0).run(p, &|_| None);
    assert!(errs.is_empty(), "{errs:?}");
    assert!(
        bx.blocks.contains_key(&(0, 24, 0)),
        "{:?}",
        bx.blocks.keys()
    );
}

#[test]
fn optional_values_at_compile_time() {
    let decls = r#"
component probe(v: int = 0, w: int = 0, k: int? = none, r: real = 0.0) -> Prop {
    fn build(box: Box) { }
}
component post(h: int? = none) -> Prop {
    fn up(n: int) -> int { return n + 1; }
    fn build(box: Box) {
        box.set(0, h ?? 7, 0, "stone");
        box.set(1, up(h?) ?? 0, 0, "stone");
        box.set(h?, 9, 0, "stone");
    }
}
component holder(h: int? = none, s: Size? = none) {
    <group>
        <probe v={h ?? 7} w={s?.w ?? s.d ?? 1} k={twice(h?)} r={h ?? 0.5}/>
        <post h={h}/>
    </group>
    fn twice(n: int) -> int { return n * 2; }
}
"#;
    let src = map_with(decls, "<holder/><holder h={3} s={5x4}/>");
    let root = expand(&src);
    let none = node(&root, "m/map/area/holder/group/probe");
    assert_eq!(attr(none, "v"), Value::Int(7), "the fallback");
    assert_eq!(attr(none, "w"), Value::Int(1), "a read of none is none");
    assert_eq!(
        attr(none, "k"),
        Value::None,
        "a call with a missing `x?` is none"
    );
    assert_eq!(attr(none, "r"), real("0.5"));
    let some = node(&root, "m/map/area/holder#2/group/probe");
    assert_eq!(attr(some, "v"), Value::Int(3));
    assert_eq!(attr(some, "w"), Value::Int(5));
    assert_eq!(attr(some, "k"), Value::Int(6));
    assert_eq!(attr(some, "r"), real("3.0"), "the int side widens");
    // In `build`: `h ?? 7`, a conditional value call, and a call statement that runs only when
    // `h` is there.
    let c = checked(&src);
    let p = node(&root, "m/map/area/holder/group/post");
    let (bx, errs) = interp::Builder::new(&c, 0).run(p, &|_| None);
    assert!(errs.is_empty(), "{errs:?}");
    let mut keys: Vec<_> = bx.blocks.keys().copied().collect();
    keys.sort();
    assert_eq!(keys, vec![(0, 7, 0), (1, 0, 0)]);
    let p = node(&root, "m/map/area/holder#2/group/post");
    let (bx, errs) = interp::Builder::new(&c, 0).run(p, &|_| None);
    assert!(errs.is_empty(), "{errs:?}");
    let mut keys: Vec<_> = bx.blocks.keys().copied().collect();
    keys.sort();
    assert_eq!(keys, vec![(0, 3, 0), (1, 4, 0), (3, 9, 0)]);
}

#[test]
fn state_initial_values_are_evaluated_per_instance() {
    let decls = r#"
component shrine(lit: bool = false) -> Prop {
    state burning: bool = lit;
    fn build(box: Box) { }
}
"#;
    let root = expand(&map_with(decls, "<shrine lit/><shrine/>"));
    let a = node(&root, "m/map/area/shrine");
    let b = node(&root, "m/map/area/shrine#2");
    assert_eq!(a.states[0].init, Value::Bool(true));
    assert_eq!(b.states[0].init, Value::Bool(false));
}

// ===================== tests and explain =====================

#[test]
fn test_worlds_expand() {
    let src = r#"
component lamp(h: int = 4) -> Prop { fn build(box: Box) { } }
test "lamp stands" {
    <area><lamp ref="l"/></area>
    assert(true);
}
"#;
    let c = checked(src);
    let e = expand_test(&c, "lamp stands", 0);
    let root = e.root.expect("root");
    let l = node(&root, "test/area/l");
    assert_eq!(l.ref_name.as_deref(), Some("l"));
    assert_eq!(attr(l, "h"), Value::Int(4));
}

#[test]
fn explain_selects_subtrees_by_path_suffix() {
    let src = map_with(STYLES, "<group wear={0.5}><reader/></group>");
    let c = checked(&src);
    let e = expand_map(&c, 0);
    let opts = |q| explain::Options {
        query: Some(q),
        depth: Some(explain::DEFAULT_DEPTH),
        file: "main.rml",
        outline: false,
    };
    let out = explain::explain(&e, &c.program.sources, &opts("group/reader")).expect("found");
    assert!(
        out.starts_with("<reader>  // m/map/area/group/reader"),
        "{out}"
    );
    assert!(out.contains("seen = 0.50  // default"), "{out}");
    assert!(
        out.contains("wear = 0.50  // inherited from m/map/area/group (written)"),
        "{out}"
    );
    let err = explain::explain(&e, &c.program.sources, &opts("nope")).unwrap_err();
    assert!(err.contains("no element at path `nope`"), "{err}");
}

/// The expansion of `body` (in the standard test map) and its sources (leaked: the
/// expansion borrows them).
fn explained(body: &str) -> (&'static Checked, Expansion<'static>) {
    let c: &'static Checked = Box::leak(Box::new(checked(&map_with("", body))));
    let e = expand_map(c, 0);
    assert_eq!(e.errors(), 0, "{:?}", e.diagnostics);
    (c, e)
}

#[test]
fn explain_cuts_deep_subtrees_with_the_command_that_shows_them() {
    // m(0) / map(1) / area(2) / group(3) / group(4): the rest is cut.
    let body =
        "<group><group><group><group><barrel/><chest/><composter/></group></group></group></group>";
    let (c, e) = explained(body);
    let show = |depth| {
        let o = explain::Options {
            query: None,
            depth,
            file: "main.rml",
            outline: false,
        };
        explain::explain(&e, &c.program.sources, &o).expect("explain")
    };
    let out = show(Some(4));
    let cut = "… 5 more nodes: rmlc explain main.rml m/map/area/group/group";
    assert!(out.contains(cut), "{out}");
    assert!(!out.contains("<barrel>"), "{out}");
    // The command in the hint shows what was cut.
    let o = explain::Options {
        query: Some("m/map/area/group/group"),
        depth: Some(4),
        file: "main.rml",
        outline: false,
    };
    let more = explain::explain(&e, &c.program.sources, &o).expect("hint path");
    assert!(more.contains("<barrel>") && !more.contains('…'), "{more}");
    // `all` has no limits; a few leaves past the limit are shown rather than summarised.
    let all = show(None);
    assert!(all.contains("<composter>") && !all.contains('…'), "{all}");
    assert_eq!(
        all,
        explain::render(e.root.as_ref().expect("root"), &c.program.sources)
    );
    let out = show(Some(0));
    assert_eq!(out.lines().count(), 3, "{out}"); // <m>, its state, one cut line
    let (c2, e2) = explained("<group><barrel/></group>");
    let o = explain::Options {
        query: Some("m/map/area/group"),
        depth: Some(0),
        file: "main.rml",
        outline: false,
    };
    let out = explain::explain(&e2, &c2.program.sources, &o).expect("explain");
    assert!(out.contains("<barrel>") && !out.contains('…'), "{out}");
}

#[test]
fn explain_caps_the_children_shown_per_node() {
    let (c, e) = explained("{% for i in 0..60 %}<barrel/>{% endfor %}");
    let o = explain::Options {
        query: Some("area"),
        depth: Some(explain::DEFAULT_DEPTH),
        file: "main.rml",
        outline: false,
    };
    let out = explain::explain(&e, &c.program.sources, &o).expect("explain");
    assert_eq!(
        out.matches("<barrel>").count(),
        explain::MAX_CHILDREN,
        "{out}"
    );
    let rest = 60 - explain::MAX_CHILDREN;
    let line = format!(
        "… {rest} more children ({rest} nodes), from m/map/area/i={}/barrel on: list them with rmlc explain main.rml m/map/area --find <name>",
        explain::MAX_CHILDREN
    );
    assert!(out.contains(&line), "{out}");
    assert!(out.lines().count() < 40, "{out}");

    // --find lists the paths; --summary counts.
    let found = explain::find(&e, None, "barrel").expect("found");
    assert_eq!(found.lines().count(), 60);
    assert!(
        found.starts_with("m/map/area/i=0/barrel  // <barrel> · vanilla block\n"),
        "{found}"
    );
    assert!(explain::find(&e, None, "nothing_here").is_err());
    let s = explain::summary(&e, None).expect("summary");
    assert!(s.starts_with("63 nodes\nkinds:\n  vanilla  60\n"), "{s}");
    assert!(s.contains("components:\n  m  1\n"), "{s}");
    let s = explain::summary(&e, Some("area")).expect("summary");
    assert!(s.starts_with("61 nodes under `area`\n"), "{s}");
}

#[test]
fn find_output_is_capped() {
    let (_, e) = explained("{% for i in 0..150 %}<barrel/>{% endfor %}");
    let found = explain::find(&e, None, "barrel").expect("found");
    assert_eq!(found.lines().count(), explain::MAX_FOUND + 1);
    assert!(
        found.ends_with(
            "… 50 more; narrow the search to a subtree: rmlc explain <file> <path> --find barrel\n"
        ),
        "{found}"
    );
}

// ===================== `..rest` forwarding =====================

#[test]
fn rest_forwards_values_with_their_provenance_and_picks() {
    let decls = r#"
component locker(sealed: bool = false, children: [Item] = [], ..rest) -> Prop {
    <chest locked={sealed} {..rest}>{children}</chest>
}
component crate_of(..more) -> Prop { <locker sealed {..more}/> }
style s { wear: 0.5 }
"#;
    let body = r#"<locker loot={"a" | "b"} style={s}/>
<crate_of loot="tower"/>
<locker/>"#;
    let root = expand(&map_with(decls, body));
    let chest = node(&root, "m/map/area/locker/chest");
    let loot = chest.attr("loot").expect("loot");
    assert_eq!(
        loot.from,
        Provenance::Forwarded {
            from: "locker".into(),
            at: "main.rml:11".into()
        }
    );
    assert_eq!(loot.role, Role::Param);
    // The pick was made once, at the use (where the expression is written).
    assert_eq!(loot.picks.len(), 1);
    assert_eq!(loot.picks[0].expr, r#""a" | "b""#);
    // `style` applies at the use, not on the target.
    let locker = node(&root, "m/map/area/locker");
    assert_eq!(attr(locker, "wear"), real("0.5"));
    assert!(
        locker.attr("loot").is_none(),
        "forwarded values aren't the locker's params"
    );
    assert!(chest.attr("style").is_none());
    // Through a chain, the value keeps the use where it was written.
    let chained = node(&root, "m/map/area/crate_of/locker/chest");
    assert_eq!(attr(chained, "loot"), text("tower"));
    assert_eq!(attr(chained, "locked"), Value::Bool(true));
    assert_eq!(
        chained.attr("loot").map(|a| a.from.clone()),
        Some(Provenance::Forwarded {
            from: "crate_of".into(),
            at: "main.rml:12".into()
        })
    );
    // Nothing forwarded: the target has only what the component wrote.
    let plain = node(&root, "m/map/area/locker#2/chest");
    let names: Vec<&str> = plain.attrs.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["locked"]);
    // An empty `children` default places nothing.
    assert!(plain.children.is_empty());
}

#[test]
fn rest_spread_many_times_gives_every_target_a_copy() {
    let decls = "component pair(..rest) -> Prop { <group><chest {..rest}/>{% for i in 0..3 %}<barrel {..rest}/>{% endfor %}</group> }";
    let body = r#"<pair loot={"a" | "b" | "c"} locked/>"#;
    let root = expand(&map_with(decls, body));
    fn walk<'t>(n: &'t Instance, out: &mut Vec<&'t Instance>) {
        if n.attr("loot").is_some() {
            out.push(n);
        }
        for c in &n.children {
            walk(c, out);
        }
    }
    let mut got = Vec::new();
    walk(&root, &mut got);
    let tags: Vec<&str> = got.iter().map(|n| n.tag.as_str()).collect();
    assert_eq!(tags, ["chest", "barrel", "barrel", "barrel"]);
    // One draw at the use, copied to each target.
    let loot = attr(got[0], "loot");
    for n in &got {
        assert_eq!(attr(n, "loot"), loot);
        assert_eq!(attr(n, "locked"), Value::Bool(true));
        assert_eq!(n.attr("loot").map(|a| a.picks.len()), Some(1));
    }
}

#[test]
fn rest_forwarding_is_deterministic_and_keyed_by_the_use() {
    let decls = "component locker(..rest) -> Prop { <chest {..rest}/> }";
    let body = r#"<locker loot={"a" | "b" | "c" | "d"}/><locker loot={"a" | "b" | "c" | "d"}/>"#;
    let src = map_with(decls, body);
    let pick = |root: &Instance, p: &str| attr(node(root, p), "loot");
    let a = expand_seed(&src, 7);
    let b = expand_seed(&src, 7);
    assert_eq!(a, b);
    // Two hand-written copies of the expression are two bags: over a few seeds the lockers
    // differ at least once.
    let differs = (0..8u64).any(|s| {
        let r = expand_seed(&src, s);
        pick(&r, "m/map/area/locker/chest") != pick(&r, "m/map/area/locker#2/chest")
    });
    assert!(differs);
}

// ===================== errors from library code =====================

/// A library component that checks its param; a wrapper passing it on by name.
const CHECKED_LAMP: &str = r#"
component lamp(height: int = 3) {
    <group>
        {% if height > 5 %}
            {error("a lamp is at most 5 high", at: height, notes: ["it would hit the ceiling"])}
        {% endif %}
        {% if height == 0 %}
            {warning("a lamp of height 0 is just a post", at: height)}
        {% endif %}
        <block:lantern/>
    </group>
}
component tall_lamp(h: int) { <lamp height={h}/> }
"#;

#[test]
fn error_reports_where_the_user_wrote_the_value() {
    let src = map_with(CHECKED_LAMP, "<lamp height={9}/>");
    let errs = expand_errors(&src);
    assert_eq!(errs.len(), 1, "{errs:#?}");
    let e = &errs[0];
    assert!(e.contains("error: a lamp is at most 5 high"), "{e}");
    assert!(e.contains("<lamp height={9}/>"), "points at the use: {e}");
    assert!(e.contains("note: it would hit the ceiling"), "{e}");
    assert!(e.contains("note: reported by `lamp` (main.rml:5)"), "{e}");
    // Through a param passed on by name: the user's `h`, not the library's `height={h}`.
    let errs = expand_errors(&map_with(CHECKED_LAMP, "<tall_lamp h={7}/>"));
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert!(errs[0].contains("<tall_lamp h={7}/>"), "{}", errs[0]);
    // A value that holds: nothing.
    assert!(expand_errors(&map_with(CHECKED_LAMP, "<lamp height={4}/>")).is_empty());
}

#[test]
fn warning_is_a_warning_and_a_default_reports_at_the_use() {
    let c = checked(&map_with(CHECKED_LAMP, "<lamp height={0}/>"));
    let e = expand_map(&c, 0);
    assert_eq!(e.diagnostics.len(), 1);
    let d = &e.diagnostics[0];
    assert_eq!(d.severity, crate::syntax::diag::Severity::Warning);
    assert_eq!(d.message, "a lamp of height 0 is just a post");
    // `at:` a defaulted param: where the component was used.
    let decls = "component post(h: int = 9) {
    <group>{% if h > 5 %}{error(\"too tall\", at: h)}{% endif %}<block:oak_fence/></group>
}";
    let errs = expand_errors(&map_with(decls, "<post/>"));
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert!(errs[0].contains("<post/>"), "{}", errs[0]);
}

#[test]
fn error_runs_in_compile_time_functions() {
    let decls = "component gauge(n: int) {
    <group>{% if check(n) %}<block:lever/>{% endif %}</group>
    fn check(v: int) -> bool {
        if v < 0 { error(\"a gauge reads from 0\", at: v); }
        return true;
    }
}";
    let errs = expand_errors(&map_with(decls, "<gauge n={-1}/>"));
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert!(errs[0].contains("a gauge reads from 0"), "{}", errs[0]);
    // A function's own param isn't traced: the use of the component.
    assert!(errs[0].contains("<gauge n={-1}/>"), "{}", errs[0]);
}

#[test]
fn a_runtime_value_reaching_a_place_through_a_param_is_judged_by_its_sink() {
    // The checker sees only values reading state directly; these come in through params.
    let lib = r#"
component gem(shine: bool) { <emerald name="g">{% if shine %}<lore>"a"</lore>{% endif %}</emerald> }
component either(shine: bool) { {% if shine %}<emerald/>{% else %}<diamond/>{% endif %} }
component named(label: text) { <villager ai={false} invulnerable name={label}/> }
component hp(h: int) { <zombie max_health={h}/> }
component trader(on_: bool) { <villager ai={false} invulnerable>{% if on_ %}<trade><emerald slot="cost"/><bread slot="result"/></trade>{% endif %}</villager> }
"#;
    // A given item's param: the checker finds it now too (user, 2026-12-07); expansion must
    // still, for what the checker can't see.
    {
        let src = format!(
            "{lib}component m() {{ <map title=\"m\"><area><lever on:use={{g}}/></area></map> state lit: bool = false; fn g() {{ player.give(<gem shine={{lit}}/>); }} }}"
        );
        let c = crate::check::check_str(&src);
        let shown = c.program.render_diagnostics();
        assert_eq!(c.errors(), 1, "{shown}");
        assert!(shown.contains("`<gem>`'s `shine` can't change"), "{shown}");
        let errs: Vec<String> = expand_map(&c, 0)
            .diagnostics
            .iter()
            .map(|d| d.render(&c.program.sources))
            .collect();
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(
            errs[0].contains("`<emerald>` can't change once its stack is made; this value depends on runtime state: state `lit` of m"),
            "{errs:?}"
        );
    }
    let cases: [(&str, &[&str]); 4] = [
        (
            "<hp h={n}/>",
            &[
                "not yet: `<zombie>`'s `max_health` can follow runtime state only by choosing between values known when the map is compiled, and this shows the number state `n` of m",
            ],
        ),
        (
            "<trader on_={lit}/>",
            &["`<trade>` can't change once the villager's offers are made"],
        ),
        (
            r#"<named label="Guard {r}"/>"#,
            &[
                "not yet: `<villager>`'s `name` can follow runtime state by choosing between values known when the map is compiled or by showing a whole number or an enum, and this shows state `r` of m",
            ],
        ),
        (
            "<pickup><emerald count={n}/></pickup>",
            &["not yet: `<emerald>`'s `count` can follow runtime state only by choosing"],
        ),
    ];
    for (markup, needles) in cases {
        let errs = expand_errors(&format!(
            "{lib}component m() {{ <map title=\"m\"><area>{markup}</area></map> state lit: bool = false; state n: int = 2; state r: real = 1.0; }}"
        ));
        assert_eq!(errs.len(), 1, "{markup}: {errs:?}");
        for n in needles {
            assert!(errs[0].contains(n), "{markup}: {n}\nin {errs:?}");
        }
    }
    // Where the place follows the state (re-applied with the container or the entity), and
    // known when compiled through the same params: fine.
    let errs = expand_errors(&format!(
        "{lib}component m() {{ <map title=\"m\"><area>
            <chest><gem shine={{lit}}/><either shine={{lit}}/></chest>
            <named label={{<text>{{% if lit %}}\"A\"{{% else %}}\"B\"{{% endif %}}</text>}}/>
            <named label={{if lit {{\"A\"}} else {{\"B\"}}}}/>
            <chest><gem shine={{true}}/><either shine={{false}}/></chest>
            <named label={{<text>{{% if 1 > 2 %}}\"A\"{{% endif %}}\"B\"</text>}}/>
            <named label=\"Guard {{n}}\"/>
            <chest><emerald count={{n}} name=\"Gem {{n + 1}}\"/></chest>
            <hp h={{if lit {{40}} else {{20}}}}/>
        </area></map> state lit: bool = false; state n: int = 2; }}"
    ));
    assert!(errs.is_empty(), "{errs:?}");
}

#[test]
fn an_element_value_keeps_its_id_where_it_is_placed() {
    let root = expand(&map_with(
        "component lamppost() -> Prop { <bell/> }\ncomponent holder(post: Prop) { <group>{post}</group> }",
        r#"<holder post={<lamppost id="lamp"/>}/>"#,
    ));
    let n = node(&root, "m/map/area/holder/group/lamp");
    assert_eq!(n.id.as_deref(), Some("lamp"));
}

/// The checker and expansion classify a component's use the same way (audit #4): by its
/// kind (`check::places::elem`), so an item component rooted in a reactive `{% if %}` is an
/// item in both (expansion used to look at its first child, the `{% if %}`, and call it
/// "other").
#[test]
fn a_component_rooted_in_a_reactive_if_is_classified_by_its_kind() {
    use crate::check::places::Elem;
    let blade = "component blade(sharp: bool) { {% if sharp %}<diamond_sword/>{% else %}<iron_sword/>{% endif %} }";
    let src = map_with(blade, "<chest><blade sharp={on_}/></chest>");
    let c = checked(&src);
    let e = expand_map(&c, 0);
    assert!(e.diagnostics.is_empty(), "{:?}", e.diagnostics);
    let root = e.root.expect("a root");
    let use_ = node(&root, "m/map/area/chest/blade");
    assert_eq!(use_.children[0].kind, Kind::Switch);
    assert_eq!(
        places::elem_of(&c, use_),
        (Elem::Item { slot: false }, true)
    );
    // In a reactive `{% if %}` among an entity's children, with `slot=`, the checker takes the
    // use for equipment (re-applied); expansion now agrees about the use itself.
    let src = map_with(
        blade,
        "<zombie name=\"Z\">{% if on_ %}<blade sharp={on_} slot=\"mainhand\"/>{% endif %}</zombie>",
    );
    let errs = expand_errors(&src);
    assert!(errs.iter().all(|e| !e.contains("`<blade>`")), "{errs:?}");
}

// ===================== element values (kept blueprints) =====================

/// An element held in an inherited property, placed with `{decor}` in a component's markup:
/// the element itself, expanded there, with the properties of the placement site.
#[test]
fn a_property_holding_an_element_places_the_element() {
    let decls = r#"
inherit property gloom: real = 0.25;
inherit property decor: Prop? = none;
component lamppost() -> Prop { <bell/> }
component post() { <group gloom={0.75}>{decor}</group> }
"#;
    let root = expand(&map_with(
        decls,
        "<group decor={<lamppost/>}><post/></group>",
    ));
    let b = node(&root, "m/map/area/group/post/group/lamppost");
    assert!(matches!(&b.kind, Kind::Component { name, .. } if name == "lamppost"));
    assert_eq!(b.prop("gloom").map(|p| p.value.clone()), Some(real("0.75")));
    // Nothing was placed as text.
    let g = node(&root, "m/map/area/group/post/group");
    assert!(g.children.iter().all(|c| !matches!(c.kind, Kind::Text(_))));
}

/// A kept element value through a list, a function's argument and result, and a param
/// passed on by name, then placed from markup.
#[test]
fn an_element_value_survives_lists_function_calls_and_params() {
    let decls = r#"
inherit property decor: Prop? = none;
component inner(x: Prop) { <group>{x}</group> }
component lamppost() -> Prop { <bell/> }
component bench() -> Prop { <bell/> }
component outer() {
    <group>{[decor, <bench/>]}<inner x={same(decor ?? <bench/>)}/></group>
    fn same(y: Prop) -> Prop { return y; }
}
"#;
    let root = expand(&map_with(
        decls,
        "<group decor={<lamppost/>}><outer/></group>",
    ));
    let g = node(&root, "m/map/area/group/outer/group");
    let kids: Vec<&str> = g.children.iter().map(|c| c.tag.as_str()).collect();
    assert_eq!(kids, ["lamppost", "bench", "inner"]);
    node(&root, "m/map/area/group/outer/group/inner/group/lamppost");
}

/// The expander is kept after expansion: element values in the tree still name their markup
/// for the build stage.
#[test]
fn the_kept_expander_still_knows_the_tree_s_element_values() {
    let decls = "component lamppost() -> Prop { <bell/> }\ncomponent bench() -> Prop { <bell/> }\ncomponent holder(x: [Prop]) { <group>{x}</group> }";
    let c = checked(&map_with(decls, "<holder x={[<lamppost/>, <bench/>]}/>"));
    let e = expand_map(&c, 0);
    let h = node(e.root.as_ref().expect("a root"), "m/map/area/holder");
    let v = attr(h, "x");
    assert!(matches!(v, Value::Markup(b) if b.n == 2), "{v:?}");
    assert_eq!(e.builder.kept_len(&v), Some(2));
    assert_eq!(e.builder.kept_len(&Value::Int(2)), None);
}

/// An element-valued param shows by its count only (the handle is left out of `Debug`), which
/// is how it enters an item's instance id, with what the elements are: identical uses get one
/// id, so their items stack, others their own.
#[test]
fn identical_element_valued_params_give_one_item_id() {
    let decls = "component note(t: text = \"Hi\") -> Lore { <lore>{t}</lore> }
component holder(x: [Lore]) -> Item { <emerald on:use={f}>{x}</emerald> fn f() {} }";
    let c = checked(&map_with(
        decls,
        "<chest><holder x={[<note/>]}/><holder x={[<note/>]}/><holder x={[<note t=\"Ho\"/>]}/></chest>",
    ));
    let e = expand_map(&c, 0);
    let root = e.root.as_ref().expect("a root");
    let a = node(root, "m/map/area/chest/holder");
    let b = node(root, "m/map/area/chest/holder#2");
    assert_eq!(attr(a, "x"), attr(b, "x"));
    assert!(crate::items::instance_id(a).is_some());
    assert_eq!(crate::items::instance_id(a), crate::items::instance_id(b));
    let other = node(root, "m/map/area/chest/holder#3");
    assert_ne!(
        crate::items::instance_id(a),
        crate::items::instance_id(other)
    );
    assert_eq!(format!("{:?}", attr(a, "x")), "Markup(1)");
    assert_eq!(attr(a, "x").to_string(), "<1 element>");
}

#[test]
fn a_style_chain_past_the_limit_warns_naming_the_limit() {
    // It used to stop silently (user, 2026-12-08: a cut-off says so).
    let n = crate::limits::EXTENDS.default + 2;
    let mut src = String::from("style s0 { wear: 0.1 }\n");
    for i in 1..=n {
        src.push_str(&format!("style s{i} extends s{} {{ wear: 0.1 }}\n", i - 1));
    }
    src.push_str(&format!(
        "component m() {{ <map title=\"m\" style={{s{n}}}><area/></map> }}"
    ));
    let d = expand_errors(&src);
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(
        d[0].contains("extends more than 32 styles in a row"),
        "{}",
        d[0]
    );
    assert!(d[0].contains("--limit extends=N"), "{}", d[0]);
    // Exactly at the limit: nothing to say.
    let n = crate::limits::EXTENDS.default;
    let mut src = String::from("style s0 { wear: 0.1 }\n");
    for i in 1..=n {
        src.push_str(&format!("style s{i} extends s{} {{ wear: 0.1 }}\n", i - 1));
    }
    src.push_str(&format!(
        "component m() {{ <map title=\"m\" style={{s{n}}}><area/></map> }}"
    ));
    assert!(expand_errors(&src).is_empty());
}
