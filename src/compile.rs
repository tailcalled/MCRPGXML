//! `rmlc build`: the whole pipeline from a checked program to a world folder.
//!
//! expand → initial state ([`crate::reactive`]) → `build` scripts ([`crate::build`]) → layout
//! ([`crate::layout`], in 2D) → terrain ([`crate::terrain`]: the landscape, and each site moved
//! to its ground) → what `build`s place late ([`crate::late`]) → every case of each reactive `{% if %}` ([`crate::switches`]) → runtime
//! scripts ([`crate::script`]) → realize ([`crate::realize`]) → world folder
//! ([`crate::world::render`]).
//! Each stage is pure; [`write`] is the only step touching the disk. A stage with errors stops
//! the pipeline, and all its errors are reported together.
//!
//! [`BuildReport`] says where things went, so tests and `scripts/smoke-test.sh` never hardcode
//! coordinates.

use std::fmt::Write as _;

use crate::check::Checked;
use crate::files::FileTree;
use crate::layout::ground::{FlatGround, Ground};
use crate::layout::{Layout, Thing};
use crate::realize::{self, DrawnKind, Realized};
use crate::syntax::diag::Diagnostic;
use crate::world::{BlockPos, World};

/// Where things ended up.
#[derive(Clone, PartialEq, Debug)]
pub struct BuildReport {
    pub title: String,
    pub namespace: String,
    pub spawn: BlockPos,
    /// The ground block under the spawn (the road).
    pub floor: BlockPos,
    pub floor_block: String,
    /// The painted ground (x/z extent; y is the stand level).
    pub ground_min: BlockPos,
    pub ground_max: BlockPos,
    /// The map's areas along the route: path, min corner, max corner.
    pub areas: Vec<(String, BlockPos, BlockPos)>,
    /// Areas with fog: path, a block in one of its cells at the ground, and that cell's base
    /// biome (`crate::fog::Planned::sample`).
    pub fog: Vec<(String, BlockPos, String)>,
    /// Notes `rmlc build` prints with the summary (the fog's biomes).
    pub notes: Vec<String>,
    pub drawn: Vec<realize::Drawn>,
    /// `box.mark`s: "path:name" and position.
    pub marks: Vec<(String, BlockPos)>,
    /// Event bindings the datapack runs (`use`/`talk`), with their functions.
    pub handlers: Vec<crate::script::HandlerInfo>,
    /// Click boxes in the initial world: element path, tag, block position.
    pub interactions: Vec<(String, String, BlockPos)>,
    /// Every record: its type and path (`step`, `tiny_hollow/map/first_light/parts/lamp`).
    pub records: Vec<(String, String)>,
    pub state_objective: String,
    pub var_objective: String,
    /// Buildings and villages, for close-up renders: a name, the box (the
    /// building's footprint from its foundation's top to its roof), and its floor's y.
    pub sites: Vec<Site>,
    /// Placed elements with an `#id`, in tree order: the id and the box (min, max inclusive).
    pub ids: Vec<(String, BlockPos, BlockPos)>,
    /// What each reactive unit changes at runtime (docs/SCRIPT.md, "Reactive blocks").
    pub swaps: Vec<crate::swaps::SwapReport>,
    /// The first sign that follows the state (the smoke test's `{sign}`).
    pub sign: Option<BlockPos>,
    /// The first doorway a script locks, and its door as built (the smoke test's `{door}` and
    /// `{doorstate}`).
    pub door: Option<(BlockPos, String)>,
    /// The debug book's lines (`--debug`; the smoke test's `{debug:...}`).
    pub debug: Vec<crate::script::DebugEntry>,
    /// How many elements `build`s placed late ([`crate::late`]), and the ones left out because
    /// their spot was taken: their paths, and why. In every other list here, the late ones come
    /// last.
    pub late: usize,
    pub dropped: Vec<(String, String)>,
}

/// Most left-out elements the summary names.
const MAX_DROPPED: usize = 10;

/// A building or village, for `rmlc render`'s close-ups.
#[derive(Clone, PartialEq, Debug)]
pub struct Site {
    pub name: String,
    pub min: BlockPos,
    pub max: BlockPos,
    /// The ground floor's stand level (a building), for a cut-away plan.
    pub floor_y: Option<i32>,
}

/// Placed nodes with the late ones last.
fn originals_first<'a, 't>(
    mut nodes: Vec<&'a crate::layout::Placed<'t>>,
) -> Vec<&'a crate::layout::Placed<'t>> {
    nodes.sort_by_key(|p| p.path.is_late());
    nodes
}

/// The buildings and villages of a layout, in tree order.
fn sites(layout: &Layout<'_>) -> Vec<Site> {
    let mut out = Vec::new();
    for p in originals_first(layout.root.walk()) {
        match &p.thing {
            Thing::Shell(_) => out.push(Site {
                name: site_name(layout, &p.path),
                min: p.min,
                max: p.max(),
                floor_y: Some(p.min.y + 1),
            }),
            Thing::Paving(_) => {
                // The whole village: its parent node holds everything.
                let parent = (p.path.0.len() > 1)
                    .then(|| crate::expand::Path(p.path.0[..p.path.0.len() - 1].to_vec()));
                if let Some(c) = parent.as_ref().and_then(|pp| layout.root.find(pp)) {
                    let site = Site {
                        name: site_name(layout, &c.path),
                        min: c.min,
                        max: c.max(),
                        floor_y: None,
                    };
                    // (A village's way to the road is in its name too.)
                    if !out.iter().any(|s| s.name == site.name && s.min == site.min) {
                        out.push(site);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The boxes of placed elements with an `#id` (the first placement of each id), those in the
/// hidden cases of a reactive `{% if %}` included: where they will stand.
fn id_boxes(layout: &Layout<'_>) -> Vec<(String, BlockPos, BlockPos)> {
    fn walk<'a, 't>(
        p: &'a crate::layout::Placed<'t>,
        out: &mut Vec<&'a crate::layout::Placed<'t>>,
    ) {
        out.push(p);
        for c in p.children.iter().chain(p.cases.iter().flatten()) {
            walk(c, out);
        }
    }
    let mut nodes = Vec::new();
    walk(&layout.root, &mut nodes);
    let mut out: Vec<(String, BlockPos, BlockPos)> = Vec::new();
    for p in originals_first(nodes) {
        if let Some(id) = &p.inst.id
            && !out.iter().any(|(i, _, _)| i == id)
        {
            out.push((id.clone(), p.min, p.max()));
        }
    }
    out
}

/// A short name for a site: the nearest component around it (`cottage`), and the last
/// segments of its path.
fn site_name(layout: &Layout<'_>, path: &crate::expand::Path) -> String {
    let segs: Vec<&str> = path.segments().collect();
    // The innermost component instance on the path names it best.
    let mut name = None;
    for k in (1..=segs.len()).rev() {
        let pre = crate::expand::Path(segs[..k].iter().map(|s| s.to_string()).collect());
        if let Some(n) = layout.root.find(&pre)
            && let crate::expand::Kind::Component { name: c, .. } = &n.inst.kind
        {
            name = Some(c.clone());
            break;
        }
    }
    name.unwrap_or_else(|| segs.last().copied().unwrap_or("site").to_string())
}

impl BuildReport {
    fn new(
        layout: &Layout<'_>,
        r: &Realized,
        title: &str,
        script: &crate::script::Script,
    ) -> BuildReport {
        let floor = layout.spawn.offset(0, -1, 0);
        let floor_block = r
            .world
            .block_state(r.world.get_block(floor))
            .id()
            .to_string();
        BuildReport {
            title: title.to_string(),
            namespace: r.namespace.clone(),
            spawn: layout.spawn,
            floor,
            floor_block,
            ground_min: layout.ground.0,
            ground_max: layout.ground.1,
            areas: layout
                .route_areas()
                .into_iter()
                .map(|a| (a.path.to_string(), a.min, a.max()))
                .collect(),
            drawn: r.drawn.clone(),
            marks: r
                .marks
                .iter()
                .map(|((p, n), pos)| (format!("{p}:{n}"), *pos))
                .collect(),
            handlers: script.handlers.clone(),
            interactions: script
                .interactions
                .iter()
                .filter(|i| i.initial)
                .map(|i| {
                    let p = BlockPos::new(
                        i.pos[0].floor() as i32,
                        i.pos[1].floor() as i32,
                        i.pos[2].floor() as i32,
                    );
                    (i.path.to_string(), i.tag.clone(), p)
                })
                .collect(),
            records: script
                .records
                .iter()
                .map(|(t, p)| (t.clone(), p.to_string()))
                .collect(),
            state_objective: script.state_objective.clone(),
            var_objective: script.var_objective.clone(),
            sites: sites(layout),
            ids: id_boxes(layout),
            swaps: r.swaps.iter().map(crate::swaps::SwapReport::new).collect(),
            sign: script
                .signs
                .iter()
                .find_map(|s| r.signs.get(&s.path).copied()),
            door: crate::script::doors::first_door(&script.doors, &r.world)
                .map(|(p, st)| (p, st.to_string())),
            debug: script.debug.clone(),
            late: 0,
            dropped: Vec::new(),
            fog: Vec::new(),
            notes: Vec::new(),
        }
        .originals_first()
    }

    /// Puts the late elements last in every list that isn't already in that order.
    fn originals_first(mut self) -> BuildReport {
        let late = |p: &str| p.split('/').any(|s| s == crate::expand::LATE_SEG);
        self.drawn.sort_by_key(|d| d.path.is_late());
        self.marks.sort_by_key(|(p, _)| late(p));
        self.handlers.sort_by_key(|h| h.element.is_late());
        self.interactions.sort_by_key(|(p, _, _)| late(p));
        self.records.sort_by_key(|(_, p)| late(p));
        self.swaps.sort_by_key(|s| late(&s.path));
        self
    }

    /// The records of a record type (tests): path, and nothing.
    #[cfg(test)]
    pub fn records_of(&self, ty: &str) -> Vec<(String, String)> {
        self.records
            .iter()
            .filter(|(t, _)| t == ty)
            .map(|(_, p)| (p.clone(), String::new()))
            .collect()
    }

    /// Labelled overlays for `rmlc render`: area outlines, the spawn, chests, placeholder
    /// markers (labelled with the component they stand in for) and entities.
    pub fn overlays(&self, world: &World) -> Vec<crate::render::Overlay> {
        use crate::render::{Overlay, colors};
        use crate::world::BlockBox;
        let mut out = Vec::new();
        for (path, min, max) in &self.areas {
            out.push(
                Overlay::area(BlockBox::new(*min, *max))
                    .label(&area_label(path))
                    .color(colors::WHITE),
            );
        }
        out.push(
            Overlay::point(self.spawn)
                .label("SPAWN")
                .color(colors::CYAN),
        );
        for d in &self.drawn {
            match d.kind {
                realize::DrawnKind::Marker => out.push(
                    Overlay::point(d.pos)
                        .label(d.line.as_deref().unwrap_or("?"))
                        .color(colors::MAGENTA),
                ),
                realize::DrawnKind::Chest => {
                    out.push(Overlay::point(d.pos).label("CHEST").color(colors::YELLOW))
                }
                _ => {}
            }
        }
        out.extend(crate::render::overlay::entity_overlays(world, None));
        out
    }

    /// `KEY=value` lines for shell scripts to `source` (positions as `"x y z"`): the spawn,
    /// the ground, the datapack, and the first thing drawn of each kind.
    pub fn env(&self) -> String {
        let mut s = String::new();
        let pos = |s: &mut String, k: &str, p: BlockPos| {
            let _ = writeln!(s, "{k}=\"{p}\"");
        };
        let text = |s: &mut String, k: &str, v: &str| {
            let _ = writeln!(s, "{k}='{}'", v.replace('\'', ""));
        };
        pos(&mut s, "SPAWN", self.spawn);
        pos(&mut s, "FLOOR", self.floor);
        text(&mut s, "FLOOR_BLOCK", &self.floor_block);
        pos(&mut s, "GROUND_MIN", self.ground_min);
        pos(&mut s, "GROUND_MAX", self.ground_max);
        text(&mut s, "NAMESPACE", &self.namespace);
        text(
            &mut s,
            "PACK_ID",
            &crate::version::world_pack_id(&self.namespace),
        );
        text(
            &mut s,
            "LOADED_OBJECTIVE",
            &realize::loaded_objective(&self.namespace),
        );
        text(&mut s, "LOADED_HOLDER", realize::LOADED_HOLDER);
        for (key, kind) in [
            ("BLOCK", DrawnKind::Block),
            ("CHEST", DrawnKind::Chest),
            ("BUILT", DrawnKind::Built),
            ("ENTITY", DrawnKind::Entity),
            ("MARKER", DrawnKind::Marker),
        ] {
            if let Some(d) = self.drawn.iter().find(|d| d.kind == kind) {
                pos(&mut s, key, d.pos);
                text(&mut s, &format!("{key}_ID"), &d.id);
                text(&mut s, &format!("{key}_STATE"), &d.state);
                text(&mut s, &format!("{key}_PATH"), &d.path.to_string());
                if let Some(line) = &d.line {
                    text(&mut s, &format!("{key}_LINE"), line);
                }
            }
        }
        text(&mut s, "STATE_OBJECTIVE", &self.state_objective);
        text(&mut s, "VAR_OBJECTIVE", &self.var_objective);
        // The first click (the smoke test's `--use`), not an entity or region event.
        if let Some(h) = self
            .handlers
            .iter()
            .find(|h| h.event == "use" || h.event == "talk")
        {
            text(&mut s, "USE_EVENT", &h.event);
            text(&mut s, "USE_ELEMENT", &h.element.to_string());
            text(&mut s, "USE_FUNCTION", &h.function.to_string());
        }
        if let Some((path, tag, p)) = self.interactions.first() {
            pos(&mut s, "INTERACTION", *p);
            text(&mut s, "INTERACTION_TAG", tag);
            text(&mut s, "INTERACTION_PATH", path);
        }
        // `SIGN`: the first sign that follows the state, for the smoke test's `{sign}`.
        if let Some(p) = self.sign {
            pos(&mut s, "SIGN", p);
        }
        // `DOOR`: the first doorway a script locks, for the smoke test's `{door}`; `DOOR_STATE`
        // its built lower half (`{doorstate}`).
        if let Some((p, st)) = &self.door {
            pos(&mut s, "DOOR", *p);
            text(&mut s, "DOOR_STATE", st);
        }
        let _ = writeln!(s, "AREAS={}", self.areas.len());
        // `BOX_<id>`: an `#id`'d element's box as selector arguments (`x=..,dx=..`), for the
        // smoke test's `{box:<id>}`.
        for (id, lo, hi) in &self.ids {
            let _ = writeln!(
                s,
                "BOX_{id}='x={},y={},z={},dx={},dy={},dz={}'",
                lo.x,
                lo.y,
                lo.z,
                hi.x - lo.x,
                hi.y - lo.y,
                hi.z - lo.z
            );
        }
        // `DEBUG_<i>`: a line of the debug book (`--debug`): its label, the function it runs
        // and where a teleport goes, for the smoke test's `{debug:<label>}` and
        // `{debugat:<label>}`.
        if !self.debug.is_empty() {
            let _ = writeln!(s, "DEBUGS={}", self.debug.len());
        }
        for (i, e) in self.debug.iter().enumerate() {
            text(&mut s, &format!("DEBUG_{i}"), &e.label);
            text(&mut s, &format!("DEBUG_{i}_FN"), &e.function.to_string());
            if let Some(p) = e.at {
                text(
                    &mut s,
                    &format!("DEBUG_{i}_AT"),
                    &crate::version::commands::pos(p),
                );
            }
        }
        // `SWAP_<i>`: a reactive unit's path, the first position it changes and that block in
        // each result, for the smoke test's `{swap:<path suffix>}`.
        let _ = writeln!(s, "SWAPS={}", self.swaps.len());
        for (i, w) in self.swaps.iter().enumerate() {
            text(&mut s, &format!("SWAP_{i}"), &w.path);
            if let Some((p, states)) = &w.probe {
                pos(&mut s, &format!("SWAP_{i}_AT"), *p);
                text(&mut s, &format!("SWAP_{i}_STATES"), &states.join(" "));
            }
            // `SWAP_<i>_LOOK_<r>`: every changed block in result r, as one condition.
            for (r, look) in w.looks.iter().enumerate() {
                text(&mut s, &format!("SWAP_{i}_LOOK_{r}"), look);
            }
        }
        // `FOG_<i>`: an area with fog, a block in it at the ground (`x y z`) and that block's
        // base biome, for the smoke test's `{fog:<path suffix>:<fog step>:<dark step>}`. Only
        // for a map with fog.
        if !self.fog.is_empty() {
            let _ = writeln!(s, "FOGS={}", self.fog.len());
        }
        for (i, (path, at, base)) in self.fog.iter().enumerate() {
            text(&mut s, &format!("FOG_{i}"), path);
            text(
                &mut s,
                &format!("FOG_{i}_AT"),
                &format!("{} {} {}", at.x, at.y, at.z),
            );
            text(&mut s, &format!("FOG_{i}_BASE"), base);
        }
        s
    }

    /// A short human summary: the route's areas and how many things of each kind.
    pub fn summary(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(
            s,
            "{}: spawn at {}, ground {} .. {}",
            self.title, self.spawn, self.ground_min, self.ground_max
        );
        for (path, lo, hi) in &self.areas {
            let _ = writeln!(
                s,
                "  area {path}: {} x {} blocks at {lo} .. {hi}",
                hi.x - lo.x + 1,
                hi.z - lo.z + 1
            );
        }
        let count = |k| self.drawn.iter().filter(|d| d.kind == k).count();
        let _ = writeln!(
            s,
            "  {} block(s), {} container(s), {} built prop(s), {} building(s), {} entit(ies), {} marker(s)",
            count(DrawnKind::Block),
            count(DrawnKind::Chest),
            count(DrawnKind::Built),
            count(DrawnKind::Shell),
            count(DrawnKind::Entity),
            count(DrawnKind::Marker)
        );
        if self.late + self.dropped.len() > 0 {
            let _ = writeln!(
                s,
                "  {} element(s) placed by builds, {} left out",
                self.late,
                self.dropped.len()
            );
            for (path, why) in self.dropped.iter().take(MAX_DROPPED) {
                let _ = writeln!(s, "    left out {path}: {why}");
            }
        }
        for w in &self.swaps {
            let _ = writeln!(
                s,
                "  reactive {} {}: {} variant(s), {} look(s), {} block(s) in {} chunk(s), {} template(s)",
                w.kind, w.path, w.variants, w.results, w.blocks, w.chunks, w.templates
            );
        }
        for n in &self.notes {
            let _ = writeln!(s, "note: {n}");
        }
        s
    }
}

/// A compiled map, in memory.
#[derive(Debug)]
pub struct Compiled {
    pub world: World,
    pub level: crate::world::LevelSettings,
    pub pack: crate::datapack::Datapack,
    pub report: BuildReport,
    /// What reactive units change at runtime (their templates are in `pack`).
    pub swaps: Vec<crate::swaps::Swap>,
    /// Warnings from every stage.
    pub diagnostics: Vec<Diagnostic>,
}

impl Compiled {
    /// The pictures `rmlc render` writes for a map: the standard views with the layout drawn
    /// as overlays (`top.png`, `oblique.png`), the bare terrain from above (`terrain.png`), and
    /// each area of the route from two opposite corners (`area<N>_<name>_se.png`, `_nw.png`).
    pub fn views(&self) -> Result<crate::render::Views, crate::render::RenderError> {
        use crate::render::{Facing, Oblique, TopDown, oblique, top_down};
        use crate::world::BlockBox;
        let w = &self.world;
        let overlays = self.report.overlays(w);
        let mut views = crate::render::standard_views(w, &overlays)?;
        let bounds = crate::render::content_bounds(w).ok_or(crate::render::RenderError::Empty)?;
        let span = (bounds.max.x - bounds.min.x + 1).max(bounds.max.z - bounds.min.z + 1);
        let bare = TopDown {
            area: Some(bounds),
            scale: (1800 / span.max(1)).clamp(1, 16) as u32,
            grid: false,
            entities: false,
            ..TopDown::default()
        };
        views.add("terrain.png", top_down(w, &bare, &[])?);
        for (k, (path, min, max)) in self.report.areas.iter().enumerate() {
            let around = BlockBox::new(
                BlockPos::new(min.x - 30, (min.y - 14).max(w.min_y()), min.z - 30),
                BlockPos::new(max.x + 30, (max.y + 60).min(w.max_y() - 1), max.z + 30),
            );
            for facing in [Facing::SouthEast, Facing::NorthWest] {
                let o = Oblique {
                    facing,
                    ..Oblique::of(around)
                };
                let name = format!("area{k}_{}_{}.png", area_label(path), facing.short());
                views.add(&name, oblique(w, &o, &[])?);
            }
        }
        Ok(views)
    }

    /// The world folder's files, for a folder called `folder_name`.
    pub fn files(&self, folder_name: &str) -> Result<FileTree, crate::world::WorldError> {
        crate::world::render(
            &self.world,
            &self.level,
            std::slice::from_ref(&self.pack),
            folder_name,
        )
    }
}

fn errors(d: &[Diagnostic]) -> bool {
    d.iter().any(Diagnostic::is_error)
}

/// Compiles the map of a checked program (which must have no errors) on real terrain. `Err`
/// holds every diagnostic of the stage that failed (and the warnings before it).
pub fn compile(checked: &Checked, seed: u64) -> Result<Compiled, Vec<Diagnostic>> {
    compile_on(checked, seed, None, &Options::default())
}

/// How `choose` offers its options to the chooser (LANGUAGE.md §10, docs/SCRIPT.md
/// "Choices").
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Choices {
    /// Clickable lines in the chooser's chat (the default since the second play-test).
    #[default]
    Chat,
    /// A dialog screen for the chooser only (`rmlc build --choices dialog`).
    Dialog,
}

/// Compiler options that change the compiled map but not the language.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub choices: Choices,
    /// `rmlc build --debug`: add the debug book (docs/SCRIPT.md, "Debug build").
    pub debug: bool,
}

/// [`compile`] with options.
pub fn compile_opts(
    checked: &Checked,
    seed: u64,
    opts: &Options,
) -> Result<Compiled, Vec<Diagnostic>> {
    compile_on(checked, seed, None, opts)
}

/// [`compile`] on the given ground instead of terrain built for the map (tests use
/// [`FlatGround`]).
pub fn compile_with(
    checked: &Checked,
    seed: u64,
    ground: &dyn Ground,
) -> Result<Compiled, Vec<Diagnostic>> {
    compile_on(checked, seed, Some(ground), &Options::default())
}

/// [`compile`] on flat ground.
pub fn compile_flat(checked: &Checked, seed: u64) -> Result<Compiled, Vec<Diagnostic>> {
    compile_on(checked, seed, Some(&FlatGround), &Options::default())
}

fn compile_on(
    checked: &Checked,
    seed: u64,
    given: Option<&dyn Ground>,
    opts: &Options,
) -> Result<Compiled, Vec<Diagnostic>> {
    let base: &dyn Ground = given.unwrap_or(&FlatGround);
    let exp = crate::expand::expand_map(checked, seed);
    let mut diags = exp.diagnostics;
    let Some(root) = exp.root else {
        // Expansion says why (two maps, none); a file with no map may also end in nothing.
        if errors(&diags) {
            return Err(diags);
        }
        diags.push(Diagnostic::file_error(
            checked
                .program
                .sources
                .get(crate::syntax::FileId(0))
                .path
                .clone(),
            "this file has no map: a component whose outermost element is `<map>`",
        ));
        return Err(diags);
    };
    if errors(&diags) {
        return Err(diags);
    }
    let mut initial = exp.initial;
    // An enum shown in a re-applied value has one look per variant.
    initial.set_enums(
        checked
            .env
            .enums
            .iter()
            .map(|e| (e.name.as_str(), e.variants.as_slice())),
    );
    // One expander for every compile-time stage: builds, then attachments, then the script's
    // bags (docs/EXPANSION.md, "Randomness").
    let mut builder = exp.builder;
    let mut builds = crate::build::run(checked, &mut builder, &root, &initial);
    diags.extend(builds.diagnostics.iter().cloned());
    if errors(&diags) {
        return Err(diags);
    }
    let mut attach = crate::build::attachment_builder(checked, builder, &initial);
    let mut layout =
        match crate::layout::layout_with(&root, &builds, &initial, base, seed, &mut attach) {
            Ok(l) => l,
            Err(d) => {
                diags.push(*d);
                return Err(diags);
            }
        };
    diags.extend(layout.diagnostics.iter().cloned());
    if errors(&diags) {
        return Err(diags);
    }
    // The terrain, from the 2D layout; then every site stands on its ground.
    let mut terrain = None;
    if given.is_none() {
        let mut t = match crate::terrain::build(&layout, &builds, &initial, seed) {
            Ok(t) => t,
            Err(d) => {
                diags.extend(d);
                return Err(diags);
            }
        };
        t.settle(&mut layout);
        terrain = Some(t);
    }
    // What the builds place on it, spliced into the tree.
    let arena = crate::late::Arena::default();
    let mut builder = attach.into_builder();
    let (late, spliced);
    (late, builder) = {
        let cx = crate::late::Cx {
            checked,
            ground: terrain.as_ref().map_or(base, |t| t as &dyn Ground),
            seed,
        };
        crate::late::run(
            &cx,
            builder,
            &root,
            &mut initial,
            &mut builds,
            &layout,
            &arena,
        )
    };
    diags.extend(late.diagnostics.iter().cloned());
    if errors(&diags) {
        return Err(diags);
    }
    let late_count = late.elems.len();
    let laid_out_diags = layout.diagnostics.len();
    let dropped: Vec<(String, String)> = late
        .dropped
        .iter()
        .map(|(p, why)| (p.to_string(), why.clone()))
        .collect();
    let (root, layout) = if late.is_empty() {
        (&root, layout)
    } else {
        if let Some(t) = &mut terrain {
            t.occupy(&late.footprints());
        }
        spliced = crate::late::splice::tree(&root, &late);
        (
            &spliced,
            crate::late::splice::layout(layout, late, &spliced),
        )
    };
    // (A second `<spawn/>` shows up once everything is placed.)
    diags.extend(layout.diagnostics.iter().skip(laid_out_diags).cloned());
    let ground: &dyn Ground = terrain.as_ref().map_or(base, |t| t as &dyn Ground);
    let name = match &root.kind {
        crate::expand::Kind::Component { name, .. } => name.clone(),
        _ => "map".into(),
    };
    let title = match layout.root.inst.attr("title").map(|a| &a.value) {
        Some(crate::expand::Value::Text(t)) => t.clone(),
        _ => name.clone(),
    };
    debug_assert!(layout.root.thing == Thing::Area);
    let ns = realize::namespace(&name);
    let switches = crate::switches::Switches::new(&layout, &builds, &initial);
    diags.extend(switches.diagnostics.iter().cloned());
    // `{% pick %}`s in runtime text draw on from the bags after builds and attachments.
    let bags = builder.into_bags();
    // Areas with fog or darkness (docs/SCRIPT.md, "Fog").
    let (fog_areas, fog_diags) = crate::fog::areas(&layout, &initial);
    diags.extend(fog_diags);
    let script = crate::script::compile(
        checked, root, &initial, &layout, &switches, &builds, &ns, opts, bags, &fog_areas,
    );
    diags.extend(script.diagnostics.iter().cloned());
    let mut r = realize::realize_with(
        &layout,
        &builds,
        &initial,
        ground,
        &name,
        &title,
        seed,
        &script.interactions,
        &script.entity_tags,
        &script.riders,
        &switches,
    );
    diags.extend(r.diagnostics.iter().cloned());
    diags.extend(crate::swaps::budget(&r.swaps));
    diags.extend(crate::swaps::weathering(&r.swaps));
    // The fog's biomes, over the ground realize painted.
    let (fog, fog_diags) = crate::fog::paint(&mut r.world, ground, &fog_areas, &ns);
    diags.extend(fog_diags);
    if errors(&diags) {
        return Err(diags);
    }
    let mut report = BuildReport::new(&layout, &r, &title, &script);
    report.fog = fog
        .areas
        .iter()
        .filter_map(|a| {
            let (at, base) = a.sample.clone()?;
            Some((a.path.to_string(), at, base))
        })
        .collect();
    if fog.defines_biomes() {
        report.notes.push(crate::fog::NOTE.to_string());
    }
    (report.late, report.dropped) = (late_count, dropped);
    // Bound items put into containers come back out: one check per container block built.
    let bound_boxes = if script.bound {
        crate::script::held::bound_containers(&crate::script::names::Names::new(&ns), &r.world)
    } else {
        Vec::new()
    };
    let mut pack = r.pack;
    let id = |p: &str| crate::datapack::ResourceId::new(&ns, p);
    match (id("load"), id("tick"), id("player/place")) {
        (Ok(load), Ok(tick), Ok(place)) => {
            script.install(&mut pack, load, tick, place);
            for (f_id, f) in bound_boxes {
                pack.add_function(f_id, f);
            }
        }
        _ => {
            diags.push(Diagnostic::error(
                root.span,
                format!("the map's name `{name}` doesn't make a valid datapack namespace"),
            ));
            return Err(diags);
        }
    }
    // Reactive blocks: the templates and the sweeps placing them (units whose state the
    // scripts watch, i.e. those with an update).
    let names = crate::script::names::Names::new(&ns);
    let live: Vec<&crate::swaps::Swap> = r
        .swaps
        .iter()
        .filter(|s| {
            pack.has_function(&names.id(&format!(
                "{}.update",
                crate::script::names::fn_path(&s.path)
            )))
        })
        .collect();
    for (f_id, f) in crate::script::reactive::swap_functions(&names, &live) {
        pack.add_function(f_id, f);
    }
    // Signs that follow the state, written where realize drew them.
    for (f_id, f) in crate::script::sinks::sign_functions(&names, &script.signs, &r.signs) {
        pack.add_function(f_id, f);
    }
    // Fog: the biomes it needs, and the repaint of what follows the state.
    let (biomes, tags) = fog.biomes(&ns);
    for (id, json) in biomes {
        match crate::datapack::ResourceId::parse(&id) {
            Ok(id) => pack.add_biome(id, json),
            Err(e) => diags.push(Diagnostic::error(root.span, format!("internal: {e}"))),
        }
    }
    for (id, values) in tags {
        match crate::datapack::ResourceId::parse(&id) {
            Ok(id) => pack.add_biome_tag(id, values),
            Err(e) => diags.push(Diagnostic::error(root.span, format!("internal: {e}"))),
        }
    }
    for (f_id, f) in crate::script::fog::functions(&names, &script.fog, &fog.areas) {
        pack.add_function(f_id, f);
    }
    // Blocks with a state of their own: as realize drew them, in either state.
    for (f_id, f) in crate::script::moving::set_functions(&names, &script.moving, &r.moving) {
        pack.add_function(f_id, f);
    }
    // Locked doorways: their looks, from the doors realize built (docs/SCRIPT.md, "Locked
    // doors").
    let (door_fns, door_errs) =
        crate::script::doors::door_functions(&names, &script.doors, &r.world, |span| {
            crate::expand::explain::location(&checked.program.sources, span)
        });
    for (f_id, f) in door_fns {
        pack.add_function(f_id, f);
    }
    diags.extend(door_errs);
    for s in &live {
        for piece in s.pieces() {
            for res in 0..s.results.len() {
                match s.template(&piece, res) {
                    Ok(t) => pack.add_structure(
                        crate::script::reactive::template_id(&names, s, res, &piece),
                        t,
                    ),
                    Err(e) => diags.push(Diagnostic::error(
                        s.span,
                        format!("can't write a reactive change of this to a template: {e}"),
                    )),
                }
            }
        }
    }
    if errors(&diags) {
        return Err(diags);
    }
    Ok(Compiled {
        world: r.world,
        level: r.level,
        pack,
        report,
        swaps: r.swaps,
        diagnostics: diags,
    })
}

/// Writes the world folder to `out` (replacing an earlier world there).
pub fn write(compiled: &Compiled, out: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let folder_name = out
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("--out {} must end in a folder name", out.display()))?;
    let files = compiled.files(folder_name)?;
    files.replace_dir(out, crate::version::LEVEL_DAT_FILE)?;
    Ok(())
}

/// A readable name for an area from its tree path: the component that made it
/// (`.../emberwick/area` is "emberwick"), without sibling numbers.
pub(crate) fn area_label(path: &str) -> String {
    let segs: Vec<&str> = path.split('/').collect();
    // Landforms around an area (`mirefen/marsh/area`) aren't its name.
    let wrapper =
        |seg: &str| crate::terrain::features::form(seg.split('#').next().unwrap_or("")).is_some();
    let mut segs = segs.as_slice();
    if let [rest @ .., last] = segs
        && last.starts_with("area")
        && !rest.is_empty()
    {
        segs = rest;
        while let [rest @ .., last] = segs
            && wrapper(last)
            && !rest.is_empty()
        {
            segs = rest;
        }
    }
    segs.last()
        .map_or("", |s| s.split('#').next().unwrap_or(""))
        .to_string()
}

#[cfg(test)]
mod overlay_tests {
    use super::area_label;

    #[test]
    fn area_labels_name_the_component_that_made_them() {
        assert_eq!(area_label("lamplighter/map/emberwick/area"), "emberwick");
        assert_eq!(area_label("lamplighter/map/area#2"), "map");
        assert_eq!(area_label("t/map/garden"), "garden");
        assert_eq!(area_label("l/map/mirefen/marsh/area"), "mirefen");
    }
}
