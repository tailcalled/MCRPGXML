//! Expansion tests: the evaluator (reference values), property precedence, provenance,
//! seeded randomness (determinism and stability under edits), templating and reactivity.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path as FsPath, PathBuf};

use super::value::{Fixed, Read, Value};
use super::*;
use crate::check::{Checked, check};
use crate::syntax::load_with;

fn checked(main: &str) -> Checked {
    let files: BTreeMap<PathBuf, String> = [("main.rml", main)]
        .iter()
        .map(|(p, t)| (PathBuf::from(p), t.to_string()))
        .collect();
    let mut read = move |p: &FsPath| {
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
fn expand_seed(main: &str, seed: u64) -> Instance {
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

fn expand(main: &str) -> Instance {
    expand_seed(main, 0)
}

/// The expansion errors of `main`, rendered.
fn expand_errors(main: &str) -> Vec<String> {
    let c = checked(main);
    let e = expand_map(&c, 0);
    e.diagnostics
        .iter()
        .map(|d| d.render(&c.program.sources))
        .collect()
}

fn node<'t>(root: &'t Instance, path: &str) -> &'t Instance {
    let p = Path(path.split('/').map(String::from).collect());
    root.find(&p).unwrap_or_else(|| {
        let all: Vec<String> = root.walk().iter().map(|n| n.path.to_string()).collect();
        panic!("no node `{path}`; have:\n{}", all.join("\n"))
    })
}

fn attr(n: &Instance, name: &str) -> Value {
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
fn map_with(decls: &str, body: &str) -> String {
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
fn text_is_verbatim_and_adjacent_strings_join_with_nothing() {
    let decls = r#"
component note(n: int, children: text) {
    <written_book title="Page {n},  of {n + 1}"><page>{children}</page></written_book>
}
"#;
    let body = r#"<chest><note n={2}>
            "The fog "
            "came in.\nIt  stayed."
        </note></chest>
        <quest title="Q"><step key="s">"Find "  "it."</step></quest>"#;
    let root = expand(&map_with(decls, body));
    let book = node(&root, "m/map/area/chest/note/written_book");
    assert_eq!(attr(book, "title"), text("Page 2,  of 3"));
    let page = node(&root, "m/map/area/chest/note/written_book/page");
    assert_eq!(
        page.children[0].kind,
        Kind::Text(text("The fog came in.\nIt  stayed."))
    );
    // Text children of a native element join into one text node.
    let step = node(&root, "m/map/area/quest/step");
    assert_eq!(step.children.len(), 1);
    assert_eq!(step.children[0].kind, Kind::Text(text("Find it.")));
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
    assert_eq!(attr(a, "children"), Value::Markup(2));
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
    root.walk()
        .into_iter()
        .filter(|n| matches!(&n.kind, Kind::Component { name, .. } if name == "rock"))
        .map(|n| (n.path.to_string(), (attr(n, "size"), attr(n, "kind"))))
        .collect()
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

#[test]
fn editing_one_element_keeps_the_others_picks() {
    let before = map_with(RANDOM, "<rock/><barrel/><rock/><group><rock/></group>");
    // Edit the first rock (now given a size) and a sibling's attribute.
    let after = map_with(
        RANDOM,
        "<rock size={5}/><barrel count={2}/><rock/><group><rock/></group>",
    );
    let a = picks_of(&expand(&before));
    let b = picks_of(&expand(&after));
    for path in ["m/map/area/rock#2", "m/map/area/group/rock"] {
        assert_eq!(a[path], b[path], "{path} was rerolled");
    }
    assert_eq!(b["m/map/area/rock"].0, Value::Int(5));
    // The first rock's other param keeps its pick too: draws are keyed per param.
    assert_eq!(a["m/map/area/rock"].1, b["m/map/area/rock"].1);
}

#[test]
fn named_siblings_keep_their_picks_when_reordered() {
    let a = picks_of(&expand(&map_with(
        RANDOM,
        r#"<rock ref="big"/><rock/><rock id="tall"/>"#,
    )));
    let b = picks_of(&expand(&map_with(
        RANDOM,
        r#"<rock id="tall"/><rock/><rock ref="big"/><rock/>"#,
    )));
    // `ref` and `id` name the path segment, so moving them changes nothing.
    for path in ["m/map/area/big", "m/map/area/tall"] {
        assert_eq!(a[path], b[path], "{path} was rerolled");
    }
    // Unnamed ones still count by name among their siblings.
    assert_eq!(a["m/map/area/rock"], b["m/map/area/rock"]);
    assert!(b.contains_key("m/map/area/rock#2"));
}

#[test]
fn adding_a_loop_iteration_keeps_the_others_picks() {
    let src = |n: u32| {
        map_with(
            RANDOM,
            &format!("{{% for i in 0..{n} %}}<rock/><rock/>{{% endfor %}}<rock/>"),
        )
    };
    let a = picks_of(&expand(&src(3)));
    let b = picks_of(&expand(&src(4)));
    assert_eq!(a.len() + 2, b.len());
    for (path, v) in &a {
        assert_eq!(Some(v), b.get(path), "{path} was rerolled");
    }
    // Iterations are path levels of their own.
    assert!(a.contains_key("m/map/area/i=2/rock#2"), "{:?}", a.keys());
    assert!(a.contains_key("m/map/area/rock"));
    // A second loop over the same variable gets its own level name.
    let c = picks_of(&expand(&map_with(
        RANDOM,
        "{% for i in 0..1 %}<rock/>{% endfor %}{% for i in 0..1 %}<rock/>{% endfor %}",
    )));
    let keys: Vec<&String> = c.keys().collect();
    assert_eq!(keys, ["m/map/area/i#2=0/rock", "m/map/area/i=0/rock"]);
}

#[test]
fn random_defaults_pick_once_per_instance() {
    let body = "{% for i in 0..20 %}<rock/>{% endfor %}";
    let picks = picks_of(&expand(&map_with(RANDOM, body)));
    assert_eq!(picks.len(), 20);
    let sizes: std::collections::BTreeSet<String> =
        picks.values().map(|(s, _)| s.to_string()).collect();
    assert!(sizes.len() > 10, "instances share picks: {sizes:?}");
}

#[test]
fn loop_iterations_draw_independently() {
    // The `chance` in the `if` is keyed by the loop index, so iterations differ.
    let body = "{% for i in 0..40 %}{% if chance(0.5) %}<barrel/>{% endif %}{% endfor %}";
    let root = expand(&map_with("", body));
    let n = node(&root, "m/map/area").children.len();
    assert!((5..35).contains(&n), "{n} of 40");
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
    // The weight-3 branch has two chests: about 3/5 of 400 picks, twice.
    let (b, ch, co) = (count["barrel"], count["chest"], count["composter"]);
    assert_eq!(ch % 2, 0);
    assert!((180..300).contains(&(ch / 2)), "{count:?}");
    assert!(
        (40..130).contains(&b) && (40..130).contains(&co),
        "{count:?}"
    );
    assert_eq!(b + ch / 2 + co, 400);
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
    let src = r#"
component m() {
    <map title="T"><area>{% for i in 0..n %}<barrel/>{% endfor %}</area></map>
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
    let src = r#"
component m() {
    <map title="T">
        <quest id="q" title="Q"><step key="s" done={party.has(emerald)}>"Find it."</step></quest>
        <area><chest locked={!#q.s.done}/></area>
    </map>
}
"#;
    let root = expand(src);
    let chest = node(&root, "m/map/area/chest");
    let Value::Runtime(r) = attr(chest, "locked") else {
        panic!("runtime");
    };
    assert_eq!(r.to_string(), "!#q.s.done");
    assert_eq!(
        r.reads(),
        vec![Read::Field {
            of: value::Target::Step {
                quest: Box::new(value::Target::Id("q".into())),
                key: "s".into()
            },
            field: "done".into()
        }]
    );
    let step = node(&root, "m/map/q/step");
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
    // Random draws in a compile-time call are keyed by the call site (the instance path), so
    // the same sources and seed give the same value.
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

/// The expansion of `body` (in the standard test map) and its sources.
fn explained(body: &str) -> (Checked, Expansion) {
    let c = checked(&map_with("", body));
    let e = expand_map(&c, 0);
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
    let body = r#"<locker loot={"a" | "b"} count={2} style={s}/>
<crate_of loot="tower"/>
<locker/>"#;
    let root = expand(&map_with(decls, body));
    let chest = node(&root, "m/map/area/locker/chest");
    assert_eq!(attr(chest, "count"), Value::Int(2));
    let loot = chest.attr("loot").expect("loot");
    assert_eq!(
        loot.from,
        Provenance::Forwarded {
            from: "locker".into(),
            at: "main.rml:11".into()
        }
    );
    assert_eq!(loot.role, Role::Param);
    // The pick was made at the use, keyed by the use's path and attribute.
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
    let body = r#"<pair loot={"a" | "b" | "c"} count={2}/>"#;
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
        assert_eq!(attr(n, "count"), Value::Int(2));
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
    // Each use draws its own value: over a few seeds the two lockers differ at least once.
    let differs = (0..8u64).any(|s| {
        let r = expand_seed(&src, s);
        pick(&r, "m/map/area/locker/chest") != pick(&r, "m/map/area/locker#2/chest")
    });
    assert!(differs);
}
