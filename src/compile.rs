//! `rmlc build`: the whole pipeline from a checked program to a world folder.
//!
//! expand → initial state ([`crate::reactive`]) → `build` scripts ([`crate::build`]) → layout
//! ([`crate::layout`]) → runtime scripts ([`crate::script`]) → realize ([`crate::realize`]) →
//! world folder ([`crate::world::render`]).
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
    pub drawn: Vec<realize::Drawn>,
    /// `box.mark`s: "path:name" and position.
    pub marks: Vec<(String, BlockPos)>,
    /// Event bindings the datapack runs (`use`/`talk`), with their functions.
    pub handlers: Vec<crate::script::HandlerInfo>,
    /// Click boxes: element path, tag, block position.
    pub interactions: Vec<(String, String, BlockPos)>,
    /// Quest steps: path and the `holder objective` of their done flag.
    pub steps: Vec<(String, String)>,
    pub state_objective: String,
    pub var_objective: String,
    /// Buildings and villages (clusters), for close-up renders: a name, the box (the
    /// building's footprint from its foundation's top to its roof), and its floor's y.
    pub sites: Vec<Site>,
}

/// A building or village, for `rmlc render`'s close-ups.
#[derive(Clone, PartialEq, Debug)]
pub struct Site {
    pub name: String,
    pub min: BlockPos,
    pub max: BlockPos,
    /// The ground floor's stand level (a building), for a cut-away plan.
    pub floor_y: Option<i32>,
}

/// The buildings and clusters of a layout, in tree order.
fn sites(layout: &Layout<'_>) -> Vec<Site> {
    let mut out = Vec::new();
    for p in layout.root.walk() {
        match &p.thing {
            Thing::Shell(_) => out.push(Site {
                name: site_name(layout, &p.path),
                min: p.min,
                max: p.max(),
                floor_y: Some(p.min.y + 1),
            }),
            Thing::Paving(_) => {
                // The whole cluster: its parent node holds everything.
                let parent = (p.path.0.len() > 1)
                    .then(|| crate::expand::Path(p.path.0[..p.path.0.len() - 1].to_vec()));
                if let Some(c) = parent.as_ref().and_then(|pp| layout.root.find(pp)) {
                    out.push(Site {
                        name: site_name(layout, &c.path),
                        min: c.min,
                        max: c.max(),
                        floor_y: None,
                    });
                }
            }
            _ => {}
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
                .map(|i| {
                    let p = BlockPos::new(
                        i.pos[0].floor() as i32,
                        i.pos[1].floor() as i32,
                        i.pos[2].floor() as i32,
                    );
                    (i.path.to_string(), i.tag.clone(), p)
                })
                .collect(),
            steps: script
                .steps
                .iter()
                .map(|(p, h)| (p.to_string(), format!("{} {}", h.name, h.obj)))
                .collect(),
            state_objective: script.state_objective.clone(),
            var_objective: script.var_objective.clone(),
            sites: sites(layout),
        }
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
        if let Some(h) = self.handlers.first() {
            text(&mut s, "USE_EVENT", &h.event);
            text(&mut s, "USE_ELEMENT", &h.element.to_string());
            text(&mut s, "USE_FUNCTION", &h.function.to_string());
        }
        if let Some((path, tag, p)) = self.interactions.first() {
            pos(&mut s, "INTERACTION", *p);
            text(&mut s, "INTERACTION_TAG", tag);
            text(&mut s, "INTERACTION_PATH", path);
        }
        let steps: Vec<&str> = self.steps.iter().map(|(_, h)| h.as_str()).collect();
        text(&mut s, "STEP_HOLDERS", &steps.join(","));
        let _ = writeln!(s, "AREAS={}", self.areas.len());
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
            "  {} block(s), {} container(s), {} built prop(s), {} entit(ies), {} marker(s)",
            count(DrawnKind::Block),
            count(DrawnKind::Chest),
            count(DrawnKind::Built),
            count(DrawnKind::Entity),
            count(DrawnKind::Marker)
        );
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
    /// Warnings from every stage.
    pub diagnostics: Vec<Diagnostic>,
}

impl Compiled {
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

/// Compiles the map of a checked program (which must have no errors). `Err` holds every
/// diagnostic of the stage that failed (and the warnings before it).
pub fn compile(checked: &Checked, seed: u64) -> Result<Compiled, Vec<Diagnostic>> {
    compile_with(checked, seed, &FlatGround)
}

pub fn compile_with(
    checked: &Checked,
    seed: u64,
    ground: &dyn Ground,
) -> Result<Compiled, Vec<Diagnostic>> {
    let exp = crate::expand::expand_map(checked, seed);
    let mut diags = exp.diagnostics;
    let Some(root) = exp.root else {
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
    let initial = crate::reactive::Initial::new(&root);
    let builds = crate::build::run(checked, exp.bags, &root, &initial);
    diags.extend(builds.diagnostics.iter().cloned());
    if errors(&diags) {
        return Err(diags);
    }
    let layout = match crate::layout::layout(&root, &builds, &initial, ground, seed) {
        Ok(l) => l,
        Err(d) => {
            diags.push(d);
            return Err(diags);
        }
    };
    diags.extend(layout.diagnostics.iter().cloned());
    if errors(&diags) {
        return Err(diags);
    }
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
    let script = crate::script::compile(checked, &root, &layout, &ns);
    diags.extend(script.diagnostics.iter().cloned());
    let r = realize::realize_with(
        &layout,
        &builds,
        &initial,
        ground,
        &name,
        &title,
        seed,
        &script.interactions,
    );
    diags.extend(r.diagnostics.iter().cloned());
    if errors(&diags) {
        return Err(diags);
    }
    let report = BuildReport::new(&layout, &r, &title, &script);
    let mut pack = r.pack;
    let id = |p: &str| crate::datapack::ResourceId::new(&ns, p);
    match (id("load"), id("tick"), id("player/place")) {
        (Ok(load), Ok(tick), Ok(place)) => script.install(&mut pack, load, tick, place),
        _ => {
            diags.push(Diagnostic::error(
                root.span,
                format!("the map's name `{name}` doesn't make a valid datapack namespace"),
            ));
            return Err(diags);
        }
    }
    Ok(Compiled {
        world: r.world,
        level: r.level,
        pack,
        report,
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
fn area_label(path: &str) -> String {
    let segs: Vec<&str> = path.split('/').collect();
    let pick = match segs.as_slice() {
        [.., parent, last] if last.starts_with("area") => parent,
        [.., last] => last,
        [] => &"",
    };
    pick.split('#').next().unwrap_or("").to_string()
}

#[cfg(test)]
mod overlay_tests {
    use super::area_label;

    #[test]
    fn area_labels_name_the_component_that_made_them() {
        assert_eq!(area_label("lamplighter/map/emberwick/area"), "emberwick");
        assert_eq!(area_label("lamplighter/map/area#2"), "map");
        assert_eq!(area_label("t/map/garden"), "garden");
    }
}
