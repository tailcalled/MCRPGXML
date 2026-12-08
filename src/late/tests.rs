//! Late placement on small maps: where things stand, what is left out, the rules' errors, and
//! that what comes after the splice sees late elements. (`tests/late_probe.rs` checks every
//! stage on the example maps.)

use crate::check::Checked;
use crate::compile::{Compiled, compile_with};
use crate::layout::ground::Ground;
use crate::world::{BlockBox, BlockPos, BlockState, World, WorldError};

/// Uneven ground: a step up every four blocks in x (over 24 blocks, again and again), under
/// water from `WATER_Z` on except for a deck along x = `DECK_X`.
struct Steps;

const WATER_Z: i32 = 40;
const WATER_Y: i32 = 70;
const DECK_X: i32 = 20;

impl Steps {
    fn surface(x: i32, z: i32) -> i32 {
        if z >= WATER_Z {
            WATER_Y - 4
        } else {
            66 + x.div_euclid(4).rem_euclid(6)
        }
    }
}

impl Ground for Steps {
    fn stand_y(&self, x: i32, z: i32) -> i32 {
        match () {
            () if z < WATER_Z => Steps::surface(x, z) + 1,
            () if x == DECK_X => WATER_Y + 2,
            () => WATER_Y + 1,
        }
    }

    fn surface_y(&self, x: i32, z: i32) -> i32 {
        Steps::surface(x, z)
    }

    fn water_y(&self, _x: i32, z: i32) -> Option<i32> {
        (z >= WATER_Z).then_some(WATER_Y)
    }

    fn deck(&self, x: i32, z: i32) -> bool {
        z >= WATER_Z && x == DECK_X
    }

    fn paint(
        &self,
        world: &mut World,
        area: BlockBox,
        _roads: &crate::layout::ground::RoadBlocks,
    ) -> Result<(), WorldError> {
        let dirt = world.block_str("dirt")?;
        let water = world.block_str("water")?;
        for x in area.min.x..=area.max.x {
            for z in area.min.z..=area.max.z {
                let top = Steps::surface(x, z);
                let at = |y| BlockPos::new(x, y, z);
                world.fill(BlockBox::new(at(top - 6), at(top)), dirt)?;
                if self.water_y(x, z).is_some() {
                    world.fill(BlockBox::new(at(top + 1), at(WATER_Y)), water)?;
                }
            }
        }
        Ok(())
    }
}

/// `post`: one stone; `pillar`: a fence, then stone above.
const PARTS: &str = "component post() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"stone\"); } }
component pillar() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"oak_fence\"); box.set(0, 1, 0, \"stone\"); } }
";

/// A map whose one area holds `body`, with a wide plot on either side of its road; `parts` are
/// more components.
fn checked(parts: &str, body: &str) -> Checked {
    let src = format!(
        "{PARTS}{parts}\ncomponent m() {{ <map title=\"t\"><area length={{120}}>{body}
            <group layout=\"room\" size={{40x24}} side=\"left\"><post/></group>
            <group layout=\"room\" size={{40x70}} side=\"right\"><post/></group></area></map> }}"
    );
    let c = crate::check::check_str(&src);
    assert_eq!(c.errors(), 0, "{}", c.program.render_diagnostics());
    c
}

fn built(parts: &str, body: &str) -> Compiled {
    let c = checked(parts, body);
    match compile_with(&c, 0, &Steps) {
        Ok(x) => x,
        Err(d) => panic!("{}", rendered(&c, &d)),
    }
}

fn rendered(c: &Checked, d: &[crate::syntax::diag::Diagnostic]) -> String {
    d.iter().map(|d| d.render(&c.program.sources)).collect()
}

/// The errors of a map that doesn't build.
fn fails(parts: &str, body: &str) -> String {
    let c = checked(parts, body);
    match compile_with(&c, 0, &Steps) {
        Ok(x) => panic!("it built: {body}, {:?}", x.report.dropped),
        Err(d) => rendered(&c, &d),
    }
}

/// Where the things whose path ends in `end` (or goes on with `#n`) were drawn (their top
/// block), in order.
fn at(c: &Compiled, end: &str) -> Vec<BlockPos> {
    c.report
        .drawn
        .iter()
        .filter(|d| {
            let p = d.path.to_string();
            p.ends_with(end) || p.rsplit_once('#').is_some_and(|(a, _)| a.ends_with(end))
        })
        .map(|d| d.pos)
        .collect()
}

fn block(c: &Compiled, p: BlockPos) -> String {
    let s = c.world.block_state(c.world.get_block(p));
    s.to_string().trim_start_matches("minecraft:").to_string()
}

#[test]
fn a_row_stands_on_the_ground_as_it_is_there() {
    let c = built(
        "component row() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"gold_block\");
            for i in 1..6 { place(<post/>, vec(-4 * i, 0, -2)); } } }",
        "<row side=\"left\"/>",
    );
    let gold = at(&c, "/row")[0];
    let posts = at(&c, "/row/late=/post");
    assert_eq!(posts.len(), 5);
    // `left`: the row is turned half round, so its box is too.
    for (i, p) in posts.iter().enumerate() {
        let i = i as i32 + 1;
        assert_eq!((p.x, p.z), (gold.x + 4 * i, gold.z + 2), "post {i}");
        assert_eq!(
            p.y,
            Steps.stand_y(p.x, p.z),
            "post {i} stands on its ground"
        );
        assert_eq!(block(&c, *p), "stone");
    }
    assert!(
        posts.windows(2).any(|w| w[0].y != w[1].y),
        "the ground is uneven here"
    );
    assert_eq!((c.report.late, c.report.dropped.len()), (5, 0));
}

#[test]
fn any_other_height_is_the_placers_own() {
    let c = built(
        "component rack() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"gold_block\");
            box.set(1, -1, 0, \"oak_planks\");
            place(<post/>, vec(0, 3, 0));
            place(<pillar/>, vec(1, 0, 0)); } }",
        "<rack/>",
    );
    let gold = at(&c, "/rack")[0];
    let post = at(&c, "late=/post")[0];
    assert_eq!(
        post.y,
        gold.y + 3,
        "three up in its box, whatever the ground"
    );
    // On a floor the build made itself, not on the ground under it.
    let pillar = at(&c, "late=/pillar")[0];
    assert_eq!(pillar.y, gold.y + 1);
}

#[test]
fn in_water_it_stands_at_the_waters_level_on_supports_down_to_the_bed() {
    let c = built(
        "component pier() -> Prop { fn build(box: Box, ground: Ground) {
            for x in -30..=30 { place(<pillar/>, vec(x, 0, 60)); }
            for x in -30..=30 { place(<shrub/>, vec(x, 0, 64)); } } }
         component shrub() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"lantern\"); } }",
        "<pier side=\"right\"/>",
    );
    let pillars = at(&c, "late=/pillar");
    assert!(pillars.len() > 30);
    let mut decks = 0;
    for p in pillars {
        assert!(p.z >= WATER_Z);
        let foot = p.offset(0, -1, 0);
        assert_eq!(foot.y, Steps.stand_y(p.x, p.z));
        let under = block(&c, foot.offset(0, -2, 0));
        if p.x == DECK_X {
            decks += 1;
            assert_eq!(under, "water", "a deck carries it");
            continue;
        }
        for y in Steps::surface(p.x, p.z) + 1..foot.y {
            let b = BlockState::parse(&block(&c, BlockPos::new(p.x, y, p.z))).unwrap();
            assert_eq!(
                b.id(),
                "minecraft:oak_fence",
                "the post goes down to the bed"
            );
            assert!(b.to_string().contains("waterlogged=true"), "{b}");
        }
    }
    assert!(decks <= 1);
    // What can't carry itself gets a post (`palette.post`).
    let shrub = at(&c, "late=/shrub")
        .into_iter()
        .find(|p| p.x != DECK_X)
        .unwrap();
    assert!(block(&c, shrub.offset(0, -1, 0)).starts_with("oak_fence"));
}

#[test]
fn a_wide_one_stands_at_its_highest_foot_with_supports_under_the_others() {
    let c = built(
        "component row() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"gold_block\"); place(<beam/>, vec(8, 0, 0)); } }
         component beam() -> Prop { fn build(box: Box) { for x in -2..=3 { box.set(x, 0, 0, \"stone\"); } } }",
        "<row side=\"right\"/>",
    );
    let top = at(&c, "late=/beam")[0];
    let gold = at(&c, "/row")[0];
    let (x0, z) = (gold.x + 8, gold.z);
    let cols: Vec<i32> = (x0 - 2..=x0 + 3).collect();
    let high = cols.iter().map(|&x| Steps.stand_y(x, z)).max().unwrap();
    assert_eq!(top.y, high);
    for x in cols {
        for y in Steps::surface(x, z) + 1..=high {
            assert_eq!(block(&c, BlockPos::new(x, y, z)), "stone", "{x} {y}");
        }
    }
}

#[test]
fn facing_is_relative_to_the_placer() {
    let c = built(
        "component row() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"gold_block\");
            place(<arrow/>, vec(3, 0, 0));
            place(<arrow/>, vec(6, 0, 0), facing: \"east\"); } }
         component arrow() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"furnace\", facing: \"north\"); box.set(0, 0, -1, \"stone\"); } }",
        "<row side=\"left\"/>",
    );
    let gold = at(&c, "/row")[0];
    // The row faces the road (south): its x runs west.
    let f = |dx: i32| BlockPos::new(gold.x - dx, Steps.stand_y(gold.x - dx, gold.z), gold.z);
    let facing = |p: BlockPos| {
        // (Two columns wide, so it may stand a block higher than its furnace's ground.)
        (0..4)
            .map(|y| block(&c, p.offset(0, y, 0)))
            .find(|b| b.starts_with("furnace"))
            .unwrap()
    };
    assert!(facing(f(3)).contains("facing=south"), "as the placer");
    assert!(facing(f(6)).contains("facing=west"), "its right hand");
}

const TWO: &str = "component two(how: Blocked) -> Prop { fn build(box: Box) {
        box.set(0, 0, 0, \"gold_block\");
        let a = place(<post/>, vec(4, 0, 0));
        let b = place(<pillar/>, vec(4, 0, 0), blocked: how);
        place(<after a={a} b={b}/>, vec(8, 0, 0)); } }
    component after(a: ref Prop? = none, b: ref Prop? = none) -> Prop {
        pub let first: bool = a != none;
        fn build(box: Box) {
            box.set(0, 0, 0, \"oak_log\");
            if a != none { box.set(0, 1, 0, \"oak_log\"); }
            if b != none { box.set(0, 2, 0, \"oak_log\"); } } }";

#[test]
fn a_taken_spot_drops_overrides_or_fails_as_asked() {
    let c = built(TWO, "<two how=\"drop\"/>");
    assert_eq!(at(&c, "late=/pillar"), []);
    assert_eq!(c.report.dropped.len(), 1);
    let (path, why) = &c.report.dropped[0];
    assert!(path.ends_with("two/late=/pillar") && why.contains("two/late=/post` is there"));
    // A dropped one is `none` for what is placed after it.
    let after = at(&c, "late=/after")[0];
    assert_eq!(after.y, Steps.stand_y(after.x, after.z) + 1);

    let c = built(TWO, "<two how=\"override\"/>");
    let p = at(&c, "late=/pillar")[0];
    assert!(
        block(&c, p.offset(0, -1, 0)).starts_with("oak_fence"),
        "it wins"
    );
    let after = at(&c, "late=/after")[0];
    assert_eq!(after.y, Steps.stand_y(after.x, after.z) + 2);

    let e = fails(TWO, "<two how=\"error\"/>");
    assert!(
        e.contains("`<pillar>` doesn't fit here") && e.contains("late=/post` is there"),
        "{e}"
    );
}

#[test]
fn late_things_keep_off_what_was_laid_out_and_the_maps_edge() {
    let c = built(
        "component row() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"gold_block\");
            for x in 1..=115 { for z in -8..=8 { place(<post/>, vec(x, 0, z)); } }
            place(<post/>, vec(0, 0, 250)); } }",
        "<row side=\"right\"/><pillar side=\"right\"/>",
    );
    let pillar = at(&c, "/area/pillar")[0];
    assert!(
        !at(&c, "late=/post")
            .iter()
            .any(|p| (p.x, p.z) == (pillar.x, pillar.z))
    );
    let why: Vec<&str> = c.report.dropped.iter().map(|(_, w)| w.as_str()).collect();
    assert!(
        why.iter().any(|w| w.contains("/area/pillar` is there")),
        "{why:?}"
    );
    assert!(why.iter().any(|w| w.contains("beyond the edge")), "{why:?}");
}

#[test]
fn a_param_that_needs_an_element_cant_get_a_dropped_one() {
    let e = fails(
        "component row() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"gold_block\");
            place(<post/>, vec(4, 0, 0));
            let b = place(<post/>, vec(4, 0, 0));
            place(<needs b={b}/>, vec(8, 0, 0)); } }
         component needs(b: ref Prop) -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"stone\"); }
            pub fn ring() { sound(b, \"block.bell.use\"); } }",
        "<row/>",
    );
    assert!(e.contains("`<needs>` needs an element for `b`"), "{e}");
    assert!(e.contains("make the param optional"), "{e}");
}

#[test]
fn size_is_a_buildings_size_and_room_round_anything_else() {
    let c = built(
        "component row() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"gold_block\");
            place(<post/>, vec(6, 0, 0), size: 5x1);
            place(<pillar/>, vec(8, 0, 0));
            place(<beam/>, vec(20, 0, 0), size: 3x3); } }
         component beam() -> Prop { fn build(box: Box) { for x in 0..6 { box.set(x, 0, 0, \"stone\"); } } }",
        "<row/>",
    );
    let why: Vec<&str> = c.report.dropped.iter().map(|(_, w)| w.as_str()).collect();
    assert_eq!(why.len(), 2, "{why:?}");
    assert!(
        why[0].contains("late=/post` is there"),
        "its room is kept free: {why:?}"
    );
    assert!(
        why[1].contains("takes 6x1, but `size` gives it 3x3"),
        "{why:?}"
    );
}

#[test]
fn what_is_placed_may_place_more_until_the_caps() {
    let vine = |cond: &str| {
        format!(
            "component vine(n: int) -> Prop {{ fn build(box: Box) {{ box.set(0, 0, 0, \"stone\");
                {cond} place(<vine n={{n - 1}}/>, vec(2, 0, 0)); {} }} }}",
            if cond.is_empty() { "" } else { "}" }
        )
    };
    let c = built(&vine("if n > 0 {"), "<vine n={5}/>");
    let ps = at(&c, "/vine");
    assert_eq!((ps.len(), c.report.late), (6, 5));
    let nested = "vine/late=/vine/late=/vine/late=/vine/late=/vine/late=/vine";
    assert!(
        c.report
            .drawn
            .iter()
            .any(|d| d.path.to_string().ends_with(nested))
    );
    let e = fails(&vine(""), "<vine n={0}/>");
    assert!(
        e.contains("late placement doesn't end: 12 times in a row"),
        "{e}"
    );
    assert!(e.contains("`vine` -> `vine`"), "{e}");
}

const LAMP: &str = "component lamp(lit: bool) -> Prop { fn build(box: Box) {
        box.set(0, 0, 0, if lit { \"glowstone\" } else { \"stone\" }); } }";

#[test]
fn a_reactive_placer_places_the_same_in_every_look() {
    // The placed lamp gets the state itself, and follows it.
    let c = built(
        &format!(
            "{LAMP} component row(open: bool) -> Prop {{ fn build(box: Box) {{
                box.set(0, 0, 0, if open {{ \"gold_block\" }} else {{ \"iron_block\" }});
                let far = if open {{ 2 + 2 }} else {{ 4 }};
                place(<lamp lit={{open}}/>, vec(far, 0, 0)); }} }}
             component yard() -> Prop {{ <row open={{open}}/> state open: bool = false;
                pub fn flip() {{ open = !open; }} }}"
        ),
        "<yard/>",
    );
    let lamp = c
        .report
        .swaps
        .iter()
        .find(|s| s.path.ends_with("row/late=/lamp"))
        .expect("the placed lamp changes with the state");
    let (_, states) = lamp.probe.as_ref().unwrap();
    assert_eq!(states, &["minecraft:stone", "minecraft:glowstone"]);

    let differs = |body: &str| {
        fails(
            &format!(
                "{LAMP} component row(open: bool, n: int) -> Prop {{ fn build(box: Box) {{
                    box.set(0, 0, 0, \"gold_block\"); let n2 = n + 1; {body} }} }}
                 component yard() -> Prop {{ <row open={{open}} n={{1}}/> state open: bool = false;
                    pub fn flip() {{ open = !open; }} }}"
            ),
            "<yard/>",
        )
    };
    for body in [
        "if open { place(<post/>, vec(4, 0, 0)); }",
        "place(<post/>, vec(if open { 4 } else { 5 }, 0, 0));",
        "if open { place(<post/>, vec(4, 0, 0)); } else { place(<pillar/>, vec(4, 0, 0)); }",
        "let x = open; place(<lamp lit={x}/>, vec(4, 0, 0));",
    ] {
        let e = differs(body);
        assert!(
            e.contains("this `build` places other things when state `open`")
                && e.contains("is true instead of false"),
            "{body}: {e}"
        );
    }
}

#[test]
fn the_same_thing_in_other_words_passes_the_placement_check() {
    let c = built(
        &format!(
            "{LAMP} component row(open: bool) -> Prop {{ fn build(box: Box) {{
                box.set(0, 0, 0, \"gold_block\");
                if open {{ place(<lamp lit={{1 < 2}}/>, vec(4, 0, 0)); }}
                else {{ place(<lamp lit={{true}}/>, vec(4, 0, 0)); }} }} }}
             component yard() -> Prop {{ <row open={{open}}/> state open: bool = false;
                pub fn flip() {{ open = !open; }} }}"
        ),
        "<yard/>",
    );
    assert_eq!(at(&c, "late=/lamp").len(), 1);
}

#[test]
fn placers_in_hidden_cases_place_into_their_case() {
    let c = built(
        "component hut() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"gold_block\");
            place(<post/>, vec(3, 0, 0)); place(<keeper/>, vec(5, 0, 0)); } }
         component keeper() { <villager ai={false} invulnerable={true}/> }
         component yard() -> Prop {
            <group layout=\"stack\">{% if open %}<pillar/>{% else %}<hut/>{% endif %}</group>
            state open: bool = true;
            pub fn flip() { open = !open; } }",
        "<yard/>",
    );
    assert_eq!(c.report.late, 2, "{:?}", c.report.dropped);
    // The hidden case isn't in the world, but its blocks are in the swap of the `{% if %}`...
    assert_eq!(at(&c, "late=/post"), []);
    let sw = c.report.swaps.iter().find(|s| s.kind == "if").unwrap();
    // (The hut's own block is where the pillar's foot is.)
    assert_eq!(sw.blocks, 3, "the pillar's two, the hut's post: {sw:?}");
    // ... and its entity is summoned with it.
    assert!(
        c.pack.functions().any(|(_, f)| f
            .lines()
            .iter()
            .any(|l| l.contains("summon") && l.contains("villager"))),
        "the keeper comes with the case"
    );
}

#[test]
fn late_scripts_work_and_originals_find_late_elements() {
    let c = built(
        &format!(
            "{LAMP} component bell() -> Prop {{ <lamp lit={{rung}} on:use={{ring}}/>
                pub state rung: bool = false; static state total: int = 0;
                pub fn ring() {{ rung = true; total += 1; }} }}
             component row() -> Prop {{ fn build(box: Box) {{ box.set(0, 0, 0, \"gold_block\");
                place(<bell id=\"late_bell\"/>, vec(4, 0, 0)); }}
                on start {{ #late_bell.ring(); }} }}"
        ),
        "<bell/><row/>",
    );
    let bell = c
        .report
        .ids
        .iter()
        .find(|(id, ..)| id == "late_bell")
        .expect("in the report");
    assert_eq!((bell.1.x, bell.1.z), {
        let p = at(&c, "late_bell/lamp")[0];
        (p.x, p.z)
    });
    let handler = |end: &str| {
        c.report
            .handlers
            .iter()
            .any(|h| h.element.to_string().ends_with(end))
    };
    assert!(handler("late_bell/lamp"), "{:?}", c.report.handlers);
    let calls = c.pack.functions().any(|(id, f)| {
        id.to_string().contains("row/") && f.lines().iter().any(|l| l.contains("late_bell/ring"))
    });
    assert!(calls, "the row's handler rings the late bell");
    // The static state stands at the type; its stand-in is the original bell.
    assert!(
        c.report.handlers.last().unwrap().element.is_late(),
        "late ones last"
    );
}

#[test]
fn positioned_builds_know_their_box_and_the_ground() {
    let c = built(
        "component strip() -> Prop { <group layout=\"room\" size={11x3}/>
            fn build(box: Box, ground: Ground) {
                for x in -(box.size.w / 2)..=box.size.w / 2 {
                    for z in -(box.size.d / 2)..=box.size.d / 2 {
                        box.set(x, ground.height(x, z), z, \"gold_block\"); } } } }",
        "<strip side=\"left\"/>",
    );
    let top = at(&c, "/strip")[0];
    let s = c
        .report
        .drawn
        .iter()
        .find(|d| d.path.to_string().ends_with("/strip"))
        .unwrap();
    assert_eq!(s.id, "minecraft:gold_block");
    // Its 33 columns, each with the block right on the ground.
    let mut n = 0;
    for x in top.x - 12..=top.x + 12 {
        for z in top.z - 4..=top.z + 4 {
            let p = BlockPos::new(x, Steps.stand_y(x, z), z);
            if block(&c, p) == "gold_block" {
                n += 1;
            }
        }
    }
    assert_eq!(n, 33);
    let e = fails(
        "component strip() -> Prop { <group layout=\"room\" size={5x3}/>
            fn build(box: Box, ground: Ground) { box.set(3, 0, 0, \"stone\"); } }",
        "<strip/>",
    );
    assert!(
        e.contains(
            "column (3, 0) is outside the box of `<strip>`, which is 5x3 here (x -2..2, z -1..1)"
        ),
        "{e}"
    );
    let e = fails(
        "component strip() -> Prop { fn build(box: Box, ground: Ground) {
            box.set(0, ground.height(90, 0), 0, \"stone\"); } }",
        "<strip/>",
    );
    assert!(e.contains("column (90, 0) is too far off"), "{e}");
}

#[test]
fn a_contents_root_has_no_box_to_build_in() {
    let e = fails(
        "component strip() -> Prop { <group><post/><post/></group>
            fn build(box: Box, ground: Ground) { place(<pillar/>, vec(0, 0, 4)); } }",
        "<strip/>",
    );
    assert!(e.contains("`<strip>` has no box of its own"), "{e}");
}

#[test]
fn a_late_building_meets_the_slope_without_digging() {
    let c = built(
        "component hut() { <building walls=\"plain\"><floor><room/></floor><roof kind=\"flat\"/></building> }
         component yard() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"gold_block\");
            place(<hut/>, vec(0, 0, 14), size: 9x7); } }",
        "<yard side=\"left\"/>",
    );
    let site = c
        .report
        .sites
        .iter()
        .find(|s| s.name == "hut")
        .expect("in the report");
    let floor = site.floor_y.unwrap();
    // The walls' columns: the shell's box without its eaves (9x7 as asked).
    let gold = at(&c, "/yard")[0];
    let cols: Vec<(i32, i32)> = (gold.x - 4..=gold.x + 4)
        .flat_map(|x| (gold.z - 17..=gold.z - 11).map(move |z| (x, z)))
        .collect();
    let mut hs: Vec<i32> = cols.iter().map(|&(x, z)| Steps.stand_y(x, z)).collect();
    hs.sort_unstable();
    assert!(hs[0] < hs[hs.len() - 1], "it is a slope");
    assert_eq!(floor, hs[hs.len() / 2], "at the median");
    for &(x, z) in &cols {
        let top = Steps::surface(x, z);
        // No ground left above the floor, and none missing under it.
        for y in floor..=top.max(floor) {
            assert_ne!(block(&c, BlockPos::new(x, y, z)), "dirt", "{x} {y} {z}");
        }
        for y in top..floor - 1 {
            assert_ne!(block(&c, BlockPos::new(x, y, z)), "air", "{x} {y} {z}");
        }
    }
    // Round it, the ground is as it was.
    for x in gold.x - 7..=gold.x + 7 {
        for z in gold.z - 19..=gold.z - 9 {
            if !cols.contains(&(x, z)) {
                let top = BlockPos::new(x, Steps::surface(x, z), z);
                let b = block(&c, top);
                assert!(b == "dirt" || top.y < floor, "{top}: {b}");
            }
        }
    }
}

#[test]
fn a_late_buildings_door_into_the_slope_is_a_warning() {
    let c = checked(
        "component hut() { <building walls=\"plain\"><floor><room door=\"street\"/></floor><roof kind=\"flat\"/></building> }
         component yard(way: text) -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"gold_block\");
            place(<hut/>, vec(0, 0, 14), size: 13x7, facing: way); } }",
        "<yard side=\"left\" way=\"east\"/>",
    );
    let warned = |x: Compiled| {
        x.diagnostics.iter().any(|d| {
            d.message
                .contains("outside door(s) of `<hut>` open into the slope")
        })
    };
    assert!(warned(compile_with(&c, 0, &Steps).unwrap()));
    assert!(!warned(crate::compile::compile_flat(&c, 0).unwrap()));
}

#[test]
fn supports_stay_when_a_look_changes() {
    let c = built(
        &format!(
            "{LAMP} component pier() -> Prop {{ <lamp lit={{open}}/> state open: bool = false;
                fn build(box: Box, ground: Ground) {{ place(<lamp lit={{open}}/>, vec(0, 0, 50)); }}
                pub fn flip() {{ open = !open; }} }}"
        ),
        "<pier side=\"right\"/>",
    );
    let lamp = at(&c, "late=/lamp")[0];
    assert!(lamp.z >= WATER_Z && lamp.x != DECK_X);
    assert_eq!(block(&c, lamp.offset(0, -1, 0)), "stone", "a support");
    let sw = c
        .report
        .swaps
        .iter()
        .find(|s| s.path.contains("late="))
        .unwrap();
    assert_eq!(sw.blocks, 1, "only the lamp changes");
}

#[test]
fn what_shapes_the_land_or_is_named_twice_cant_be_placed() {
    let row = |body: &str| {
        format!(
            "component row() -> Prop {{ fn build(box: Box) {{ box.set(0, 0, 0, \"gold_block\"); {body} }} }}"
        )
    };
    let e = fails(
        &row("for i in 1..3 { place(<post id=\"one\"/>, vec(i * 3, 0, 0)); }"),
        "<row/>",
    );
    assert!(e.contains("`#one` is placed twice"), "{e}");
    let e = fails(
        &row("for i in 1..3 { place(<spawn/>, vec(i * 3, 0, 0)); }"),
        "<row/>",
    );
    assert!(e.contains("a map has one player spawn"), "{e}");
    let e = fails(
        &row("place(<group layout=\"route\"><post/></group>, vec(4, 0, 0));"),
        "<row/>",
    );
    assert!(e.contains("`<group>` can't be placed by a `build`"), "{e}");
    let e = fails(
        &row("place(<post facing=\"south\"/>, vec(4, 0, 0));"),
        "<row/>",
    );
    assert!(
        e.contains("`facing` on an element given to `place` does nothing"),
        "{e}"
    );
    let e = fails(
        &row("place(<post/>, vec(4, 0, 0)); place(<post id=\"one\"/>, vec(4, 0, 0));"),
        "<row/>",
    );
    assert!(
        e.contains("`#one` can't be left out, but its spot is taken"),
        "{e}"
    );
    // What the checker can see.
    for (body, want) in [
        ("place(<area/>, vec(4, 0, 0));", "can't go here"),
        (
            "place(<post ref=\"p\"/>, vec(4, 0, 0));",
            "can't have `ref`",
        ),
    ] {
        let src = format!(
            "{PARTS}{}\ncomponent m() {{ <map title=\"t\"><area><row/></area></map> }}",
            row(body)
        );
        let c = crate::check::check_str(&src);
        let d = c.program.render_diagnostics();
        assert!(c.errors() > 0 && d.contains(want), "{body}: {d}");
    }
    let src = format!(
        "{PARTS}component m() {{ <map title=\"t\"><area><post/></area></map> fn f() {{ place(<post/>, vec(1, 0, 0)); }} }}"
    );
    let d = crate::check::check_str(&src).program.render_diagnostics();
    assert!(d.contains("`place` is only for a `build`"), "{d}");
}

#[test]
fn a_late_spawn_is_where_the_players_start() {
    let c = built(
        "component gate() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"gold_block\");
            place(<spawn/>, vec(0, 0, 3), facing: \"south\"); } }",
        "<gate side=\"right\"/>",
    );
    let gold = at(&c, "/gate")[0];
    let want = (gold.x, gold.z + 3);
    assert_eq!((c.report.spawn.x, c.report.spawn.z), want);
    assert_eq!(c.report.spawn.y, Steps.stand_y(want.0, want.1));
    assert_eq!(c.level.spawn_yaw, 0.0, "south");
}

#[test]
fn reading_a_late_element_too_early_says_so() {
    let parts = format!(
        "{LAMP} component bell() -> Prop {{ <lamp lit={{rung}}/> pub state rung: bool = false; pub fn ring() {{ rung = true; }} }}
         component row() -> Prop {{ fn build(box: Box) {{ box.set(0, 0, 0, \"gold_block\");
            place(<bell id=\"late_bell\"/>, vec(4, 0, 0)); }} }}"
    );
    let e = fails(
        &parts,
        "<row/><group layout=\"stack\">{% if #late_bell.rung %}<post/>{% endif %}</group>",
    );
    assert!(
        e.contains("`#late_bell` is placed by a `build`, after this was laid out"),
        "{e}"
    );
    let e = fails(&parts, "<row/><lamp lit={#late_bell.rung}/>");
    assert!(
        e.contains("`#late_bell` isn't in the map when this build runs"),
        "{e}"
    );
    // Runtime code may read it.
    built(
        &parts,
        "<row/><villager ai={false} invulnerable={true} name={if #late_bell.rung { \"Awake\" } else { \"Asleep\" }}/>",
    );
}

/// Every function of the map without late elements is in the one with them, its lines in the
/// same order (with more between them: the late elements' own).
fn functions_only_gain_lines(without: &Compiled, with: &Compiled) {
    for (id, f) in without.pack.functions() {
        let (_, g) = with
            .pack
            .functions()
            .find(|(j, _)| *j == id)
            .unwrap_or_else(|| panic!("{id} is gone"));
        let mut rest = g.lines().iter();
        for l in f.lines() {
            assert!(
                rest.any(|m| m == l),
                "{id} lost or changed `{l}`; now:\n{}",
                g.lines().join("\n")
            );
        }
    }
}

#[test]
fn rooms_keep_their_numbers_and_regions_their_size() {
    // The yard's path comes before the hut's, and its late hut has a room too. Both rooms'
    // doors, and who is in which, are read by scripts; the group's region is what it holds.
    let map = |n: i32| {
        built(
            &format!(
                "component hut() {{ <building walls=\"plain\"><floor><room ref=\"r\" door=\"street\" on:enter={{seen}}/></floor><roof kind=\"flat\"/></building>
                    state here: int = 0;
                    fn seen() {{ if player.room == r {{ here += 1; }} }} }}
                 component a_yard() -> Prop {{ fn build(box: Box) {{ box.set(0, 0, 0, \"gold_block\");
                    for i in 0..{n} {{ place(<hut/>, vec(0, 0, 14), size: 9x7); }} }} }}
                 component all_of_it() {{ <group on:enter={{seen}}><a_yard side=\"right\"/><post side=\"left\"/></group>
                    state here: int = 0; fn seen() {{ here += 1; }} }}"
            ),
            "<all_of_it/><hut side=\"left\"/>",
        )
    };
    let (without, with) = (map(0), map(1));
    assert_eq!((without.report.late, with.report.late), (0, 1));
    functions_only_gain_lines(&without, &with);
}

#[test]
fn late_placement_is_the_same_every_time_and_draws_its_own_numbers() {
    let parts = "component rock() -> Prop { fn build(box: Box) {
            box.set(0, 0, 0, \"stone\" | \"oak_log\" | \"sand\" | \"clay\"); } }
        component row() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"gold_block\");
            for i in 1..5 { place(<rock/>, vec(i * 2, 0, 0)); } } }";
    let c = checked(parts, "<row/>");
    let of = |seed| compile_with(&c, seed, &Steps).unwrap();
    let a = of(3);
    let files = |c: &Compiled| c.files("w").unwrap();
    assert!(files(&a) == files(&of(3)));
    let mut kinds: Vec<String> = at(&a, "late=/rock").iter().map(|p| block(&a, *p)).collect();
    kinds.sort();
    kinds.dedup();
    assert_eq!(
        kinds.len(),
        4,
        "four placements, one draw each from one bag"
    );
}

#[test]
fn nothing_grows_where_late_elements_stand() {
    // On the real terrain: the late posts' columns hold nothing but them.
    let c = checked(
        "component row() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"gold_block\");
            for i in 1..12 { for j in 0..5 { place(<post/>, vec(i * 2 - 12, 0, 4 + j * 2)); } } } }",
        "<row side=\"left\"/>",
    );
    let b = crate::compile::compile(&c, 5).unwrap();
    let posts = at(&b, "late=/post");
    assert!(posts.len() > 40, "{:?}", b.report.dropped);
    for p in posts {
        assert_eq!(block(&b, p), "stone");
        assert_eq!(block(&b, p.offset(0, 1, 0)), "air", "over {p}");
    }
}
