//! Every case of a reactive `{% if %}` looks the way the main layout measured it: a
//! `<building>` in a case keeps its attachments (sills, chimney, woodshed) in the initial
//! world, in every case's swap template and in [`crate::switches::Switches`], and its
//! entities stand where the initial world would put them (red-team finding 6 of
//! docs/proposals/build-order-and-roads-redteam.md). Positions come from the layouts under
//! test (CLAUDE.md rule 7).

use crate::check::check_str;
use crate::compile::{Compiled, compile_flat};
use crate::expand::Path;
use crate::layout::{Layout, Placed, Thing};
use crate::structure::plan::Plan;
use crate::switches::Switches;
use crate::world::{BlockPos, World};

/// A building with three attachments, shown while `lit`; a cobweb otherwise. `LIT` is the
/// initial value.
const HOUSE: &str = "import \"std/buildings.rml\";
import \"std/rooms.rml\";
component m() {
    <map title=\"T\">
        <area length={30}>
            <lever on:use={go}/>
            {% if lit %}
            <building size={9x7}><floor><room door=\"street\"><table/></room></floor>
                <window_sill at=\"window\" odds={1.0}/><chimney at=\"ridge\"/><woodshed at=\"side_wall\"/>
            </building>
            <cat name=\"Kit\" ai={false}/>
            {% else %}
            <cobweb/>
            {% endif %}
        </area>
    </map>
    state lit: bool = LIT;
    fn go() { lit = !lit; }
}
";

/// The same building, placed directly (no `{% if %}`).
const DIRECT: &str = "import \"std/buildings.rml\";
import \"std/rooms.rml\";
component m() {
    <map title=\"T\">
        <area length={30}>
            <lever/>
            <building size={9x7}><floor><room door=\"street\"><table/></room></floor>
                <window_sill at=\"window\" odds={1.0}/><chimney at=\"ridge\"/><woodshed at=\"side_wall\"/>
            </building>
        </area>
    </map>
}
";

fn src(lit: bool) -> String {
    HOUSE.replace("LIT", if lit { "true" } else { "false" })
}

/// Lays `src` out on flat ground as `rmlc build` does (attachments built at their marks),
/// places every case of its switches, and calls `f`.
fn with_switches(src: &str, f: impl FnOnce(&Layout<'_>, &Switches<'_>)) {
    with_switches_on(src, false, f)
}

/// [`with_switches`], on the map's own terrain (settled on it) if `terrain`.
fn with_switches_on(src: &str, terrain: bool, f: impl FnOnce(&Layout<'_>, &Switches<'_>)) {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let mut exp = crate::expand::expand_map(&checked, 0);
    let root = exp.root.expect("a map");
    let initial = crate::reactive::Initial::new(&root);
    let builds = crate::build::run(&checked, &mut exp.builder, &root, &initial);
    assert_eq!(builds.errors(), 0, "{:?}", builds.diagnostics);
    let ground = crate::layout::ground::FlatGround;
    let mut attach = crate::build::attachment_builder(&checked, exp.builder, &initial);
    let mut layout =
        crate::layout::layout_with(&root, &builds, &initial, &ground, 0, &mut attach).unwrap();
    if terrain {
        let mut t = crate::terrain::build(&layout, &builds, &initial, 0).expect("terrain");
        t.settle(&mut layout);
    }
    let sw = Switches::new(&layout, &builds, &initial);
    f(&layout, &sw);
}

/// Every building plan under `nodes`, with its shell's placed node.
fn shells<'a, 't>(
    nodes: impl IntoIterator<Item = &'a Placed<'t>>,
) -> Vec<(&'a Placed<'t>, &'a Plan)>
where
    't: 'a,
{
    nodes
        .into_iter()
        .flat_map(|n| n.walk())
        .filter_map(|p| match &p.thing {
            Thing::Shell(plan) => Some((p, plan.as_ref())),
            _ => None,
        })
        .collect()
}

/// A building's attachments must all be there: three, each with blocks.
fn assert_attached(plan: &Plan, what: &str) {
    assert_eq!(plan.attached.len(), 3, "{what}: sills, chimney, woodshed");
    for (i, a) in plan.attached.iter().enumerate() {
        assert!(
            !a.bx.blocks.is_empty(),
            "{what}: attachment {i} has no blocks"
        );
    }
}

/// The building case's shell and the cat, as `Switches` places them (case 0).
fn case0<'a, 't>(sw: &'a Switches<'t>) -> (BlockPos, Plan, Path, BlockPos) {
    assert_eq!(sw.list.len(), 1);
    let s = shells(&sw.list[0].placed[0]);
    let [(shell, plan)] = s.as_slice() else {
        panic!("one building in the case, got {}", s.len());
    };
    let (cat, e) = sw
        .entities
        .iter()
        .find(|(p, _)| p.to_string().ends_with("/cat"))
        .expect("the cat");
    (shell.min, (*plan).clone(), cat.clone(), e.min)
}

#[test]
fn a_building_in_a_case_keeps_its_attachments_in_every_placement() {
    // Shown initially: the main layout's building, and the switch's placement of the same case.
    let mut shown = None;
    with_switches(&src(true), |l, sw| {
        let main = shells([&l.root]);
        let [(shell, plan)] = main.as_slice() else {
            panic!("one building in the initial world");
        };
        assert_attached(plan, "the main layout");
        let (min, cplan, cat, cat_min) = case0(sw);
        assert_attached(&cplan, "the initial case in Switches");
        assert_eq!(min, shell.min, "the initial case where the layout put it");
        assert_eq!(&cplan, *plan, "the same plan as the main layout");
        let leaf = l.root.find(&cat).expect("the cat in the initial world");
        assert_eq!(cat_min, leaf.min);
        shown = Some((min, cplan, cat_min));
    });
    let (min, plan, cat_min) = shown.unwrap();
    // Hidden initially: the switch's placement of the case is the one the initial world shows
    // when it starts shown.
    with_switches(&src(false), |l, sw| {
        assert!(shells([&l.root]).is_empty(), "the cobweb shows");
        let (cmin, cplan, _, ccat) = case0(sw);
        assert_attached(&cplan, "a hidden case in Switches");
        assert_eq!((cmin, &cplan, ccat), (min, &plan, cat_min));
    });
    // A direct build of the same building has the same attachments.
    with_switches(DIRECT, |l, _| {
        let s = shells([&l.root]);
        let [(_, plan)] = s.as_slice() else {
            panic!("one building");
        };
        assert_attached(plan, "the direct build");
    });
}

fn flat(src: &str) -> Compiled {
    let checked = check_str(src);
    assert_eq!(checked.errors(), 0);
    compile_flat(&checked, 0).unwrap_or_else(|d| panic!("build failed: {d:?}"))
}

/// `world` with case `case`'s template cells of every swap of `c` placed on it.
fn with_case(c: &Compiled, case: usize) -> World {
    let mut world = c.world.clone();
    assert_eq!(c.swaps.len(), 1);
    let s = &c.swaps[0];
    let r = s.result_of[case];
    for (i, p) in s.positions.iter().enumerate() {
        let cell = &s.results[r][i];
        let id = world.block(&cell.state);
        world.set_block(*p, id).unwrap();
        if let Some(be) = &cell.entity {
            world.set_block_entity(*p, be.clone()).unwrap();
        }
    }
    world
}

/// Every block (and block entity) where two worlds differ.
fn world_diff(a: &World, b: &World) -> Vec<String> {
    let mut chunks = std::collections::BTreeSet::new();
    for w in [a, b] {
        for (cp, ch) in w.chunks() {
            for (si, sec) in ch.sections().iter().enumerate() {
                if sec.is_some() {
                    chunks.insert((cp.x, cp.z, si));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (cx, cz, si) in chunks {
        let y0 = a.min_y() + 16 * si as i32;
        for y in y0..y0 + 16 {
            for z in cz * 16..cz * 16 + 16 {
                for x in cx * 16..cx * 16 + 16 {
                    let p = BlockPos::new(x, y, z);
                    let (sa, sb) = (a.block_state(a.get_block(p)), b.block_state(b.get_block(p)));
                    if sa != sb || a.get_block_entity(p) != b.get_block_entity(p) {
                        out.push(format!("{p}: {sa} vs {sb}"));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn every_cases_template_draws_the_look_the_initial_world_would_have() {
    let (on, off) = (flat(&src(true)), flat(&src(false)));
    // Turning the building on in the world that starts without it gives the world that starts
    // with it, block for block (attachments included); and off again the other way.
    for (from, case, to, what) in [(&off, 0, &on, "on"), (&on, 1, &off, "off")] {
        let d = world_diff(&with_case(from, case), &to.world);
        assert!(
            d.is_empty(),
            "turned {what}: {} differences: {:?}",
            d.len(),
            &d[..d.len().min(10)]
        );
    }
}

#[test]
fn a_hidden_case_settles_on_the_terrain_where_the_shown_one_would() {
    let mut shown = None;
    with_switches_on(&src(true), true, |_, sw| shown = Some(case0(sw)));
    let (min, plan, _, cat_min) = shown.unwrap();
    with_switches_on(&src(false), true, |_, sw| {
        let (hmin, hplan, _, hcat) = case0(sw);
        assert_attached(&hplan, "a hidden case on terrain");
        assert_eq!((hmin, &hplan, hcat), (min, &plan, cat_min));
    });
}
