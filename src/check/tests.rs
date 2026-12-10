//! Checker tests: one per class of error (with the message and the suggestion it must carry),
//! and reference values for what the tables record.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use super::types::Ty;
use super::*;
use crate::syntax::ast::{Item, Node};
use crate::syntax::diag::Severity;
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

/// Checks in-memory files; `import "std/..."` reads the standard library from disk.
fn check_files(files: &[(&str, &str)]) -> Checked {
    let map: BTreeMap<PathBuf, String> = files
        .iter()
        .map(|(p, t)| (PathBuf::from(p), t.to_string()))
        .collect();
    let std_dir = crate::syntax::loader::normalize(&crate::syntax::loader::std_dir());
    let mut read = move |p: &Path| {
        if p.starts_with(&std_dir) {
            return std::fs::read_to_string(p);
        }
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
fn built_in_event_handlers_take_the_element_then_a_prefix_of_its_values() {
    no_errors(
        r#"component m() {
    <map title="T"><area>
        <zombie on:hurt={a} on:death={b}/><zombie on:hurt={c} on:death={d}/>
        <zombie on:hurt={e}/><villager on:talk={f}/>
    </area></map>
    fn a(z: ref Entity, by: ref Entity?, amount: real) { }
    fn b(by: ref Entity?) { }
    fn c() { }
    fn d(z: ref Entity) { }
    fn e(by: ref Entity?) { if by == none { } }
    fn f(v: ref Entity) { }
}"#,
    );
    one_error(
        r#"component m() {
    <map title="T"><area><zombie on:death={b}/></area></map>
    fn b(amount: real) { }
}"#,
        &[
            "handler `b` doesn't fit `on:death` on `<zombie>`",
            "then any of `death`'s values from the start, in order: (by: ref Entity?)",
        ],
    );
    one_error(
        r#"component m() {
    <map title="T"><area><villager on:talk={f}/></area></map>
    fn f(n: int) { }
}"#,
        &["handler `f` doesn't fit `on:talk` on `<villager>`"],
    );
}

#[test]
fn custom_event_handlers_may_take_a_prefix_of_the_values() {
    no_errors(
        r#"component b() { <block:lever on:use={go}/> fn go() { emit rung(3, "loud"); } }
component m() {
    <map title="T"><area><b on:rung={heard}/></area></map>
    fn heard(n: int) { }
}"#,
    );
}

#[test]
fn share_goes_on_the_reward_or_drop_not_the_item() {
    one_error(
        r#"component m() {
    <map title="T"><quest title="Q"><step ref="a">"A."</step>
        <reward share="each"><emerald count={2} share="one"/></reward></quest></map>
}
import "std/quests.rml";"#,
        &[
            "main.rml:3:49: error: `share` goes on the container, not on `<emerald>`",
            "write it on the `<reward>`, `<drop>` or `<pickup>` holding the items",
        ],
    );
    one_error(
        r#"component m() {
    <map title="T"><quest title="Q"><step ref="a">"A."</step>
        <reward><emerald count={2}/></reward></quest></map>
}
import "std/quests.rml";"#,
        &["missing", "share"],
    );
    one_error(
        r#"component m() {
    <map title="T"><area><zombie><drop chance={0.5}><emerald/></drop></zombie></area></map>
}"#,
        &["missing", "share"],
    );
    no_errors(
        r#"component m() {
    <map title="T"><area><zombie><drop share="one"><emerald/><bread/></drop></zombie></area>
        <area><pickup><emerald/></pickup><pickup share="one"><bread/></pickup></area></map>
}"#,
    );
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
            "error: `<bread>` (a vanilla item, kind Item) can't go here: expected `Room | Prop`",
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
    fn f() { #biscut.start(); } }
import "std/quests.rml";"#,
        &["unknown id `#biscut`", "did you mean `#biscuit`?"],
    );
}

#[test]
fn duplicate_id_names_both_places() {
    one_error(
        r#"component c() { <area><quest id="q" title="a"/><quest id="q" title="b"/></area> }
import "std/quests.rml";"#,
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
component m() { <map title="m"><area><inner/><inner/></area></map> }
import "std/quests.rml";"#,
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
component m() { <map title="m"><area>{% for i in 0..3 %}<inner/>{% endfor %}</area></map> }
import "std/quests.rml";"#,
        &["placed more than once", "placed in a loop here"],
    );
}

#[test]
fn unknown_block_in_a_string_literal() {
    one_error(
        r#"inherit property palette.lamp: Block = "soul_lanter";"#,
        &[
            &format!(
                "unknown block `soul_lanter`: not in the {} `block` registry",
                crate::version::MC_VERSION
            ),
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
            "no params, or one param that `<lamp_column>` (ref Prop (<lamp_column>)) fits",
        ],
    );
}

#[test]
fn handler_taking_the_firing_element_is_fine() {
    let c = no_errors(
        r#"import "lib.rml";
component c() {
    <area><lamp_column on:use={light}/><lamp_column on:use={plain}/></area>
    fn light(lamp: ref Prop) { sound(lamp, "block.fire.ambient"); }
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
            "`<lamp_column>` never sends `lit`",
            "events it sends: `talk`",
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
fn near_miss_that_fits_the_near_component_is_a_typo() {
    // Everything written on `<hil>` fits `<hill>`: a typo (STRUCTURES.md open question 2).
    one_error(
        r#"component c() -> Area { <area><hil rise={10}/></area> }"#,
        &["unknown component `<hil>`", "did you mean `<hill>`?"],
    );
    // A bare tag fits anything with optional params.
    one_error(
        r#"component c() -> Area { <area><hil/></area> }"#,
        &["unknown component `<hil>`", "did you mean `<hill>`?"],
    );
}

#[test]
fn near_miss_that_doesnt_fit_is_a_placeholder_with_a_suggestion() {
    // `hill` has no `pillars`: `<hall>` is a new name, not a typo.
    let c =
        no_errors(r#"component c() -> Area { <area><hall size={21x15} pillars={2x3}/></area> }"#);
    assert_eq!(placeholder_names(&c), vec!["component <hall>"]);
    let w = c.program.render_diagnostics();
    assert!(w.contains("did you mean `<hill>`?"), "{w}");
    // Children `<lamp_column>` can't take (it has no `children` param) make it a new name too.
    let c = check_files(&[
        (
            "main.rml",
            r#"import "lib.rml";
component c() { <area><lamp_colum><lamp_oil/></lamp_colum></area> }"#,
        ),
        ("lib.rml", LIB),
    ]);
    assert!(errors(&c).is_empty(), "{}", errors(&c).join("\n"));
    assert_eq!(placeholder_names(&c), vec!["component <lamp_colum>"]);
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
        errs[0].contains(
            "main.rml:1:21: error: import alias `palette` clashes with the property namespace `palette` (`palette.floor`"
        ),
        "{}",
        errs[0]
    );
}

/// In markup too: the alias is the error (at the import), and the property keeps its meaning.
#[test]
fn alias_that_clashes_with_a_property_namespace_in_markup() {
    let c = check_files(&[
        (
            "main.rml",
            r#"import "lib.rml" as road;
component c() { <area road.width={5}><barrel palette.wall="stone"/></area> }"#,
        ),
        ("lib.rml", LIB),
    ]);
    let errs = errors(&c);
    assert_eq!(errs.len(), 1, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("import alias `road` clashes with the property namespace `road`"),
        "{}",
        errs[0]
    );
    assert!(errs[0].contains("import it without `as`"), "{}", errs[0]);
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
    <area><quest id="q" title="Q"><step ref="find">"Find it."</step></quest></area>
    fn f() { if #q.find.active && #q.fnd.completed { } } }
import "std/quests.rml";"#,
        &["has no member `fnd`", "did you mean `find`?"],
    );
}

#[test]
fn text_children_only_where_children_is_text() {
    one_error(
        r#"component c() { <floor>"hello"</floor> }"#,
        &["quoted text (`text`) can't be a child of `<floor>`: its children are `[Room | Prop]`"],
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
    let c = check_src(r#"component c(style: int = 1) { <area><area ref="for"/></area> }"#);
    let errs = errors(&c);
    assert_eq!(errs.len(), 3, "{}", errs.join("\n"));
    assert!(
        errs[1].contains("a component can't declare a param named `style`"),
        "{}",
        errs[0]
    );
    assert!(
        errs[2].contains("ref `for` is a script keyword"),
        "{}",
        errs[2]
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
        &["`<w>` (Floor (<w>)) can't go here: expected `Room | Prop`"],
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
    let c = no_errors(
        r#"component c(h: int = 3~5) { <area/> concurrent fn f() { wait (8~15) * 1s; } }"#,
    );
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

// ===================== #ids follow imports =====================

const QUESTS: &str = r#"component main_quest() { <quest id="road" title="The Road"/> }
import "std/quests.rml";"#;

fn warnings(c: &Checked) -> Vec<String> {
    c.program
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.render(&c.program.sources))
        .collect()
}

#[test]
fn id_from_a_file_not_imported_names_the_file_and_the_import() {
    let c = check_files(&[
        (
            "m/map.rml",
            r#"import "lib/quests.rml"; import "areas/town.rml";
component m() { <map title="m"><main_quest/><town/></map> }"#,
        ),
        ("m/lib/quests.rml", QUESTS),
        (
            "m/areas/town.rml",
            r#"component town() { <area/> fn f() { #road.hint("x"); } }"#,
        ),
    ]);
    let errs = errors(&c);
    assert_eq!(errs.len(), 1, "{}", errs.join("\n"));
    for n in [
        "m/areas/town.rml:1:37: error: id `#road` is declared in `m/lib/quests.rml`, which this file doesn't import",
        "m/lib/quests.rml:1:33: declared here",
        "add `import \"../lib/quests.rml\";` to this file",
    ] {
        assert!(errs[0].contains(n), "missing `{n}` in:\n{}", errs[0]);
    }
}

#[test]
fn ids_are_visible_through_direct_imports_only() {
    // town imports quests: fine. The map imports town, not quests: imports aren't re-exported.
    let c = check_files(&[
        (
            "map.rml",
            r#"import "town.rml";
component m() { <map title="m"><town/></map> fn f() { #road.hint("x"); } }"#,
        ),
        ("quests.rml", QUESTS),
        (
            "town.rml",
            r#"import "quests.rml";
component town() { <area><main_quest/></area> fn f() { #road.hint("x"); } }"#,
        ),
    ]);
    let errs = errors(&c);
    assert_eq!(errs.len(), 1, "{}", errs.join("\n"));
    assert!(
        errs[0].starts_with("map.rml:2:55: error: id `#road` is declared in `quests.rml`"),
        "{}",
        errs[0]
    );
    // An `as` import also makes the file's ids visible (ids aren't qualified).
    let c = check_files(&[
        (
            "main.rml",
            r#"import "quests.rml" as q;
component m() { <map title="m"><q.main_quest/></map> fn f() { #road.hint("x"); } }"#,
        ),
        ("quests.rml", QUESTS),
    ]);
    assert_eq!(errors(&c), Vec::<String>::new());
}

#[test]
fn a_test_world_missing_an_id_a_placed_component_uses_warns() {
    let town = r#"import "quests.rml";
component town() { <area/> fn f() { #road.hint("x"); } }"#;
    let c = check_files(&[
        (
            "t.rml",
            r#"import "town.rml"; import "quests.rml";
test "alone" { <town/> }
test "with the quest" { <group><main_quest/><town/></group> }"#,
        ),
        ("quests.rml", QUESTS),
        ("town.rml", town),
    ]);
    assert_eq!(errors(&c), Vec::<String>::new());
    let w = warnings(&c);
    assert_eq!(w.len(), 1, "{}", w.join("\n"));
    for n in [
        "town.rml:2:37: warning: `<town>` uses `#road`, which test \"alone\" doesn't place",
        "t.rml:2:17: `<town>` placed here",
        "declared here, in `<main_quest>`",
        "place `<main_quest/>` in test \"alone\" too",
    ] {
        assert!(w[0].contains(n), "missing `{n}` in:\n{}", w[0]);
    }
}

#[test]
fn a_test_using_an_id_its_world_lacks_is_an_error() {
    let c = check_files(&[
        (
            "t.rml",
            r#"import "quests.rml";
test "no quest" { <area/> let p = sim.join(); assert(#road.completed); }"#,
        ),
        ("quests.rml", QUESTS),
    ]);
    let errs = errors(&c);
    assert_eq!(errs.len(), 1, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("`#road` is not placed in test \"no quest\", so it names nothing here"),
        "{}",
        errs[0]
    );
}

#[test]
fn the_map_must_place_every_id_its_components_use() {
    let c = check_files(&[
        (
            "map.rml",
            r#"import "town.rml";
component m() { <map title="m"><town/></map> }"#,
        ),
        ("quests.rml", QUESTS),
        (
            "town.rml",
            r#"import "quests.rml";
component town() { <area/> fn f() { #road.hint("x"); } }"#,
        ),
    ]);
    let errs = errors(&c);
    assert_eq!(errs.len(), 1, "{}", errs.join("\n"));
    assert!(
        errs[0].contains("`<town>` uses `#road`, which the map `<m>` doesn't place"),
        "{}",
        errs[0]
    );
}

#[test]
fn relative_import_paths() {
    let r = |a: &str, b: &str| super::expr::relative_import(Path::new(a), Path::new(b));
    assert_eq!(
        r("m/areas/town.rml", "m/lib/quests.rml"),
        "../lib/quests.rml"
    );
    assert_eq!(r("m/map.rml", "m/lib/quests.rml"), "lib/quests.rml");
    assert_eq!(r("m/lib/a.rml", "m/lib/b.rml"), "b.rml");
    assert_eq!(r("a.rml", "b.rml"), "b.rml");
}

// ===================== vanilla items are bare names =====================

#[test]
fn vanilla_items_are_bare_names_where_an_item_type_is_expected() {
    let c = no_errors(
        r#"component c() { <area/> fn f() { if party.has(emerald) && player.count(cookie) > 2 { player.take(emerald, 1); } } }"#,
    );
    let mut items: Vec<String> = c.tables[0]
        .names
        .values()
        .filter_map(|n| match n {
            NameRef::VanillaItem(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    items.sort();
    assert_eq!(items, vec!["cookie", "emerald", "emerald"]);
}

#[test]
fn a_string_where_an_item_type_is_expected_is_a_vanilla_item() {
    // As `"grass"` is a block where one is expected (user, 2026-12-07).
    let c = no_errors(r#"component c() { <area/> fn f() { party.has("emerald"); } }"#);
    let convs: Vec<&Conversion> = c.tables[0].conversions.values().collect();
    assert_eq!(
        convs,
        vec![&Conversion::Registry(RegistryKind::Item, "emerald".into())]
    );
    one_error(
        r#"component c() { <area/> fn f() { party.has("emerld"); } }"#,
        &["unknown item `emerld`", "did you mean `emerald`?"],
    );
    // An item component is a name, not a vanilla id.
    one_error(
        r#"component oil() { <honey_bottle name="Oil"/> }
component c() { <area/> fn f() { party.has("oil"); } }"#,
        &["unknown item `oil`", "without quotes (`oil`)"],
    );
}

#[test]
fn a_vanilla_item_elsewhere_is_an_unknown_name() {
    one_error(
        r#"component c() { <area/> fn f() { let x = emerald; } }"#,
        &[
            "unknown name `emerald`",
            "its bare name is a value only where an `ItemType` is expected",
        ],
    );
}

#[test]
fn names_in_scope_win_over_vanilla_items() {
    // A local named like an item is the local (and here it's an int, so it doesn't fit).
    one_error(
        r#"component c() { <area/> fn f() { let emerald = 3; party.has(emerald); } }"#,
        &["expected `ItemType`, found this value of type `int`"],
    );
}

#[test]
fn declared_kind_decides_an_ambiguous_root() {
    let c = no_errors(
        r#"component lamp() -> Item { <lantern name="L"/> }
component big_bell() -> Prop { <bell/> }"#,
    );
    let mut regs: Vec<String> = c.tables[0]
        .elements
        .values()
        .filter_map(|i| match &i.target {
            TagTarget::Vanilla { registry, id, .. } => Some(format!("{}:{id}", registry.prefix())),
            _ => None,
        })
        .collect();
    regs.sort();
    assert_eq!(regs, vec!["block:bell", "item:lantern"]);
}

#[test]
fn slots_in_templates_take_at_most_one_element_per_branch() {
    let decls = r#"component post(sign: Prop, children: [Prop] = []) { <group>{sign}{children}</group> }
component stall(awning: Prop? = none, children: [Prop] = []) { <group>{awning}{children}</group> }"#;
    let src = |body: &str| {
        format!("import \"lib.rml\";\n{decls}\ncomponent c() {{ <area>{body}</area> }}")
    };
    // An `{% if %}` or `{% pick %}` whose every branch fills the slot once: fine.
    no_errors(&src(
        r#"<post>{% if gloom > 0.5 %}<oak_sign slot="sign"/>{% else %}<birch_sign slot="sign"/>{% endif %}</post>
           <post>{% pick %}<oak_sign slot="sign"/>{% or %}<birch_sign slot="sign"/>{% endpick %}</post>
           <stall>{% if gloom > 0.5 %}<oak_sign slot="awning"/>{% endif %}<barrel/></stall>"#,
    ));
    // On an entity (its equipment params are optional), a branch may fill nothing.
    no_errors(&src(
        r#"<zombie>{% if gloom > 0.5 %}<iron_axe slot="mainhand"/><iron_helmet slot="head"/>{% endif %}</zombie>"#,
    ));
    // A `{% for %}` can't fill a slot.
    one_error(
        &src(r#"<post>{% for i in 0..1 %}<oak_sign slot="sign"/>{% endfor %}</post>"#),
        &["can't be inside a `{% for %}`", "<group slot=\"sign\">"],
    );
    // Two elements for one slot in a branch.
    one_error(
        &src(
            r#"<post>{% if gloom > 0.5 %}<oak_sign slot="sign"/><birch_sign slot="sign"/>{% else %}<oak_sign slot="sign"/>{% endif %}</post>"#,
        ),
        &["fills `slot=\"sign\"` of `<post>` with 2 elements; it takes one"],
    );
    one_error(
        &src(
            r#"<zombie>{% if gloom > 0.5 %}<iron_axe slot="mainhand"/>{% if gloom > 0.7 %}<stick slot="mainhand"/>{% endif %}{% endif %}</zombie>"#,
        ),
        &["with 2 elements"],
    );
    // A required param must be filled in every branch.
    one_error(
        &src(r#"<post>{% if gloom > 0.5 %}<oak_sign slot="sign"/>{% endif %}</post>"#),
        &["`<post>`'s `sign` must be given", "add an `{% else %}`"],
    );
    // As an attribute and as a child, of a native element or a component, directly or in a
    // block: an error saying so.
    for body in [
        r#"<zombie head={<iron_helmet/>}><stick slot="head"/></zombie>"#,
        r#"<zombie head={<iron_helmet/>}>{% if gloom > 0.5 %}<stick slot="head"/>{% endif %}</zombie>"#,
    ] {
        one_error(
            &src(body),
            &[
                "`head` of `<zombie>` is given twice: as the attribute `head=` and as a child with `slot=\"head\"`",
                "keep one",
            ],
        );
    }
    one_error(
        &src(r#"<stall awning={<block:barrel/>}><barrel slot="awning"/></stall>"#),
        &["`awning` of `<stall>` is given twice: as the attribute"],
    );
    one_error(
        &src(r#"<zombie head={<iron_helmet/>} head={<stick/>}/>"#),
        &["`head` is written twice on this `<zombie>`"],
    );
    // Directly and in a block: twice.
    one_error(
        &src(
            r#"<stall><oak_sign slot="awning"/>{% if gloom > 0.5 %}<birch_sign slot="awning"/>{% endif %}</stall>"#,
        ),
        &["`awning` of `<stall>` is given more than once"],
    );
    // A block filling a component's slot holds nothing else.
    one_error(
        &src(r#"<stall>{% if gloom > 0.5 %}<oak_sign slot="awning"/><barrel/>{% endif %}</stall>"#),
        &["holds other children too", "<group slot=\"awning\">"],
    );
    // The group form still works, and its contents are checked.
    no_errors(&src(
        r#"<post><group slot="sign">{% if gloom > 0.5 %}<oak_sign/>{% else %}<lamp_column/>{% endif %}</group></post>"#,
    ));
    one_error(
        &src(r#"<post><group slot="sign"><zombie/></group></post>"#),
        &["`<zombie>`", "can't go here: expected `Prop`"],
    );
}

#[test]
fn pick_is_a_template_block() {
    no_errors(
        r#"component c() { <area>{% pick %}<barrel/>{% or weight 3 %}<chest/><barrel/>{% or %}<composter/>{% endpick %}</area> }"#,
    );
    let errs = errors(&check_src(
        r#"component c() { <area><pick><barrel/></pick></area> }"#,
    ));
    assert!(
        errs[0].contains("`<pick>` is a template block") && errs[0].contains("{% pick %}"),
        "{errs:?}"
    );
    let errs = errors(&check_src(
        r#"component c() { <area>{% pick weight 0 %}<barrel/>{% endpick %}</area> }"#,
    ));
    assert!(
        errs[0].contains("a pick weight is a positive whole number"),
        "{errs:?}"
    );
}

// ===================== `..rest` forwarding =====================

/// A component forwarding to a vanilla chest, and one chaining through it.
const REST: &str = r#"
component locker(sealed: bool = false, ..rest) -> Prop { <chest locked={sealed} {..rest}/> }
component crate_of(..more) -> Prop { <locker sealed {..more}/> }
"#;

#[test]
fn rest_forwards_the_targets_params_and_chains() {
    let c = no_errors(&format!(
        r#"{REST}
component c() {{ <area>
    <locker loot="village" style={{s}} side="left"/>
    <crate_of loot="tower"/>
    <locker sealed loot="x" ref="l"/>
</area> }}
style s {{ wear: 0.5 }}"#
    ));
    let tab = c.table(FileId(0));
    let mut forwarded: Vec<String> = tab
        .attrs
        .values()
        .filter_map(|t| match t {
            AttrTarget::Forwarded(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    forwarded.sort();
    assert_eq!(forwarded, ["loot", "loot", "loot"]);
    // `style`, `side` and `ref` stay on the use; `sealed` is the locker's own.
    for t in [
        AttrTarget::Style,
        AttrTarget::Placement("side".into()),
        AttrTarget::Ref("l".into()),
        AttrTarget::Param("sealed".into()),
    ] {
        assert!(tab.attrs.values().any(|x| *x == t), "missing {t:?}");
    }
}

#[test]
fn rest_misspelt_attribute_suggests_the_targets_params() {
    one_error(
        &format!("{REST}\ncomponent c() {{ <area><crate_of lot=\"x\"/></area> }}"),
        &[
            "unknown attribute `lot` on `<crate_of>`",
            "did you mean `loot`?",
            "forwards to its `<locker>`: loot: text?",
        ],
    );
}

#[test]
fn rest_attribute_written_on_the_target_is_not_forwarded() {
    // `locked` is set by the locker on its chest, so it can't come from the use; the chain
    // reports it too.
    let main =
        format!("{REST}\ncomponent c() {{ <area><locker locked/><crate_of locked/></area> }}");
    let errs = errors(&check_src(&main));
    assert_eq!(errs.len(), 2, "{}", errs.join("\n"));
    assert!(
        errs[0]
            .contains("`<locker>` can't take `locked`: it sets `locked` on its `<chest>` itself"),
        "{}",
        errs[0]
    );
    assert!(
        errs[1]
            .contains("`<crate_of>` can't take `locked`: it sets `locked` on its `<chest>` itself"),
        "{}",
        errs[1]
    );
}

#[test]
fn rest_must_be_spread_and_only_by_its_component() {
    one_error(
        "component c(..rest) { <area/> }",
        &[
            "`..rest` is never spread",
            "write `{..rest}` among the attributes",
        ],
    );
    one_error(
        "component c(..rest) { <area {..other}><chest {..rest}/></area> }",
        &[
            "`{..other}`: component `c` has no `..other` param",
            "write `{..rest}`",
        ],
    );
    one_error(
        "component c() { <area {..rest}/> }",
        &[
            "`{..rest}`: component `c` has no `..rest` param",
            "component c(..., ..rest)",
        ],
    );
    one_error(
        "component c(..rest) { <area><group {..rest}/></area> }",
        &["`<group>` takes no attributes to forward"],
    );
    one_error(
        "component c(x: int = 1, ..x) { <area {..x}/> }",
        &["`x` is already declared in this component"],
    );
}

#[test]
fn rest_spread_many_times_forwards_what_every_target_takes() {
    // Twice, and inside a loop: both chests take `loot` and `locked`.
    let decls = "component pair(..rest) -> Prop { <group><chest {..rest}/>{% for i in 0..2 %}<barrel {..rest}/>{% endfor %}</group> }";
    let c = no_errors(&format!(
        "{decls}\ncomponent c() {{ <area><pair loot=\"x\" locked/></area> }}"
    ));
    let n = c
        .table(FileId(0))
        .attrs
        .values()
        .filter(|t| matches!(t, AttrTarget::Forwarded(_)))
        .count();
    assert_eq!(n, 2);
    // A param only one target takes isn't forwarded, and the error says which target lacks it.
    one_error(
        "component job(..rest) { <group><quest title=\"Errand\" {..rest}/><chest {..rest}/></group> }\ncomponent c() { <area><job main/></area> }\nimport \"std/quests.rml\";",
        &[
            "`<job>` can't take `main`: it forwards its attributes to `<chest>` too, which takes no `main`",
        ],
    );
}

#[test]
fn rest_spread_many_times_requires_what_any_target_requires() {
    let decls = "component a(x: int) -> Prop { <chest/> }\ncomponent b(x: int = 1) -> Prop { <chest/> }\ncomponent ab(..rest) { <group><a {..rest}/><b {..rest}/></group> }";
    no_errors(&format!(
        "{decls}\ncomponent c() {{ <area><ab x={{3}}/></area> }}"
    ));
    one_error(
        &format!("{decls}\ncomponent c() {{ <area><ab/></area> }}"),
        &[
            "`<ab>` is missing `x` (`int`), which it forwards to its `<a>` and `<b>` and has no default",
        ],
    );
    // The same name with different types can't be forwarded.
    one_error(
        "component a(x: int = 1) -> Prop { <chest/> }\ncomponent b(x: text = \"\") -> Prop { <chest/> }\ncomponent ab(..rest) { <group><a {..rest}/><b {..rest}/></group> }\ncomponent c() { <area><ab x={3}/></area> }",
        &["`<ab>` can't take `x`: its targets take `x` as different types (`int`, `text`)"],
    );
}

#[test]
fn rest_conflicts_apply_per_target() {
    // The component sets `locked` on one of its targets: `locked` can't come from the use,
    // though the other target would take it.
    one_error(
        "component two(..rest) -> Prop { <group><chest locked {..rest}/><barrel {..rest}/></group> }\ncomponent c() { <area><two locked/></area> }",
        &["`<two>` can't take `locked`: it sets `locked` on its `<chest>` itself"],
    );
    no_errors(
        "component two(..rest) -> Prop { <group><chest locked {..rest}/><barrel {..rest}/></group> }\ncomponent c() { <area><two loot=\"x\"/></area> }",
    );
}

#[test]
fn rest_is_opaque() {
    one_error(
        "component c(..rest) { <area {..rest}><chest loot={rest}/></area> }",
        &["`rest` holds forwarded attributes and can only be spread"],
    );
    one_error(
        "component c(..rest) { <area {..rest}>{rest}</area> }",
        &["`rest` holds forwarded attributes and can only be spread"],
    );
    one_error(
        "component c(..rest) { <area {..rest}/> fn f() { let w = <witch {..rest}/>; } }",
        &["an element written as a value can't spread `..rest`"],
    );
}

#[test]
fn rest_required_params_are_required_at_the_use() {
    // `<quest>` needs a `title`; forwarded, the use must give it (the quest itself doesn't).
    let decls = "component job(..rest) { <quest {..rest}/> }\nimport \"std/quests.rml\";";
    no_errors(&format!(
        "{decls}\ncomponent c() {{ <area><job title=\"Errand\"/></area> }}"
    ));
    one_error(
        &format!("{decls}\ncomponent c() {{ <area><job/></area> }}"),
        &[
            "`<job>` is missing `title` (`text`), which it forwards to its `<quest>` and has no default",
        ],
    );
    // Slots aren't forwarded: only attributes are.
    let errs = errors(&check_src(
        "component deal(..rest) { <trade result={<bread/>} {..rest}/> }\ncomponent c() { <area><villager><deal><emerald slot=\"cost\"/></deal></villager></area> }",
    ));
    assert_eq!(errs.len(), 2, "{}", errs.join("\n"));
    assert!(errs[0].contains("has no param `cost`"), "{}", errs[0]);
    assert!(
        errs[0].contains("`..rest` forwards attributes only, not slot children"),
        "{}",
        errs[0]
    );
    assert!(
        errs[1].contains("`<deal>` is missing `cost`"),
        "{}",
        errs[1]
    );
}

#[test]
fn rest_onto_a_placeholder_forwards_anything() {
    let c = check_src(
        "component hut(..rest) { <stilt_hut {..rest}/> }\ncomponent c() { <area><hut legs={4}/></area> }",
    );
    assert!(errors(&c).is_empty(), "{:?}", errors(&c));
    assert_eq!(placeholder_names(&c), ["component <stilt_hut>"]);
}

#[test]
fn style_is_accepted_everywhere_and_never_a_param() {
    no_errors(
        r#"style s { wear: 0.5 }
component k() -> Prop { fn build(box: Box) { } }
component c() { <area style={s}><group style={s}><chest style={s}/><k style={s}/></group><hut><floor style={s}><room style={s}/></floor></hut></area> }"#,
    );
    // `style` is also a script keyword, which the parser reports first.
    let errs = errors(&check_src("component c(style: int = 1) { <area/> }"));
    assert!(
        errs.iter()
            .any(|e| e.contains("a component can't declare a param named `style`")),
        "{errs:?}"
    );
}

#[test]
fn a_policy_on_a_function_that_never_waits_is_a_warning() {
    let c = no_errors(
        "component m() {
    <area><pickup><bread/></pickup></area>
    state n: int = 0;
    exclusive fn quick() { n += 1; }
    queued fn slow() { wait 1s; }
    restarting fn calls_slow() { slow(); }
    exclusive on pickup { quick(); }
    queued fn forks() { fork slow(); }
}",
    );
    let w: Vec<String> = warnings(&c)
        .into_iter()
        .filter(|w| w.contains("changes nothing"))
        .collect();
    assert_eq!(w.len(), 3, "{w:#?}");
    assert!(w[0].contains("`exclusive` changes nothing here: `fn quick` never waits"));
    assert!(w[1].contains("`on pickup`"));
    assert!(w[2].contains("`queued` changes nothing here: `fn forks`"));
}

#[test]
fn code_that_waits_must_say_what_overlapping_calls_do() {
    let c = check_src(
        "component m() {
    <map title=\"M\"><area><other ref=\"o\"/><pickup><bread/></pickup></area></map>
    state n: int = 0;
    fn slow() { wait 1s; }
    fn calls(k: int) { if k > 1 { o.talk(); } }
    on pickup { parallel { \"A\": \"Hello.\"; } }
    when n > 2 { wait until n > 4; }
    for q in note.all { when q.read { choose { \"A\" => {}, } } }
    fn waits_in_a_loop() { while n < 3 { wait 1s; } }
    // Not code that waits.
    on start { wait 1s; o.talk(); }
    fn forks() { fork slow(); emit gone; }
    fn quick() { n += 1; }
}
component other() {
    <block:stone/>
    pub exclusive fn talk() { \"B\": \"Hello.\"; }
}
component note() { <record/> pub state read: bool = false; }",
    );
    let e: Vec<String> = errors(&c);
    let what: Vec<&str> = e
        .iter()
        .map(|m| {
            let m = m.split(": error: ").nth(1).unwrap();
            m.split(" can wait, so it may be started again while it runs")
                .next()
                .unwrap()
        })
        .collect();
    assert_eq!(
        what,
        [
            "`fn slow`",
            "`fn calls`",
            "`on pickup`",
            "`when`",
            "`when`",
            "`fn waits_in_a_loop`"
        ],
        "{e:#?}"
    );
    // The statement that waits, through the calls, and the four words.
    let shown = c.program.render_diagnostics();
    for want in [
        "main.rml:5:35: it waits for this call",
        "main.rml:17:31: which waits here",
        "`exclusive fn calls`: a call while one runs is ignored",
        "`queued fn calls`: a call waits for the running one to end",
        "`restarting fn calls`: a call cancels the running one",
        "`concurrent fn calls`: every call runs at once",
        "`exclusive when`:",
    ] {
        assert!(shown.contains(want), "no {want:?} in\n{shown}");
    }
}

#[test]
fn on_start_runs_once_so_a_policy_there_changes_nothing() {
    let c = no_errors("component m() { <area/> exclusive on start { wait 1s; } }");
    let w = warnings(&c);
    assert!(
        w.iter()
            .any(|w| w.contains("changes nothing here: `on start` runs once per world")),
        "{w:#?}"
    );
}

#[test]
fn a_function_that_ignores_or_awaits_a_call_of_itself_is_an_error() {
    let go = |p: &str, body: &str| {
        check_src(&format!(
            "component m() {{ <area/> state n: int = 0; {p} fn go() {{ {body} }}
    concurrent fn through() {{ wait 1s; go(); }} }}"
        ))
    };
    for (p, body, what) in [
        ("exclusive", "wait 1s; go();", "is always ignored"),
        ("exclusive", "through();", "is always ignored"),
        (
            "queued",
            "choose { \"A\" => { if n > 1 { go(); } }, }",
            "waits for ever",
        ),
    ] {
        let e = errors(&go(p, body));
        assert_eq!(e.len(), 1, "{body}: {e:#?}");
        assert!(e[0].contains(what), "{}", e[0]);
    }
    for (p, body) in [
        ("concurrent", "wait 1s; go();"),
        ("restarting", "wait 1s; go();"),
        ("queued", "wait 1s; fork go();"),
    ] {
        let e = errors(&go(p, body));
        assert!(e.is_empty(), "{body}: {e:#?}");
    }
}

#[test]
fn a_loop_variable_may_have_a_type() {
    let keep = "component keep(stone: Block = \"stone\", r: real = 1.0) -> Prop { fn build(box: Box) { box.set(0, 0, 0, stone); } }\n";
    let markup = |m: &str| check_src(&format!("{keep}component m() {{ <area>{m}</area> }}"));
    // Without a type a list written in place is text.
    let e = errors(&markup(
        "{% for s in [\"sandstone\", \"tuff\"] %}<keep stone={s}/>{% endfor %}",
    ));
    assert_eq!(e.len(), 1, "{e:#?}");
    for ok in [
        "{% for s: Block in [\"sandstone\", \"tuff\"] %}<keep stone={s}/>{% endfor %}",
        "{% for c: Color in [\"red\", \"blue\"] %}<keep stone={dyed(\"white_wool\", c)}/>{% endfor %}",
        "{% for r: real in [1, 2.5] %}<keep r={r}/>{% endfor %}",
        "{% for i: int in 0..3 %}<keep r={i}/>{% endfor %}",
        "{% for i: int in [1, 2] %}<keep r={i}/>{% endfor %}",
    ] {
        let c = markup(ok);
        assert_eq!(c.errors(), 0, "{ok}\n{}", c.program.render_diagnostics());
    }
    for (bad, want) in [
        (
            "{% for s: Block in [\"sandstone\", \"tufff\"] %}<keep stone={s}/>{% endfor %}",
            "did you mean `tuff`?",
        ),
        (
            "{% for s: int in [\"a\"] %}<keep/>{% endfor %}",
            "expected `int`, found this value of type `text`",
        ),
        (
            "{% for s: Block in 0..3 %}<keep/>{% endfor %}",
            "a range gives `int`s, not `Block`s",
        ),
        (
            "{% for s: Blok in [\"stone\"] %}<keep/>{% endfor %}",
            "`Blok`",
        ),
    ] {
        let c = markup(bad);
        let shown = c.program.render_diagnostics();
        assert!(
            c.errors() == 1 && shown.contains(want),
            "{bad}: no {want:?} in\n{shown}"
        );
    }
    // In scripts, and where the type of the list is known anyway.
    no_errors(
        "component tower(stones: [Block] = [\"stone\", \"tuff\"]) -> Prop {
    fn build(box: Box) {
        let y = 0;
        for s: Block in [\"stone\", \"dirt\"] { box.set(0, y, 0, s); y += 1; }
        for s: Block in stones { box.set(0, y, 0, s); y += 1; }
        for i: int in 0..3 { box.set(i, 0, 1, \"stone\"); }
    }
}",
    );
}

// ===================== optional values =====================

/// A map whose zombie's `hurt` handler is `fn hit(z: ref Entity, by: ref Entity?) { body }`, with a
/// helper `fn hurt_it(e: ref Entity)` and `fn count(k: int) -> int`.
fn on_hurt(body: &str) -> String {
    format!(
        r#"component m() {{
    <map title="T"><area><zombie ref="zed" on:hurt={{hit}}/></area></map>
    state n: int = 0;
    fn hurt_it(e: ref Entity) {{ }}
    fn count(k: int) -> int {{ return k; }}
    concurrent fn hit(z: ref Entity, by: ref Entity?) {{ {body} }}
}}"#
    )
}

#[test]
fn an_action_on_an_optional_needs_question_dot() {
    one_error(
        &on_hurt(r#"by.effect("slowness");"#),
        &[
            "`by` may be none, so calling `effect` on it needs `?.`",
            "write `by?.effect(...)`: it runs only if `by` is there",
            "or check it first: `if by != none { by.effect(...); }`",
        ],
    );
    no_errors(&on_hurt(r#"by?.effect("slowness"); by?.teleport_to(zed);"#));
    // A read through the optional is optional too, so an action on it needs `?.` as well.
    one_error(
        &on_hurt("by.room.lock_doors();"),
        &["`by.room` may be none, so calling `lock_doors` on it needs `?.`"],
    );
    // Once a `?` is written, the whole chain runs only if `by` is there.
    no_errors(&on_hurt("by?.room.lock_doors(); by.room?.lock_doors();"));
}

#[test]
fn a_read_of_an_optional_is_optional() {
    let c = no_errors(&on_hurt("let h = by.health; let a = by?.alive;"));
    let types: Vec<String> = c.tables[0]
        .expr_types
        .values()
        .map(|t| c.env.show(t))
        .collect();
    assert!(types.contains(&"int?".to_string()), "{types:?}");
    assert!(types.contains(&"bool?".to_string()), "{types:?}");
    one_error(
        &on_hurt("n = by.health;"),
        &[
            "expected `int`, found this value of type `int?`",
            "`by.health` may be none: write `by.health ?? default` for a fallback, or check it first: `if by.health != none { ... }`",
        ],
    );
    one_error(
        &on_hurt("if by.health > 3 { }"),
        &["`>` needs two numbers", "`by.health ?? default`"],
    );
    one_error(
        &on_hurt(r#"party.say("hp {by.health}");"#),
        &[
            "a `int?` can't be written into text",
            "`by.health ?? default`",
        ],
    );
}

#[test]
fn passing_an_optional_lists_the_three_ways() {
    one_error(
        &on_hurt("hurt_it(by);"),
        &[
            "expected `ref Entity`, found this value of type `ref Entity?`",
            "`by` may be none; there are three ways:",
            "`by?` makes the whole call run only when it is there",
            "`by ?? default` uses a fallback when it is none",
            "or check it first: `if by != none { ... }`",
        ],
    );
    no_errors(&on_hurt("hurt_it(by?); hurt_it(by ?? zed);"));
    // A value-returning call with an `x?` argument gives an optional.
    no_errors(&on_hurt(
        "let k: int? = count(by.health?); n = count(by.health?) ?? 0;",
    ));
    one_error(
        &on_hurt("n = count(by.health?);"),
        &["expected `int`, found this value of type `int?`"],
    );
}

#[test]
fn question_mark_only_goes_before_a_dot_or_after_an_argument() {
    one_error(
        &on_hurt("let x = by?;"),
        &[
            "`by?` can't go here",
            "`?` goes before `.`",
            "for a value, write `by ?? default`",
        ],
    );
    one_error(&on_hurt("let x = (by?).health;"), &["`by?` can't go here"]);
    // On a value that is never none it changes nothing: a warning.
    let c = no_errors(&on_hurt("zed?.wake();"));
    assert!(
        warnings(&c)
            .iter()
            .any(|w| w.contains("`zed` is never none here, so `?` changes nothing")),
        "{:?}",
        warnings(&c)
    );
    let c = no_errors(&on_hurt("if by != none { by?.wake(); }"));
    assert!(
        warnings(&c)
            .iter()
            .any(|w| w.contains("`by` is never none here (it was checked above)")),
        "{:?}",
        warnings(&c)
    );
}

#[test]
fn coalesce_gives_a_fallback_of_the_same_type() {
    no_errors(&on_hurt(
        "n = by.health ?? 0; let r: real = by.health ?? 0.5;",
    ));
    one_error(
        &on_hurt(r#"n = by.health ?? "lots";"#),
        &["the fallback is a `text`, but the value it stands in for is a `int`"],
    );
    let c = no_errors(&on_hurt("n = n ?? 1;"));
    assert!(
        warnings(&c)
            .iter()
            .any(|w| w.contains("`n` is never none here, so `??` changes nothing")),
        "{:?}",
        warnings(&c)
    );
}

#[test]
fn checking_for_none_narrows_an_optional() {
    for body in [
        "if by != none { by.wake(); n = by.health; }",
        "if none != by { by.wake(); }",
        "if by == none { return; } by.wake();",
        "if by == none { n = 1; return; } else if n > 2 { return; } by.wake();",
        "if by == none { } else { by.wake(); }",
        "if by != none && by.health > 3 { by.wake(); }",
        "if by == none || by.health > 3 { } else { by.wake(); }",
        "if !(by == none) { by.wake(); }",
        "if by.alive == true { by.wake(); }",
        "if n > 1 && by.alive == true { by.wake(); }",
        "if by?.alive != true { } else { by.wake(); }",
        "while by != none { by.wake(); wait 1s; }",
        "if by != none { n = 1; } else { return; } by.wake();",
    ] {
        no_errors(&on_hurt(body));
    }
}

/// `spacing` and `jitter` are params of `<group>` (docs/LAYOUT.md, the `grid` layout): no
/// placeholder warning, the wrong type is an error, and they don't flow into what is inside.
#[test]
fn a_groups_grid_takes_spacing_and_jitter() {
    let group = |attrs: &str| {
        check_str(&format!(
            "component g() {{ <group layout=\"grid\" {attrs}><stone/><stone/></group> }}"
        ))
    };
    let ck = group("spacing={3} jitter={1}");
    assert!(
        ck.program.diagnostics.is_empty(),
        "{}",
        ck.program.render_diagnostics()
    );
    assert_eq!(group("spacing=\"wide\"").errors(), 1);
}

/// `{% if x != none %}` in markup narrows like `if` in a script: in its branch, and in the
/// `{% elif %}`s and the `{% else %}` after an `{% if x == none %}`.
#[test]
fn checking_for_none_in_markup_narrows_an_optional() {
    let src = |body: &str| {
        format!(
            r#"component grave(name: text? = none, years: int? = none) {{
    <group>{body}</group>
}}
component stone(n: int, label: text = "") -> Prop {{
    fn build(box: Box) {{ box.sign(0, n, 0, label); }}
}}"#
        )
    };
    for ok in [
        r#"{% if years != none %}<stone n={years} label="{years} years"/>{% endif %}"#,
        r#"{% if years == none %}<bell/>{% elif years > 3 %}<stone n={years}/>{% else %}<stone n={years}/>{% endif %}"#,
        r#"{% if name != none && years != none %}<stone n={years} label={name}/>{% endif %}"#,
    ] {
        let ck = check_str(&src(ok));
        assert_eq!(ck.errors(), 0, "{}", ck.program.render_diagnostics());
    }
    for bad in [
        r#"{% if years == none %}<stone n={years}/>{% endif %}"#,
        r#"{% if years != none %}<bell/>{% endif %}<stone n={years}/>"#,
        r#"{% if name != none %}<stone n={years}/>{% endif %}"#,
    ] {
        assert_eq!(check_str(&src(bad)).errors(), 1, "{bad}");
    }
}

#[test]
fn narrowing_stops_where_it_no_longer_holds() {
    for (body, why) in [
        ("if by != none { } by.wake();", "after the `if`"),
        (
            "if by == none { n = 1; } by.wake();",
            "the branch doesn't leave",
        ),
        ("if by != none || n > 1 { by.wake(); }", "`||`"),
        ("if by.alive || n > 1 { by.wake(); }", "`||` with a read"),
        ("if by == none { by.wake(); }", "the wrong branch"),
        (
            "if by != none { } else { by.wake(); }",
            "the else of `!= none`",
        ),
        (
            "let t: ref Entity? = by; if t != none { t = none; t.wake(); }",
            "assigned",
        ),
        (
            "if by != none { let by: ref Entity? = zed; by.wake(); }",
            "a new binding",
        ),
    ] {
        let c = check_src(&on_hurt(body));
        let errs = errors(&c);
        assert!(
            errs.iter()
                .any(|e| e.contains("may be none, so calling `wake`")),
            "{why}: {body}\n{errs:#?}"
        );
    }
}

/// `m` with two optional locals (`x`, `z`) and `body` in a function.
fn with_optionals(body: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\"/>
    state y: int = 0;
    state c: bool = false;
    concurrent fn go(x0: int?) {{ let x: int? = x0; let z: int? = x0; let n = 0; {body} }}
}}"
    )
}

#[test]
fn a_loop_that_assigns_a_name_ends_its_narrowing() {
    // On the second pass `x` is what the body left there.
    for body in [
        "if x != none { while n < 2 { y = x + 1; x = none; n += 1; } }",
        "if x != none { for i in 0..2 { y = x + 1; x = none; } }",
        "if x == none { return; } while n < 2 { y = x + 1; x = none; n += 1; }",
        // In the condition itself.
        "if x != none { while x + 1 < 9 { x = none; } }",
        // Assigned in a nested block or loop, `choose`, or only sometimes.
        "if x != none { while n < 2 { y = x + 1; if c { x = none; } n += 1; } }",
        "if x != none { while n < 2 { y = x + 1; for i in 0..2 { x = z; } n += 1; } }",
        "if x != none { for i in 0..2 { while n < 2 { y = x + 1; n += 1; } x = none; } }",
        "if x != none { for i in 0..2 { y = x + 1; choose { \"A\" => { x = none; }, } } }",
        // The loop's condition narrows another name only.
        "if x != none { while z != none { y = x + 1; x = none; } }",
        // After the loop.
        "if x != none { while n < 2 { x = none; n += 1; } y = x + 1; }",
    ] {
        let e = one_error(&with_optionals(body), &["can't combine `int?` and `int`"]);
        assert!(
            body.contains("y = x + 1; }") && body.ends_with("y = x + 1; }")
                || e.contains("`x` was checked before the loop, but the loop assigns it (line 5)"),
            "{body}\n{e}"
        );
    }
    // An action on an element says so too.
    one_error(
        &on_hurt(
            "let t: ref Entity? = by; if t != none { while n < 2 { t.wake(); t = none; n += 1; } }",
        ),
        &["`t` may be none, so calling `wake`", "the loop assigns it"],
    );
}

#[test]
fn a_loop_keeps_the_narrowing_it_proves_or_leaves_alone() {
    for body in [
        // The loop's own condition checks it on every pass.
        "if x != none { while x != none { y = x + 1; x = none; } }",
        "while x != none && n < 2 { y = x + 1; x = z; n += 1; }",
        "if x != none { while n < 2 { if x != none { y = x + 1; } x = none; n += 1; } }",
        // Not assigned in the loop.
        "if x != none { while n < 2 { y = x + 1; n += 1; } y = x + 1; }",
        "if x != none { for i in 0..2 { for j in 0..2 { y = x + 1; z = none; } } }",
        // An inner variable of the same name is another one.
        "if x != none { for i in 0..2 { if c { let z: int? = none; z = 2; } y = x + 1; } }",
        "if x != none && z != none { for i in 0..2 { y = x + z; if c { let z = 1; z = 2; } } }",
        // Assigned before the loop, checked after.
        "x = none; if x != none { while n < 2 { y = x + 1; n += 1; } }",
        // The value is computed before the name is assigned.
        "if x != none { x = x + 1; }",
        "while x != none && n < 2 { x = x + 1; n += 1; }",
    ] {
        no_errors(&with_optionals(body));
    }
}

#[test]
fn a_branch_that_assigns_a_name_proves_nothing_after_the_if() {
    one_error(
        &with_optionals("if x != none { if c { x = none; } y = x + 1; }"),
        &["can't combine `int?` and `int`"],
    );
    // The other branches don't follow it, nor does the rest when it leaves.
    no_errors(&with_optionals(
        "if x != none { if c { x = none; } else if n > 0 { y = x + 1; } else { x = x + 1; } }",
    ));
    no_errors(&with_optionals(
        "if x != none { if c { x = none; return; } y = x + 1; }",
    ));
    one_error(
        &with_optionals("if x != none { x = none; } else { return; } y = x + 1;"),
        &["can't combine `int?` and `int`"],
    );
    no_errors(&with_optionals(
        "if x != none { z = none; } else { return; } y = x + 1;",
    ));
}

#[test]
fn a_loop_that_assigns_a_name_ends_what_is_proved() {
    let with = |body: &str| {
        format!(
            "{STEPS}component z(children: [task | prize] = []) {{ <record ref=\"parts\">{{children}}</record> fn f() {{ for t in parts.children {{ let u = t; let n = 0; {body} }} }} }}"
        )
    };
    no_errors(&with(
        "if u is ref task { while n < 2 { if u.ready { } n += 1; } }",
    ));
    one_error(
        &with("if u is ref task { while n < 2 { if u.ready { } u = t; n += 1; } }"),
        &["has no member `ready`"],
    );
    no_errors(&with(
        "while u is ref task && n < 2 { if u.ready { } u = t; n += 1; }",
    ));
}

#[test]
fn a_bool_read_through_an_optional_is_no_condition() {
    // `bool?` doesn't become `bool` (user, 2026-12-07); `== true` says what none means, and
    // proves the chain there.
    no_errors(&on_hurt(
        "if by.alive == true { by.wake(); } while by?.alive != false { wait 1s; }",
    ));
    let shown = one_error(
        &on_hurt("if by.alive { }"),
        &[
            "expected `bool`, found this value of type `bool?`",
            "write `by.alive == true` (false when it is none)",
        ],
    );
    assert!(shown.contains("`by.alive ?? default`"), "{shown}");
    one_error(
        &on_hurt("if !by.alive { }"),
        &["expected `bool`, found this value of type `bool?`"],
    );
    one_error(
        &on_hurt("let b: bool? = by.alive; if b { }"),
        &["expected `bool`, found this value of type `bool?`"],
    );
}

/// A map with a lever whose `use` handler is `go`, and the given members.
fn lever(members: &str) -> String {
    format!(
        r#"component m() {{
    <map title="T"><area><block:lever on:use={{go}}/></area></map>
    {members}
}}"#
    )
}

#[test]
fn player_may_be_none_without_a_triggering_player() {
    // A click has a player; an action on it is fine.
    no_errors(&lever("fn go() { player.give(emerald); }"));
    one_error(
        &lever("fn go() { } on start { player.give(emerald); }"),
        &[
            "`player` may be none, so calling `give` on it needs `?.`",
            "`player` may be none here: a `start` handler runs with no player",
        ],
    );
    no_errors(&lever("fn go() { } on start { player?.give(emerald); }"));
    one_error(
        r#"component m() {
    <map title="T"><area><zombie on:death={d}/></area></map>
    fn d() { player.give(emerald); }
}"#,
        &["`player` is the attacker only when a player attacked"],
    );
    // A function bound to an event without a player, and one called from such a handler.
    one_error(
        r#"component m() {
    <map title="T"><area><zombie on:tick={t}/></area></map>
    fn t() { player.give(emerald); }
}"#,
        &["`t` handles `tick` (`on:tick`)"],
    );
    one_error(
        &lever("fn go() { } on start { helper(); } fn helper() { player.give(emerald); }"),
        &["`helper` is called from `on start`, where `player` may be none"],
    );
    one_error(
        &lever("concurrent fn go() { wait 1s; helper(); } fn helper() { player.give(emerald); }"),
        &["`helper` is called from `fn go`, where `player` may be none"],
    );
}

#[test]
fn player_may_have_left_after_a_wait() {
    one_error(
        &lever("concurrent fn go() { wait 1s; player.give(emerald); }"),
        &[
            "`player` may be none, so calling `give` on it needs `?.`",
            "after a wait (`wait`, a dialogue line, `choose`, or a call that waits) the player who started this may have left",
        ],
    );
    for body in [
        "concurrent fn go() { player.give(emerald); wait 1s; player?.give(emerald); }",
        "concurrent fn go() { wait 1s; if player != none { player.give(emerald); } }",
        "concurrent fn go() { wait 1s; if player == none { return; } player.give(emerald); }",
        "concurrent fn go() { if n > 1 { player.give(emerald); } else { wait 1s; } }",
        "concurrent fn go() { wait 1s; if player?.holds(emerald) == true { } }",
        "concurrent fn go() { slow(); player?.actionbar(\"x\"); } concurrent fn slow() { wait 1s; }",
        "fn go() { fork slow(); player.actionbar(\"x\"); } concurrent fn slow() { wait 1s; }",
    ] {
        let src = format!("state n: int = 0; {body}");
        no_errors(&lever(&src));
    }
    for body in [
        "concurrent fn go() { if n > 1 { wait 1s; } player.give(emerald); }",
        "concurrent fn go() { if player != none { wait 1s; player.give(emerald); } }",
        "concurrent fn go() { slow(); player.actionbar(\"x\"); } concurrent fn slow() { wait 1s; }",
        "concurrent fn go() { for i in 0..3 { player.give(emerald); wait 1s; } }",
        "concurrent fn go() { choose { \"a\" => player.give(emerald), } }",
        "concurrent fn go() { while n < 3 { player.give(emerald); wait 1s; } }",
    ] {
        let src = format!("state n: int = 0; {body}");
        let c = check_src(&lever(&src));
        let errs = errors(&c);
        assert!(
            errs.iter()
                .any(|e| e.contains("`player` may be none, so calling")),
            "{body}\n{errs:#?}"
        );
    }
}

#[test]
fn player_may_be_none_in_a_pub_fn_and_a_custom_event_handler() {
    // Optional values follow-up (user): the caller of a `pub fn`, and the emitter of a custom
    // event, are unknown, so `player` may be none there.
    one_error(
        &lever("fn go() { } pub fn gift() { player.give(emerald); }"),
        &[
            "`player` may be none, so calling `give` on it needs `?.`",
            "`gift` is a `pub fn`, so its caller is unknown",
        ],
    );
    one_error(
        r#"component bell() { <block:lever on:use={ring}/> fn ring() { emit rang(); } }
component m() {
    <map title="T"><area><bell/></area></map>
    on rang { player.give(emerald); }
}"#,
        &["`rang` is a custom event: its handler runs as whoever emitted it"],
    );
    // A function that needs a player takes one: checked at each call.
    no_errors(&lever(
        "fn go() { gift(player); } pub fn gift(p: Player) { p.give(emerald); }",
    ));
    no_errors(&lever(
        "concurrent fn go() { wait 1s; gift(player?); } pub fn gift(p: Player) { p.give(emerald); }",
    ));
    one_error(
        &lever(
            "concurrent fn go() { wait 1s; gift(player); } pub fn gift(p: Player) { p.give(emerald); }",
        ),
        &["`player` may be none"],
    );
}

// ===================== quests in std: the general features =====================

/// A record type with public state, a `let` and a private state, placed with an id.
const COUNTER: &str = r#"component counter(step: int = 1, children: [Element] = []) {
    <record>{children}</record>
    pub state count: int = 0;
    state secret: int = 0;
    pub let big: bool = count >= 10 * step;
    pub fn bump() { count += step; }
}
"#;

#[test]
fn pub_state_and_pub_let_are_readable_from_outside_without_parens() {
    no_errors(&format!(
        "{COUNTER}component m() {{ <map title=\"m\"><counter id=\"c\"/></map>
    state seen: bool = false;
    fn f() {{ if #c.big || #c.count > 3 {{ seen = true; }} #c.bump(); }} }}"
    ));
    one_error(
        &format!(
            "{COUNTER}component m() {{ <map title=\"m\"><counter id=\"c\"/></map> fn f() {{ if #c.secret > 0 {{ }} }} }}"
        ),
        &[
            "`secret` is inside component `counter`; only tests can reach it",
            "make it public (`pub state`, `pub let x: T = ...;`) or expose a `pub fn`",
        ],
    );
    one_error(
        &format!(
            "{COUNTER}component m() {{ <map title=\"m\"><counter id=\"c\"/></map> fn f() {{ #c.count = 3; }} }}"
        ),
        &[
            "`count` is state of component `counter`: it can be read from outside but only assigned inside it",
        ],
    );
    one_error(
        &format!(
            "{COUNTER}component m() {{ <map title=\"m\"><counter id=\"c\"/></map> fn f() {{ #c.big = true; }} }}"
        ),
        &["`big` is a `let` member: it is computed, so it can't be assigned"],
    );
}

#[test]
fn an_id_reaches_refs_the_author_wrote_inside_it_never_a_components_own() {
    let lib = r#"component crate_of(children: [Prop] = []) -> Prop {
    <group><chest ref="lid"/>{children}</group>
    pub fn open() { }
}
"#;
    // The author's `<barrel ref="mine"/>`, inside `#c`'s markup: reachable as `#c.mine`.
    no_errors(&format!(
        "{lib}component m() {{ <map title=\"m\"><area><crate_of id=\"c\"><barrel ref=\"mine\"/></crate_of></area></map>
    fn f() {{ #c.open(); sound(#c.mine, \"block.barrel.open\"); }} }}"
    ));
    // The component's own `<chest ref="lid">` stays hidden.
    one_error(
        &format!("{lib}component m() {{ <map title=\"m\"><area><crate_of id=\"c\"><barrel ref=\"mine\"/></crate_of></area></map>
    fn f() {{ sound(#c.lid, \"block.chest.open\"); }} }}"),
        &["`lid` is inside component `crate_of`; only tests can reach it"],
    );
}

#[test]
fn a_public_member_hides_an_authors_ref_of_its_name_and_a_private_one_doesnt() {
    let lib = r#"component crate_of(children: [Prop] = []) -> Prop {
    <group>{children}</group>
    pub fn open() { }
    fn shut() { }
}
"#;
    // `#c.open` is the `pub fn`, silently; `#c.shut` is the author's barrel (`shut` is private).
    no_errors(&format!(
        "{lib}component m() {{ <map title=\"m\"><area><crate_of id=\"c\"><barrel ref=\"open\"/><barrel ref=\"shut\"/></crate_of></area></map>
    fn f() {{ #c.open(); sound(#c.shut, \"block.barrel.open\"); }} }}"
    ));
    // No ref of that name: the private member says so.
    one_error(
        &format!(
            "{lib}component m() {{ <map title=\"m\"><area><crate_of id=\"c\"/></area></map>
    fn f() {{ #c.shut(); }} }}"
        ),
        &["`shut` is not `pub` in component `crate_of`"],
    );
}

const STEPS: &str = r#"component task(done: bool = false) {
    <record/>
    pub state active: bool = false;
    pub let ready: bool = active && done;
}
component prize(children: [Item] = []) {
    <record>{children}</record>
}
component job(children: [task | prize] = []) {
    <record ref="parts">{children}</record>
    for t in parts.children {
        when t is ref task && t.ready { finish(); }
    }
    fn finish() {
        for t in parts.children {
            if t is ref task { if t.active { } }
        }
    }
}
"#;

#[test]
fn is_narrows_a_union_of_record_types() {
    no_errors(&format!(
        "{STEPS}component m() {{ <map title=\"m\"><job><task/><prize><emerald/></prize></job></map> }}"
    ));
    // Without the test, `ready` isn't a member of every alternative.
    one_error(
        &format!(
            "{STEPS}component z(children: [task | prize] = []) {{ <record ref=\"parts\">{{children}}</record> fn f() {{ for t in parts.children {{ if t.ready {{ }} }} }} }}"
        ),
        &["has no member `ready`"],
    );
    one_error(
        &format!("{STEPS}component z(n: int = 0) {{ <record/> fn f() {{ if n is task {{ }} }} }}"),
        &["`is` tests what an element is, but `n` is a `int`"],
    );
}

#[test]
fn a_record_typed_slot_takes_only_those_records() {
    // A record goes anywhere, except where the slot names the record types it holds.
    let e = one_error(
        &format!(
            "{STEPS}component note() {{ <record/> }}
component m() {{ <map title=\"m\"><job><task/><note/></job></map> }}"
        ),
        &[
            "`<note>` (note) can't go here: expected `task | prize`",
            "allowed here: the records `<task>`, `<prize>`",
        ],
    );
    assert!(e.contains("main.rml:21:45:"), "at the `<note>`: {e}");
    // Elsewhere a record is still accepted anywhere.
    no_errors(&format!(
        "{STEPS}component m() {{ <map title=\"m\"><area><task/></area></map> }}"
    ));
}

#[test]
fn styled_text_is_a_text_element_checked_like_markup() {
    one_error(
        r#"component m() { <map title="m"/> fn f() { party.say(<text><golden>"Hi"</golden></text>); } }"#,
        &[
            "`<golden>` can't be inside `<text>`",
            "inside `<text>`: quoted strings, `{...}` values and style elements",
        ],
    );
    one_error(
        r#"component m() { <map title="m"/> fn f() { party.say(<text><hover>"Hi"</hover></text>); } }"#,
        &["`<hover>` needs `text={...}`"],
    );
    one_error(
        r#"component m() { <map title="m"/> fn f() { party.say(<text><click run="/a" url="b">"Hi"</click></text>); } }"#,
        &["`<click>` does one thing"],
    );
    one_error(
        r#"component m() { <map title="m"/> fn f() { party.say(<text><b bold>"Hi"</b></text>); } }"#,
        &[
            "unknown attribute `bold` on `<b>`",
            "`<b>` takes no attributes",
        ],
    );
    // Where the game needs a bare string, styled text is an error.
    one_error(
        r#"component m() { <map title="m"/> fn f() { command(<text><b>"say hi"</b></text>); } }"#,
        &["`command`'s `line` takes plain text, not styled text"],
    );
    one_error(
        r#"component m() { <map title="m"><area><chest><written_book title={<text><b>"T"</b></text>}/></chest></area></map> }"#,
        &["`title` on `<written_book>` takes plain text, not styled text"],
    );
    // Plain strings are plain: a `<` is a `<`.
    no_errors(
        r#"component m() { <map title="m"><area><villager name={<text><gold>"Pip"</gold></text>} ai={false} invulnerable/></area></map>
    state n: int = 0;
    fn f() { party.say(<text><gold>"[{n}]"</gold>" "<hover text={<text><i>"more"</i></text>}><b>"Done"</b></hover>" 1 < 2"</text>); party.say("a <b> c"); command("say <not markup>"); } }"#,
    );
}

#[test]
fn layout_is_a_param_of_group_and_area_only() {
    // An ordinary enum param (user, 2026-12-07).
    one_error(
        r#"component m() { <map title="M" layout="route"><area/></map> }"#,
        &[
            "`<map>` takes no `layout`",
            "wrap them in a `<group layout=",
            "`<area>` and `<group>` take a `layout`",
        ],
    );
    one_error(
        r#"component m() { <map title="M"><area layout="stack"/></map> }"#,
        &[
            "is not a variant of enum `AreaLayout`",
            "`route`, `village`",
        ],
    );
    one_error(
        r#"component m() { <map title="M"><area><hill layout="grid"/></area></map> }"#,
        &["`<hill>` takes no `layout`"],
    );
    for el in [
        "<building layout=\"building\"><floor><room/></floor></building>",
        "<building><floor layout=\"floor\"><room/></floor></building>",
        "<building><floor><room layout=\"room\"/></floor></building>",
    ] {
        one_error(
            &format!(r#"component m() {{ <map title="M"><area>{el}</area></map> }}"#),
            &["takes no `layout`"],
        );
    }
    // `building` and `floor` aren't words a group takes.
    one_error(
        r#"component m() { <map title="M"><area><group layout="building"/></area></map> }"#,
        &["is not a variant of enum `Layout`"],
    );
    // A component passes it on.
    one_error(
        r#"component plot() { <group layout="room"/> }
component m() { <map title="M"><area><plot layout="overlay"/></area></map> }"#,
        &[
            "`<plot>` takes no `layout`",
            "taking a param `layout` and passing it on",
        ],
    );
    no_errors(
        r#"component plot(layout: Layout = Layout.room) { <group layout={layout}/> }
component m() { <map title="M"><area layout="village"/><area><group layout="grid"/>
    <group layout="room" size={3x2}/><group layout="stack"/><plot layout="overlay"/></area></map> }"#,
    );
}

#[test]
fn a_turn_takes_a_direction_or_align_not_both() {
    one_error(
        r#"component m() { <map title="M"><area/><turn dir="left" align="nearest"/><area/></map> }"#,
        &[
            "`align` or `dir`/`angle`, not both",
            "turns until the road lines up",
        ],
    );
    one_error(
        r#"component m() { <map title="M"><area/><turn/><area/></map> }"#,
        &["`<turn>` needs a direction", "a signed `angle`"],
    );
    // A signed angle needs no `dir` (user, 2026-12-07).
    no_errors(
        r#"component m() { <map title="M"><area/><turn angle={-30}/><area/><turn angle={30}/><area/></map> }"#,
    );
    no_errors(
        r#"component m() { <map title="M"><area/><turn dir="right" angle={45}/><area><turn align="left"/></area></map> }"#,
    );
}

#[test]
fn a_map_has_at_most_one_spawn() {
    one_error(
        r#"component m() { <map title="M"><area><spawn/></area><area><spawn/></area></map> }"#,
        &["one player spawn", "a `<spawn/>`"],
    );
    one_error(
        r#"component s() { <group><stone/><spawn/></group> }
           component m() { <map title="M"><area>{% for i in 0..2 %}<s/>{% endfor %}</area></map> }"#,
        &["one player spawn", "placed more than once"],
    );
}

#[test]
fn static_members_belong_to_the_type_and_cant_read_an_instance() {
    // Static members read other static members, `T.all` and anything global; others call
    // them freely.
    no_errors(
        r#"component note(n: int = 1) {
    <record/>
    static state count: int = 0;
    pub state read: bool = false;
    pub static let twice: int = count * 2;
    static on join(first: bool) { if first { tally(); } }
    pub static fn tally() { count = 0; for x in note.all { if x.read { count += 1; } } }
    pub static exclusive fn slow() { wait 1s; tally(); }
    fn mark() { read = true; tally(); count += n; }
}
component m() { <map title="m"><area><note/></area></map> }"#,
    );
    let cases: [(&str, &[&str]); 8] = [
        (
            "static fn f() { let x = n; }",
            &[
                "`static fn f` can't read `n`, a param of each `note`",
                "static here",
                "drop `static`",
            ],
        ),
        (
            "static on join(first: bool) { read = true; }",
            &["`static on join` can't read `read`, state of each `note`"],
        ),
        (
            "static fn f() { mark(); }",
            &["`static fn f` can't read `mark`, a function of each `note`"],
        ),
        (
            "static fn f() { party.say(\"{label}\"); }",
            &["can't read `label`, a `let` of each `note`"],
        ),
        (
            "static fn f() { let x = item; }",
            &["`static fn f` can't read `item`, a ref of each `note`"],
        ),
        (
            "static fn f() { let x = here; }",
            &["can't read `here`: it belongs to the type `note`"],
        ),
        (
            "static state s: int = n;",
            &["`static state s` can't read `n`, a param of each `note`"],
        ),
        (
            "static fn f() { emit rung; }",
            &["`static fn f` can't `emit`"],
        ),
    ];
    for (body, needles) in cases {
        one_error(
            &format!(
                r#"component note(n: int = 1) {{
    <record><entity:armor_stand ref="item"/></record>
    pub state read: bool = false;
    let label: text = "x";
    fn mark() {{ read = true; }}
    {body}
}}
component m() {{ <map title="m"><area><note/></area></map> }}"#
            ),
            needles,
        );
    }
}

#[test]
fn static_goes_on_functions_handlers_whens_state_and_lets_only() {
    let c =
        check_src(r#"component m() { <map title="m"/> state x: bool = false; static bubble x; }"#);
    let errs = errors(&c);
    assert!(
        errs.iter()
            .any(|e| e.contains("`fn`, `on`, `when`, `state` or `let` after `static`")),
        "{errs:?}"
    );
    one_error(
        r#"component m(children: [ref Element]) { <map title="m"/> static for x in children { when true { } } }"#,
        &[
            "there is no `static for`",
            "usually `children`",
            "drop `static`",
        ],
    );
}

#[test]
fn a_static_when_reads_only_static_members() {
    no_errors(
        r#"component note() {
    <record/>
    static state count: int = 0;
    pub state read: bool = false;
    static state done: bool = false;
    static when count >= 3 && !done { done = true; tally(); }
    static fn tally() { for x in note.all { if x.read { count += 1; } } }
}
component m() { <map title="m"><area><note/></area></map> }"#,
    );
    one_error(
        r#"component note() {
    <record/>
    pub state read: bool = false;
    static when read { }
}
component m() { <map title="m"><area><note/></area></map> }"#,
        &[
            "`static when` can't read `read`, state of each `note`",
            "static here",
        ],
    );
}

#[test]
fn pub_static_members_through_the_type_name() {
    no_errors(
        r#"component note(n: int = 1) {
    <record/>
    pub static state count: int = 0;
    pub static let twice: int = count * 2;
    pub static fn tally() { count += 1; }
}
component journal() {
    <book name="J" on:use={open}/>
    pub static fn open() { }
}
component m() {
    <map title="m"><area><note/></area></map>
    state x: int = 0;
    fn f() { note.tally(); x = note.count + note.twice; journal.open(); for y in note.all { } }
}"#,
    );
    let src = |body: &str| {
        format!(
            r#"component note(n: int = 1) {{
    <record><entity:armor_stand ref="item"/></record>
    pub state read: bool = false;
    static state hidden: int = 0;
    pub static fn tally() {{ }}
    pub fn mark() {{ }}
}}
component m() {{ <map title="m"><area><note/></area></map> state x: int = 0; fn f() {{ {body} }} }}"#
        )
    };
    let cases: [(&str, &[&str]); 6] = [
        (
            "note.mark();",
            &[
                "`mark` belongs to each `note`; reach it through an instance",
                "for x in note.all",
            ],
        ),
        (
            "if note.read { }",
            &["`read` belongs to each `note`; reach it through an instance"],
        ),
        ("let i = note.item;", &["`item` belongs to each `note`"]),
        ("x = note.n;", &["`n` belongs to each `note`"]),
        (
            "x = note.hidden;",
            &["`hidden` is not `pub` in component `note`", "pub static"],
        ),
        (
            "note.talley();",
            &[
                "component `note` has no static member `talley`",
                "did you mean `tally`",
            ],
        ),
    ];
    for (body, needles) in cases {
        one_error(&src(body), needles);
    }
}

#[test]
fn text_takes_blocks_and_runtime_hovers_but_no_runtime_number_in_a_click() {
    no_errors(
        r#"enum Mood { calm, cross }
component m(k: int = 2) {
    <map title="m"><area><villager name={<text>{% for i in 0..k %}"*"{% endfor %}{% pick %}"Pip"{% or %}"Pim"{% endpick %}</text>} ai={false} invulnerable/></area></map>
    state n: int = 0;
    state open: bool = false;
    state mood: Mood = Mood.calm;
    fn f() {
        party.say(<text>{% if open %}<hover text={<text>"{n} lamps"</text>}>"[?]"</hover>{% else %}"shut"{% endif %}</text>);
        party.say(<text><click run="/trigger door set {open}">"Door"</click><click suggest={"{mood}"}>"Mood"</click><click copy="{k}">"k"</click></text>);
    }
}"#,
    );
    one_error(
        r#"component m() { <map title="m"/> state n: int = 0; fn f() { party.say(<text><click run="/trigger t set {n}">"Go"</click></text>); } }"#,
        &[
            "`<click run=...>` can't hold a number that changes at runtime: this reads the state `n`",
            "a click's command is a plain string",
            "pass a `bool` or an enum",
        ],
    );
    one_error(
        r#"component m() { <map title="m"/> fn f(x: int) { party.say(<text><click copy="{x + 1}">"Go"</click></text>); } }"#,
        &["this reads the variable `x`"],
    );
    one_error(
        r#"component m() { <map title="m"/> fn f() { party.say(<text>{% for i in true %}"x"{% endfor %}</text>); } }"#,
        &["`{% for %}` needs a range or a list, found `bool`"],
    );
}

#[test]
fn a_runtime_value_where_the_place_cant_change_is_an_error() {
    // Each case: markup inside an area of a map with `state lit: bool` and `state n: int`,
    // and what the error says. Docs: SCRIPT.md, "Where reactive `{% if %}` works"; the sinks
    // are in `check::places`.
    let t = r#"<text>{% if lit %}"A"{% else %}"B"{% endif %}</text>"#;
    let trade = r#"<trade><emerald slot="cost"/><bread slot="result"/></trade>"#;
    let cases: Vec<(String, &[&str])> = vec![
        (
            format!("<villager ai={{false}}>{{% if lit %}}{trade}{{% endif %}}</villager>"),
            &[
                "`<trade>` can't change once the villager's offers are made; this value depends on runtime state: the state `lit`",
                "put the `{% if %}` around the whole entity",
            ],
        ),
        (
            "<zombie burns_in_daylight={lit}/>".into(),
            &[
                "`<zombie>`'s `burns_in_daylight` can't change once the entity is made",
                "the state `lit`",
            ],
        ),
        (
            "<chest loot={if lit { \"a\" } else { \"b\" }}/>".into(),
            &[
                "`<chest>`'s `loot` can't change once the map is built",
                "around the block",
            ],
        ),
        (
            "{% for i in 0..n %}<stone/>{% endfor %}".into(),
            &["`{% for %}` is unrolled when the map is compiled, but this reads the state `n`"],
        ),
    ];
    for (markup, needles) in cases {
        one_error(
            &format!(
                "component m() {{ <map title=\"m\"><area>{markup}</area></map> state lit: bool = false; state n: int = 2; }}"
            ),
            needles,
        );
    }
    // In runtime code: a `{% for %}` over state in `<text>`, and item elements given (an
    // item stack is made once).
    one_error(
        r#"component m() { <map title="m"/> state n: int = 2; fn f() { party.say(<text>{% for i in 0..n %}"x"{% endfor %}</text>); } }"#,
        &["`{% for %}` is unrolled when the map is compiled"],
    );
    one_error(
        &format!(
            "component m() {{ <map title=\"m\"/> state lit: bool = false; fn f() {{ player.give(<emerald name={{{t}}}/>); }} }}"
        ),
        &[
            "`<emerald>`'s `name` can't change once its stack is made; this value depends on runtime state: the state `lit`",
        ],
    );
    one_error(
        r#"component m() { <map title="m"/> state n: int = 2; fn f() { player.give(<emerald name="Lamp {n}"/>); } }"#,
        &[
            "`<emerald>`'s `name` can't change once its stack is made",
            "the state `n`",
        ],
    );
    // In an item component's own markup (its stacks are made once, wherever it goes).
    one_error(
        r#"component gem() -> Item { <emerald>{% if lit %}<lore>"a"</lore>{% endif %}</emerald> state lit: bool = false; }
component m() { <map title="m"/> }"#,
        &["`<emerald>` can't change once its stack is made"],
    );
    // Where it works: blocks and whole entities (replaced), an entity's name, data and
    // equipment, a building's sign and a container's contents (re-applied), drops, pickups and
    // spawner slots (decided then), text shown at runtime, and a condition known when compiled
    // anywhere.
    no_errors(&format!(
        r#"component m(k: bool = true) {{
    <map title="m"><area>
        {{% if lit %}}<stone/><villager ai={{false}} name="A"/><chest><emerald/></chest>{{% endif %}}
        <chest>{{% if lit %}}<emerald name={{{t}}}><lore>{t}</lore></emerald>{{% endif %}}</chest>
        <chest><written_book title="t"><page>{t}</page></written_book></chest>
        <villager ai={{false}} invulnerable name={{{t}}} silent={{!lit}}>
            <group slot="mainhand">{{% if lit %}}<iron_sword/>{{% else %}}<stick/>{{% endif %}}</group>
        </villager>
        <zombie>{{% if lit %}}<drop share="one"><emerald/></drop>{{% endif %}}<drop share="one">{{% if lit %}}<diamond/>{{% endif %}}</drop></zombie>
        <zombie ai={{!lit}} invulnerable={{lit}} max_health={{if lit {{40}} else {{20}}}} scale={{if lit {{1.5}} else {{1.0}}}}
                speed={{if lit {{1.2}} else {{1.0}}}} knockback_resistance={{if lit {{0.5}} else {{0.0}}}}
                effects={{if lit {{[effect("glowing")]}} else {{[]}}}}>
            {{% if lit %}}<iron_axe slot="mainhand"/>{{% endif %}}
        </zombie>
        <pickup>{{% if lit %}}<emerald/>{{% endif %}}</pickup>
        <spawner>{{% if lit %}}<zombie/>{{% else %}}<skeleton/>{{% endif %}}</spawner>
        <building sign={{{t}}}/>
        <chest>{{% if k %}}<emerald/>{{% endif %}}</chest>
        {{% for i in 0..2 %}}<chest>{{% if i == 1 %}}<emerald/>{{% endif %}}</chest>{{% endfor %}}
    </area></map>
    state lit: bool = false;
    fn f() {{ party.say({t}); party.title({t}); }}
}}"#
    ));
}

#[test]
fn a_when_block_writes_the_box_directly_or_through_the_functions_it_calls() {
    let c = no_errors(
        "component gate(a: int = 0, b: int = 0) -> Prop {
    fn build(box: Box) { box.set(0, 0, 0, \"oak_fence\"); }
    when a changes { lay(); }
    when b changes { }
    when a > 2 { box.clear(0, 0, 0); }
    pub fn other() { box.clear(0, 1, 0); }
    fn lay() { more(); }
    fn more() { box.set(0, 0, 0, \"air\"); }
}
component m() { <map title=\"M\"><area><gate/></area></map> }",
    );
    let gate = CompId(c.env.comps.iter().position(|x| x.name == "gate").unwrap() as u32);
    let writes: Vec<bool> = (0..3).map(|n| c.when_writes_box(gate, n)).collect();
    assert_eq!(writes, [true, false, true]);
}

#[test]
fn when_changes_takes_a_value_kept_in_a_score() {
    no_errors(
        "enum Mood { calm, grim }
component m() {
    <map title=\"M\"><area/></map>
    state n: int = 0;
    state r: real = 0.0;
    state mood: Mood = Mood.calm;
    when n changes { }
    when r * 2.0 changes { }
    when mood changes { }
    when n > 2 changes { }
}",
    );
    one_error(
        "component m() {
    <map title=\"M\"><area/></map>
    state n: int = 0;
    when \"x {n}\" changes { }
}",
        &["`when ... changes` watches a number, a true/false or an enum value, found `text`"],
    );
}

/// Components for the element-value tests: `holder` places its `post` once, `twice` twice,
/// `fwd` forwards it to `twice`.
const POSTS: &str = r#"component lamppost() -> Prop { <bell/> }
component holder(post: Prop) { <group>{post}</group> }
component twice(post: Prop) { <group>{post}{post}</group> }
component fwd(post: Prop) { <twice post={post}/> }
component quest_post() -> Prop { <quest id="road" title="The Road"/> }
import "std/quests.rml";"#;

fn with_posts(body: &str) -> String {
    format!("{POSTS}\ncomponent m() {{ <map title=\"m\"><area>{body}</area></map> }}")
}

#[test]
fn an_element_value_may_have_an_id_like_a_slot_child() {
    let c = no_errors(&with_posts(
        r#"<holder post={<lamppost id="lamp"/>}/><holder><lamppost slot="post" id="lamp2"/></holder>"#,
    ));
    let ids: Vec<String> = c.tables[0]
        .attrs
        .values()
        .filter_map(|a| match a {
            AttrTarget::Id(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    assert!(ids.contains(&"lamp".to_string()), "{ids:?}");
    assert!(ids.contains(&"lamp2".to_string()), "{ids:?}");
    // Scripts reach it.
    no_errors(
        &with_posts(r#"<holder post={<lamppost id="lamp"/>}/>"#).replace(
            "</map> }",
            r#"</map> fn f() { sound(#lamp, "block.bell.use"); } }"#,
        ),
    );
}

#[test]
fn an_element_value_has_no_ref_and_code_makes_no_ids() {
    one_error(
        &with_posts(r#"<holder post={<lamppost ref="lamp"/>}/>"#),
        &[
            "an element written as a value can't have `ref`",
            "slot=\"post\"",
        ],
    );
    one_error(
        &with_posts(r#"<holder post={<quest_post/>}/>"#).replace(
            "</map> }",
            "</map> fn f() { spawn_near(#road, <zombie id=\"z\"/>); } }",
        ),
        &["an element made by code can't have `id`"],
    );
}

#[test]
fn an_id_given_to_a_param_placed_twice_is_placed_twice() {
    // As a value, as a slot child, and forwarded to a component placing it twice.
    for body in [
        r#"<twice post={<lamppost id="lamp"/>}/>"#,
        r#"<twice><lamppost slot="post" id="lamp"/></twice>"#,
        r#"<fwd post={<lamppost id="lamp"/>}/>"#,
    ] {
        one_error(
            &with_posts(body),
            &[
                "`id=\"lamp\"` is on an element that is placed more than once",
                "places its `post` more than once",
            ],
        );
    }
    one_error(
        &with_posts(r#"{% for i in 0..2 %}<lamppost id="lamp"/>{% endfor %}"#),
        &["placed more than once", "inside this loop"],
    );
    // A component with an id, reached only through an element value placed twice.
    one_error(
        &with_posts(r#"<twice post={<quest_post/>}/>"#),
        &["`id=\"road\"` is inside component `quest_post`, which is placed more than once"],
    );
}

/// Components placing their `children` (or a forwarded attribute) in different ways.
const KIDS: &str = r#"
component kids(children: [Prop] = []) { <group>{children}{children}</group> }
component loop_kids(children: [Prop] = []) { <group>{% for i in 0..2 %}{children}{% endfor %}</group> }
component either(on_: bool = false, children: [Prop] = []) { <group>{% if on_ %}{children}{% else %}<group>{children}</group>{% endif %}</group> }
component spread(..rest) { <group><twice {..rest}/></group> }"#;

fn with_kids(body: &str) -> String {
    with_posts(body).replace("component m()", &format!("{KIDS}\ncomponent m()"))
}

#[test]
fn the_placement_count_follows_each_param_to_its_uses() {
    for (body, why) in [
        (
            r#"<kids><lamppost id="lamp"/></kids>"#,
            "places its children more than once",
        ),
        (
            r#"<loop_kids><lamppost id="lamp"/></loop_kids>"#,
            "places its children more than once",
        ),
        (
            r#"<spread post={<lamppost id="lamp"/>}/>"#,
            "places its `post` more than once",
        ),
        (
            r#"<twice post={<lamppost id="lamp"/>}/>"#,
            "places its `post` more than once",
        ),
    ] {
        one_error(
            &with_kids(body),
            &[
                "`id=\"lamp\"` is on an element that is placed more than once",
                why,
            ],
        );
    }
    // An `{% if %}`/`{% else %}` pair placing them once per branch: once.
    no_errors(&with_kids(r#"<either><lamppost id="lamp"/></either>"#));
    // At most one `<spawn/>`, counted the same way.
    one_error(
        &with_kids(r#"<kids><spawn/></kids>"#),
        &["more than one `<spawn/>`"],
    );
    no_errors(&with_kids(r#"<either><spawn/></either>"#));
    // A component in a slot placed twice is placed more than once.
    one_error(
        &with_kids(r#"<loop_kids><quest_post/></loop_kids>"#),
        &["`id=\"road\"` is inside component `quest_post`, which is placed more than once"],
    );
}

/// Components written directly in the branches of an `{% if %}` or `{% pick %}` count like
/// params: the busiest branch.
const BRANCHY: &str = r#"
component sp() -> Prop { <group><spawn/></group> }
component m() { <map title="m"><area>BODY</area></map> }
import "std/quests.rml";"#;

fn branchy(body: &str) -> String {
    BRANCHY.replace("BODY", body)
}

#[test]
fn a_component_in_both_branches_is_placed_once() {
    // An id on the same tag in both branches of an `{% if %}`: one placement.
    no_errors(&branchy(
        r#"{% if true %}<quest id="a" title="x"/>{% else %}<quest id="a" title="y"/>{% endif %}"#,
    ));
    // A component setting an id, in both branches: one placement.
    no_errors(&with_posts(
        r#"{% if true %}<quest_post/>{% elif false %}<group/>{% else %}<quest_post/>{% endif %}"#,
    ));
    // The same in a loop: placed more than once (one report).
    one_error(
        &branchy(
            r#"{% for i in 0..2 %}{% if true %}<quest id="a" title="x"/>{% else %}<quest id="a" title="y"/>{% endif %}{% endfor %}"#,
        ),
        &[
            "`id=\"a\"` is on an element that is placed more than once",
            "inside this loop",
        ],
    );
    one_error(
        &with_posts(
            r#"{% for i in 0..2 %}{% if true %}<quest_post/>{% else %}<quest_post/>{% endif %}{% endfor %}"#,
        ),
        &["`id=\"road\"` is inside component `quest_post`, which is placed more than once"],
    );
    // Both branches and once more outside: twice.
    one_error(
        &with_posts(r#"{% if true %}<quest_post/>{% else %}<quest_post/>{% endif %}<quest_post/>"#),
        &["which is placed more than once"],
    );
    one_error(
        &branchy(
            r#"{% if true %}<quest id="a" title="x"/>{% else %}<quest id="a" title="y"/>{% endif %}<quest id="a" title="z"/>"#,
        ),
        &["duplicate id `#a`"],
    );
    // A different tag in the other branch is still a duplicate.
    one_error(
        &branchy(r#"{% if true %}<quest id="a" title="x"/>{% else %}<group id="a"/>{% endif %}"#),
        &["duplicate id `#a`", "on the same tag only"],
    );
    // A `<spawn/>` in both branches, directly or through a component: one spawn.
    no_errors(&branchy(
        r#"{% if true %}<spawn/>{% else %}<sp/>{% endif %}"#,
    ));
    one_error(
        &branchy(r#"{% if true %}<spawn/>{% endif %}<sp/>"#),
        &["more than one `<spawn/>`"],
    );
    // A `{% pick %}` with the component in two branches.
    no_errors(&with_posts(
        r#"{% pick %}<quest_post/>{% or weight 2 %}<group/>{% or %}<quest_post/>{% endpick %}"#,
    ));
    no_errors(&branchy(r#"{% pick %}<sp/>{% or %}<sp/>{% endpick %}"#));
}

#[test]
fn the_placement_graph_follows_element_values() {
    // Its id is placed (no false "names nothing").
    no_errors(
        &with_posts(r#"<holder post={<quest_post/>}/>"#)
            .replace("</map> }", "</map> fn f() { #road.hint(\"x\"); } }"),
    );
    // Its own id uses are checked.
    let src = with_posts(r#"<holder post={<user/>}/>"#).replace(
        "component m()",
        "component other() { <quest id=\"other\" title=\"o\"/> }\ncomponent user() -> Prop { <bell/> fn f() { #other.hint(\"x\"); } }\ncomponent m()",
    );
    one_error(
        &src,
        &["`<user>` uses `#other`, which the map `<m>` doesn't place"],
    );
    // Recursion through a value is a cycle.
    one_error(
        &with_posts(r#"<road/>"#).replace(
            "component m()",
            "component road() -> Prop { <holder post={<road/>}/> }\ncomponent m()",
        ),
        &["`<road>` places itself"],
    );
}

/// The palette roles' defaults are written once, in the prelude (audit #6): code that needs
/// one asks [`prelude_text_default`]. A non-test line of Rust naming a role together with its
/// default (`("palette.wall", "oak_planks")`, `role("palette.floor", "oak_planks")`) is a new
/// hard-coded copy that would drift silently.
#[test]
fn palette_defaults_live_only_in_the_prelude() {
    for role in crate::structure::ROLES {
        assert!(
            prelude_text_default(role).is_some(),
            "`{role}` has no default in the prelude"
        );
    }
    assert_eq!(prelude_text_default("palette.wall"), Some("oak_planks"));
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("src")
            .map(|e| e.expect("entry").path())
            .collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                rust_files(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut copies = Vec::new();
    for f in files
        .iter()
        .filter(|f| !f.to_string_lossy().ends_with("tests.rs"))
    {
        let text = std::fs::read_to_string(f).expect("readable");
        // Only the code before its unit tests.
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        for (i, line) in code.lines().enumerate() {
            for role in crate::structure::ROLES {
                let default = prelude_text_default(role).unwrap_or_default();
                if line.contains(&format!("\"{role}\"")) && line.contains(&format!("\"{default}\""))
                {
                    copies.push(format!("{}:{}: {}", f.display(), i + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        copies.is_empty(),
        "palette defaults copied out of the prelude (use `check::prelude_text_default`):\n{}",
        copies.join("\n")
    );
}

#[test]
fn a_parallel_branch_that_changes_a_local_warns() {
    // Each branch has its own copy of the locals (user, 2026-12-07: a warning at check).
    let c = no_errors(&lever(
        "state s: int = 0;
    concurrent fn go() {
        let n = 0;
        parallel { n += 1; s += 1; wait 1s; }
    }",
    ));
    let w = warnings(&c);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].contains("`n` is changed inside `parallel`"),
        "{}",
        w[0]
    );
}

#[test]
fn entity_attributes_are_typed() {
    // A villager's profession and a boss bar's colour are enums (user, 2026-12-07), the same
    // words as the version layer's tables.
    let c = no_errors(
        r#"component m() { <map title="T"><area>
        <villager profession="librarian"/><zombie bossbar="red"/>
    </area></map> }"#,
    );
    let variants = |name: &str| {
        c.env
            .enums
            .iter()
            .find(|e| e.name == name)
            .map(|e| e.variants.clone())
            .unwrap()
    };
    assert_eq!(
        variants("Profession"),
        crate::version::chunk::VILLAGER_PROFESSIONS.to_vec()
    );
    assert_eq!(
        variants("BarColour"),
        crate::version::commands::BOSSBAR_COLOURS.to_vec()
    );
    one_error(
        r#"component m() { <map title="T"><area><villager profession="libarian"/></area></map> }"#,
        &[
            "not a variant of enum `Profession`",
            "did you mean `librarian`?",
        ],
    );
    one_error(
        r#"component m() { <map title="T"><area><zombie bossbar="orange"/></area></map> }"#,
        &["not a variant of enum `BarColour`"],
    );
}

#[test]
fn a_test_needs_no_map() {
    // A test's markup is one element of any kind: its world is that element, in an implied
    // `<map>` (user, 2026-12-07).
    no_errors(
        r#"component lamp() -> Prop { <lantern/> pub state lit: bool = false; }
test "a prop" { <lamp ref="l"/> assert(!l.lit); }
test "an area" { <area><lamp/></area> }
test "a map" { <map title="T"><area><lamp/></area></map> }"#,
    );
}

#[test]
fn placement_properties_only_on_what_stands_in_the_world() {
    // User, 2026-12-07: an item in a chest has no side.
    one_error(
        r#"component m() { <map title="T"><area><chest side="left"><bread side="left"/></chest></area></map> }"#,
        &[
            "`<bread>` takes no `side`: an item is in an inventory or a container",
            "write them on what stands in the world",
        ],
    );
    one_error(
        r#"component m() { <map title="T" at="center"><area/></map> }"#,
        &["`<map>` takes no `at`: the map is the whole world"],
    );
    one_error(
        r#"component m() { <map title="T"><area><zombie><drop share="each" weight={2}><bread/></drop></zombie></area></map> }"#,
        &["`<drop>` takes no `weight`"],
    );
}

#[test]
fn two_maps_in_the_root_file_are_an_error_of_check() {
    // `build` found it before (user, 2026-12-07: check finds what it can).
    one_error(
        r#"component a() { <map title="A"><area/></map> }
component b() { <map title="B"><area/></map> }"#,
        &["a second map component, `b`", "`a` is the map"],
    );
}

#[test]
fn a_number_state_reaching_a_build_through_a_param_is_an_error_of_check() {
    // `build` found it before (user, 2026-12-07: check finds what it can).
    let src = |value: &str| {
        format!(
            r#"component tower(height: int = 3) -> Prop {{
    fn build(box: Box) {{ for y in 0..height {{ box.set(0, y, 0, "stone"); }} }}
}}
component m() {{
    <map title="T"><area><tower height={{{value}}}/></area></map>
    state n: int = 2;
    state up: bool = false;
}}"#
        )
    };
    one_error(
        &src("n + 1"),
        &[
            "`<tower>`'s `build` reads `height`, which depends on the state `n`",
            "every state of the true/false and enum state",
        ],
    );
    // A number chosen by a true/false state is drawn in both.
    no_errors(&src("if up { 5 } else { 3 }"));
}

#[test]
fn a_state_value_reaching_a_given_item_through_a_param_is_an_error_of_check() {
    // `build` found it before (user, 2026-12-07: check finds what it can).
    let src = |inside: &str| {
        format!(
            r#"component token(n: int = 0) {{ <paper name="Token {{n}}"/> }}
component m() {{
    <map title="T"><area>{inside}<lever on:use={{go}}/></area></map>
    state lit: int = 0;
    fn go() {{ player.give(<token n={{lit}}/>); }}
}}"#
        )
    };
    one_error(&src(""), &["`<token>`'s `n`", "the state `lit`"]);
    // In a chest the stack follows the state (rewritten).
    no_errors(
        r#"component token(n: int = 0) { <paper name="Token {n}"/> }
component m() {
    <map title="T"><area><chest><token n={lit}/></chest></area></map>
    state lit: int = 0;
}"#,
    );
}

#[test]
fn whether_a_build_or_markup_reads_a_param_goes_by_resolved_names() {
    // A comment naming the param, or a local of the same name, is no read: no error on a
    // guess (the build stage judges what the names can't show).
    let tower = |build: &str| {
        format!(
            r#"component tower(height: int = 3) -> Prop {{
    fn build(box: Box) {{ {build} }}
}}
component m() {{
    <map title="T"><area><tower height={{n}}/></area></map>
    state n: int = 2;
}}"#
        )
    };
    no_errors(&tower(
        "// height is ignored here\n        box.set(0, 0, 0, \"stone\");",
    ));
    no_errors(&tower(
        r#"for height in 0..3 { box.set(0, height, 0, "stone"); }"#,
    ));
    // A `let` computed from it is a read.
    one_error(
        &tower(r#"let h = height + 1; box.set(0, h, 0, "stone");"#),
        &["`<tower>`'s `build` reads `height`"],
    );
    // The same for an item component's markup.
    let token = |markup: &str| {
        format!(
            r#"component token(n: int = 0) {{ {markup} }}
component m() {{
    <map title="T"><area><lever on:use={{go}}/></area></map>
    state lit: int = 0;
    fn go() {{ player.give(<token n={{lit}}/>); }}
}}"#
        )
    };
    no_errors(&token(r#"<paper name="Token"/> /* n is unused */"#));
    one_error(
        &token(r#"<paper name="Token"><lore>"{n}"</lore></paper>"#),
        &["`<token>`'s `n`", "the state `lit`"],
    );
}

#[test]
fn an_element_around_a_component_may_bind_its_custom_events() {
    // An `emit` goes out through the markup of whoever placed the component, running every
    // `on:x` on the way (the runtime's `receivers`), so a native element around it may bind it.
    let src = |inner: &str| {
        format!(
            r#"component valve() -> Prop {{ <lever on:use={{turn}}/> fn turn() {{ emit opened(1); }} }}
component m() {{
    <map title="T"><area on:opened={{count}}>{inner}</area></map>
    state n: int = 0;
    fn count(k: int) {{ n += k; }}
}}"#
        )
    };
    no_errors(&src("<valve/>"));
    no_errors(&src("{% if true %}<group><valve/></group>{% endif %}"));
    one_error(&src("<lever/>"), &["`<area>` never sends `opened`"]);
}

/// Text displays and riders (docs/reference.md, "Entities"): the text-display params only on
/// a `<text_display>`, only a text display riding, no handlers on a rider; a name that rides a
/// mob and follows the state is fine.
#[test]
fn text_displays_and_what_rides_an_entity() {
    let wrap = |markup: &str| {
        format!(
            "component m() {{\n    <map title=\"T\"><area>{markup}</area></map>\n    state seen: bool = false;\n    fn f() {{ }}\n}}\n"
        )
    };
    no_errors(&wrap(
        "<husk name=\"Shade\"><text_display text={<text><aqua>\"Agnes\"</aqua></text>} shown={seen} billboard=\"vertical\" background={false} see_through scale={1.5}/></husk>
         <text_display text=\"Mind the step\"/>",
    ));
    one_error(
        &wrap("<zombie text=\"Agnes\"/>"),
        &[
            "`text` is a text display's: `<zombie>` has no `text`",
            "only a `<text_display>` takes `text`, `billboard`",
        ],
    );
    one_error(
        &wrap("<horse><zombie/></horse>"),
        &[
            "not yet: `<zombie>` riding an entity",
            "only a `<text_display>` can yet",
        ],
    );
    one_error(
        &wrap("<horse><text_display text=\"H\" on:tick={f}/></horse>"),
        &["not yet: a handler on `<text_display>`, which rides an entity"],
    );
}
