//! Checker tests: one per class of error (with the message and the suggestion it must carry),
//! and reference values for what the tables record.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use super::types::Ty;
use super::*;
use crate::syntax::ast::{Item, Node};
use crate::syntax::load_with;

/// A small in-memory library most tests import.
const LIB: &str = r#"
inherit property gloom: real = 0.0;
enum Ending { beacon, bell }

component lamp_column(height: int = 3, lit: bool = false) -> Prop {
    fn build(box: Box) { box.set(0, height, 0, palette.stone); }
}

component lamp_oil() {
    <honey_bottle name="Lamp Oil"/>
}
"#;

fn check_files(files: &[(&str, &str)]) -> Checked {
    let map: BTreeMap<PathBuf, String> = files
        .iter()
        .map(|(p, t)| (PathBuf::from(p), t.to_string()))
        .collect();
    let mut read = move |p: &Path| {
        map.get(p)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found"))
    };
    check(load_with(Path::new(files[0].0), &mut read))
}

/// Checks `main` (which may `import "lib.rml";`).
fn check_src(main: &str) -> Checked {
    check_files(&[("main.rml", main), ("lib.rml", LIB)])
}

fn errors(c: &Checked) -> Vec<String> {
    c.program
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.render(&c.program.sources))
        .collect()
}

/// Asserts exactly one error, containing every needle (message, notes and labels included).
fn one_error(main: &str, needles: &[&str]) -> String {
    let c = check_src(main);
    let errs = errors(&c);
    assert_eq!(
        errs.len(),
        1,
        "expected one error, got:\n{}",
        errs.join("\n")
    );
    for n in needles {
        assert!(errs[0].contains(n), "missing `{n}` in:\n{}", errs[0]);
    }
    errs[0].clone()
}

fn no_errors(main: &str) -> Checked {
    let c = check_src(main);
    let errs = errors(&c);
    assert!(errs.is_empty(), "unexpected errors:\n{}", errs.join("\n"));
    c
}

#[test]
fn prelude_checks_clean() {
    let c = check_files(&[("main.rml", "")]);
    assert_eq!(errors(&c), Vec::<String>::new());
    assert_eq!(c.warnings(), 0);
}

#[test]
fn misspelt_param_suggests_the_param() {
    let e = one_error(
        r#"import "lib.rml";
component c() { <area><lamp_column heigth={3}/></area> }"#,
        &[
            "main.rml:2:36: error: unknown attribute `heigth` on `<lamp_column>`",
            "did you mean `height`?",
            "takes: height: int, lit: bool",
        ],
    );
    assert!(e.contains("^^^^^^"), "{e}");
}

#[test]
fn item_in_a_floor_says_what_a_floor_takes() {
    one_error(
        "component c() { <floor><bread/></floor> }",
        &[
            "error: `<bread>` (a vanilla item, kind Item) can't go here: expected `Room`",
            "allowed here: elements of kind `Room`",
        ],
    );
}

#[test]
fn vanilla_tags_resolve_by_slot() {
    // In a room <chest> is the block; inside the chest, <chest> is the item.
    let c = no_errors("component c() { <room><chest><chest/></chest></room> }");
    let f = &c.tables[0];
    let mut targets: Vec<(u32, String)> = f
        .elements
        .iter()
        .map(|(id, i)| {
            let t = match &i.target {
                TagTarget::Vanilla { registry, id, .. } => format!("{}:{id}", registry.prefix()),
                TagTarget::Native(n) => format!("native {}", c.env.comp(*n).name),
                t => format!("{t:?}"),
            };
            (id.0, t)
        })
        .collect();
    targets.sort();
    let names: Vec<&str> = targets.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(names, vec!["item:chest", "block:chest", "native room"]);
}

#[test]
fn ambiguous_root_suggests_registry_prefixes() {
    one_error(
        "component c() { <lantern/> }",
        &[
            "`<lantern>` is ambiguous: there is a vanilla item and a vanilla block",
            "write `<item:lantern>` (item) or `<block:lantern>` (block)",
        ],
    );
}

#[test]
fn unknown_id_suggests_a_near_one() {
    one_error(
        r#"component c() { <area><quest id="biscuit" title="x"/></area>
    fn f() { #biscut.start(); } }"#,
        &["unknown id `#biscut`", "did you mean `#biscuit`?"],
    );
}

#[test]
fn duplicate_id_names_both_places() {
    one_error(
        r#"component c() { <area><quest id="q" title="a"/><quest id="q" title="b"/></area> }"#,
        &[
            "main.rml:1:55: error: duplicate id `#q`",
            "note: main.rml:1:30: first declared here",
        ],
    );
}

#[test]
fn id_inside_a_component_placed_twice() {
    one_error(
        r#"component inner() { <quest id="q" title="a"/> }
component m() { <map title="m"><area><inner/><inner/></area></map> }"#,
        &[
            "`id=\"q\"` is inside component `inner`, which is placed more than once",
            "main.rml:2:39: `<inner>` placed here",
            "main.rml:2:47: `<inner>` placed here",
        ],
    );
}

#[test]
fn id_inside_a_component_placed_in_a_loop() {
    one_error(
        r#"component inner() { <quest id="q" title="a"/> }
component m() { <map title="m"><area>{% for i in 0..3 %}<inner/>{% endfor %}</area></map> }"#,
        &["placed more than once", "placed in a loop here"],
    );
}

#[test]
fn unknown_block_in_a_string_literal() {
    one_error(
        r#"inherit property palette.lamp: Block = "soul_lanter";"#,
        &[
            "unknown block `soul_lanter`: not in the 26.3 `block` registry",
            "did you mean `soul_lantern`?",
        ],
    );
}

#[test]
fn item_where_a_block_is_expected_says_so() {
    one_error(
        r#"inherit property palette.lamp: Block = "emerald";"#,
        &[
            "unknown block `emerald`",
            "`emerald` is an item, not a block",
        ],
    );
}

#[test]
fn block_states_are_accepted_and_recorded() {
    let c = no_errors(r#"inherit property palette.lamp: Block = "lantern[hanging=true]";"#);
    let convs: Vec<&Conversion> = c.tables[0].conversions.values().collect();
    assert_eq!(
        convs,
        vec![&Conversion::Registry(RegistryKind::Block, "lantern".into())]
    );
}

#[test]
fn enum_literal_not_in_the_enum() {
    one_error(
        r#"import "lib.rml";
component c() { <area/> fn f() { let e: Ending = "bel"; } }"#,
        &[
            "`\"bel\"` is not a variant of enum `Ending`",
            "did you mean `bell`?",
            "variants of `Ending`: `beacon`, `bell`",
        ],
    );
}

#[test]
fn enum_literal_converts_and_compares() {
    let c = no_errors(
        r#"import "lib.rml";
component c() { <area/>
    fn f(choice: Ending) -> bool { return choice == "bell" || choice == Ending.beacon; } }"#,
    );
    let convs: Vec<&Conversion> = c.tables[0].conversions.values().collect();
    assert!(
        matches!(convs.as_slice(), [Conversion::Enum(_, 1)]),
        "{convs:?}"
    );
}

#[test]
fn placement_enum_rejects_unknown_side() {
    one_error(
        r#"component c() { <area><area side="middle"/></area> }"#,
        &[
            "`\"middle\"` is not a variant of enum `Side`",
            "`left`, `right`, `center`, `across`",
        ],
    );
}

#[test]
fn handler_with_the_wrong_signature() {
    one_error(
        r#"import "lib.rml";
component c() {
    <area><lamp_column on:use={light}/></area>
    fn light(a: int, b: int) { }
}"#,
        &[
            "handler `light` doesn't fit `on:use` on `<lamp_column>`",
            "it is `light(a: int, b: int)`",
            "no params, or one param that `<lamp_column>` (Prop (<lamp_column>)) fits",
        ],
    );
}

#[test]
fn handler_taking_the_firing_element_is_fine() {
    let c = no_errors(
        r#"import "lib.rml";
component c() {
    <area><lamp_column on:use={light}/><lamp_column on:use={plain}/></area>
    fn light(lamp: Prop) { sound(lamp, "block.fire.ambient"); }
    fn plain() { }
}"#,
    );
    let hs: Vec<String> = c.tables[0]
        .handlers
        .values()
        .map(|h| format!("{}:{:?}", h.event, h.func))
        .collect();
    assert_eq!(hs.len(), 2);
    assert!(hs[0].starts_with("use:User("), "{hs:?}");
}

#[test]
fn handler_for_an_event_the_element_never_fires() {
    one_error(
        r#"import "lib.rml";
component c() { <area><lamp_column on:lit={f}/></area> fn f() { } }"#,
        &[
            "`<lamp_column>` never fires `lit`",
            "events it can fire: the built-in `talk`",
        ],
    );
}

#[test]
fn on_and_bubble_must_match_what_can_arrive() {
    let c = check_src(
        r#"import "lib.rml";
component shrine() { <area/> fn f() { emit lit(3); } }
component fen() {
    <area><shrine/></area>
    bubble lit;
    bubble turned;
    on lit(n: bool) { }
}"#,
    );
    let errs = errors(&c);
    assert_eq!(errs.len(), 2, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("`on lit(n: bool)` doesn't match what is emitted: `lit(int)`"),
        "{}",
        errs[0]
    );
    assert!(errs[0].contains("emitted here"), "{}", errs[0]);
    assert!(
        errs[1].contains("`bubble turned`: no `turned` event can arrive"),
        "{}",
        errs[1]
    );
}

#[test]
fn bubbled_events_reach_the_next_component_out() {
    no_errors(
        r#"component shrine() { <area/> fn f() { emit lit; } }
component fen() { <area><shrine/></area> bubble lit; }
component m() { <map title="m"><fen/></map> on lit { } }"#,
    );
}

#[test]
fn events_stop_at_the_boundary_without_bubble() {
    one_error(
        r#"component shrine() { <area/> fn f() { emit lit; } }
component fen() { <area><shrine/></area> }
component m() { <map title="m"><fen/></map> on lit { } }"#,
        &["no `lit` event can arrive at the markup of `m`"],
    );
}

#[test]
fn wrong_argument_types_and_names() {
    let c = check_src(
        r#"component c() { <area/>
    fn f() {
        sound(here, "block.fire.ambient", volum: 2.0);
        particles(here, 3);
        party.title(5);
    } }"#,
    );
    let errs = errors(&c);
    assert_eq!(errs.len(), 3, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("`sound` has no param `volum`")
            && errs[0].contains("did you mean `volume`?"),
        "{}",
        errs[0]
    );
    assert!(
        errs[1].contains("expected `Particle`, found this value of type `int`"),
        "{}",
        errs[1]
    );
    assert!(
        errs[2].contains("expected `text`, found this value of type `int`"),
        "{}",
        errs[2]
    );
}

#[test]
fn int_widens_to_real_and_is_recorded() {
    let c = no_errors(
        r#"import "lib.rml";
component c() { <area gloom={1}/> }"#,
    );
    assert!(
        c.tables[0]
            .conversions
            .values()
            .any(|v| *v == Conversion::IntToReal)
    );
    one_error(
        r#"component c(n: int = 1) { <area/> fn f() { let x: int = 0.5 * 2; } }"#,
        &[
            "expected `int`, found this value of type `real`",
            "a `real` never becomes an `int` implicitly",
        ],
    );
}

#[test]
fn unknown_component_near_a_defined_one_is_an_error() {
    one_error(
        r#"import "lib.rml";
component c() { <area><lamp_colum/></area> }"#,
        &[
            "unknown component `<lamp_colum>`",
            "did you mean `<lamp_column>`?",
        ],
    );
}

#[test]
fn undefined_standard_component_is_one_warning() {
    let c = no_errors(r#"component c() { <area><grove trees={3}/><grove/></area> }"#);
    assert_eq!(placeholder_names(&c), vec!["component <grove>"]);
    let w = c.program.render_diagnostics();
    assert!(w.contains("used 1 more time"), "{w}");
}

#[test]
fn import_alias_qualifies_names() {
    let c = check_files(&[
        (
            "main.rml",
            r#"import "lib.rml" as lamp;
component c() { <area><lamp.lamp_column height={2}/><lamp_column/></area>
    fn f() { let e = lamp.Ending.bell; } }"#,
        ),
        ("lib.rml", LIB),
    ]);
    let errs = errors(&c);
    // Without the alias, the name isn't visible: a placeholder warning, not an error.
    assert!(errs.is_empty(), "{}", errs.join("\n"));
    assert_eq!(placeholder_names(&c), vec!["component <lamp_column>"]);
}

#[test]
fn alias_that_clashes_with_a_property_namespace() {
    let c = check_files(&[
        (
            "main.rml",
            r#"import "lib.rml" as palette; component c() { <area/> fn f() { let b = palette.wall; } }"#,
        ),
        ("lib.rml", LIB),
    ]);
    let errs = errors(&c);
    assert_eq!(errs.len(), 1, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("`palette` is ambiguous: it is an import alias and a property namespace"),
        "{}",
        errs[0]
    );
}

#[test]
fn imports_are_not_reexported() {
    let c = check_files(&[
        (
            "main.rml",
            r#"import "mid.rml"; component c() { <area><lamp_column/></area> }"#,
        ),
        ("mid.rml", r#"import "lib.rml";"#),
        ("lib.rml", LIB),
    ]);
    assert!(errors(&c).is_empty());
    assert_eq!(placeholder_names(&c), vec!["component <lamp_column>"]);
}

#[test]
fn two_imports_declaring_a_name_is_an_error_when_used() {
    let c = check_files(&[
        (
            "main.rml",
            r#"import "a.rml"; import "b.rml"; component c() { <area><x/></area> }"#,
        ),
        ("a.rml", "component x() { <area/> }"),
        ("b.rml", "component x() { <area/> }"),
    ]);
    let errs = errors(&c);
    assert_eq!(errs.len(), 1, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("`x` is ambiguous") && errs[0].contains("declared in a.rml"),
        "{}",
        errs[0]
    );
}

#[test]
fn refs_are_lexical_and_tests_may_reach_inside() {
    let c = check_src(
        r#"import "lib.rml";
component shrine() { <area><lamp_column ref="lamp"/></area> state burning: bool = false; }
component other() { <area><shrine ref="s"/></area> fn f() { let b = s.burning; } }
test "reach in" { <shrine ref="s"/> assert(s.burning); sim.run(1s); s.lamp; }"#,
    );
    let errs = errors(&c);
    // `s.lamp;` does nothing as a statement; `s.burning` outside a test is an error.
    assert_eq!(errs.len(), 2, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("`burning` is inside component `shrine`; only tests can reach it"),
        "{}",
        errs[0]
    );
    assert!(
        errs[1].contains("does nothing as a statement"),
        "{}",
        errs[1]
    );
}

#[test]
fn quest_steps_are_members_of_the_quest() {
    one_error(
        r#"component c() {
    <area><quest id="q" title="Q"><step key="find">"Find it."</step></quest></area>
    fn f() { if #q.find.active && #q.fnd.done { } } }"#,
        &["has no member `fnd`", "did you mean `find`?"],
    );
}

#[test]
fn text_children_only_where_children_is_text() {
    one_error(
        r#"component c() { <floor>"hello"</floor> }"#,
        &["quoted text (`text`) can't be a child of `<floor>`: its children are `[Room]`"],
    );
}

#[test]
fn missing_required_param() {
    one_error(
        r#"component page_of(n: int, children: text) { <written_book><page>{children}</page></written_book> }
component c() { <area><chest><page_of>"x"</page_of></chest></area> }"#,
        &["`<page_of>` is missing `n` (`int`), which has no default"],
    );
}

#[test]
fn fixed_attribute_and_keyword_names() {
    let c = check_src(r#"component c(layout: int = 1) { <area><area ref="for"/></area> }"#);
    let errs = errors(&c);
    assert_eq!(errs.len(), 2, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("a component can't declare a param named `layout`"),
        "{}",
        errs[0]
    );
    assert!(
        errs[1].contains("ref `for` is a script keyword"),
        "{}",
        errs[1]
    );
}

#[test]
fn interpolated_string_where_an_id_is_expected() {
    one_error(
        r#"component c(n: int = 1) { <area/> fn f() { sound(here, "block.{n}.x"); } }"#,
        &["a `Sound` must be a plain string, without `{...}`"],
    );
}

#[test]
fn every_independent_error_in_one_run() {
    let c = check_src(
        r#"import "lib.rml";
component c() {
    <area>
        <lamp_column heigth={1}/>
        <floor><bread/></floor>
    </area>
    fn f() { #nobody.wake(); let e: Ending = "bel"; }
}"#,
    );
    // The floor can't be in an area, the bread can't be in the floor, and three more.
    assert_eq!(errors(&c).len(), 5, "{}", errors(&c).join("\n"));
}

#[test]
fn item_components_are_item_types() {
    let c = no_errors(
        r#"import "lib.rml";
component c() { <area/> fn f() { if player.holds(lamp_oil) { party.take(lamp_oil, 2); } } }"#,
    );
    assert!(
        c.tables[0]
            .names
            .values()
            .any(|n| matches!(n, NameRef::ItemComponent(_)))
    );
}

#[test]
fn component_kinds_come_from_roots() {
    let c = no_errors(
        r#"import "lib.rml";
component w() { <room/> }
component x() { <floor><w/></floor> }"#,
    );
    let w = c
        .env
        .comps
        .iter()
        .find(|x| x.name == "w")
        .map(|x| c.env.show(&x.kind));
    assert_eq!(w.as_deref(), Some("Room"));
    one_error(
        r#"component w() { <floor/> }
component x() { <floor><w/></floor> }"#,
        &["`<w>` (Floor (<w>)) can't go here: expected `Room`"],
    );
}

#[test]
fn sim_only_in_tests() {
    one_error(
        r#"component c() { <area/> fn f() { sim.run(1s); } }"#,
        &["`sim` (the simulator) is only available in tests"],
    );
}

#[test]
fn types_are_recorded_for_expressions() {
    let c = no_errors(r#"component c(h: int = 3~5) { <area/> fn f() { wait (8~15) * 1s; } }"#);
    let shown: Vec<String> = c.tables[0]
        .expr_types
        .values()
        .map(|t| c.env.show(t))
        .collect();
    assert!(shown.contains(&"duration".to_string()), "{shown:?}");
    assert!(c.tables[0].expr_types.values().all(|t| *t != Ty::Error));
    // The test file's own AST is untouched.
    assert!(matches!(c.program.files[0].items[0], Item::Component(_)));
    let _ = Node::Text;
}
