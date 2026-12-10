//! Terrain features, read from the laid-out tree.
//!
//! The RPG tree doesn't build terrain; it *anchors* features (docs/proposals/terrain.md §3).
//! Layout has already placed everything in 2D, so each feature gets its geometry from layout:
//!
//! - **landforms with children** (`<sea_stack><lighthouse/></sea_stack>`) are containers: their
//!   footprint is their children's plus a margin, and the children stand on their top;
//! - **a landform around an area** (`<marsh><area>...</area></marsh>`) shapes the whole
//!   area: its footprint is the area's;
//! - **childless point and region landforms** (`<mountain/>`, `<lake size={20x14}/>`) are laid
//!   out like any other thing beside the road, with their `size` as footprint;
//! - **childless area-wide landforms** (`<shore/>`, `<marsh/>`, `<ridge/>`) take no space:
//!   they shape the area they are written in (a sea and a ridge on one side of it);
//! - **a `<river>`** is laid out across the road, `width` plus its banks long.
//!
//! Plus the features nobody writes: the route corridor, the `edge` barrier and the world rim
//! (`shape.rs`).

use crate::expand::value::Value;
use crate::expand::{Instance, Kind, Path};
use std::collections::BTreeSet;

use crate::layout::{AccessRoad, Attrs, Layout, Placed, Reach};
use crate::structure::paving;
use crate::syntax::source::Span;

/// The water surface of the sea (the y of the top water block).
pub const SEA_LEVEL: i32 = 62;
/// The ordinary land level when nothing says otherwise: the surface block's y.
pub const LAND: i32 = SEA_LEVEL + 3;

/// What a landform is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Form {
    /// A flat-topped rise with long smooth slopes (a hill, a mesa).
    Plateau,
    /// A summit: steeper, pointed slopes; its top holds a small pad.
    Peak,
    /// A steep-sided column (a sea stack, a crag).
    Pillar,
    /// A hollow, filled with water unless `water={false}` (a lake, a pond, a dry dell).
    Basin,
    /// Low wet ground at a water level, with pools (a marsh, a fen).
    Wetland,
    /// The sea on one side, behind a shoreline.
    Sea,
    /// A long crest on one side, along the area.
    Ridge,
    /// A river crossing the road.
    Channel,
    /// Shallow water round the road (tidal flats), the road on what it holds (a causeway).
    Flats,
}

/// The native terrain-feature elements (`src/check/prelude.rml`, kind `Landform`).
pub const NATIVES: [(&str, Form); 9] = [
    ("hill", Form::Plateau),
    ("mountain", Form::Peak),
    ("sea_stack", Form::Pillar),
    ("lake", Form::Basin),
    ("marsh", Form::Wetland),
    ("shore", Form::Sea),
    ("ridge", Form::Ridge),
    ("river", Form::Channel),
    ("shallows", Form::Flats),
];

/// How much of a marsh is under water (the prelude's default for `wet`).
pub const WET: f64 = 0.75;

/// The landform a native element name stands for.
pub fn form(native: &str) -> Option<Form> {
    NATIVES.iter().find(|(n, _)| *n == native).map(|(_, f)| *f)
}

impl Form {
    /// Takes no space when it has no children: it shapes its whole area.
    pub fn area_wide(self) -> bool {
        matches!(self, Form::Sea | Form::Wetland | Form::Ridge)
    }

    /// The footprint of a childless one laid out beside the road, without `size`.
    pub fn default_size(self) -> (i32, i32) {
        match self {
            Form::Plateau => (14, 12),
            Form::Peak => (5, 5),
            Form::Pillar => (7, 7),
            Form::Basin => (16, 12),
            Form::Flats => (5, 30),
            _ => (1, 1),
        }
    }

    /// Default height of the top above sea level (surface y = [`SEA_LEVEL`] + height).
    fn default_height(self) -> i32 {
        match self {
            // A hill's default `rise` (10) above the ordinary land (3 above the sea).
            Form::Plateau => 13,
            Form::Peak => 40,
            Form::Pillar => 20,
            Form::Ridge => 30,
            _ => 0,
        }
    }

    /// Its height is measured from the land around it (terrain v6): a hill's `rise` and a
    /// mountain's `height` stand above the base land round its footprint, not above the sea.
    pub fn relative(self) -> bool {
        matches!(self, Form::Plateau | Form::Peak)
    }

    /// The road running over it must run at its top (option b of the proposal: the route's
    /// height derives from the landforms it crosses). Since terrain v7 a hill or a mountain
    /// sets the road's level only where the road crosses its top (or it holds the road's
    /// area); one beside the road leaves the road on the land (`profile::crossed`). So does a
    /// sea stack (terrain v8): its bridge climbs from the road to its top.
    pub fn carries_road(self) -> bool {
        matches!(
            self,
            Form::Plateau | Form::Peak | Form::Pillar | Form::Flats
        )
    }
}

/// The room a hill's or a mountain's slope (its skirt) takes beyond its top, for a rise
/// above the land round it (terrain v7: layout reserves it, so nothing beside the landform
/// stands on its flank by accident, and the terrain fits the slope into it). Long and smooth
/// for a hill (2.4 blocks per block of rise), concave and longer for a mountain.
pub fn skirt(form: Form, rise: i32) -> i32 {
    let rise = rise.max(0) as f32;
    match form {
        Form::Plateau => ((2.4 * rise).round() as i32).clamp(3, 40),
        Form::Peak => ((1.6 * rise + 6.0).round() as i32).clamp(10, 70),
        _ => 0,
    }
}

/// Which side of the road (the route heads east: left is north).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
    Left,
    Right,
}

impl Toward {
    /// -1 for north (left), +1 for south (right).
    pub fn sign(self) -> i32 {
        match self {
            Toward::Left => -1,
            Toward::Right => 1,
        }
    }
}

/// One landform, with its geometry from layout.
#[derive(Clone, Debug)]
pub struct Landform {
    pub form: Form,
    pub path: Path,
    pub span: Span,
    /// Footprint (inclusive, x/z). For area-wide ones, the area's.
    pub min: (i32, i32),
    pub max: (i32, i32),
    /// It holds an area (or is area-wide): it shapes the whole area.
    pub wraps_area: bool,
    /// Surface y of its top (plateau, peak, pillar, ridge), or its water level (basin and
    /// wetland: computed later for basins; sea: [`SEA_LEVEL`]).
    pub top: i32,
    /// Basin depth below its water, channel depth.
    pub depth: i32,
    /// Basin: holds water.
    pub water: bool,
    /// Sea and ridge: which side.
    pub toward: Toward,
    /// Channel: water width.
    pub width: i32,
    /// Wetland: how much of it is under water (0..1).
    pub wet: f32,
    /// Seed for its own noise (keyed by its path).
    pub key: u64,
    /// The stretch of route alongside it (route indices, inclusive): its area's whole road
    /// if it shapes an area, else the road abreast of its footprint ([`abreast`]).
    pub along: (usize, usize),
    /// The room layout left for its slope beyond its top (a hill's or a mountain's skirt,
    /// [`skirt`]; 0 for the others): the slope fits inside it.
    pub skirt: i32,
    /// Its top's outline as a signed distance (negative inside), shaped from what stands on
    /// it (terrain v7: the union of its contents' footprints, grown and smoothed), over its
    /// footprint and skirt; `None`: its footprint's rounded rectangle.
    pub outline: Option<std::rc::Rc<super::grid::Grid<f32>>>,
}

impl Landform {
    pub fn centre(&self) -> (f32, f32) {
        (
            (self.min.0 + self.max.0) as f32 / 2.0,
            (self.min.1 + self.max.1) as f32 / 2.0,
        )
    }
}

/// An area along the route, with the ambience the terrain reads from it.
#[derive(Clone, Debug)]
pub struct AreaInfo {
    pub path: Path,
    pub min: (i32, i32),
    pub max: (i32, i32),
    /// Its stretch of the route (indices, inclusive).
    pub along: (usize, usize),
    pub biome: String,
    pub roughness: f32,
    pub edge: Edge,
    /// Bridges to sea stacks: the deck (`palette.floor`), rails (`palette.post`) and supports
    /// (`palette.frame`).
    pub deck_block: String,
    pub rail_block: String,
    pub support_block: String,
}

/// What keeps players near the route, past the playable strip (the inherited `edge`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Dense forest: a band of undergrowth and trees too high to climb.
    Forest,
    /// Mountains: steep, broken slopes rising from the valley.
    Cliffs,
    /// Open sea: the land runs down to the water.
    Sea,
}

impl Edge {
    pub const ALL: [Edge; 3] = [Edge::Cliffs, Edge::Forest, Edge::Sea];

    /// Index into a per-edge weight array (`[cliffs, forest, sea]`).
    pub fn index(self) -> usize {
        match self {
            Edge::Cliffs => 0,
            Edge::Forest => 1,
            Edge::Sea => 2,
        }
    }
}

/// An `<area underground>`: the road runs inside the mountain between route points `k_in`
/// and `k_out` (its mouths), whichever way it runs.
#[derive(Clone, Debug)]
pub struct Underground {
    pub path: Path,
    /// The first and last route point inside the mountain (the tunnel's mouths).
    pub k_in: usize,
    pub k_out: usize,
    /// The underground area's whole stretch of route (indices, inclusive).
    pub along: (usize, usize),
    /// The roads of the areas inside it (side passages off what stands on the road).
    pub side_roads: Vec<SideRoad>,
}

/// A side path inside an underground area (`Underground::side_roads`).
#[derive(Clone, Debug)]
pub struct SideRoad {
    /// Its centre line, as (x, z) points.
    pub cells: Vec<(i32, i32)>,
    /// What it leads off, when that is a site on the road rather than the road itself (the
    /// hall's side chambers lead off the hall): the footprints (min, max) of what stands
    /// beside it in its parent. Its passage joins them, never the tunnel past them.
    pub leads_off: Vec<((i32, i32), (i32, i32))>,
}

impl Underground {
    /// Whether route point k is inside the mountain's stretch of road.
    pub fn holds_k(&self, k: usize) -> bool {
        (self.k_in..=self.k_out).contains(&k)
    }

    /// Whether a footprint stands inside the mountain: its front (the first point of the
    /// road abreast of it) is inside the stretch (an entrance's portal isn't; an exit's is).
    pub fn holds(&self, route: &[(i32, i32)], min: (i32, i32), max: (i32, i32)) -> bool {
        let (k0, k1) = (
            self.along.0,
            self.along.1.min(route.len().saturating_sub(1)),
        );
        if route.is_empty() || k0 > k1 {
            return false;
        }
        let (lo, _) = abreast(&route[k0..=k1], min, max);
        self.holds_k(k0 + lo)
    }
}

/// Everything the terrain needs from the laid-out tree.
#[derive(Clone, Debug)]
pub struct Skeleton {
    pub landforms: Vec<Landform>,
    pub areas: Vec<AreaInfo>,
    pub undergrounds: Vec<Underground>,
    /// The route's centre line (x, z), in order, each point next to the one before.
    pub route: Vec<(i32, i32)>,
    /// How wide the road is at each route point and the room beside it (to its area's edges).
    pub reach: Vec<Reach>,
    /// Footprints of everything placed (x/z, inclusive), for the playable strip.
    pub extent: ((i32, i32), (i32, i32)),
    /// Paved cells (a village's streets, side paths): nothing grows on them or near them.
    pub paths: Vec<(i32, i32)>,
    /// What belongs to them beside their paving: nothing grows there either.
    pub verges: Vec<(i32, i32)>,
    /// Those of the side paths that are decks where they meet water.
    pub decked: Vec<(i32, i32)>,
    /// Access roads (a hill's, from the road up to its village's gate): their cells, in no
    /// particular order (the terrain finds the line from the road to the far end), and how
    /// wide it is.
    pub access: Vec<AccessRoad>,
}

fn path_key(seed: u64, path: &Path) -> u64 {
    super::noise::sub(seed, &path.to_string())
}

/// Reads the skeleton from a layout.
pub(crate) fn skeleton(layout: &Layout<'_>, attrs: &Attrs<'_>, seed: u64) -> Skeleton {
    let route: Vec<(i32, i32)> = layout.root.road.iter().map(|p| (p.x, p.z)).collect();
    let mut areas = Vec::new();
    for a in layout.route_areas() {
        areas.push(area_info(a, attrs, &route));
    }
    let mut landforms = Vec::new();
    collect(&layout.root, attrs, seed, &mut landforms);
    // The stretch of road each laid-out landform is alongside: its area's, if it shapes one.
    for lf in &mut landforms {
        lf.along = match areas
            .iter()
            .find(|a| lf.wraps_area && a.path.0.starts_with(&lf.path.0))
        {
            Some(a) => a.along,
            None => {
                let m = if lf.form == Form::Flats {
                    crate::layout::landform::MARGIN
                } else {
                    0
                };
                abreast(&route, (lf.min.0 + m, lf.min.1), (lf.max.0 - m, lf.max.1))
            }
        };
    }
    // Area-wide landforms: childless `sea`, `wetland`, `ridge` written in an area.
    for a in layout.root.walk() {
        if a.thing != crate::layout::Thing::Area || std::ptr::eq(a, &layout.root) {
            continue;
        }
        let mut found = Vec::new();
        area_wide(a.inst, &mut found);
        for inst in found {
            let Kind::Native(n) = &inst.kind else {
                continue;
            };
            let Some(f) = form(n) else { continue };
            let mut lf = landform(inst, f, attrs, seed);
            lf.min = (a.min.x, a.min.z);
            let m = a.max();
            lf.max = (m.x, m.z);
            lf.wraps_area = true;
            lf.along = road_range(&route, a);
            landforms.push(lf);
        }
    }
    let undergrounds = layout
        .route_areas()
        .into_iter()
        .filter(|a| is_underground(a.inst))
        .map(|a| underground(a, &route))
        .collect();
    let (lo, hi) = (layout.root.min, layout.root.max());
    let mut paths = Vec::new();
    let mut verges = Vec::new();
    let mut decked = Vec::new();
    let mut access = Vec::new();
    for p in layout.root.walk() {
        if let crate::layout::Thing::Paving(pv) = &p.thing {
            let frame = crate::world::Frame::new(p.min, p.turn, pv.size);
            let cells: Vec<(i32, i32)> = pv
                .streets
                .iter()
                .map(|&(x, z)| frame.column(x, z))
                .collect();
            let beside = |_| pv.beside;
            verges.extend(pv.bed.iter().map(|&(x, z)| frame.column(x, z)));
            if pv.access.is_none() && pv.beside > 0 {
                let mut seen: BTreeSet<(i32, i32)> = cells.iter().copied().collect();
                let strip = paving::rings(cells.iter().copied(), beside, |_, q| seen.insert(q));
                verges.extend(strip.into_iter().map(|(c, _, _)| c));
            }
            paths.extend(&cells);
            if pv.deck {
                decked.extend(&cells);
            }
            if let Some(road) = pv.access {
                access.push((cells, road));
            }
        }
    }
    let reach = if layout.root.reach.len() == route.len() {
        layout.root.reach.clone()
    } else {
        vec![Reach::default(); route.len()]
    };
    Skeleton {
        landforms,
        areas,
        undergrounds,
        route,
        reach,
        extent: ((lo.x, lo.z), (hi.x, hi.z)),
        paths,
        verges,
        decked,
        access,
    }
}

/// Landforms that are laid out (they have a placed node).
fn collect(p: &Placed<'_>, attrs: &Attrs<'_>, seed: u64, out: &mut Vec<Landform>) {
    if let Kind::Native(n) = &p.inst.kind
        && let Some(f) = form(n)
        && p.path == p.inst.path
    {
        let mut lf = landform(p.inst, f, attrs, seed);
        let m = p.max();
        lf.min = (p.min.x, p.min.z);
        lf.max = (m.x, m.z);
        lf.wraps_area = holds_area(p);
        if !lf.wraps_area {
            // Layout left room for its slope round its top (`layout::landform`): the top is
            // the footprint less that room.
            lf.skirt = skirt(f, lf.top - LAND);
            let k = lf.skirt.min((m.x - p.min.x) / 2).min((m.z - p.min.z) / 2);
            lf.min = (p.min.x + k, p.min.z + k);
            lf.max = (m.x - k, m.z - k);
            if lf.skirt > 0 {
                lf.outline = outline(p, &lf);
            }
        }
        out.push(lf);
    }
    for c in &p.children {
        collect(c, attrs, seed, out);
    }
}

/// Blocks of top round what stands on a hill (as in layout, `layout::landform::MARGIN`).
const TOP_MARGIN: f32 = 2.5;
/// The radius over which a top's outline is smoothed (gaps and notches narrower than about
/// twice this are filled).
const CLOSE: f32 = 5.0;

/// A hill's or a mountain's top shaped from what stands on it (terrain v7): the union of the
/// footprints of its contents (their leaves, a village's streets and enclosure) grown by
/// [`TOP_MARGIN`] and smoothed by a closing of radius [`CLOSE`], as a signed distance over its
/// footprint and skirt. `None` if nothing stands on its top (it keeps its `size`).
fn outline(p: &Placed<'_>, lf: &Landform) -> Option<std::rc::Rc<super::grid::Grid<f32>>> {
    use super::grid::{Grid, distance};
    let m = p.max();
    let pad = 4;
    let (x0, z0) = (p.min.x - pad, p.min.z - pad);
    let (w, d) = (
        (m.x - p.min.x + 1 + 2 * pad) as usize,
        (m.z - p.min.z + 1 + 2 * pad) as usize,
    );
    let mut mask: Grid<bool> = Grid::new(x0, z0, w, d, false);
    let on_top = |c: &Placed<'_>| {
        let cm = c.max();
        c.min.x <= lf.max.0 && cm.x >= lf.min.0 && c.min.z <= lf.max.1 && cm.z >= lf.min.1
    };
    let rect = |mask: &mut Grid<bool>, n: &Placed<'_>| {
        let nm = n.max();
        for z in n.min.z..=nm.z {
            for x in n.min.x..=nm.x {
                mask.set(x, z, true);
            }
        }
    };
    let mut any = false;
    for c in p.children.iter().filter(|c| on_top(c)) {
        for n in c.walk() {
            match &n.thing {
                crate::layout::Thing::Paving(pv) if pv.access.is_none() => {
                    let frame = crate::world::Frame::new(n.min, n.turn, pv.size);
                    for &(x, z) in pv.streets.iter().chain(&pv.ring) {
                        let (wx, wz) = frame.column(x, z);
                        mask.set(wx, wz, true);
                        any = true;
                    }
                }
                crate::layout::Thing::Paving(_) => {}
                t if t.is_leaf() => {
                    rect(&mut mask, n);
                    any = true;
                }
                _ if n.children.is_empty() && n.size.w > 1 => {
                    rect(&mut mask, n);
                    any = true;
                }
                _ => {}
            }
        }
    }
    if !any {
        return None;
    }
    // Grown, then closed: dilated by the closing radius as well, then eroded by it.
    let d1 = distance(&mask);
    let dilated = Grid {
        x0,
        z0,
        w,
        d,
        v: d1.v.iter().map(|&v| v <= TOP_MARGIN + CLOSE).collect(),
    };
    let outside = Grid {
        x0,
        z0,
        w,
        d,
        v: dilated.v.iter().map(|&v| !v).collect(),
    };
    let to_in = distance(&dilated);
    let to_out = distance(&outside);
    let sd = Grid {
        x0,
        z0,
        w,
        d,
        v: (0..w * d)
            .map(|i| {
                if dilated.v[i] {
                    CLOSE + 0.5 - to_out.v[i]
                } else {
                    CLOSE + 0.5 + to_in.v[i]
                }
            })
            .collect(),
    };
    Some(std::rc::Rc::new(sd))
}

/// Whether a placed node holds an area directly (through single-child wrappers).
fn holds_area(p: &Placed<'_>) -> bool {
    let mut n = p;
    for _ in 0..64 {
        match n.children.as_slice() {
            [c] if c.thing == crate::layout::Thing::Area => return true,
            [c] => n = c,
            _ => return false,
        }
    }
    false
}

/// Childless area-wide landforms under an area's instance (not inside nested areas).
fn area_wide<'t>(inst: &'t Instance, out: &mut Vec<&'t Instance>) {
    for c in &inst.children {
        match &c.kind {
            Kind::Native(n) if n == "area" || n == "map" => {}
            Kind::Native(n) => {
                if form(n).is_some_and(Form::area_wide) && !has_spatial_children(c) {
                    out.push(c);
                } else {
                    area_wide(c, out);
                }
            }
            _ => area_wide(c, out),
        }
    }
}

fn has_spatial_children(inst: &Instance) -> bool {
    inst.children
        .iter()
        .any(|c| !matches!(c.kind, Kind::Text(_)))
}

fn int_attr(attrs: &Attrs<'_>, inst: &Instance, name: &str, default: i32) -> i32 {
    attrs.int(inst, name).unwrap_or(default)
}

fn landform(inst: &Instance, f: Form, attrs: &Attrs<'_>, seed: u64) -> Landform {
    // A hill says how far it rises above the ordinary land; the others their height above
    // the sea.
    let height = match f {
        Form::Plateau => attrs
            .int(inst, "rise")
            .map_or(f.default_height(), |r| r + LAND - SEA_LEVEL),
        _ => int_attr(attrs, inst, "height", f.default_height()),
    };
    // The shore names the side the sea is on.
    let side = if f == Form::Sea { "sea" } else { "toward" };
    let toward = match attrs.text(inst, side).as_deref() {
        Some("left") => Toward::Left,
        Some("right") => Toward::Right,
        _ if f == Form::Ridge => Toward::Left,
        _ => Toward::Right,
    };
    let water = !matches!(attrs.value(inst, "water"), Some(Value::Bool(false)));
    let top = match f {
        Form::Wetland => SEA_LEVEL + int_attr(attrs, inst, "level", 1),
        Form::Sea | Form::Basin | Form::Channel => SEA_LEVEL,
        // The road over shallows runs a block above the water.
        Form::Flats => SEA_LEVEL + 1,
        _ => SEA_LEVEL + height.max(1),
    };
    Landform {
        form: f,
        path: inst.path.clone(),
        span: inst.span,
        min: (0, 0),
        max: (0, 0),
        wraps_area: false,
        top,
        // The prelude's defaults: a river 2 deep, shallows 1 (wadeable flats; v4 read 3 here
        // and the play-test found them 3 deep), a lake 3.
        depth: int_attr(
            attrs,
            inst,
            "depth",
            match f {
                Form::Channel => 2,
                Form::Flats => 1,
                _ => 3,
            },
        )
        .max(1),
        water,
        toward,
        width: int_attr(attrs, inst, "width", 5).clamp(1, 32),
        wet: attrs.real(inst, "wet").unwrap_or(WET).clamp(0.0, 1.0) as f32,
        key: path_key(seed, &inst.path),
        along: (0, 0),
        skirt: 0,
        outline: None,
    }
}

fn area_info(a: &Placed<'_>, attrs: &Attrs<'_>, route: &[(i32, i32)]) -> AreaInfo {
    let inst = a.inst;
    let prop = |name: &str| inst.prop(name).map(|p| attrs.initial.value(&p.value));
    let text = |v: Option<Value>| match v {
        Some(Value::Id { id, .. } | Value::Text(id)) => Some(id),
        Some(Value::Enum { variant, .. }) => Some(variant),
        _ => None,
    };
    let biome = text(prop("biome")).unwrap_or_else(|| "plains".into());
    let roughness = match prop("roughness") {
        Some(Value::Real(r)) => r.0 as f32 / 100.0,
        Some(Value::Int(n)) => n as f32,
        _ => 0.3,
    }
    .clamp(0.0, 1.0);
    let edge = match text(prop("edge")).as_deref() {
        Some("cliffs") => Edge::Cliffs,
        Some("sea") => Edge::Sea,
        _ => Edge::Forest,
    };
    // The area's palette roles (every expanded element carries them, the prelude's defaults
    // included; the fallback is for an element that somehow has none).
    let role = |name: &str| {
        text(prop(name)).unwrap_or_else(|| {
            crate::check::prelude_text_default(name)
                .unwrap_or("")
                .into()
        })
    };
    let m = a.max();
    AreaInfo {
        path: a.path.clone(),
        min: (a.min.x, a.min.z),
        max: (m.x, m.z),
        along: road_range(route, a),
        biome,
        roughness,
        edge,
        deck_block: role("palette.floor"),
        rail_block: role("palette.post"),
        support_block: role("palette.frame"),
    }
}

/// Whether an area is written `underground`.
pub fn is_underground(inst: &Instance) -> bool {
    matches!(
        inst.attr("underground").map(|a| &a.value),
        Some(Value::Bool(true))
    )
}

/// How far into an underground area its first thing along the road may start and still be
/// its entrance (a tunnel mouth, standing at the foot of the cliff).
const MOUTH_REACH: i32 = 12;

/// An underground area's stretch inside the mountain, as route indices: from the back of its
/// entrance (the first thing along its road, if that starts near the area's start: a tunnel
/// mouth, whose back two rows are set into the cliff) or from just inside the area's start, to
/// the front of its exit (the last thing, if it ends near the area's end) or just before its
/// end. Along the road whichever way it runs (terrain v8: it may turn).
fn underground(a: &Placed<'_>, route: &[(i32, i32)]) -> Underground {
    let (k0, k1) = road_range(route, a);
    let k1 = k1.max(k0).min(route.len().saturating_sub(1));
    let slice = &route[k0.min(k1)..=k1];
    // Each piece's stretch of the area's road (the points abreast of it).
    let units: Vec<(usize, usize)> = super::units(a, &Default::default())
        .into_iter()
        .filter(|u| !std::ptr::eq(*u, a))
        .map(|u| {
            let m = u.max();
            let (lo, hi) = abreast(slice, (u.min.x, u.min.z), (m.x, m.z));
            (k0 + lo, k0 + hi)
        })
        .collect();
    let reach = MOUTH_REACH as usize;
    let first = units.iter().min_by_key(|u| (u.0, u.1));
    let k_in = match first {
        Some(&(lo, hi)) if lo <= k0 + reach && hi >= lo + 2 => hi - 1,
        _ => k0 + 2,
    };
    // The way out, likewise: the last thing along the road, if it ends near the area's end
    // (a portal whose front rows are set into the cliff).
    let last = units
        .iter()
        .filter(|u| u.0 > k_in)
        .max_by_key(|u| (u.1, std::cmp::Reverse(u.0)));
    let k_out = match last {
        Some(&(lo, hi)) if hi + reach >= k1 && hi >= lo + 2 => lo + 1,
        _ => k1.saturating_sub(2),
    };
    /// The side paths under `p`, each with what it leads off: the things beside it in its
    /// parent, unless the parent is the underground area itself (then it leads off the road).
    fn sides(p: &Placed<'_>, top: bool, out: &mut Vec<SideRoad>, depth: usize) {
        if depth > 64 {
            return;
        }
        let is_side = |c: &Placed<'_>| c.thing == crate::layout::Thing::Area && !c.road.is_empty();
        let leads_off: Vec<((i32, i32), (i32, i32))> = if top {
            Vec::new()
        } else {
            p.children
                .iter()
                .filter(|c| c.thing != crate::layout::Thing::Area)
                .map(|c| {
                    let m = c.max();
                    ((c.min.x, c.min.z), (m.x, m.z))
                })
                .collect()
        };
        for c in &p.children {
            if is_side(c) {
                out.push(SideRoad {
                    cells: c.road.iter().map(|q| (q.x, q.z)).collect(),
                    leads_off: leads_off.clone(),
                });
            }
            sides(c, false, out, depth + 1);
        }
    }
    let mut side_roads = Vec::new();
    sides(a, true, &mut side_roads, 0);
    let k_in = k_in.min(k1);
    Underground {
        path: a.path.clone(),
        k_in,
        k_out: k_out.clamp(k_in, k1),
        along: (k0, k1),
        side_roads,
    }
}

/// The route point of `route` nearest a footprint's middle within `range` (inclusive), and
/// whether any of its points lies in the footprint (grown by `pad`).
pub fn on_road(
    route: &[(i32, i32)],
    range: (usize, usize),
    min: (i32, i32),
    max: (i32, i32),
    pad: i32,
) -> Option<(usize, bool)> {
    let (a, b) = (range.0, range.1.min(route.len().checked_sub(1)?));
    let c = ((min.0 + max.0) / 2, (min.1 + max.1) / 2);
    let k = (a..=b).min_by_key(|&k| {
        let (x, z) = route[k];
        ((x - c.0).pow(2) + (z - c.1).pow(2), k)
    })?;
    let inside = route[a..=b].iter().any(|&(x, z)| {
        (min.0 - pad..=max.0 + pad).contains(&x) && (min.1 - pad..=max.1 + pad).contains(&z)
    });
    Some((k, inside))
}

/// An area's stretch of the route: from its first road point to its last (route indices).
pub fn road_range(route: &[(i32, i32)], a: &Placed<'_>) -> (usize, usize) {
    let find = |p: Option<&crate::world::BlockPos>| {
        p.and_then(|p| route.iter().position(|r| *r == (p.x, p.z)))
    };
    match (find(a.road.first()), find(a.road.last())) {
        (Some(s), Some(e)) if e >= s => (s, e),
        _ => {
            let m = a.max();
            abreast(route, (a.min.x, a.min.z), (m.x, m.z))
        }
    }
}

/// The stretch of route alongside a rectangle (inclusive x/z): the route points whose line
/// across the road (perpendicular to the road's general direction there, snapped to the block
/// grid) meets it, and that aren't much farther from it than the nearest of them; the run of
/// them around the nearest. On a road running east that is the points whose x is within the
/// rectangle's.
pub fn abreast(route: &[(i32, i32)], min: (i32, i32), max: (i32, i32)) -> (usize, usize) {
    let n = route.len();
    if n == 0 {
        return (0, 0);
    }
    let dist = |p: (i32, i32)| -> i32 {
        let dx = (min.0 - p.0).max(p.0 - max.0).max(0);
        let dz = (min.1 - p.1).max(p.1 - max.1).max(0);
        dx.max(dz)
    };
    // The road's general direction at k (over 20 points), snapped: along x or along z.
    let along_x = |k: usize| -> bool {
        let (a, b) = (route[k.saturating_sub(10)], route[(k + 10).min(n - 1)]);
        (b.0 - a.0).abs() >= (b.1 - a.1).abs()
    };
    let meets = |k: usize| -> bool {
        let p = route[k];
        if along_x(k) {
            (min.0..=max.0).contains(&p.0)
        } else {
            (min.1..=max.1).contains(&p.1)
        }
    };
    let cand: Vec<usize> = (0..n).filter(|&k| meets(k)).collect();
    let Some(&best) = cand.iter().min_by_key(|&&k| (dist(route[k]), k)) else {
        // Nothing abreast: the nearest point alone.
        let k = (0..n).min_by_key(|&k| (dist(route[k]), k)).unwrap_or(0);
        return (k, k);
    };
    let near = dist(route[best]);
    let ok = |k: usize| meets(k) && dist(route[k]) <= near + 40;
    let (mut lo, mut hi) = (best, best);
    // Grow over the run (small gaps allowed: a road bending past a corner).
    loop {
        let next = (1..=3)
            .map(|g| lo.saturating_sub(g))
            .find(|&k| k < lo && ok(k));
        match next {
            Some(k) => lo = k,
            None => break,
        }
    }
    loop {
        let next = (1..=3).map(|g| hi + g).find(|&k| k < n && ok(k));
        match next {
            Some(k) => hi = k,
            None => break,
        }
    }
    (lo, hi)
}
