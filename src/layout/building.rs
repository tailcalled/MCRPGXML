//! Buildings: the `building` layout (a `<building>`'s floors on top of each other, cellars
//! below the ground, the roof's attic on top), the `floor` layout (each floor divided into its
//! rooms), the stairs between floors, its
//! wings, the attachments at its shell's marks, and the `room` layout of each room's
//! furniture (docs/STRUCTURES.md).
//!
//! A `<building>` is measured whole, because its parts depend on each other:
//! 1. each body (the building, and each `<wing>`) gets its footprint (its `size`, or one that
//!    fits its rooms; the same on every floor) and each floor is split into its rooms by
//!    `weight` (alternating cuts across the longer side, interior walls one block thick, a
//!    door in every cut so all rooms connect);
//! 2. the wings are placed against the main body (`side` + `align`, `corner`, or `to` a room),
//!    sharing a wall with it, and doors are cut through the shared wall on every level both
//!    have;
//! 3. rooms that ask for `door="street"` (or `"yard"`...) get an outside door on that wall,
//!    and the ground floor always has one;
//! 4. stairs from each floor to the next (and into the attic): a flight along a room's walls
//!    (straight in and out, a landing where it turns, a spiral in a round tower) or a ladder;
//! 5. the windows, then the shell's **marks** (each window, each door, the wall runs, the
//!    eaves, the ridge, each floor's edge), where the **attachments** are built
//!    ([`super::Measurer::attach`]): every mark of that name gets one;
//! 6. each room's furniture is anchored ([`super::room`]) around what must stay free.
//!
//! Without a `size`, a body that can't fit its rooms grows (at most [`MAX_GROW`] times). The
//! footprint is everything together: bodies, eaves, attachments, and an apron for the steps.
//!
//! The result is a [`Plan`] (drawn at realize by `structure::shell`) as the building's first
//! leaf, `Thing::Shell`, and the floors and rooms as containers holding the furniture.
//! Everything is written facing forward: the entrance is on the front (-z) wall.
//!
//! **Ground contact**: [`settle`] runs after placement, and puts each building's floor at the
//! median of the ground under it (terrain v6): it digs in a little, some foundation shows on
//! the low side, and the terrain cuts the high side back to the floor (`Terrain::settle`).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::ground::Ground;
use super::room::{self, Space};
use super::{Item, Kid, Measurer, Placed, Size3, Thing};
use crate::expand::interp::{BuildBox, Claim, MarkCx, ShellCx, ShellMark};
use crate::expand::value::Value;
use crate::expand::{Instance, Kind, Path};
use crate::rng::Rng;
use crate::structure::brush::RoofShape;
use crate::structure::plan::{
    Attached, Door, FloorPlan, Foundation, Plan, Rect, Shape, Stair, StairKind, WallLook, Window,
    WindowLook,
};
use crate::structure::{Dir, shell, spot_rng};
use crate::syntax::ast::Registry;
use crate::syntax::diag::Diagnostic;
use crate::world::{BlockPos, BlockState, Turn};

/// Cells in front of the front eaves, for steps down to the ground.
pub const APRON: i32 = 2;
/// The smallest room side (inside its walls).
pub const MIN_ROOM: i32 = 2;
/// How often a building without a `size` grows to fit its rooms.
pub const MAX_GROW: usize = 5;
/// Most landings in one flight of stairs.
pub const MAX_LANDINGS: usize = 3;
/// Default floor-to-floor height.
pub const STORY: i32 = 4;
/// The marks a building's shell offers its attachments (docs/STRUCTURES.md, "Attachments").
pub const SHELL_MARKS: [&str; 11] = [
    "window",
    "door",
    "front_wall",
    "back_wall",
    "left_wall",
    "right_wall",
    "side_wall",
    "eaves",
    "ridge",
    "gable",
    "floor_edge",
];

/// A room as written: its wrappers (components around the `<room>`), weight, door wish, the
/// names `to=` can find it by, and its furniture measured.
struct RoomSrc<'t> {
    chain: Vec<&'t Instance>,
    room: Option<&'t Instance>,
    weight: i32,
    door: Option<String>,
    names: Vec<String>,
    items: Vec<Item<'t>>,
}

/// An attachment: a component whose `build` takes the shell (it asks for its own marks), or
/// a block `at` a shell mark.
struct AttachSrc<'t> {
    inst: &'t Instance,
    /// `at`, as written (a block goes at one mark of that name).
    at: Option<String>,
}

struct FloorSrc<'t> {
    chain: Vec<&'t Instance>,
    floor: Option<&'t Instance>,
    rooms: Vec<RoomSrc<'t>>,
    open_sides: bool,
    /// `jetty`: the floor oversails the front wall below by a block.
    jetty: bool,
    /// `stairs` written on the floor: how the floor below climbs up to it (`none`: not at all).
    stairs: Option<String>,
    attach: Vec<AttachSrc<'t>>,
}

struct RoofSrc<'t> {
    chain: Vec<&'t Instance>,
    inst: Option<&'t Instance>,
    kind: RoofShape,
    overhang: i32,
    rooms: Vec<RoomSrc<'t>>,
    attach: Vec<AttachSrc<'t>>,
}

/// A body's settings, from its attributes.
#[derive(Clone)]
struct Spec {
    size: Option<(i32, i32)>,
    radius: Option<i32>,
    shape: Shape,
    story: i32,
    stairs: String,
    walls: WallLook,
    windows: WindowLook,
    sign: Option<Vec<crate::syntax::rich::Rich>>,
}

/// The building, or one of its wings.
struct BodySrc<'t> {
    inst: &'t Instance,
    spec: Spec,
    /// From the deepest cellar up.
    floors: Vec<FloorSrc<'t>>,
    cellars: usize,
    roof: RoofSrc<'t>,
    attach: Vec<AttachSrc<'t>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Align {
    Start,
    Center,
    End,
}

struct WingSrc<'t> {
    chain: Vec<&'t Instance>,
    body: BodySrc<'t>,
    side: Dir,
    /// Whether `side` (or `corner`) was written: else a wing `to` a room goes on the side
    /// that room touches.
    side_given: bool,
    align: Align,
    /// A corner wing projects past the main body's end by half its depth (`toward`).
    toward: Option<Dir>,
    to: Option<String>,
}

fn attr_bool(m: &Measurer<'_>, inst: &Instance, name: &str) -> Option<bool> {
    match m.attrs.value(inst, name)? {
        Value::Bool(b) => Some(b),
        _ => None,
    }
}

/// The parts among `inst`'s children, looking through components (without a build),
/// contents groups and the initial case of reactive `{% if %}`s: each with the wrappers
/// around it (outermost first).
fn gather<'t>(
    m: &Measurer<'_>,
    inst: &'t Instance,
    chain: &[&'t Instance],
    out: &mut Vec<(Vec<&'t Instance>, &'t Instance)>,
) {
    for c in m.initial().children(inst) {
        match &c.kind {
            Kind::Native(n) if n == "group" => gather(m, c, chain, out),
            Kind::Component { build: false, .. } => {
                let mut ch = chain.to_vec();
                ch.push(c);
                gather(m, c, &ch, out);
            }
            Kind::Text(_) | Kind::Case { .. } => {}
            Kind::Native(n) if super::NON_SPATIAL.contains(&n.as_str()) => {}
            _ => out.push((chain.to_vec(), c)),
        }
    }
}

/// `c` as an attachment, if it is one: a component whose build takes the shell, or a block
/// `at` a shell mark. A `build` that doesn't take the shell but is written at a shell mark
/// gets a warning saying how to write it (`Some(None)`: handled, nothing to attach).
fn attachment<'t>(
    m: &mut Measurer<'_>,
    chain: &[&Instance],
    c: &'t Instance,
) -> Option<Option<AttachSrc<'t>>> {
    let at = m
        .attrs
        .text(c, "at")
        .or_else(|| chain.iter().rev().find_map(|w| m.attrs.text(w, "at")));
    let at_mark = at.as_deref().is_some_and(|a| SHELL_MARKS.contains(&a));
    match &c.kind {
        Kind::Component {
            attachment: true, ..
        } => Some(Some(AttachSrc { inst: c, at })),
        Kind::Vanilla {
            registry: Registry::Block,
            ..
        } if at_mark => Some(Some(AttachSrc { inst: c, at })),
        Kind::Component { build: true, .. } if at_mark => {
            m.warn_once(
                Diagnostic::warning(
                    c.span,
                    format!(
                        "`<{}>` is written at a mark of the building's shell, but its build doesn't take the shell, so it is left out",
                        c.tag
                    ),
                )
                .note("an attachment's build asks the shell for its marks: `fn build(box: Box, shell: Shell) { for w in shell.marks(\"window\") { let b = box.at(w); b.set(0, 0, 0, ...); } }` (docs/STRUCTURES.md, \"Attachments\")"),
            );
            Some(None)
        }
        _ => None,
    }
}

fn not_here(m: &mut Measurer<'_>, o: &Instance, what: &str, note: &str) {
    m.warn_once(
        Diagnostic::warning(
            o.span,
            format!("`<{}>` isn't {what}, so it is left out", o.tag),
        )
        .note(note.to_string()),
    );
}

/// The rooms of a floor (or a roof), and its attachments.
fn rooms_of<'t>(
    m: &mut Measurer<'_>,
    f: &'t Instance,
    what: &str,
) -> (Vec<RoomSrc<'t>>, Vec<AttachSrc<'t>>) {
    let mut parts = Vec::new();
    gather(m, f, &[], &mut parts);
    let mut rooms = Vec::new();
    let mut attach = Vec::new();
    for (chain, c) in parts {
        if matches!(&c.kind, Kind::Native(n) if n == "room") {
            let weight = m
                .attrs
                .int(c, "weight")
                .or_else(|| chain.iter().rev().find_map(|w| m.attrs.int(w, "weight")))
                .unwrap_or(1)
                .clamp(1, 100);
            let door = m.attrs.text(c, "door");
            let mut names: Vec<String> = chain
                .iter()
                .filter_map(|w| match &w.kind {
                    Kind::Component { name, .. } => Some(name.clone()),
                    _ => None,
                })
                .collect();
            for w in chain.iter().copied().chain([c]) {
                for a in ["ref", "id"] {
                    if let Some(v) = m.attrs.text(w, a) {
                        names.push(v);
                    }
                }
                names.push(w.path.segments().last().unwrap_or("").to_string());
            }
            let items = m.children_items(c);
            rooms.push(RoomSrc {
                chain,
                room: Some(c),
                weight,
                door,
                names,
                items,
            });
        } else if let Some(a) = attachment(m, &chain, c) {
            attach.extend(a);
        } else {
            not_here(
                m,
                c,
                "a room",
                &format!(
                    "{what} holds `<room>`s, and attachments at the shell's marks (`at=\"window\"`...: {})",
                    SHELL_MARKS.join(", ")
                ),
            );
        }
    }
    (rooms, attach)
}

fn spec_of(m: &Measurer<'_>, inst: &Instance) -> Spec {
    let text = |n: &str| m.attrs.text(inst, n);
    Spec {
        size: m.attrs.size(inst),
        radius: m.attrs.int(inst, "radius").filter(|r| *r > 0),
        shape: match text("shape").as_deref() {
            Some("round") => Shape::Round,
            _ => Shape::Rect,
        },
        story: m.attrs.int(inst, "story").unwrap_or(STORY).clamp(3, 8),
        stairs: text("stairs").unwrap_or_else(|| "auto".into()),
        walls: text("walls")
            .and_then(|w| WallLook::parse(&w))
            .unwrap_or(WallLook::Auto),
        windows: text("windows")
            .and_then(|w| WindowLook::parse(&w))
            .unwrap_or(WindowLook::Plain),
        sign: m.attrs.value(inst, "sign").and_then(|v| v.rich()),
    }
}

/// Reads a body (the building or a wing): its floors, roof, attachments and wings.
fn body_of<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    wings: Option<&mut Vec<WingSrc<'t>>>,
) -> BodySrc<'t> {
    let spec = spec_of(m, inst);
    let mut parts = Vec::new();
    gather(m, inst, &[], &mut parts);
    let mut below: Vec<FloorSrc<'t>> = Vec::new();
    let mut above: Vec<FloorSrc<'t>> = Vec::new();
    let mut roof: Option<RoofSrc<'t>> = None;
    let mut attach = Vec::new();
    let mut wing_list = Vec::new();
    for (chain, c) in parts {
        match &c.kind {
            Kind::Native(n) if n == "floor" => {
                let (rooms, fattach) = rooms_of(m, c, "a floor");
                let f = FloorSrc {
                    chain,
                    floor: Some(c),
                    rooms,
                    open_sides: attr_bool(m, c, "open_sides").unwrap_or(false),
                    jetty: attr_bool(m, c, "jetty").unwrap_or(false),
                    stairs: m.attrs.text(c, "stairs").filter(|s| s != "auto"),
                    attach: fattach,
                };
                if attr_bool(m, c, "below").unwrap_or(false) {
                    below.push(f);
                } else {
                    above.push(f);
                }
            }
            Kind::Native(n) if n == "roof" => {
                if roof.is_some() {
                    not_here(m, c, "the only roof", "a building has one `<roof>`, on top");
                    continue;
                }
                let (rooms, rattach) = rooms_of(m, c, "a roof");
                let kind = m
                    .attrs
                    .text(c, "kind")
                    .and_then(|k| RoofShape::parse(&k))
                    .unwrap_or(RoofShape::Gable);
                if !rooms.is_empty() && !matches!(kind, RoofShape::Gable | RoofShape::Steep) {
                    m.warn_once(
                        Diagnostic::warning(
                            c.span,
                            "only a `gable` or `steep` roof has room for an attic, so its rooms are left out",
                        )
                        .note("use `kind=\"gable\"` or `kind=\"steep\"`, or put the rooms on a `<floor>`"),
                    );
                }
                roof = Some(RoofSrc {
                    chain,
                    inst: Some(c),
                    kind,
                    overhang: m.attrs.int(c, "overhang").unwrap_or(1).clamp(0, 2),
                    rooms: if matches!(kind, RoofShape::Gable | RoofShape::Steep) {
                        rooms
                    } else {
                        Vec::new()
                    },
                    attach: rattach,
                });
            }
            Kind::Native(n) if n == "wing" => {
                if wings.is_none() {
                    not_here(
                        m,
                        c,
                        "allowed in a wing",
                        "wings attach to the main building, not to each other",
                    );
                    continue;
                }
                let body = body_of(m, c, None);
                let text = |n: &str| m.attrs.text(c, n);
                let (side, toward) = match text("corner").as_deref() {
                    Some("front_left") => (Dir::West, Some(Dir::North)),
                    Some("front_right") => (Dir::East, Some(Dir::North)),
                    Some("back_left") => (Dir::West, Some(Dir::South)),
                    Some("back_right") => (Dir::East, Some(Dir::South)),
                    _ => (
                        match text("side").as_deref() {
                            Some("front") => Dir::North,
                            Some("back") => Dir::South,
                            Some("left") => Dir::West,
                            Some("right") => Dir::East,
                            _ => Dir::South,
                        },
                        None,
                    ),
                };
                let align = match text("align").as_deref() {
                    Some("start") => Align::Start,
                    Some("end") => Align::End,
                    _ => Align::Center,
                };
                let side_given = text("side").is_some() || toward.is_some();
                wing_list.push(WingSrc {
                    chain,
                    body,
                    side,
                    side_given,
                    align,
                    toward,
                    to: text("to"),
                });
            }
            _ => {
                if let Some(a) = attachment(m, &chain, c) {
                    attach.extend(a);
                } else {
                    not_here(
                        m,
                        c,
                        "a floor",
                        "a building holds `<floor>`s, a `<roof>`, `<wing>`s and attachments at its shell's marks (`<window_sill at=\"window\"/>`); put things in a `<room>` of a `<floor>`",
                    );
                }
            }
        }
    }
    if let Some(w) = wings {
        w.extend(wing_list);
    }
    if above.is_empty() {
        above.push(FloorSrc {
            chain: Vec::new(),
            floor: None,
            rooms: Vec::new(),
            open_sides: false,
            jetty: false,
            stairs: None,
            attach: Vec::new(),
        });
    }
    let cellars = below.len();
    let mut floors: Vec<FloorSrc<'t>> = below.into_iter().rev().collect();
    floors.extend(above);
    for f in &mut floors {
        if f.rooms.is_empty() {
            f.rooms.push(RoomSrc {
                chain: Vec::new(),
                room: None,
                weight: 1,
                door: None,
                names: Vec::new(),
                items: Vec::new(),
            });
        }
    }
    let roof = roof.unwrap_or(RoofSrc {
        chain: Vec::new(),
        inst: None,
        kind: if spec.shape == Shape::Round {
            RoofShape::Cone
        } else {
            RoofShape::Gable
        },
        overhang: 1,
        rooms: Vec::new(),
        attach: Vec::new(),
    });
    BodySrc {
        inst,
        spec,
        floors,
        cellars,
        roof,
        attach,
    }
}

/// Measures a `<building>`.
pub(super) fn measure<'t>(m: &mut Measurer<'_>, inst: &'t Instance) -> Item<'t> {
    let mut wings = Vec::new();
    let main = body_of(m, inst, Some(&mut wings));
    let rng = m.rng.fork_path(inst.path.segments()).fork("building");
    let (foundation, lift) = match m.stilts {
        Some(h) => (Foundation::Stilts, h.clamp(1, 16)),
        None => (Foundation::Auto, 0),
    };
    let mut sizes: Vec<(i32, i32)> = std::iter::once(&main)
        .chain(wings.iter().map(|w| &w.body))
        .map(initial_size)
        .collect();
    // A centred wing sits exactly in the middle of the wall it shares: where its width and
    // the wall's differ in parity (a 6-wide tower on a 9-wide nave), it is one block wider.
    // (Both grow by two when they grow, so this holds.)
    for (k, w) in wings.iter().enumerate() {
        if w.align != Align::Center
            || w.toward.is_some()
            || w.to.is_some()
            || w.body.spec.shape == Shape::Round
            || main.spec.shape == Shape::Round
        {
            continue;
        }
        let along_x = matches!(w.side, Dir::North | Dir::South);
        let wall = if along_x { sizes[0].0 } else { sizes[0].1 };
        let (ww, wd) = &mut sizes[k + 1];
        let square = *ww == *wd;
        let own = if along_x { &mut *ww } else { &mut *wd };
        if (wall - *own) % 2 != 0 && *own < wall {
            *own += 1;
            if square {
                // A square tower stays square.
                *ww = (*ww).max(*wd);
                *wd = *ww;
            }
        }
    }
    let mut attempt = 0;
    let mut ladders = false;
    // A failed attempt is thrown away with its attachments' draws and diagnostics: only the
    // kept attempt's count, so how often a building retries moves nothing.
    let bags = m.attach.as_ref().map(|a| a.save());
    loop {
        let saved = m.checkpoint();
        match lay_out(
            m,
            inst,
            &main,
            &wings,
            &sizes,
            (foundation, lift, ladders),
            &rng,
        ) {
            Ok(item) => return item,
            Err(e) => {
                let (item, why, which) = *e;
                let src = if which == 0 {
                    &main
                } else {
                    &wings[which - 1].body
                };
                let fixed = src.spec.size.is_some() || src.spec.radius.is_some();
                if fixed && !ladders {
                    // A fixed size the flights of stairs crowd: ladders take less floor.
                    retry(m, saved, &bags);
                    ladders = true;
                    continue;
                }
                if fixed || attempt >= MAX_GROW * (1 + wings.len()) {
                    if let Some(why) = why {
                        m.diags.push(why);
                    }
                    return item;
                }
                retry(m, saved, &bags);
                attempt += 1;
                // Grow along the shorter side first, keeping it square-ish.
                let (bw, bd) = &mut sizes[which];
                if src.spec.shape == Shape::Round {
                    *bw += 2;
                    *bd += 2;
                } else if *bw <= *bd {
                    *bw += 2;
                } else {
                    *bd += 2;
                }
            }
        }
    }
}

/// Undoes a failed layout attempt: its diagnostics (forgotten as given, so the next attempt
/// reports them again) and its attachments' draws.
fn retry(m: &mut Measurer<'_>, saved: super::Checkpoint, bags: &Option<crate::build::AttachState>) {
    m.rewind(saved);
    if let (Some(a), Some(b)) = (m.attach.as_mut(), bags) {
        a.restore(b.clone());
    }
}

/// A body's first footprint: its `size` or `radius`, else one that fits its rooms.
fn initial_size(b: &BodySrc<'_>) -> (i32, i32) {
    let (bw, bd) = match (b.spec.size, b.spec.radius) {
        (_, Some(r)) => (2 * r.clamp(2, 24) + 1, 2 * r.clamp(2, 24) + 1),
        (Some((w, d)), None) => (w.max(5), d.max(5)),
        (None, None) => auto_size(b),
    };
    if b.spec.shape == Shape::Round {
        let s = bw.max(bd) | 1;
        (s, s)
    } else {
        (bw, bd)
    }
}

/// A footprint that fits the rooms' furniture with room to walk.
fn auto_size(b: &BodySrc<'_>) -> (i32, i32) {
    let area = b
        .floors
        .iter()
        .map(|f| {
            f.rooms
                .iter()
                .map(|r| {
                    let need: i32 = r
                        .items
                        .iter()
                        .map(|i| (i.size.w + 1) * (i.size.d + 1))
                        .sum();
                    (need * 3 / 2 + 4).max(9) + 3
                })
                .sum::<i32>()
        })
        .max()
        .unwrap_or(9);
    let mut w = (f64::from(area) * 1.3).sqrt().ceil() as i32;
    let mut d = (area + w - 1) / w;
    if b.floors.len() > 1 || !b.roof.rooms.is_empty() {
        // Room for a flight of stairs along a wall, with its landing.
        w = w.max(b.spec.story + 2);
        d = d.max(4);
    }
    w = w.max(4);
    d = d.max(3);
    (w + 2, d + 2)
}

/// A failed attempt: what there is to show, why, and which body (0 the main one) to grow.
type Attempt<'t> = Result<Item<'t>, Box<(Item<'t>, Option<Diagnostic>, usize)>>;

/// A body being laid out.
struct Laid<'s, 't> {
    src: &'s BodySrc<'t>,
    plan: Plan,
    /// Cells taken on each level (`floors.len()` is the attic) and cells to keep free.
    reserved: Vec<BTreeSet<(i32, i32)>>,
    keeps: Vec<BTreeSet<(i32, i32)>>,
    /// A round tower's spiral newel, chosen with its floors' rooms so its ring stays in one
    /// room on every floor ([`split_floors`]).
    newel: Option<Rect>,
    /// A wall spiral's flights, floor to floor, chosen with the floors' rooms
    /// ([`wall_spiral`]).
    wall: Option<Vec<Stair>>,
}

/// One attempt at laying the building out with each body `sizes[i]` (walls included). All
/// coordinates start in a frame where the main body's corner is (0, 0); the footprint is
/// worked out at the end and everything moves into it.
#[allow(clippy::too_many_arguments)]
fn lay_out<'t>(
    m: &mut Measurer<'_>,
    inst: &'t Instance,
    main: &BodySrc<'t>,
    wings: &[WingSrc<'t>],
    sizes: &[(i32, i32)],
    (foundation, lift, ladders): (Foundation, i32, bool),
    rng: &Rng,
) -> Attempt<'t> {
    let mut bodies: Vec<Laid<'_, 't>> = Vec::new();
    // 1. Every body's floors split into rooms, the main body at (0, 0).
    let (mw, md) = sizes[0];
    let mut laid = new_body(
        main,
        Rect::new(0, 0, mw - 1, md - 1),
        None,
        rng,
        foundation,
        lift,
    );
    if let Err(why) = split_floors(m, &mut laid, ladders, rng) {
        return Err(Box::new((shell_only(inst, laid.plan), Some(*why), 0)));
    }
    // A jetty, on every side no wing stands against.
    let wing_sides: Vec<Dir> = wings.iter().map(|w| wing_side(&laid, w)).collect();
    mark_jetty(&mut laid, &wing_sides);
    bodies.push(laid);
    // 2. The wings, against the main body.
    let sides: Vec<Dir> = wings.iter().map(|w| wing_side(&bodies[0], w)).collect();
    for (k, w) in wings.iter().enumerate() {
        let (ww, wd) = sizes[k + 1];
        let rect = place_wing(m, &bodies[0], w, sides[k], ww, wd);
        let wr = rng.fork(&format!("wing{k}"));
        let mut laid = new_body(
            &w.body,
            rect,
            Some(sides[k].opposite()),
            &wr,
            foundation,
            lift,
        );
        if let Err(why) = split_floors(m, &mut laid, ladders, &wr) {
            return Err(Box::new((
                shell_only(inst, bodies.remove(0).plan),
                Some(*why),
                k + 1,
            )));
        }
        if let Err(why) = shared_doors(&mut bodies[0], &mut laid, w, sides[k], &wr) {
            let which = if w.to.is_some() || w.body.spec.size.is_some() {
                0
            } else {
                k + 1
            };
            return Err(Box::new((
                shell_only(inst, bodies.remove(0).plan),
                Some(*why),
                which,
            )));
        }
        bodies.push(laid);
    }
    // 3. Outside doors, avoiding walls the other bodies cover.
    let rects: Vec<(Rect, Rect)> = bodies
        .iter()
        .map(|b| (b.plan.body, b.plan.eaves()))
        .collect();
    // The main body's front door, unless a wing stands in front: then it is the way in.
    let front_wing = wings
        .iter()
        .zip(&sides)
        .position(|(w, s)| *s == Dir::North && w.toward.is_none());
    for (k, b) in bodies.iter_mut().enumerate() {
        let others: Vec<(Rect, Rect)> = rects
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != k)
            .map(|(_, r)| *r)
            .collect();
        let covered = |x: i32, z: i32| others.iter().any(|(_, e)| e.contains(x, z));
        let br = rng.fork(&format!("body{k}"));
        let force = match front_wing {
            Some(f) => k == f + 1,
            None => k == 0,
        };
        outside_doors(m, b, force, &covered, &br);
    }
    // 4. Stairs (and the attic), every body.
    for (k, b) in bodies.iter_mut().enumerate() {
        let br = rng.fork(&format!("body{k}"));
        if let Err(why) = stairs_and_attic(m, inst, b, ladders, &br) {
            return Err(Box::new((
                shell_only(inst, bodies.remove(0).plan),
                Some(*why),
                k,
            )));
        }
    }
    // 5. The marks, the attachments' claims, the windows (around the claims), then the
    //    attachments against the whole shell.
    let mut extent: Option<Rect> = None;
    for (k, b) in bodies.iter_mut().enumerate() {
        let others: Vec<(Rect, Rect)> = rects
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != k)
            .map(|(_, r)| *r)
            .collect();
        let covered = |x: i32, z: i32| {
            others
                .iter()
                .any(|(r, e)| r.contains(x, z) || e.contains(x, z))
        };
        let mut marks = marks(&b.plan, &covered);
        jetty_marks(&b.plan, &mut marks);
        let claims = attach(m, b, &marks, true);
        b.plan.windows = windows(&b.plan, &covered, &claims);
        let mut at_windows = window_marks(&b.plan);
        jetty_marks(&b.plan, &mut at_windows);
        marks.extend(at_windows);
        attach(m, b, &marks, false);
    }
    // 6. Furniture in every room.
    let mut missing = 0;
    let mut floor_kids: Vec<Vec<(usize, Kid<'t>)>> = Vec::new();
    let mut misfit_body = 0;
    for (k, b) in bodies.iter().enumerate() {
        let (kids, miss) = furnish(m, b);
        if miss > 0 && missing == 0 {
            misfit_body = k;
        }
        missing += miss;
        floor_kids.push(kids);
    }
    // 7. The footprint: bodies, eaves, attachments, the apron in front for the steps.
    for b in &bodies {
        let p = &b.plan;
        let ring = p.overhang.max(1);
        let mut r = p.body.grow(ring).union(&p.eaves());
        for (i, fp) in p.floors.iter().enumerate() {
            if i != p.cellars {
                continue;
            }
            for d in fp.doors.iter().filter(|d| d.exterior) {
                let (dx, dz) = d.dir.step();
                let reach = ring + APRON;
                r = r.union(&Rect::new(
                    d.x + dx * reach,
                    d.z + dz * reach,
                    d.x + dx * reach,
                    d.z + dz * reach,
                ));
            }
        }
        for bx in p.attached.iter().flat_map(Attached::boxes) {
            for (x, _, z) in bx.blocks.keys() {
                r = r.union(&Rect::new(*x, *z, *x, *z));
            }
        }
        extent = Some(extent.map_or(r, |e| e.union(&r)));
    }
    let main_body = bodies[0].plan.body;
    let mut ext = extent.unwrap_or(main_body);
    // At least v1's apron: two cells beyond the front eaves, one beyond the back ones.
    let ring = bodies[0].plan.overhang.max(1);
    ext = ext.union(&Rect::new(
        main_body.x0,
        main_body.z0 - ring - APRON,
        main_body.x1,
        main_body.z1 + ring + 1,
    ));
    let (sx, sz) = (-ext.x0, -ext.z0);
    let size = (ext.w(), ext.d());
    let mut plans: Vec<Plan> = Vec::new();
    for b in &mut bodies {
        b.plan.shift(sx, sz);
        b.plan.size = size;
    }
    let s = main.spec.story;
    let mut floor_items: Vec<Kid<'t>> = Vec::new();
    // The main body's floors (and roof), then each wing in its container.
    let mut wing_items: Vec<Kid<'t>> = Vec::new();
    for (k, (b, kids)) in bodies.iter().zip(floor_kids).enumerate() {
        let items = level_items(inst, b, kids, size, (sx, sz));
        if k == 0 {
            floor_items.extend(items);
        } else {
            let w = &wings[k - 1];
            let wi = w.body.inst;
            let h = b.plan.wall_top() + 2 + s;
            let mut item = Item::container(wi, Thing::Container, items);
            item.size = Size3 {
                w: size.0,
                h,
                d: size.1,
            };
            item.y0 = 0;
            let mut item = wrap(&w.chain, item);
            item.at_owner = Some(inst.path.child("shell"));
            wing_items.push(Kid {
                dx: 0,
                dy: 0,
                dz: 0,
                item,
            });
        }
    }
    floor_items.extend(wing_items);
    for b in bodies {
        plans.push(b.plan);
    }
    let mut plan = plans.remove(0);
    plan.wings = plans;
    let item = assemble(inst, plan, floor_items);
    if missing > 0 {
        // The rooms reported what doesn't fit; a building without a `size` grows instead.
        return Err(Box::new((item, None, misfit_body)));
    }
    Ok(item)
}

/// A body's empty plan.
fn new_body<'s, 't>(
    src: &'s BodySrc<'t>,
    body: Rect,
    shared: Option<Dir>,
    rng: &Rng,
    foundation: Foundation,
    lift: i32,
) -> Laid<'s, 't> {
    let spec = &src.spec;
    let plan = Plan {
        size: (body.w(), body.d()),
        body,
        shape: spec.shape,
        story: spec.story,
        floors: Vec::new(),
        cellars: src.cellars,
        stairs: Vec::new(),
        roof: src.roof.kind,
        attic: None,
        overhang: src.roof.overhang,
        foundation,
        lift,
        walls: spec.walls,
        window_look: spec.windows,
        windows: Vec::new(),
        sign: spec.sign.clone(),
        shared,
        wings: Vec::new(),
        attached: Vec::new(),
        key: rng.key(),
    };
    let levels = src.floors.len() + 1;
    Laid {
        src,
        plan,
        reserved: vec![BTreeSet::new(); levels],
        keeps: vec![BTreeSet::new(); levels],
        newel: None,
        wall: None,
    }
}

/// Splits every floor of a body into its rooms, with a door through every cut.
fn split_floors(
    m: &mut Measurer<'_>,
    b: &mut Laid<'_, '_>,
    ladders: bool,
    rng: &Rng,
) -> Result<(), Box<Diagnostic>> {
    let body = b.plan.body;
    let inner = Rect::new(body.x0 + 1, body.z0 + 1, body.x1 - 1, body.z1 - 1);
    // A spiral up the wall: its flights first, then every floor's rooms cut round them.
    let n = b.src.floors.len();
    let wall = !ladders && n >= 2 && (0..n - 1).all(|i| wants_wall(&b.plan, own_stairs(b.src, i)));
    if wall && wall_spiral(b, inner, rng) {
        return Ok(());
    }
    // A round tower climbed by a spiral whose floors have several rooms: its rooms are cut
    // round the newel's ring, so the spiral winds up through one room on every floor. The
    // middle first, then cells near it (not against the front, where the door comes in).
    let split_spiral = !ladders
        && b.plan.shape == Shape::Round
        && matches!(b.src.spec.stairs.as_str(), "spiral" | "auto" | "wall")
        && b.src.floors.iter().any(|f| f.rooms.len() > 1);
    if split_spiral {
        let mid = b.plan.newel();
        let (cx2, cz2) = (mid.x0 + mid.x1, mid.z0 + mid.z1);
        let mut near: Vec<(i32, Rect)> = body
            .cells()
            .map(|(x, z)| Rect::new(x, z, x, z))
            .filter(|nw| {
                let a = nw.grow(1);
                a.z0 > inner.z0 && a.cells().all(|(x, z)| b.plan.is_inside(x, z))
            })
            .map(|nw| {
                let (vx, vz) = (2 * nw.x0 - cx2, 2 * nw.z0 - cz2);
                (vx * vx + vz * vz, nw)
            })
            .collect();
        near.sort_by_key(|&(d, nw)| (d, -nw.z0, nw.x0));
        // Of the middle and the 24 cells nearest it, the one that moves the cuts least
        // from where the rooms' weights put them (so no room is squeezed thin), in the
        // rooms with the least furniture.
        let cands = std::iter::once(mid).chain(near.into_iter().map(|c| c.1).take(24));
        let mut best: Option<(i32, Rect, Vec<FloorPlan>)> = None;
        for nw in cands {
            let around = nw.grow(1);
            let mut floors = Vec::new();
            let mut moved = 0;
            for (i, f) in b.src.floors.iter().enumerate() {
                let mut r = rng.fork(&format!("split{i}"));
                let mut shift = 0;
                let avoid: BTreeSet<(i32, i32)> = around.cells().collect();
                match split_level(&b.plan, inner, &f.rooms, &avoid, &mut shift, &mut r) {
                    Ok(mut fp) => {
                        let Some(room) = in_one_room(&b.plan, &fp, around) else {
                            break;
                        };
                        fp.open_sides = f.open_sides;
                        floors.push(fp);
                        // The spiral is best in the room with the least furniture to fit.
                        let need = room_needs(b.src, i).get(room).copied().unwrap_or(0);
                        moved += 4 * shift + need;
                    }
                    Err(_) => break,
                }
            }
            if floors.len() == b.src.floors.len() && best.as_ref().is_none_or(|b| moved < b.0) {
                best = Some((moved, nw, floors));
            }
        }
        if let Some((_, nw, floors)) = best {
            b.plan.floors = floors;
            b.newel = Some(nw);
            return Ok(());
        }
    }
    for (i, f) in b.src.floors.iter().enumerate() {
        let mut r = rng.fork(&format!("split{i}"));
        let fp = split_level(&b.plan, inner, &f.rooms, &BTreeSet::new(), &mut 0, &mut r).map_err(|e| {
            Diagnostic::error(
                f.floor.map_or(b.src.inst.span, |fl| fl.span),
                e.unwrap_or_else(|| format!(
                    "this floor's {} rooms don't fit in the building ({} x {} blocks inside the walls): each needs at least {MIN_ROOM} x {MIN_ROOM}",
                    f.rooms.len(),
                    inner.w(),
                    inner.d()
                )),
            )
            .note("give the building a larger `size`, or fewer rooms on this floor")
        })?;
        let mut fp = fp;
        fp.open_sides = f.open_sides;
        b.plan.floors.push(fp);
    }
    let _ = m;
    Ok(())
}

/// Splits `inner` among rooms and joins them with doors. `Err(None)`: they don't fit. No
/// cut runs through `avoid` (a spiral's ring), nor has a door opening into it; `shift` adds
/// up how far that moved the cuts.
fn split_level(
    plan: &Plan,
    inner: Rect,
    rooms: &[RoomSrc<'_>],
    avoid: &BTreeSet<(i32, i32)>,
    shift: &mut i32,
    r: &mut Rng,
) -> Result<FloorPlan, Option<String>> {
    let reqs: Vec<Req> = rooms
        .iter()
        .map(|rm| {
            let pref = match rm.door.as_deref() {
                Some("street" | "front") => -1,
                Some("yard" | "back") => 1,
                _ => 0,
            };
            Req {
                weight: rm.weight,
                pref,
                side: room_side(&rm.items),
            }
        })
        .collect();
    let (rects, walls) = split(inner, &reqs, avoid, shift, r).ok_or(None)?;
    let mut fp = FloorPlan {
        rooms: rects,
        walls: walls.iter().flat_map(|w| w.cells.iter().copied()).collect(),
        doors: Vec::new(),
        open_sides: false,
        jetty: Vec::new(),
    };
    for w in &walls {
        let mid = w.cells.len() as i32 / 2;
        let mut cands: Vec<(i64, (i32, i32))> = w
            .cells
            .iter()
            .enumerate()
            .filter(|&(_, &(x, z))| {
                let (dx, dz) = w.across.step();
                let open =
                    |x: i32, z: i32| room_in(plan, &fp, x, z).is_some() && !avoid.contains(&(x, z));
                open(x + dx, z + dz) && open(x - dx, z - dz)
            })
            .map(|(k, &c)| {
                // Not right beside a spiral's ring either, where its railing would be.
                let (dx, dz) = w.across.step();
                let near_cell = |x: i32, z: i32| {
                    (-1..=1).any(|a| (-1..=1).any(|b| avoid.contains(&(x + a, z + b))))
                };
                let near = near_cell(c.0 + dx, c.1 + dz) || near_cell(c.0 - dx, c.1 - dz);
                (
                    (k as i32 - mid).abs() as i64 * 1000
                        + r.below(900) as i64
                        + if near { 1_000_000 } else { 0 },
                    c,
                )
            })
            .collect();
        cands.sort();
        match cands.first() {
            Some(&(_, (x, z))) => fp.doors.push(Door {
                x,
                z,
                dir: w.across,
                exterior: false,
            }),
            None => {
                return Err(Some(
                    "two rooms of this floor can't be joined by a door: the building is too small for its rooms".into(),
                ));
            }
        }
    }
    Ok(fp)
}

/// Where a wing goes: against the main body's `side` wall (sharing it), along it by `align`,
/// projecting past its end for a corner, or opposite the room it opens into (`to`).
fn place_wing(
    m: &mut Measurer<'_>,
    main: &Laid<'_, '_>,
    w: &WingSrc<'_>,
    side: Dir,
    ww: i32,
    wd: i32,
) -> Rect {
    let b = main.plan.body;
    // The run along the shared wall: x for front/back wings, z for side wings.
    let along_x = matches!(side, Dir::North | Dir::South);
    let (lo, hi, len) = if along_x {
        (b.x0, b.x1, ww)
    } else {
        (b.z0, b.z1, wd)
    };
    let span = hi - lo + 1;
    let mut start = match w.align {
        Align::Start => lo,
        Align::Center => lo + (span - len) / 2,
        Align::End => hi - len + 1,
    };
    if let Some(t) = w.toward {
        // A corner: past the main body's front (or back) by half the wing's depth.
        let proj = len / 2;
        start = match t {
            Dir::North => lo - proj,
            _ => hi - len + 1 + proj,
        };
    } else if let Some(to) = &w.to {
        let ground = main.plan.cellars;
        let found = main.plan.floors.get(ground).and_then(|fp| {
            let k = named_room(main.src, to)?;
            fp.rooms.get(k).copied()
        });
        match found {
            Some(r) => {
                let (rlo, rhi) = if along_x { (r.x0, r.x1) } else { (r.z0, r.z1) };
                start = (rlo + rhi + 1 - len) / 2;
                // Keep at least three cells of shared wall over the room.
                start = start.clamp(rlo + 2 - len, rhi - 2);
            }
            None => {
                let span = w.body.inst.span;
                m.warn_once(
                    Diagnostic::warning(
                        span,
                        format!(
                            "`to=\"{to}\"`: no room of the building's ground floor is called that"
                        ),
                    )
                    .note("name a room by its kind (`kitchen`), or give the room a `ref`"),
                );
            }
        }
    }
    let (x0, z0) = match side {
        Dir::West => (b.x0 - ww + 1, start),
        Dir::East => (b.x1, start),
        Dir::North => (start, b.z0 - wd + 1),
        Dir::South => (start, b.z1),
    };
    Rect::new(x0, z0, x0 + ww - 1, z0 + wd - 1)
}

/// The side a wing goes on: as written, or (a wing `to` a room, without a `side`) the first
/// of back, right, left, front that the room touches.
fn wing_side(main: &Laid<'_, '_>, w: &WingSrc<'_>) -> Dir {
    if w.side_given {
        return w.side;
    }
    let Some(r) = w.to.as_ref().and_then(|t| {
        let k = named_room(main.src, t)?;
        main.plan
            .floors
            .get(main.plan.cellars)?
            .rooms
            .get(k)
            .copied()
    }) else {
        return w.side;
    };
    let b = main.plan.body;
    [Dir::South, Dir::East, Dir::West, Dir::North]
        .into_iter()
        .find(|d| match d {
            Dir::South => r.z1 == b.z1 - 1,
            Dir::East => r.x1 == b.x1 - 1,
            Dir::West => r.x0 == b.x0 + 1,
            Dir::North => r.z0 == b.z0 + 1,
        })
        .unwrap_or(w.side)
}

/// The main body's ground-floor room a wing's `to` names (its index): by the room's kind
/// (the component around it, `kitchen`), its `ref` or `id`.
fn named_room(main: &BodySrc<'_>, to: &str) -> Option<usize> {
    main.floors
        .get(main.cellars)?
        .rooms
        .iter()
        .position(|r| r.names.iter().any(|n| n == to))
}

/// Doors through the wall a wing shares with the main body, on every level both have.
fn shared_doors(
    main: &mut Laid<'_, '_>,
    wing: &mut Laid<'_, '_>,
    w: &WingSrc<'_>,
    side: Dir,
    rng: &Rng,
) -> Result<(), Box<Diagnostic>> {
    let (dx, dz) = side.step();
    let mb = main.plan.body;
    // The shared wall's cells: the main body's wall on that side, inside the wing's body.
    let cells: Vec<(i32, i32)> = mb
        .cells()
        .filter(|&(x, z)| {
            main.plan.is_outer_wall(x, z)
                && !main.plan.in_body(x + dx, z + dz)
                && wing.plan.in_body(x, z)
                && wing.plan.is_outer_wall(x, z)
        })
        .collect();
    let to_room = w.to.as_ref().and_then(|t| named_room(main.src, t));
    let mut any_ground = false;
    for i in 0..main.plan.floors.len() {
        let mf = &main.plan.floors[i];
        let y = (i as i32 - main.plan.cellars as i32) * main.plan.story;
        let Some(j) = (0..wing.plan.floors.len())
            .find(|&j| (j as i32 - wing.plan.cellars as i32) * wing.plan.story == y)
        else {
            continue;
        };
        let wf = &wing.plan.floors[j];
        let mut cands: Vec<(i64, (i32, i32))> = Vec::new();
        let mid2: i32 =
            cells.iter().map(|c| c.0 + c.1).sum::<i32>() * 2 / cells.len().max(1) as i32;
        for &(x, z) in &cells {
            let inside = (x - dx, z - dz);
            let outside = (x + dx, z + dz);
            let Some(mr) = room_in(&main.plan, mf, inside.0, inside.1) else {
                continue;
            };
            if room_in(&wing.plan, wf, outside.0, outside.1).is_none() {
                continue;
            }
            // Not where an inner wall meets this wall, on either side.
            let (ax, az) = side.cw().step();
            let wall_near = |fp: &FloorPlan, c: (i32, i32)| {
                fp.walls.contains(&(c.0 + ax, c.1 + az)) || fp.walls.contains(&(c.0 - ax, c.1 - az))
            };
            if wall_near(mf, inside) || wall_near(wf, outside) {
                continue;
            }
            let pref = if to_room.is_some_and(|t| t != mr) && y == 0 {
                100_000
            } else {
                0
            };
            let off = (2 * (x + z) - mid2).abs();
            let jitter = spot_rng(rng, (x, y, z), "door").below(90) as i64;
            cands.push((pref + i64::from(off) * 100 + jitter, (x, z)));
        }
        cands.sort();
        let Some(&(_, (x, z))) = cands.first() else {
            continue;
        };
        if y == 0 {
            any_ground = true;
        }
        let door = Door {
            x,
            z,
            dir: side,
            exterior: false,
        };
        main.plan.floors[i].doors.push(door);
        wing.plan.floors[j].doors.push(door);
    }
    if !any_ground {
        return Err(Box::new(Diagnostic::error(
            w.body.inst.span,
            "this wing has no room on the ground floor that a door through the shared wall can reach",
        )
        .note("give the wing (or the building) more room, or move it with `align`")));
    }
    Ok(())
}

/// Outside doors: rooms that ask, and (`force`: the main body, or a wing in front of it)
/// always one at the front of the ground floor. An upper floor with an attachment at its edge (a
/// gallery) or its doors (a balcony), the doors its rooms ask for, else one at the front.
fn outside_doors(
    m: &mut Measurer<'_>,
    b: &mut Laid<'_, '_>,
    force: bool,
    covered: &dyn Fn(i32, i32) -> bool,
    rng: &Rng,
) {
    let ground = b.src.cellars;
    let shared = b.plan.shared;
    for (i, f) in b.src.floors.iter().enumerate() {
        if i < ground {
            continue;
        }
        let opens_out = i > ground
            && f.attach
                .iter()
                .any(|a| matches!(a.at.as_deref(), Some("floor_edge" | "door")));
        let mut want: Vec<(usize, Dir)> = Vec::new();
        for (k, rm) in f.rooms.iter().enumerate() {
            let side = match rm.door.as_deref() {
                Some("street" | "front") => Some(Dir::North),
                Some("yard" | "back") => Some(Dir::South),
                Some("side" | "left") => Some(Dir::West),
                Some("right") => Some(Dir::East),
                Some(other) => {
                    if let Some(room) = rm.room {
                        m.warn_once(
                            Diagnostic::warning(
                                room.span,
                                format!("`door=\"{other}\"`: a room's outside door is `street` (front), `yard` (back), `left` or `right`"),
                            )
                            .note("it gets no outside door"),
                        );
                    }
                    None
                }
                None => None,
            };
            if let Some(side) = side
                && (i == ground || opens_out)
                && Some(side) != shared
            {
                want.push((k, side));
            }
        }
        let fp = &b.plan.floors[i];
        if (force && i == ground && !want.iter().any(|(_, d)| *d == Dir::North))
            || (opens_out && want.is_empty())
        {
            // The front room with the most floor gets the entrance.
            let best = fp
                .rooms
                .iter()
                .enumerate()
                .filter(|(_, rc)| {
                    outer_door_cell(
                        &b.plan,
                        fp,
                        rc,
                        Dir::North,
                        covered,
                        &b.reserved[i],
                        &mut rng.fork("probe"),
                    )
                    .is_some()
                })
                .max_by_key(|(k, rc)| (rc.w() * rc.d(), -(*k as i32)))
                .map(|(k, _)| k);
            if let Some(k) = best {
                want.insert(0, (k, Dir::North));
            }
        }
        for (k, side) in want {
            let mut dr = rng.fork(&format!("door{i}.{k}"));
            let fp = &b.plan.floors[i];
            match outer_door_cell(
                &b.plan,
                fp,
                &fp.rooms[k],
                side,
                covered,
                &b.reserved[i],
                &mut dr,
            ) {
                Some((x, z)) => b.plan.floors[i].doors.push(Door {
                    x,
                    z,
                    dir: side,
                    exterior: true,
                }),
                None => {
                    if let Some(room) = f.rooms[k].room {
                        m.warn_once(Diagnostic::warning(
                            room.span,
                            format!("this room doesn't touch the building's {} wall, so it gets no outside door there", side.name()),
                        ));
                    }
                }
            }
        }
    }
    // Door insides stay free on every level.
    for (i, fp) in b.plan.floors.iter().enumerate() {
        for d in &fp.doors {
            let (dx, dz) = d.dir.step();
            for s in [1, -1] {
                let (x, z) = (d.x + s * dx, d.z + s * dz);
                if b.plan.is_inside(x, z) {
                    b.keeps[i].insert((x, z));
                }
            }
        }
    }
}

/// The stairs from each floor to the next, and the attic with its stair.
fn stairs_and_attic(
    m: &mut Measurer<'_>,
    inst: &Instance,
    b: &mut Laid<'_, '_>,
    ladders: bool,
    rng: &Rng,
) -> Result<(), Box<Diagnostic>> {
    let n = b.plan.floors.len();
    // The attic: rooms on the top plate where there is headroom under the roof.
    if !b.src.roof.rooms.is_empty() {
        let top = b.plan.wall_top();
        let heights = shell::roof_heights(&b.plan);
        let usable: Vec<(i32, i32)> = b
            .plan
            .body
            .cells()
            .filter(|&(x, z)| {
                b.plan.is_inside(x, z) && heights.get(&(x, z)).is_some_and(|&h| h >= top + 4)
            })
            .collect();
        let rect = usable.iter().fold(None::<Rect>, |r, &(x, z)| {
            let c = Rect::new(x, z, x, z);
            Some(r.map_or(c, |r| r.union(&c)))
        });
        let span = b.src.roof.inst.map_or(inst.span, |r| r.span);
        let Some(rect) = rect.filter(|r| r.cells().all(|c| usable.contains(&c))) else {
            return Err(Box::new(
                Diagnostic::error(span, "there is no headroom under this roof for its rooms")
                    .note("a wider building (or `kind=\"steep\"`) gives the attic more room"),
            ));
        };
        let mut r = rng.fork("attic");
        let fp = split_level(&b.plan, rect, &b.src.roof.rooms, &BTreeSet::new(), &mut 0, &mut r).map_err(|e| {
            Diagnostic::error(
                span,
                e.unwrap_or_else(|| {
                    format!(
                        "the attic's {} rooms don't fit under the roof ({} x {} blocks with headroom)",
                        b.src.roof.rooms.len(),
                        rect.w(),
                        rect.d()
                    )
                }),
            )
            .note("give the building a larger `size`, or fewer rooms in the roof")
        })?;
        for d in &fp.doors {
            let (dx, dz) = d.dir.step();
            for s in [1, -1] {
                b.keeps[n].insert((d.x + s * dx, d.z + s * dz));
            }
        }
        b.plan.attic = Some(fp);
        // The attic's floor is only its rooms: everything else is under the slope.
        for c in b.plan.body.cells() {
            if !rect.contains(c.0, c.1) {
                b.reserved[n].insert(c);
            }
        }
    }
    let levels = n + usize::from(b.plan.attic.is_some());
    let own_of = |i: usize| own_stairs(b.src, i);
    // The wall spiral's flights (chosen with the floors' rooms) climb every floor.
    let walled = |i: usize| b.wall.as_ref().is_some_and(|w| i < w.len());
    // A round tower's spirals all wind round one newel: in the middle where its ring is in
    // one room on every floor, else as near the middle as it is.
    let spiral_levels: Vec<usize> = (0..levels.saturating_sub(1))
        .filter(|&i| !ladders && !walled(i) && matches!(own_of(i), "spiral" | "auto" | "wall"))
        .collect();
    let newel = if b.plan.shape == Shape::Round && !spiral_levels.is_empty() {
        b.newel.or_else(|| {
            pick_newel(
                &b.plan,
                &spiral_levels,
                &b.reserved,
                &b.keeps,
                &rng.fork("newel"),
            )
        })
    } else {
        None
    };
    for i in 0..levels.saturating_sub(1) {
        let mut r = rng.fork(&format!("stairs{i}"));
        let needs = (room_needs(b.src, i), room_needs(b.src, i + 1));
        let own = own_of(i);
        if own == "none" {
            // No way up: the floor is a real volume under its roof, with nothing to reach.
            continue;
        }
        let kind = if ladders { "ladder" } else { own };
        // A round tower winds a spiral round a newel, where one fits; else a flight along
        // its walls (or a ladder).
        let spiral = match newel {
            _ if walled(i) => b.wall.as_ref().map(|w| w[i].clone()),
            Some(newel) if matches!(kind, "spiral" | "auto" | "wall") => {
                let prev = b
                    .plan
                    .stairs
                    .last()
                    .filter(|s| s.kind == StairKind::Spiral && s.from + 1 == i);
                spiral_stairs(&b.plan, newel, i, prev, &b.reserved, &b.keeps, &mut r)
            }
            _ => None,
        };
        let found = spiral.or_else(|| {
            stairs(
                &b.plan,
                i,
                kind,
                &b.reserved,
                &b.keeps,
                (&needs.0, &needs.1),
                &mut r,
            )
        });
        match found {
            Some(st) => {
                if let Some(nw) = st.newel {
                    for c in nw.cells() {
                        b.reserved[i].insert(c);
                        b.reserved[i + 1].insert(c);
                    }
                }
                b.reserved[i].insert(st.approach);
                b.keeps[i].insert(st.approach);
                for &c in &st.steps {
                    b.reserved[i].insert(c);
                }
                for c in st.holes(b.plan.story) {
                    b.reserved[i + 1].insert(c);
                }
                // The last step stands in the floor above: kept clear in front of it.
                if let Some(&last) = st.steps.last() {
                    b.reserved[i + 1].insert(last);
                }
                b.reserved[i + 1].insert(st.landing);
                b.keeps[i + 1].insert(st.landing);
                b.plan.stairs.push(st);
            }
            None => {
                let span = if i + 1 < n {
                    b.src.floors[i + 1].floor.map_or(inst.span, |f| f.span)
                } else {
                    b.src.roof.inst.map_or(inst.span, |r| r.span)
                };
                let _ = &m;
                return Err(Box::new(Diagnostic::error(
                    span,
                    format!(
                        "there is no room for stairs up to this {} (level {} of the building)",
                        if i + 1 < n { "floor" } else { "roof" },
                        i + 2
                    ),
                )
                .note("stairs need a room on both floors with a free run along a wall; give the building a larger `size`, or `stairs=\"ladder\"`")));
            }
        }
    }
    // A railing round each spiral's well on the floor above (and along a wall spiral's open
    // side), its cells kept free.
    for k in 0..b.plan.stairs.len() {
        let (rail, posts) = if b.plan.stairs[k].kind == StairKind::Wall {
            wall_rails(&b.plan, k, &b.keeps)
        } else {
            (rails(&b.plan, k, &b.keeps), Vec::new())
        };
        let from = b.plan.stairs[k].from;
        for &c in &rail {
            b.reserved[from + 1].insert(c);
        }
        for &(x, _, z) in &posts {
            b.reserved[from].insert((x, z));
        }
        b.plan.stairs[k].rail = rail;
        b.plan.stairs[k].posts = posts;
    }
    Ok(())
}

/// `<floor jetty>`: that floor and every one above oversail the walls below by a block, on
/// every side of the main body that no wing stands against (`wing_sides`: a free-standing
/// house jetties all round). Not the ground floor nor a cellar (nothing to oversail), nor a
/// round body.
fn mark_jetty(b: &mut Laid<'_, '_>, wing_sides: &[Dir]) {
    if b.plan.shape != Shape::Rect {
        return;
    }
    let sides: Vec<Dir> = Dir::ALL
        .into_iter()
        .filter(|d| !wing_sides.contains(d))
        .collect();
    let ground = b.src.cellars;
    let mut on = false;
    for (i, (fp, f)) in b.plan.floors.iter_mut().zip(&b.src.floors).enumerate() {
        on |= f.jetty && i > ground;
        fp.jetty = if on { sides.clone() } else { Vec::new() };
    }
}

/// Marks on a jettied floor's outside walls move out with the wall (a window's sill).
fn jetty_marks(plan: &Plan, marks: &mut [Mark]) {
    let body = plan.body;
    for mk in marks.iter_mut() {
        let jettied = mk
            .floor
            .and_then(|f| plan.floors.get(f))
            .is_some_and(|fp| fp.jetty.contains(&mk.dir));
        let (x, _, z) = mk.origin;
        let outside = match mk.dir {
            Dir::North => z < body.z0,
            Dir::South => z > body.z1,
            Dir::West => x < body.x0,
            Dir::East => x > body.x1,
        };
        if jettied && outside {
            let (dx, dz) = mk.dir.step();
            mk.origin.0 += dx;
            mk.origin.2 += dz;
        }
    }
}

/// `stairs` on the floor above level `i`, else the body's.
fn own_stairs<'a>(src: &'a BodySrc<'_>, i: usize) -> &'a str {
    src.floors
        .get(i + 1)
        .and_then(|f| f.stairs.as_deref())
        .unwrap_or(src.spec.stairs.as_str())
}

/// Round towers this wide (radius 5) and wider climb by a spiral up the wall when their
/// `stairs` is `auto`; narrower ones wind round a newel (a wall spiral's railing would leave
/// them no room).
pub const WALL_SPIRAL_WIDTH: i32 = 11;

/// Whether a way up written `kind` is a spiral up the wall in this body.
fn wants_wall(plan: &Plan, kind: &str) -> bool {
    kind == "wall"
        || (kind == "auto"
            && plan.shape == Shape::Round
            && plan.body.w().min(plan.body.d()) >= WALL_SPIRAL_WIDTH)
}

/// The floor each room of level `i` needs for its furniture (the attic is level
/// `floors.len()`).
fn room_needs(src: &BodySrc<'_>, i: usize) -> Vec<i32> {
    let rooms = match src.floors.get(i) {
        Some(f) => &f.rooms,
        None => &src.roof.rooms,
    };
    rooms
        .iter()
        .map(|r| {
            r.items
                .iter()
                .map(|i| (i.size.w + 1) * (i.size.d + 1))
                .sum()
        })
        .collect()
}

/// The windows of a body's outer walls, at irregular spacing (even, for arched ones),
/// never beside a door, where stairs lean on the wall, where an inner wall meets it, or
/// where another body covers the wall, nor on a stretch an attachment claimed (the spacing
/// starts again beyond it).
fn windows(plan: &Plan, covered: &dyn Fn(i32, i32) -> bool, claims: &[Claim]) -> Vec<Window> {
    let mut no_window: BTreeSet<(i32, i32, usize)> = BTreeSet::new();
    for (i, fp) in plan.floors.iter().enumerate() {
        for d in &fp.doors {
            for k in -1..=1 {
                let (cx, cz) = d.dir.cw().step();
                no_window.insert((d.x + k * cx, d.z + k * cz, i));
            }
        }
        for &(x, z) in &fp.walls {
            for d in Dir::ALL {
                let (dx, dz) = d.step();
                no_window.insert((x + dx, z + dz, i));
            }
        }
    }
    // (A wall spiral climbs past its windows, as in a lighthouse.)
    for st in plan.stairs.iter().filter(|s| s.kind != StairKind::Wall) {
        for &(x, z) in st.steps.iter().chain([&st.approach, &st.landing]) {
            for d in Dir::ALL {
                let (dx, dz) = d.step();
                no_window.insert((x + dx, z + dz, st.from));
                no_window.insert((x + dx, z + dz, st.from + 1));
            }
        }
    }
    if let Some((x, z, _)) = shell::sign_cell(plan) {
        no_window.insert((x, z, plan.cellars));
    }
    let body = plan.body;
    let outer: BTreeSet<(i32, i32)> = body
        .cells()
        .filter(|&(x, z)| plan.is_outer_wall(x, z))
        .collect();
    let ring = shell::ring_order(plan, &outer);
    let is_corner = |x: i32, z: i32| {
        plan.shape == Shape::Rect
            && (x == body.x0 || x == body.x1)
            && (z == body.z0 || z == body.z1)
    };
    let out_dir = |x: i32, z: i32| {
        Dir::ALL.into_iter().find(|d| {
            let (dx, dz) = d.step();
            !plan.in_body(x + dx, z + dz)
        })
    };
    let key = Rng::new(plan.key).fork("windows");
    let mut out = Vec::new();
    for i in plan.cellars..plan.floors.len() {
        if plan.floors[i].open_sides {
            continue;
        }
        let y0 = plan.floor_y(i);
        let mut last: BTreeMap<Dir, i32> = BTreeMap::new();
        for &(x, z) in &ring {
            if is_corner(x, z) || no_window.contains(&(x, z, i)) {
                continue;
            }
            let Some(d) = out_dir(x, z) else { continue };
            let (dx, dz) = d.step();
            if covered(x + dx, z + dz) || plan.shared == Some(d) {
                continue;
            }
            let pos_along = if d.axis() == "z" { x } else { z };
            // A claimed stretch (a woodshed's, a chimney's): no window, and the spacing of
            // the next one counts from here, so windows don't crowd its edge.
            let (wy0, wy1) = (y0 + 1, y0 + 2);
            if claims
                .iter()
                .any(|c| c.y0 <= wy1 && c.y1 >= wy0 && c.cells.contains(&(x, z)))
            {
                last.insert(d, pos_along);
                continue;
            }
            let gap = last.get(&d).map_or(9, |&p| (pos_along - p).abs());
            let mut r = spot_rng(&key, (x, y0, z), "win");
            let want = match plan.window_look {
                WindowLook::Plain => gap >= 2 && r.chance(if gap >= 4 { 0.7 } else { 0.35 }),
                WindowLook::Arched => gap >= 3 && r.chance(if gap >= 4 { 0.95 } else { 0.6 }),
                WindowLook::Slit => gap >= 4 && r.chance(0.5),
            };
            if !want {
                continue;
            }
            last.insert(d, pos_along);
            out.push(Window {
                x,
                z,
                floor: i,
                dir: d,
            });
        }
    }
    out
}

/// A mark of a body's shell, in the building's frame.
struct Mark {
    name: &'static str,
    /// The floor it belongs to (windows, doors, floor edges).
    floor: Option<usize>,
    origin: (i32, i32, i32),
    /// Out of the building: the attachment's front faces this way.
    dir: Dir,
    cx: MarkCx,
}

impl Mark {
    /// As an attachment's build sees it.
    fn shell_mark(&self, plan: &Plan) -> ShellMark {
        let side = match self.name {
            "ridge" => "top",
            "floor_edge" => "all",
            _ => match self.dir {
                Dir::North => "front",
                Dir::South => "back",
                Dir::West => "left",
                Dir::East => "right",
            },
        };
        // Along the mark (+x) is `dir.cw()`: towards the front (-z) is 1.
        let toward_front = -self.dir.cw().step().1;
        ShellMark {
            name: self.name.to_string(),
            floor: self.floor.map(|f| f as i32 - plan.cellars as i32),
            origin: self.origin,
            dir: self.dir,
            cx: self.cx,
            side,
            toward_front: if side == "top" || side == "all" {
                0
            } else {
                toward_front
            },
        }
    }
}

/// The windows' marks (once the windows are planned, after the attachments' claims).
fn window_marks(plan: &Plan) -> Vec<Mark> {
    let rows = if plan.window_look == WindowLook::Arched {
        (plan.story - 3).max(2)
    } else if plan.story >= 5 && plan.window_look == WindowLook::Plain {
        2
    } else {
        1
    };
    plan.windows
        .iter()
        .map(|w| {
            let (dx, dz) = w.dir.step();
            let y = plan.floor_y(w.floor);
            Mark {
                name: "window",
                floor: Some(w.floor),
                origin: (w.x + dx, y, w.z + dz),
                dir: w.dir,
                cx: MarkCx {
                    w: 1,
                    d: 1,
                    height: rows,
                    round: false,
                },
            }
        })
        .collect()
}

/// The shell's marks but its windows' ([`window_marks`]): each outside door, the wall runs,
/// the eaves, the ridge, a gable end, each floor's edge.
fn marks(plan: &Plan, covered: &dyn Fn(i32, i32) -> bool) -> Vec<Mark> {
    let mut out = Vec::new();
    let heights = shell::roof_heights(plan);
    let top = plan.wall_top();
    let above = |x: i32, z: i32, y: i32| -> i32 {
        heights
            .get(&(x, z))
            .copied()
            .filter(|&h| h > y)
            .map_or(99, |h| h - y)
    };
    for (i, fp) in plan.floors.iter().enumerate() {
        for d in fp.doors.iter().filter(|d| d.exterior) {
            let (dx, dz) = d.dir.step();
            let (ox, oz) = (d.x + dx, d.z + dz);
            let y = plan.floor_y(i);
            out.push(Mark {
                name: "door",
                floor: Some(i),
                origin: (ox, y, oz),
                dir: d.dir,
                cx: MarkCx {
                    w: 1,
                    d: 1,
                    height: above(ox, oz, y),
                    round: false,
                },
            });
        }
    }
    let b = plan.body;
    let mut side_wall = None;
    if plan.shape == Shape::Rect {
        let mut free_sides = Vec::new();
        for d in Dir::ALL {
            let (dx, dz) = d.step();
            let cells: Vec<(i32, i32)> = b
                .cells()
                .filter(|&(x, z)| !plan.in_body(x + dx, z + dz))
                .collect();
            if plan.shared == Some(d) || cells.iter().any(|&(x, z)| covered(x + dx, z + dz)) {
                continue;
            }
            // From the end on the attachment's left (its -x), seen from outside.
            let (ox, oz) = match d {
                Dir::North => (b.x0, b.z0 - 1),
                Dir::East => (b.x1 + 1, b.z0),
                Dir::South => (b.x1, b.z1 + 1),
                Dir::West => (b.x0 - 1, b.z1),
            };
            let len = if d.axis() == "z" { b.w() } else { b.d() };
            let name = match d {
                Dir::North => "front_wall",
                Dir::South => "back_wall",
                Dir::West => "left_wall",
                Dir::East => "right_wall",
            };
            let cx = MarkCx {
                w: len,
                d: 1,
                height: top + 1,
                round: false,
            };
            out.push(Mark {
                name,
                floor: None,
                origin: (ox, 0, oz),
                dir: d,
                cx,
            });
            if matches!(d, Dir::East | Dir::West) {
                free_sides.push((ox, oz, d, cx));
            }
            // The eaves on the sides the roof comes down to.
            let eave = match plan.roof {
                RoofShape::Gable | RoofShape::Steep => (d.axis() == "z") == plan.ridge_x(),
                RoofShape::Hip | RoofShape::Cone | RoofShape::Spire => true,
                RoofShape::Shed => d == Dir::North,
                RoofShape::Flat | RoofShape::None => false,
            };
            if eave {
                out.push(Mark {
                    name: "eaves",
                    floor: None,
                    origin: (ox, plan.roof_base() - 1, oz),
                    dir: d,
                    cx: MarkCx {
                        w: len,
                        d: 1,
                        height: 1,
                        round: false,
                    },
                });
            }
            // A pitched roof's slope over this wall, for dormers: (0, 0, 1) is the roof's
            // block over the wall's left end; the slope rises `height` over `d` cells in to
            // the ridge.
            if eave && matches!(plan.roof, RoofShape::Gable | RoofShape::Steep) {
                let wall = (ox - dx, oz - dz);
                let h = |k: i32| heights.get(&(wall.0 - k * dx, wall.1 - k * dz)).copied();
                if let Some(h0) = h(0) {
                    let mut run = 0;
                    while run < 64 && h(run + 1).is_some_and(|n| n > h(run).unwrap_or(n)) {
                        run += 1;
                    }
                    if run > 0 {
                        out.push(Mark {
                            name: "slope",
                            floor: None,
                            origin: (ox, h0, oz),
                            dir: d,
                            cx: MarkCx {
                                w: len,
                                d: run,
                                height: h(run).unwrap_or(h0) - h0,
                                round: false,
                            },
                        });
                    }
                }
            }
            // Each upper floor's run of this wall (a jetty, a pentice), at the floor's level.
            for i in plan.cellars + 1..plan.floors.len() {
                out.push(Mark {
                    name: "upper_wall",
                    floor: Some(i),
                    origin: (ox, plan.floor_y(i), oz),
                    dir: d,
                    cx: MarkCx {
                        w: len,
                        d: 1,
                        height: plan.story,
                        round: false,
                    },
                });
            }
        }
        if !free_sides.is_empty() {
            let mut r = Rng::new(plan.key).fork("side_wall");
            let (ox, oz, d, cx) = free_sides[r.below(free_sides.len() as u64) as usize];
            side_wall = Some(d);
            out.push(Mark {
                name: "side_wall",
                floor: None,
                origin: (ox, 0, oz),
                dir: d,
                cx,
            });
        }
    }
    // The ridge: a cell along its top, away from the ends.
    let peak = b
        .cells()
        .filter(|&(x, z)| plan.is_inside(x, z))
        .filter_map(|c| heights.get(&c).map(|&h| (h, c)))
        .map(|(h, _)| h)
        .max();
    if let Some(peak) = peak {
        let mut cands: Vec<(i32, i32)> = b
            .cells()
            .filter(|&(x, z)| plan.is_inside(x, z) && heights.get(&(x, z)) == Some(&peak))
            .collect();
        if cands.len() > 4 {
            // Not at the very ends of a long ridge.
            let n = cands.len();
            cands = cands[n / 6..n - n / 6].to_vec();
        }
        let mut r = Rng::new(plan.key).fork("ridge");
        // A cone or a spire has no ridge, only a point: a stack there is a pole on its tip.
        // Its "ridge" is half way down the slope instead (towards the back, where a hearth
        // against the back wall would send its flue), the stack's foot just over the roof
        // round it, so it clears the slope on the uphill side.
        let pointed = plan.roof == RoofShape::Cone;
        let slope: Vec<(i32, i32)> = if pointed {
            let (cx2, cz2) = (b.x0 + b.x1, b.z0 + b.z1);
            let half = (b.w().min(b.d()) - 1) / 2;
            b.cells()
                .filter(|&(x, z)| {
                    let (vx, vz) = (2 * x - cx2, 2 * z - cz2);
                    let d2 = vx * vx + vz * vz;
                    plan.is_inside(x, z)
                        && vz > 0
                        && d2 >= half * half
                        && d2 <= (half + 2) * (half + 2)
                })
                .collect()
        } else {
            Vec::new()
        };
        let (x, z, y) = if slope.is_empty() {
            let (x, z) = cands[r.below(cands.len() as u64) as usize];
            (x, z, peak + 1)
        } else {
            let (x, z) = slope[r.below(slope.len() as u64) as usize];
            let over = (-1..=1)
                .flat_map(|dx| (-1..=1).map(move |dz| (x + dx, z + dz)))
                .filter_map(|c| heights.get(&c).copied())
                .max()
                .unwrap_or(peak);
            (x, z, over + 1)
        };
        out.push(Mark {
            name: "ridge",
            floor: None,
            origin: (x, y, z),
            dir: Dir::North,
            cx: MarkCx {
                w: 1,
                d: 1,
                height: y - top,
                round: false,
            },
        });
        // A gable end where a chimney stack fits, if any (a chimney falls back to the ridge).
        out.extend(gable_mark(plan, peak, side_wall, covered));
    }
    for i in plan.cellars..plan.floors.len() {
        out.push(Mark {
            name: "floor_edge",
            floor: Some(i),
            origin: (b.x0, plan.floor_y(i), b.z0),
            dir: Dir::North,
            cx: MarkCx {
                w: b.w(),
                d: b.d(),
                height: plan.story,
                round: plan.shape == Shape::Round,
            },
        });
    }
    out
}

/// The `gable` mark: outside one gable end of a gable or steep roof, a spot where a chimney
/// stack fits, from the ground up past the ridge: a wall cell away from the corners and off
/// the middle (the gable window), with no door on it or beside it (the windows are planned
/// later, around what a chimney claims), and nothing
/// covering the ground out to beyond the verge. The end the `side_wall` (a woodshed) didn't
/// take is preferred. `peak` is the ridge's height.
fn gable_mark(
    plan: &Plan,
    peak: i32,
    side_wall: Option<Dir>,
    covered: &dyn Fn(i32, i32) -> bool,
) -> Option<Mark> {
    if plan.shape != Shape::Rect || !matches!(plan.roof, RoofShape::Gable | RoofShape::Steep) {
        return None;
    }
    let b = plan.body;
    let ov = if plan.roof.overhangs() {
        plan.overhang.max(0)
    } else {
        0
    };
    // Out past the verge: the stack is that deep, so it rises clear of the roof's edge.
    let depth = (ov + 1).max(2);
    let ends = if plan.ridge_x() {
        [Dir::West, Dir::East]
    } else {
        [Dir::North, Dir::South]
    };
    let busy = |x: i32, z: i32| {
        plan.windows.iter().any(|w| (w.x, w.z) == (x, z))
            || plan
                .floors
                .iter()
                .chain(plan.attic.as_ref())
                .any(|f| f.doors.iter().any(|d| (d.x, d.z) == (x, z)))
    };
    let mut spots = Vec::new();
    for d in ends {
        if plan.shared == Some(d) {
            continue;
        }
        let (dx, dz) = d.step();
        let (ax, az) = d.cw().step();
        // The wall's cells, the middle of the run (the gable window's) left out.
        let cells: Vec<(i32, i32)> = match d {
            Dir::West => (b.z0 + 2..=b.z1 - 2).map(|z| (b.x0, z)).collect(),
            Dir::East => (b.z0 + 2..=b.z1 - 2).map(|z| (b.x1, z)).collect(),
            Dir::North => (b.x0 + 2..=b.x1 - 2).map(|x| (x, b.z0)).collect(),
            Dir::South => (b.x0 + 2..=b.x1 - 2).map(|x| (x, b.z1)).collect(),
        };
        let mid = if d.axis() == "x" {
            (b.z0 + b.z1) / 2
        } else {
            (b.x0 + b.x1) / 2
        };
        let along = |(x, z): (i32, i32)| if d.axis() == "x" { z } else { x };
        let mut cells: Vec<(i32, i32)> = cells.into_iter().filter(|&c| along(c) != mid).collect();
        cells.sort_by_key(|&c| ((along(c) - mid).abs(), along(c)));
        let fits = |(x, z): (i32, i32)| {
            !(-1..=1).any(|k| busy(x + k * ax, z + k * az))
                && (1..=depth).all(|k| {
                    let (cx, cz) = (x + k * dx, z + k * dz);
                    !covered(cx, cz) && !plan.in_body(cx, cz)
                })
        };
        if let Some(c) = cells.into_iter().find(|&c| fits(c)) {
            spots.push((c, d));
        }
    }
    if spots.len() > 1 && side_wall.is_some() {
        spots.retain(|&(_, d)| Some(d) != side_wall);
    }
    if spots.is_empty() {
        return None;
    }
    let mut r = Rng::new(plan.key).fork("gable");
    let ((x, z), d) = spots[r.below(spots.len() as u64) as usize];
    let (dx, dz) = d.step();
    Some(Mark {
        name: "gable",
        floor: None,
        origin: (x + dx, 0, z + dz),
        dir: d,
        cx: MarkCx {
            w: 1,
            d: depth,
            // Two blocks over the ridge.
            height: peak + 2,
            round: false,
        },
    })
}

/// Runs every attachment of a body against its shell (`marks`). A `dry` run only collects
/// what they claim (the windows aren't planned yet; nothing is kept); otherwise what they
/// build goes into the plan.
fn attach(m: &mut Measurer<'_>, b: &mut Laid<'_, '_>, marks: &[Mark], dry: bool) -> Vec<Claim> {
    // A floor's own attachments (a gallery, a balcony) first: where two want the same cell
    // the first wins, so a balcony over the front door stands in for its door hood.
    let mut all: Vec<(&AttachSrc<'_>, Option<usize>)> = Vec::new();
    for (i, f) in b.src.floors.iter().enumerate() {
        for a in &f.attach {
            all.push((a, Some(i)));
        }
    }
    for a in b.src.attach.iter().chain(&b.src.roof.attach) {
        all.push((a, None));
    }
    let mut claims = Vec::new();
    for (a, floor) in all {
        // In a floor, only that floor's marks (and the body's own).
        let shell = Rc::new(ShellCx {
            marks: marks
                .iter()
                .filter(|mk| floor.is_none() || mk.floor.is_none() || mk.floor == floor)
                .map(|mk| mk.shell_mark(&b.plan))
                .collect(),
            key: b.plan.key,
        });
        let mut looks = None;
        let mut bx = match &a.inst.kind {
            // A block at one of the marks of its name (picked per building).
            Kind::Vanilla { id, .. } => {
                let mut bx = BuildBox::default();
                let here: Vec<&ShellMark> = shell
                    .marks
                    .iter()
                    .filter(|mk| Some(&mk.name) == a.at.as_ref())
                    .collect();
                if !here.is_empty() && !dry {
                    let mut r = Rng::new(b.plan.key)
                        .fork_path(a.inst.path.segments())
                        .fork("at");
                    let mk = here[r.below(here.len() as u64) as usize];
                    let block = match BlockState::parse(id) {
                        Ok(s) => {
                            let s = crate::version::block_states::rotate(&s, mk.turn()).to_string();
                            s.strip_prefix("minecraft:")
                                .map(str::to_string)
                                .unwrap_or(s)
                        }
                        Err(_) => id.clone(),
                    };
                    bx.blocks.insert(
                        mk.at((0, 0, 0)),
                        crate::expand::interp::BoxBlock {
                            block,
                            span: a.inst.span,
                        },
                    );
                }
                bx
            }
            _ => match m.attach.as_mut() {
                Some(build) => {
                    let job = build.run(a.inst, &shell, dry);
                    // Without windows a dry run may warn about what it misses; its errors
                    // stand (claims that differ between states are found there).
                    for d in job.diags {
                        if !dry || d.is_error() {
                            m.warn_once(d);
                        }
                    }
                    let mut bx = job.bx;
                    bx.claims = job.claims;
                    looks = job.variants;
                    bx
                }
                None => BuildBox::default(),
            },
        };
        if dry {
            claims.extend(bx.claims);
            continue;
        }
        bx.claims.clear();
        // Its looks, if they differ (a property it doesn't use, like an area's `gloom`,
        // gives the same box in every state).
        let looks = looks
            .map(|mut v: crate::build::Variants| {
                for l in &mut v.boxes {
                    l.claims.clear();
                }
                v
            })
            .filter(|v| v.boxes.iter().any(|l| *l != bx));
        b.plan.attached.push(Attached {
            path: a.inst.path.clone(),
            bx,
            shell,
            looks,
        });
    }
    claims
}

/// Anchors every room's furniture, on every level (the attic last): the rooms' items by
/// level, and how many things didn't fit.
fn furnish<'t>(m: &mut Measurer<'_>, b: &Laid<'_, 't>) -> (Vec<(usize, Kid<'t>)>, usize) {
    let plan = &b.plan;
    let mut missing = 0;
    let mut out: Vec<(usize, Kid<'t>)> = Vec::new();
    let n = plan.floors.len();
    let mut levels: Vec<(usize, &FloorPlan, &[RoomSrc<'t>])> = plan
        .floors
        .iter()
        .zip(&b.src.floors)
        .enumerate()
        .map(|(i, (fp, f))| (i, fp, f.rooms.as_slice()))
        .collect();
    if let Some(a) = &plan.attic {
        levels.push((n, a, b.src.roof.rooms.as_slice()));
    }
    for (i, fp, rooms) in levels {
        for (rs, rect) in rooms.iter().zip(&fp.rooms) {
            let mut space = Space::new(rect.w(), rect.d());
            for (x, z) in rect.cells() {
                let (lx, lz) = (x - rect.x0, z - rect.z0);
                if !plan.is_inside(x, z)
                    || (b.reserved[i].contains(&(x, z)) && !b.keeps[i].contains(&(x, z)))
                {
                    space.blocked.push((lx, lz));
                }
                if b.keeps[i].contains(&(x, z)) {
                    space.keep.push((lx, lz));
                }
            }
            for d in &fp.doors {
                let (dx, dz) = d.dir.step();
                for sgn in [1, -1] {
                    let (ix, iz) = (d.x + sgn * dx, d.z + sgn * dz);
                    if rect.contains(ix, iz) {
                        space
                            .doors
                            .push(((d.x - rect.x0, d.z - rect.z0), (ix - rect.x0, iz - rect.z0)));
                    }
                }
            }
            let Some(room) = rs.room else {
                continue;
            };
            let items = rs.items.clone();
            let (kids, miss) = m.two_pass(room, items, |m, items| {
                room::arrange(m, room, &space, items, "room")
            });
            missing += miss;
            let mut item = Item::container(room, Thing::Container, kids);
            let h = if i == n { 3 } else { plan.story - 1 };
            item.size = Size3 {
                w: rect.w(),
                h,
                d: rect.d(),
            };
            item.y0 = 0;
            let item = wrap(&rs.chain, item);
            out.push((
                i,
                Kid {
                    dx: rect.x0,
                    dy: 0,
                    dz: rect.z0,
                    item,
                },
            ));
        }
    }
    (out, missing)
}

/// A body's levels as items: each `<floor>` (and the `<roof>`, holding the attic's rooms)
/// a container the size of the footprint, its rooms inside. `kids` come from [`furnish`]
/// (by level), in the frame before the shift `(sx, sz)`.
fn level_items<'t>(
    building: &'t Instance,
    b: &Laid<'_, 't>,
    kids: Vec<(usize, Kid<'t>)>,
    size: (i32, i32),
    (sx, sz): (i32, i32),
) -> Vec<Kid<'t>> {
    let plan = &b.plan;
    let n = plan.floors.len();
    let mut by_level: BTreeMap<usize, Vec<Kid<'t>>> = BTreeMap::new();
    for (lvl, k) in kids {
        by_level.entry(lvl).or_default().push(Kid {
            dx: k.dx + sx,
            dy: 0,
            dz: k.dz + sz,
            item: k.item,
        });
    }
    let mut out = Vec::new();
    for lvl in 0..=n {
        let (inst, chain) = if lvl < n {
            let f = &b.src.floors[lvl];
            (f.floor, &f.chain)
        } else {
            (b.src.roof.inst, &b.src.roof.chain)
        };
        let Some(inst) = inst else { continue };
        let rooms = by_level.remove(&lvl).unwrap_or_default();
        let mut item = Item::container(inst, Thing::Container, rooms);
        item.size = Size3 {
            w: size.0,
            h: plan.story,
            d: size.1,
        };
        item.y0 = 0;
        let mut item = wrap(chain, item);
        item.at_owner = Some(building.path.child("shell"));
        out.push(Kid {
            dx: 0,
            dy: plan.level_y(lvl),
            dz: 0,
            item,
        });
    }
    out
}

/// Wraps `item` in the component instances around it (innermost last in `chain`).
fn wrap<'t>(chain: &[&'t Instance], item: Item<'t>) -> Item<'t> {
    chain.iter().rev().fold(item, |inner, &c| {
        let size = inner.size;
        let y0 = inner.y0;
        let mut w = Item::container(
            c,
            Thing::Container,
            vec![Kid {
                dx: 0,
                dy: 0,
                dz: 0,
                item: inner,
            }],
        );
        w.size = size;
        w.y0 = y0;
        w
    })
}

/// The building item: its shell first, then its floors.
fn assemble<'t>(inst: &'t Instance, plan: Plan, floors: Vec<Kid<'t>>) -> Item<'t> {
    let mut h = 1;
    for p in plan.bodies() {
        let roof_h = shell::roof_heights(p)
            .values()
            .copied()
            .max()
            .unwrap_or(p.wall_top());
        h = h.max(roof_h + 2);
        for bx in p.attached.iter().flat_map(Attached::boxes) {
            for (_, y, _) in bx.blocks.keys() {
                h = h.max(y + 2);
            }
        }
    }
    let (w, d) = plan.size;
    let shell = Item {
        inst,
        path: inst.path.child("shell"),
        thing: Thing::Shell(Rc::new(plan)),
        size: Size3 { w, h, d },
        y0: -1,
        kids: Vec::new(),
        road_z: None,
        road: Vec::new(),
        reach: Vec::new(),
        stand_in: false,
        turn: Turn::NONE,
        loose: false,
        at_owner: None,
        defaults: Vec::new(),
        cases: Vec::new(),
    };
    let mut kids = vec![Kid {
        dx: 0,
        dy: 0,
        dz: 0,
        item: shell,
    }];
    kids.extend(floors);
    let mut item = Item::container(inst, Thing::Container, kids);
    item.size = Size3 { w, h: h + 1, d };
    item.y0 = -1;
    item
}

/// A building that couldn't be laid out: just its shell (so the error has something to show).
fn shell_only<'t>(inst: &'t Instance, mut plan: Plan) -> Item<'t> {
    let b = plan.body.grow(plan.overhang.max(1) + APRON);
    plan.shift(-b.x0, -b.z0);
    plan.size = (b.w(), b.d());
    assemble(inst, plan, Vec::new())
}

/// The room (index) of a floor cell, if it is a room's floor (not a wall).
fn room_in(plan: &Plan, fp: &FloorPlan, x: i32, z: i32) -> Option<usize> {
    if !plan.is_inside(x, z) {
        return None;
    }
    fp.rooms.iter().position(|r| r.contains(x, z))
}

/// A cell of the outer wall on `side` of the room, for an outside door: near the room's
/// middle, with the room's floor just inside it, not leading into another body.
#[allow(clippy::too_many_arguments)]
fn outer_door_cell(
    plan: &Plan,
    fp: &FloorPlan,
    room: &Rect,
    side: Dir,
    covered: &dyn Fn(i32, i32) -> bool,
    taken: &BTreeSet<(i32, i32)>,
    r: &mut Rng,
) -> Option<(i32, i32)> {
    let (dx, dz) = side.step();
    let mut cands: Vec<(i64, (i32, i32))> = Vec::new();
    for (x, z) in room.cells() {
        // (Not onto a wall spiral's steps.)
        if !plan.is_inside(x, z) || taken.contains(&(x, z)) {
            continue;
        }
        let (wx, wz) = (x + dx, z + dz);
        if !plan.is_outer_wall(wx, wz) || covered(wx + dx, wz + dz) {
            continue;
        }
        if fp.doors.iter().any(|d| (d.x, d.z) == (wx, wz)) {
            continue;
        }
        // Not at a corner of the outline: both neighbours along the wall are wall too.
        let (ax, az) = side.cw().step();
        if !plan.is_outer_wall(wx + ax, wz + az) || !plan.is_outer_wall(wx - ax, wz - az) {
            continue;
        }
        let (mx2, mz2) = (room.x0 + room.x1, room.z0 + room.z1);
        let off = if dx == 0 {
            (2 * x - mx2).abs()
        } else {
            (2 * z - mz2).abs()
        };
        cands.push((i64::from(off) * 1000 + r.below(1500) as i64, (wx, wz)));
    }
    cands.sort();
    cands.first().map(|&(_, c)| c)
}

/// An interior wall made by one cut: its cells and the direction across it.
struct Cut {
    cells: Vec<(i32, i32)>,
    across: Dir,
}

/// What a room asks of a floor's split.
#[derive(Clone, Copy, Debug)]
struct Req {
    /// Its share of the floor.
    weight: i32,
    /// -1: towards the front (the street), 1: towards the back, 0: either.
    pref: i32,
    /// The narrowest it should be either way, for its furniture ([`room_side`]).
    side: i32,
}

/// The narrowest a room should be (either way) for its furniture: its bulkiest piece's
/// short side and a block to pass it, at least [`MIN_ROOM`]. A cut keeps to it where the
/// floor allows (a weight split, and its jitter, would otherwise leave a bedroom 2 blocks
/// wide beside a 5-wide one).
fn room_side(items: &[Item<'_>]) -> i32 {
    items
        .iter()
        .map(|i| i.size.w.min(i.size.d) + 1)
        .max()
        .unwrap_or(0)
        .max(MIN_ROOM)
}

/// Splits `r` among rooms by their [`Req`]s: cuts across the longer side, sizes by weight
/// (with a block of jitter, kept to each side's rooms' `side` where there is room for it),
/// rooms that want the street towards the front. `None` if a room would be smaller than
/// [`MIN_ROOM`].
fn split(
    r: Rect,
    reqs: &[Req],
    avoid: &BTreeSet<(i32, i32)>,
    shift: &mut i32,
    rng: &mut Rng,
) -> Option<(Vec<Rect>, Vec<Cut>)> {
    let mut rects = vec![None; reqs.len()];
    let mut cuts = Vec::new();
    let idx: Vec<usize> = (0..reqs.len()).collect();
    let mut cx = SplitCx {
        reqs,
        avoid,
        shift,
        rng,
        rects: &mut rects,
        cuts: &mut cuts,
    };
    split_rec(r, &idx, &mut cx, 0)?;
    Some((
        rects
            .into_iter()
            .map(|r| r.expect("every room placed"))
            .collect(),
        cuts,
    ))
}

/// What [`split_rec`] carries down: the rooms' requests, the cells no cut may cross, and
/// what it has cut so far.
struct SplitCx<'a, 'r> {
    reqs: &'a [Req],
    avoid: &'a BTreeSet<(i32, i32)>,
    /// How far, all told, cuts were moved off `avoid`.
    shift: &'a mut i32,
    rng: &'a mut Rng,
    rects: &'r mut [Option<Rect>],
    cuts: &'r mut Vec<Cut>,
}

fn split_rec(r: Rect, idx: &[usize], cx: &mut SplitCx<'_, '_>, depth: usize) -> Option<()> {
    if r.w() < MIN_ROOM || r.d() < MIN_ROOM || depth > 16 {
        return None;
    }
    if idx.len() == 1 {
        cx.rects[idx[0]] = Some(r);
        return Some(());
    }
    let reqs = cx.reqs;
    // Cut across the longer side; a cut across z separates front from back.
    let cut_x = r.w() >= r.d();
    let mut order = idx.to_vec();
    if !cut_x {
        order.sort_by_key(|&i| reqs[i].pref);
    }
    let total: i32 = order.iter().map(|&i| reqs[i].weight).sum();
    let mut best = (i32::MAX, 1);
    let mut acc = 0;
    for k in 1..order.len() {
        acc += reqs[order[k - 1]].weight;
        let diff = (2 * acc - total).abs();
        if diff < best.0 {
            best = (diff, k);
        }
    }
    let k = best.1;
    let left: i32 = order[..k].iter().map(|&i| reqs[i].weight).sum();
    let len = if cut_x { r.w() } else { r.d() };
    let avail = len - 1;
    let lo = MIN_ROOM;
    let hi = avail - MIN_ROOM;
    if hi < lo {
        // Too narrow to cut this way: try the other way.
        let alt = if cut_x { r.d() } else { r.w() };
        if alt - 1 - MIN_ROOM < MIN_ROOM {
            return None;
        }
        return split_rec_axis(r, &order, k, left, total, !cut_x, cx, depth);
    }
    // Across the longer side; where no cut that way misses `avoid`, the other way.
    let (cuts, shift) = (cx.cuts.len(), *cx.shift);
    if split_rec_axis(r, &order, k, left, total, cut_x, cx, depth).is_some() {
        return Some(());
    }
    if cx.avoid.is_empty() {
        return None;
    }
    cx.cuts.truncate(cuts);
    *cx.shift = shift;
    let alt = if cut_x { r.d() } else { r.w() };
    if alt - 1 - MIN_ROOM < MIN_ROOM {
        return None;
    }
    split_rec_axis(r, &order, k, left, total, !cut_x, cx, depth)
}

#[allow(clippy::too_many_arguments)]
fn split_rec_axis(
    r: Rect,
    order: &[usize],
    k: usize,
    left: i32,
    total: i32,
    cut_x: bool,
    cx: &mut SplitCx<'_, '_>,
    depth: usize,
) -> Option<()> {
    let len = if cut_x { r.w() } else { r.d() };
    let avail = len - 1;
    let (lo, hi) = (MIN_ROOM, avail - MIN_ROOM);
    if hi < lo {
        return None;
    }
    // Where the floor allows, neither side narrower than its rooms' furniture needs.
    let side = |rooms: &[usize]| rooms.iter().map(|&i| cx.reqs[i].side).max().unwrap_or(0);
    let soft = (lo.max(side(&order[..k])), hi.min(avail - side(&order[k..])));
    let (slo, shi) = if soft.0 <= soft.1 { soft } else { (lo, hi) };
    let mut a = ((f64::from(avail) * f64::from(left)) / f64::from(total.max(1))).round() as i32;
    a += cx.rng.range_i32(-1, 1);
    let a = a.clamp(slo, shi);
    // Off `avoid`: the nearest cut that misses it, if the rectangle reaches it at all.
    let crosses = |a: i32| {
        if cut_x {
            (r.z0..=r.z1).any(|z| cx.avoid.contains(&(r.x0 + a, z)))
        } else {
            (r.x0..=r.x1).any(|x| cx.avoid.contains(&(x, r.z0 + a)))
        }
    };
    let want = a;
    // (Within the furniture's bounds if a cut there misses it, else anywhere it may go.)
    let near = |lo: i32, hi: i32| {
        (0..=len)
            .flat_map(|o| [a - o, a + o])
            .find(|&c| (lo..=hi).contains(&c) && !crosses(c))
    };
    let a = near(slo, shi).or_else(|| near(lo, hi))?;
    *cx.shift += (a - want).abs();
    let (ra, rb, cut) = if cut_x {
        let x = r.x0 + a;
        (
            Rect::new(r.x0, r.z0, x - 1, r.z1),
            Rect::new(x + 1, r.z0, r.x1, r.z1),
            Cut {
                cells: (r.z0..=r.z1).map(|z| (x, z)).collect(),
                across: Dir::East,
            },
        )
    } else {
        let z = r.z0 + a;
        (
            Rect::new(r.x0, r.z0, r.x1, z - 1),
            Rect::new(r.x0, z + 1, r.x1, r.z1),
            Cut {
                cells: (r.x0..=r.x1).map(|x| (x, z)).collect(),
                across: Dir::South,
            },
        )
    };
    cx.cuts.push(cut);
    split_rec(ra, &order[..k], cx, depth + 1)?;
    split_rec(rb, &order[k..], cx, depth + 1)
}

/// The cells of a room along its walls, in order around it (a loop, each next to the one
/// before), for stairs that follow the walls.
fn wall_ring(plan: &Plan, room: &Rect) -> Vec<(i32, i32)> {
    let cells: BTreeSet<(i32, i32)> = room
        .cells()
        .filter(|&(x, z)| plan.is_inside(x, z))
        .collect();
    let inside = |x: i32, z: i32| cells.contains(&(x, z));
    let mut edge: Vec<(i32, i32)> = cells
        .iter()
        .copied()
        .filter(|&(x, z)| {
            Dir::ALL.iter().any(|d| {
                let (dx, dz) = d.step();
                !inside(x + dx, z + dz)
            })
        })
        .collect();
    let (cx2, cz2) = (room.x0 + room.x1, room.z0 + room.z1);
    edge.sort_by_key(|&(x, z)| {
        let a = crate::structure::pseudo_angle(i64::from(2 * x - cx2), i64::from(2 * z - cz2));
        (a, x, z)
    });
    // Join diagonal steps through a cell of the room.
    let mut out: Vec<(i32, i32)> = Vec::new();
    for i in 0..edge.len() {
        let a = edge[i];
        let b = edge[(i + 1) % edge.len()];
        out.push(a);
        if (a.0 - b.0).abs() == 1 && (a.1 - b.1).abs() == 1 {
            if inside(b.0, a.1) && !edge.contains(&(b.0, a.1)) {
                out.push((b.0, a.1));
            } else if inside(a.0, b.1) && !edge.contains(&(a.0, b.1)) {
                out.push((a.0, b.1));
            }
        }
    }
    out
}

/// The way up from level `i` (the top floor's leads into the attic): a flight along a
/// room's walls, straight in and out with landings where it turns (or a ladder), on cells
/// free on both levels.
fn stairs(
    plan: &Plan,
    i: usize,
    kind: &str,
    reserved: &[BTreeSet<(i32, i32)>],
    keeps: &[BTreeSet<(i32, i32)>],
    needs: (&[i32], &[i32]),
    r: &mut Rng,
) -> Option<Stair> {
    let s = plan.story as usize;
    let lower = plan.level(i)?;
    let upper = plan.level(i + 1)?;
    let free_low = |c: (i32, i32)| !reserved[i].contains(&c);
    let free_up = |c: (i32, i32)| !reserved[i + 1].contains(&c);
    let ladder_only = kind == "ladder";
    // A round room's walls turn all the time: more landings there.
    let max_landings = match plan.shape {
        Shape::Round => 2 * MAX_LANDINGS,
        Shape::Rect => MAX_LANDINGS,
    };
    let mut best: Option<(i64, Stair)> = None;
    if !ladder_only {
        for (ri, room) in lower.rooms.iter().enumerate() {
            let ring = wall_ring(plan, room);
            let n = ring.len();
            if n < s + 2 {
                continue;
            }
            for start in 0..n {
                for dir in [1i64, -1] {
                    let at = |k: usize| {
                        ring[((start as i64 + dir * k as i64).rem_euclid(n as i64)) as usize]
                    };
                    // Walk round until `s` steps: cells where the path turns are landings.
                    let mut path: Vec<(i32, i32)> = vec![at(0), at(1)];
                    let mut rises = 0;
                    let mut k = 1;
                    let mut ok = true;
                    while rises < s {
                        // At most a few landings: a flight that winds on and on would fill the
                        // room (a ladder does instead).
                        if k + 1 >= n || k > s + max_landings {
                            ok = false;
                            break;
                        }
                        let (a, b, c) = (at(k - 1), at(k), at(k + 1));
                        if (b.0 - a.0).abs() + (b.1 - a.1).abs() != 1
                            || (c.0 - b.0).abs() + (c.1 - b.1).abs() != 1
                        {
                            ok = false;
                            break;
                        }
                        let turn = (b.0 - a.0, b.1 - a.1) != (c.0 - b.0, c.1 - b.1);
                        if !turn {
                            rises += 1;
                        } else if k == 1 {
                            // Straight onto the first step (and so off the last: a step
                            // goes on the way it came).
                            ok = false;
                            break;
                        }
                        path.push(c);
                        k += 1;
                    }
                    if !ok {
                        continue;
                    }
                    let distinct: BTreeSet<_> = path.iter().collect();
                    if distinct.len() != path.len() {
                        continue;
                    }
                    let m = path.len();
                    let (approach, steps, landing) = (path[0], &path[1..m - 1], path[m - 1]);
                    let st = Stair {
                        from: i,
                        kind: StairKind::Flight,
                        approach,
                        steps: steps.to_vec(),
                        landing,
                        wall: Dir::North,
                        newel: None,
                        rail: Vec::new(),
                        posts: Vec::new(),
                    };
                    let holes: BTreeSet<(i32, i32)> = st.holes(plan.story).into_iter().collect();
                    let last = steps[steps.len() - 1];
                    let low_ok = path[..m - 1]
                        .iter()
                        .all(|&c| room_in(plan, lower, c.0, c.1) == Some(ri) && free_low(c))
                        && steps.iter().all(|c| !keeps[i].contains(c));
                    let up_room = room_in(plan, upper, landing.0, landing.1);
                    let up_ok = up_room.is_some()
                        && holes
                            .iter()
                            .chain([&last, &landing])
                            .all(|&c| room_in(plan, upper, c.0, c.1) == up_room && free_up(c))
                        && holes
                            .iter()
                            .chain([&last])
                            .all(|c| !keeps[i + 1].contains(c));
                    if !low_ok || !up_ok {
                        continue;
                    }
                    // Prefer flights against the outer walls, towards the back, few turns.
                    let outer = steps
                        .iter()
                        .filter(|&&(x, z)| {
                            Dir::ALL.iter().any(|d| {
                                let (dx, dz) = d.step();
                                plan.is_outer_wall(x + dx, z + dz)
                            })
                        })
                        .count() as i64;
                    let back: i64 = steps.iter().map(|c| i64::from(c.1)).sum();
                    let turns = (steps.len() - s) as i64;
                    // And in rooms with little furniture to fit (a landing, a hall).
                    let crowd = (needs.0.get(ri).copied().unwrap_or(0)
                        + up_room.and_then(|u| needs.1.get(u).copied()).unwrap_or(0))
                        as i64
                        * 6;
                    let score = -outer * 100 - back * 3 + turns * 60 + crowd + r.below(40) as i64;
                    if best.as_ref().is_none_or(|(b, _)| score < *b) {
                        best = Some((score, st));
                    }
                }
            }
        }
    }
    if best.is_none() {
        // A ladder on an outer wall.
        for (ri, room) in lower.rooms.iter().enumerate() {
            for c in room.cells() {
                if room_in(plan, lower, c.0, c.1) != Some(ri) || !free_low(c) || !free_up(c) {
                    continue;
                }
                let Some(up) = room_in(plan, upper, c.0, c.1) else {
                    continue;
                };
                for wall in Dir::ALL {
                    let (dx, dz) = wall.step();
                    if !plan.is_outer_wall(c.0 + dx, c.1 + dz) {
                        continue;
                    }
                    let a = (c.0 - dx, c.1 - dz);
                    if room_in(plan, lower, a.0, a.1) != Some(ri)
                        || room_in(plan, upper, a.0, a.1) != Some(up)
                        || !free_low(a)
                        || !free_up(a)
                        || keeps[i].contains(&c)
                        || keeps[i + 1].contains(&c)
                    {
                        continue;
                    }
                    let crowd = (needs.0.get(ri).copied().unwrap_or(0)
                        + needs.1.get(up).copied().unwrap_or(0))
                        as i64
                        * 6;
                    let score = -i64::from(c.1) * 3 + crowd + r.below(40) as i64;
                    if best.as_ref().is_none_or(|(b, _)| score < *b) {
                        best = Some((
                            score,
                            Stair {
                                from: i,
                                kind: StairKind::Ladder,
                                approach: a,
                                steps: vec![c],
                                landing: a,
                                wall,
                                newel: None,
                                rail: Vec::new(),
                                posts: Vec::new(),
                            },
                        ));
                    }
                }
            }
        }
    }
    best.map(|(_, s)| s)
}

/// A spiral up from level `i` round the newel ([`Plan::newel`]), every cell of the ring
/// round it in a room on both levels: going on from `prev`'s landing (the spiral up to
/// level `i`) the same way round, or else from a free corner of the ring.
fn spiral_stairs(
    plan: &Plan,
    newel: Rect,
    i: usize,
    prev: Option<&Stair>,
    reserved: &[BTreeSet<(i32, i32)>],
    keeps: &[BTreeSet<(i32, i32)>],
    r: &mut Rng,
) -> Option<Stair> {
    let lower = plan.level(i)?;
    let upper = plan.level(i + 1)?;
    let around = newel.grow(1);
    let ring = newel_ring(newel);
    // The newel and its ring in one room on each level.
    in_one_room(plan, lower, around)?;
    in_one_room(plan, upper, around)?;
    let n = ring.len() as i64;
    let pos = |c: (i32, i32)| ring.iter().position(|&q| q == c).map(|p| p as i64);
    // Walks round from `start` (the approach) `dir`-wise until the steps climb a story, with
    // a landing straight ahead of the last.
    let proto = Stair {
        from: i,
        kind: StairKind::Spiral,
        approach: ring[0],
        steps: Vec::new(),
        landing: ring[0],
        wall: Dir::North,
        newel: Some(newel),
        rail: Vec::new(),
        posts: Vec::new(),
    };
    let walk = |start: i64, dir: i64| wind(&ring, plan.story, &proto, start, dir);
    if let Some(p) = prev {
        // On from the landing below, the same way round.
        let land = pos(p.landing)?;
        let last = pos(*p.steps.last()?)?;
        let dir = if (last + 1).rem_euclid(n) == land {
            1
        } else {
            -1
        };
        return walk(land, dir);
    }
    let free = |lvl: usize, c: &(i32, i32)| !reserved[lvl].contains(c) && !keeps[lvl].contains(c);
    let mut options: Vec<Stair> = Vec::new();
    for start in 0..n {
        for dir in [1, -1] {
            let Some(st) = walk(start, dir) else { continue };
            let low_ok = std::iter::once(&st.approach)
                .chain(&st.steps)
                .all(|c| free(i, c));
            let up_ok = st
                .holes(plan.story)
                .iter()
                .chain([&st.landing])
                .all(|c| free(i + 1, c));
            if low_ok && up_ok {
                options.push(st);
            }
        }
    }
    if options.is_empty() {
        return None;
    }
    // Where the spiral starts decides where each floor's well opens: the start that leaves
    // the fewest open cells its railing can't close (the spirals above simulated from it),
    // then any.
    let mut scored: Vec<(usize, u64, Stair)> = options
        .into_iter()
        .map(|st| {
            let mut sim = plan.clone();
            sim.stairs.push(st.clone());
            let mut j = i + 1;
            while j < 64 && sim.level(j + 1).is_some() {
                let prev = sim.stairs.last().cloned();
                let Some(next) = spiral_stairs(
                    &sim,
                    newel,
                    j,
                    prev.as_ref(),
                    reserved,
                    keeps,
                    &mut Rng::new(0),
                ) else {
                    break;
                };
                sim.stairs.push(next);
                j += 1;
            }
            let open: usize = (plan.stairs.len()..sim.stairs.len())
                .map(|k| rails_of(&sim, k, keeps).1)
                .sum();
            (open, r.below(1 << 20), st)
        })
        .collect();
    scored.sort_by_key(|o| (o.0, o.1));
    Some(scored.swap_remove(0).2)
}

/// The ring of cells round a newel, clockwise from its north-west corner.
fn newel_ring(newel: Rect) -> Vec<(i32, i32)> {
    let a = newel.grow(1);
    let mut ring: Vec<(i32, i32)> = Vec::new();
    ring.extend((a.x0..a.x1).map(|x| (x, a.z0)));
    ring.extend((a.z0..a.z1).map(|z| (a.x1, z)));
    ring.extend((a.x0 + 1..=a.x1).rev().map(|x| (x, a.z1)));
    ring.extend((a.z0 + 1..=a.z1).rev().map(|z| (a.x0, z)));
    ring
}

/// The room of a level holding every cell of `r`, if one does.
fn in_one_room(plan: &Plan, fp: &FloorPlan, r: Rect) -> Option<usize> {
    let mut rooms = r.cells().map(|(x, z)| room_in(plan, fp, x, z));
    let first = rooms.next()?;
    first.filter(|_| rooms.all(|q| q == first))
}

/// The newel a round tower's spirals wind round, climbing from each of `levels`: the
/// middle ([`Plan::newel`]) if its ring is in one room on every one of them and the level
/// above; else the cell nearest the middle whose ring is (in one room, clear of door
/// insides and anything reserved), so a floor split across the middle still gets its
/// spiral, in one of its rooms; else the middle (and a floor its rooms split climbs by a
/// flight or a ladder).
fn pick_newel(
    plan: &Plan,
    levels: &[usize],
    reserved: &[BTreeSet<(i32, i32)>],
    keeps: &[BTreeSet<(i32, i32)>],
    rng: &Rng,
) -> Option<Rect> {
    let in_rooms = |nw: Rect| {
        levels.iter().all(|&i| {
            [i, i + 1].into_iter().all(|l| {
                plan.level(l)
                    .is_some_and(|fp| in_one_room(plan, fp, nw.grow(1)).is_some())
            })
        })
    };
    let mid = plan.newel();
    if in_rooms(mid) {
        return Some(mid);
    }
    let clear = |nw: Rect| {
        levels.iter().all(|&i| {
            [i, i + 1].into_iter().all(|l| {
                nw.grow(1)
                    .cells()
                    .all(|c| !keeps[l].contains(&c) && !reserved[l].contains(&c))
            })
        })
    };
    let (cx2, cz2) = (mid.x0 + mid.x1, mid.z0 + mid.z1);
    let mut r = rng.fork("near");
    let mut cands: Vec<(i64, Rect)> = plan
        .body
        .cells()
        .map(|(x, z)| {
            let (vx, vz) = (i64::from(2 * x - cx2), i64::from(2 * z - cz2));
            (
                (vx * vx + vz * vz) * 1000 + r.below(1000) as i64,
                Rect::new(x, z, x, z),
            )
        })
        .collect();
    cands.sort_by_key(|c| c.0);
    cands
        .into_iter()
        .map(|(_, nw)| nw)
        .find(|&nw| in_rooms(nw) && clear(nw))
        .or(Some(mid))
}

/// The railing round spiral `k`'s well on the floor above it. Wherever a cell someone can
/// stand on at that floor (its floor, or the next spiral's first step) is beside a cell of
/// the ring open two or more blocks down (the well over the steps below, where the next
/// spiral's steps don't cover it), a fence: in the open cell itself where the climber below
/// has headroom under it, else on the floor cell beside it (not the landing, a door's
/// inside, nor anything reserved, like the next flight). Fences on the floor that would cut
/// the floor's doors from the landing are left out.
fn rails(plan: &Plan, k: usize, keeps: &[BTreeSet<(i32, i32)>]) -> Vec<(i32, i32)> {
    rails_of(plan, k, keeps).0
}

/// [`rails`], and how many open cells of the well (beside a floor cell) it can't close.
fn rails_of(plan: &Plan, k: usize, keeps: &[BTreeSet<(i32, i32)>]) -> (Vec<(i32, i32)>, usize) {
    let st = &plan.stairs[k];
    let Some(newel) = st.newel else {
        return (Vec::new(), 0);
    };
    let lvl = st.from + 1;
    let Some(fp) = plan.level(lvl) else {
        return (Vec::new(), 0);
    };
    let story = plan.story;
    let ring = newel_ring(newel);
    let in_ring = |c: (i32, i32)| ring.contains(&c);
    let holes: BTreeSet<(i32, i32)> = st.holes(story).into_iter().collect();
    let rises = st.rises();
    let need = |r: &[(i32, Option<Dir>)], j: usize| {
        if r.get(j + 1).is_some_and(|q| q.1.is_some()) {
            3
        } else {
            2
        }
    };
    // The surface under a ring cell, from the floor's stand level (0: the floor, or the
    // last step standing in it).
    let surface = |c: (i32, i32)| -> i32 {
        if !holes.contains(&c) {
            return 0;
        }
        let mut s = if c == st.approach { -story } else { i32::MIN };
        for (j, &q) in st.steps.iter().enumerate() {
            if q == c && rises[j].0 < story {
                s = s.max(rises[j].0 - story);
            }
        }
        s
    };
    // A fence in the open cell itself: no climber's head below reaches the floor's level.
    let fence_in = |c: (i32, i32)| {
        holes.contains(&c)
            && c != st.approach
            && st
                .steps
                .iter()
                .enumerate()
                .filter(|&(_, &q)| q == c)
                .all(|(j, _)| rises[j].0 + need(&rises, j) <= story)
    };
    let up = plan
        .stairs
        .iter()
        .find(|s| s.from == lvl && s.kind == StairKind::Spiral && s.newel == st.newel);
    let up_rises = up.map(Stair::rises).unwrap_or_default();
    // The lowest block of the next spiral in a cell, from the floor's stand level.
    let up_low = |c: (i32, i32)| -> Option<i32> {
        let u = up?;
        u.steps
            .iter()
            .enumerate()
            .filter(|&(_, &q)| q == c)
            .map(|(j, _)| up_rises[j].0 - 1)
            .min()
    };
    // Open two or more blocks down, and nothing of the next spiral at head or foot height.
    let pit = |c: (i32, i32)| in_ring(c) && up_low(c).is_none_or(|y| y >= 2) && surface(c) <= -2;
    // Where someone stands at (or a step above) the floor's level: with no spiral going on
    // up, the newel's top is part of the floor.
    let stand = |c: (i32, i32)| {
        if newel.contains(c.0, c.1) {
            up.is_none()
        } else if in_ring(c) {
            up_low(c) == Some(0) || (up_low(c).is_none_or(|y| y >= 2) && surface(c) == 0)
        } else {
            room_in(plan, fp, c.0, c.1).is_some()
        }
    };
    // A fence may go on a floor cell: not the landing, a step, a door's inside, nor reserved
    // (the hole, the next flight's way).
    let may_fence = |c: (i32, i32)| {
        c != st.landing
            && up_low(c).is_none()
            && !keeps[lvl].contains(&c)
            && !(in_ring(c) && holes.contains(&c))
            && up.is_none_or(|u| u.approach != c)
            && plan
                .stairs
                .iter()
                .filter(|s| s.from == lvl)
                .all(|s| s.approach != c && !s.steps.contains(&c))
    };
    let mut inside: BTreeSet<(i32, i32)> = BTreeSet::new();
    let mut outside: BTreeSet<(i32, i32)> = BTreeSet::new();
    let mut open = 0;
    for &c in &ring {
        if !pit(c) {
            continue;
        }
        for d in Dir::ALL {
            let (dx, dz) = d.step();
            let n = (c.0 + dx, c.1 + dz);
            if !stand(n) || inside.contains(&n) || outside.contains(&n) {
                continue;
            }
            if fence_in(c) {
                inside.insert(c);
                break;
            }
            if may_fence(n) {
                outside.insert(n);
            } else {
                open += 1;
            }
        }
    }
    // Close the rail's corners outside the ring, where two fences meet diagonally.
    let pairs: Vec<((i32, i32), (i32, i32))> = outside
        .iter()
        .flat_map(|&a| outside.iter().map(move |&b| (a, b)))
        .filter(|&(a, b)| a < b && (a.0 - b.0).abs() == 1 && (a.1 - b.1).abs() == 1)
        .collect();
    for (a, b) in pairs {
        for q in [(a.0, b.1), (b.0, a.1)] {
            if !in_ring(q) && stand(q) && may_fence(q) {
                outside.insert(q);
            }
        }
    }
    // Fences on the floor must not cut the landing off from the floor's doors.
    if !outside.is_empty() {
        let doors: BTreeSet<(i32, i32)> = fp.doors.iter().map(|d| (d.x, d.z)).collect();
        let walk = |c: (i32, i32), fenced: bool| {
            if newel.contains(c.0, c.1) || inside.contains(&c) || (fenced && outside.contains(&c)) {
                return false;
            }
            if in_ring(c) {
                // Round the well: anything but the open well and the next spiral overhead.
                !pit(c) && up_low(c).is_none_or(|y| y == 0 || y >= 2) && surface(c) >= -1
            } else {
                room_in(plan, fp, c.0, c.1).is_some() || doors.contains(&c)
            }
        };
        let reach = |fenced: bool| {
            let mut seen: BTreeSet<(i32, i32)> = BTreeSet::from([st.landing]);
            let mut queue = vec![st.landing];
            while let Some(c) = queue.pop() {
                for d in Dir::ALL {
                    let (dx, dz) = d.step();
                    let n = (c.0 + dx, c.1 + dz);
                    if walk(n, fenced) && seen.insert(n) {
                        queue.push(n);
                    }
                }
            }
            seen
        };
        let (before, after) = (reach(false), reach(true));
        // The doors' insides the landing reached before (a corner fenced off is no loss).
        let cut = keeps[lvl]
            .iter()
            .any(|c| before.contains(c) && !in_ring(*c) && !after.contains(c));
        if cut {
            open += outside.len();
            outside.clear();
        }
    }
    (inside.into_iter().chain(outside).collect(), open)
}

/// Winds a flight round `ring` from cell `start` (the approach) `dir`-wise until its steps
/// climb `story` blocks: `proto` with those steps and the landing straight ahead of the last.
/// The first cell must be a step (straight on from the approach). The ring is a loop; the
/// flight may go round it more than once (a newel's ring is short).
fn wind(ring: &[(i32, i32)], story: i32, proto: &Stair, start: i64, dir: i64) -> Option<Stair> {
    let n = ring.len() as i64;
    if n == 0 {
        return None;
    }
    let at = |k: i64| ring[k.rem_euclid(n) as usize];
    let mut st = proto.clone();
    st.approach = at(start);
    st.steps.clear();
    st.landing = at(start);
    for k in 1..=4 * n {
        st.steps.push(at(start + dir * k));
        st.landing = at(start + dir * (k + 1));
        let rises = st.rises();
        let (h, d) = *rises.last()?;
        if h == story && d.is_some() {
            return rises[0].1.is_some().then_some(st);
        }
        if h > story {
            return None;
        }
    }
    None
}

/// The way an outside door asked for by a room's `door` faces (`None`: no outside door).
fn door_side(door: Option<&str>) -> Option<Dir> {
    match door? {
        "street" | "front" => Some(Dir::North),
        "yard" | "back" => Some(Dir::South),
        "side" | "left" => Some(Dir::West),
        "right" => Some(Dir::East),
        _ => None,
    }
}

/// The cells beside a ring cell on the room's side (inside the walls, not on the ring).
fn off_ring(plan: &Plan, ring: &[(i32, i32)], c: (i32, i32)) -> Vec<(i32, i32)> {
    Dir::ALL
        .iter()
        .map(|d| {
            let (dx, dz) = d.step();
            (c.0 + dx, c.1 + dz)
        })
        .filter(|&q| plan.is_inside(q.0, q.1) && !ring.contains(&q))
        .collect()
}

/// The ring cells walked from `from` to `to` going `dir`-wise (both included; at most a
/// quarter of the ring, else just the two).
fn ring_between(
    ring: &[(i32, i32)],
    from: (i32, i32),
    to: (i32, i32),
    dir: i64,
) -> Vec<(i32, i32)> {
    let n = ring.len() as i64;
    let Some(p) = ring.iter().position(|&q| q == from) else {
        return vec![from, to];
    };
    let mut out = vec![from];
    for k in 1..=n / 4 {
        let c = ring[(p as i64 + dir * k).rem_euclid(n) as usize];
        out.push(c);
        if c == to {
            return out;
        }
    }
    vec![from, to]
}

/// The direction a flight winds round `ring` (+1 or -1 in its order).
fn ring_dir(ring: &[(i32, i32)], st: &Stair) -> i64 {
    let n = ring.len() as i64;
    let pos = |c: (i32, i32)| ring.iter().position(|&q| q == c).map(|p| p as i64);
    match (st.steps.last().and_then(|&c| pos(c)), pos(st.landing)) {
        (Some(a), Some(b)) if (a + 1).rem_euclid(n) == b => 1,
        _ => -1,
    }
}

/// A wall spiral's `flights` flights, floor to floor: the first from ring cell `start`, each
/// next going on round from the landing below (or a cell or three past it, where the ring
/// turns just there and no step could start). `None` where the flights don't clear each
/// other ([`wall_clear`]).
fn wall_chain(
    plan: &Plan,
    ring: &[(i32, i32)],
    flights: usize,
    start: i64,
    dir: i64,
) -> Option<Vec<Stair>> {
    let pos = |c: (i32, i32)| ring.iter().position(|&q| q == c).map(|p| p as i64);
    let mut out: Vec<Stair> = Vec::new();
    let mut at = start;
    for f in 0..flights {
        let proto = Stair {
            from: f,
            kind: StairKind::Wall,
            approach: ring[0],
            steps: Vec::new(),
            landing: ring[0],
            wall: Dir::North,
            newel: None,
            rail: Vec::new(),
            posts: Vec::new(),
        };
        let skips = if f == 0 { 1 } else { 4 };
        let st = (0..skips).find_map(|k| wind(ring, plan.story, &proto, at + dir * k, dir))?;
        // Up the wall, never round over itself within one flight.
        let cells: BTreeSet<&(i32, i32)> = st.steps.iter().collect();
        if cells.len() != st.steps.len() || cells.contains(&st.approach) {
            return None;
        }
        at = pos(st.landing)?;
        out.push(st);
    }
    wall_clear(plan, &out).then_some(out)
}

/// Whether a wall spiral's flights clear each other: wherever one passes over another (a
/// lap higher) or under a floor, everyone standing on a step, a landing or the floor at
/// either end has two free blocks over them, three where the next cell steps up; and no
/// flight starts in the hole the one below came up through.
fn wall_clear(plan: &Plan, flights: &[Stair]) -> bool {
    let mut blocks: BTreeMap<(i32, i32), Vec<i32>> = BTreeMap::new();
    let mut stands: Vec<((i32, i32), i32, i32)> = Vec::new();
    let mut holes: Vec<BTreeSet<(i32, i32)>> = Vec::new();
    let mut cells: BTreeSet<(i32, i32)> = BTreeSet::new();
    for st in flights {
        let y0 = plan.level_y(st.from);
        let rises = st.rises();
        stands.push((st.approach, y0, 3));
        for (k, (&c, &(h, _))) in st.steps.iter().zip(&rises).enumerate() {
            blocks.entry(c).or_default().push(y0 + h - 1);
            let up_next = rises.get(k + 1).is_some_and(|r| r.1.is_some());
            stands.push((c, y0 + h, if up_next { 3 } else { 2 }));
        }
        stands.push((st.landing, plan.level_y(st.from + 1), 2));
        holes.push(st.holes(plan.story).into_iter().collect());
        cells.insert(st.approach);
        cells.insert(st.landing);
        cells.extend(st.steps.iter().copied());
    }
    // The floors' slabs over the stairs, but for each one's hole.
    for (l, hs) in holes.iter().enumerate() {
        let y = plan.level_y(l + 1) - 1;
        for c in cells.iter().filter(|c| !hs.contains(c)) {
            blocks.entry(*c).or_default().push(y);
        }
    }
    for f in 1..flights.len() {
        let st = &flights[f];
        if std::iter::once(&st.approach)
            .chain(&st.steps)
            .any(|c| holes[f - 1].contains(c))
        {
            return false;
        }
    }
    stands.iter().all(|&(c, y, need)| {
        blocks
            .get(&c)
            .is_none_or(|bs| bs.iter().all(|&b| b < y || b >= y + need))
    })
}

/// The cells of level `l` a wall spiral uses: the flight up from it (its approach, steps
/// and the room-side cells its railing stands on), and the top of the flight up to it (the
/// hole in the floor, the railing round it, the last step and the landing, and the cells
/// along the wall to where the next flight starts). They must all be in one room.
fn wall_zone(plan: &Plan, ring: &[(i32, i32)], chain: &[Stair], l: usize) -> BTreeSet<(i32, i32)> {
    let mut z = BTreeSet::new();
    if let Some(st) = chain.get(l) {
        z.insert(st.approach);
        for (&c, &(h, _)) in st.steps.iter().zip(&st.rises()) {
            z.insert(c);
            if h >= 2 {
                z.extend(off_ring(plan, ring, c));
            }
        }
    }
    if let Some(st) = l.checked_sub(1).and_then(|k| chain.get(k)) {
        for c in st.holes(plan.story) {
            z.insert(c);
            z.extend(off_ring(plan, ring, c));
        }
        z.extend(st.steps.last().copied());
        z.insert(st.landing);
        if let Some(next) = chain.get(l) {
            z.extend(ring_between(
                ring,
                st.landing,
                next.approach,
                ring_dir(ring, st),
            ));
        }
    }
    z
}

/// A spiral up the inside of the outer wall (a lighthouse's): its flights, floor to floor,
/// and every floor's rooms cut round them, so on each floor the flight coming up and the one
/// going on are in one room with the floor's other rooms off it. Of every start round the
/// wall and both ways round, the one whose flights clear each other, keep out of the middle
/// of the walls where the outside doors go, and move the floors' cuts least (in the rooms
/// with the least furniture), with seeded jitter. Sets the floors and `b.wall`; false when
/// no start works (the tower then climbs as before: round a newel, or by flights).
fn wall_spiral(b: &mut Laid<'_, '_>, inner: Rect, rng: &Rng) -> bool {
    let plan = &b.plan;
    let ring = wall_ring(plan, &inner);
    let n = ring.len();
    let floors = b.src.floors.len();
    if n < 8 || floors < 2 {
        return false;
    }
    // Where the outside doors will go (the middle of their wall): no stairs there.
    let ground = b.src.cellars;
    let (mx2, mz2) = (plan.body.x0 + plan.body.x1, plan.body.z0 + plan.body.z1);
    let doorway: Vec<BTreeSet<(i32, i32)>> = b
        .src
        .floors
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let opens_out = i > ground
                && f.attach
                    .iter()
                    .any(|a| matches!(a.at.as_deref(), Some("floor_edge" | "door")));
            let mut sides: Vec<Dir> = Vec::new();
            if i == ground || opens_out {
                sides.extend(
                    f.rooms
                        .iter()
                        .filter_map(|rm| door_side(rm.door.as_deref())),
                );
                if i == ground || sides.is_empty() {
                    sides.push(Dir::North);
                }
            }
            ring.iter()
                .copied()
                .filter(|&c| {
                    sides.iter().any(|d| {
                        let (dx, dz) = d.step();
                        let off = if dx == 0 {
                            (2 * c.0 - mx2).abs()
                        } else {
                            (2 * c.1 - mz2).abs()
                        };
                        plan.is_outer_wall(c.0 + dx, c.1 + dz) && off <= 2
                    })
                })
                .collect()
        })
        .collect();
    let mut r = rng.fork("wall");
    type Best = (i64, Vec<Stair>, Vec<FloorPlan>, Vec<BTreeSet<(i32, i32)>>);
    let mut best: Option<Best> = None;
    for start in 0..n as i64 {
        for dir in [1i64, -1] {
            let jitter = r.below(1000) as i64;
            let Some(chain) = wall_chain(plan, &ring, floors - 1, start, dir) else {
                continue;
            };
            let zones: Vec<BTreeSet<(i32, i32)>> = (0..floors)
                .map(|l| wall_zone(plan, &ring, &chain, l))
                .collect();
            if zones.iter().zip(&doorway).any(|(z, d)| !z.is_disjoint(d)) {
                continue;
            }
            let mut fps = Vec::new();
            let mut cost = 0i64;
            for (i, f) in b.src.floors.iter().enumerate() {
                let mut rr = rng.fork(&format!("split{i}"));
                let mut shift = 0;
                let Ok(mut fp) = split_level(plan, inner, &f.rooms, &zones[i], &mut shift, &mut rr)
                else {
                    break;
                };
                let mut rooms = zones[i].iter().map(|&(x, z)| room_in(plan, &fp, x, z));
                let first = rooms.next().flatten();
                let Some(room) = first.filter(|_| rooms.all(|q| q == first)) else {
                    break;
                };
                fp.open_sides = f.open_sides;
                let need = room_needs(b.src, i).get(room).copied().unwrap_or(0);
                cost += i64::from(4 * shift + need);
                fps.push(fp);
            }
            if fps.len() != floors {
                continue;
            }
            let score = cost * 1000 + jitter;
            if best.as_ref().is_none_or(|bs| score < bs.0) {
                best = Some((score, chain, fps, zones));
            }
        }
    }
    let Some((_, chain, fps, zones)) = best else {
        return false;
    };
    b.plan.floors = fps;
    for (i, z) in zones.into_iter().enumerate() {
        b.reserved[i].extend(z);
    }
    b.wall = Some(chain);
    true
}

/// A fence block beside a wall spiral's step: `(x, dy, z)`, `dy` above its floor.
type Post = (i32, i32, i32);

/// A wall spiral's railings: along its open side, beside every step and landing two or more
/// blocks above its floor, two fence blocks (level with the step and the one above, so a
/// step's pair meets the next one's and the rail climbs with the flight; none in the floor
/// above); and on the floor above, round the hole it comes up through, wherever a cell
/// people stand on is beside a cell of the hole open two or more blocks down: in the open
/// cell itself where the climber below has headroom under it, else on the floor beside it
/// (not on the way from the landing to the next flight, nor a door's inside); fences there
/// that would cut the landing off from the floor's doors are left out.
fn wall_rails(
    plan: &Plan,
    k: usize,
    keeps: &[BTreeSet<(i32, i32)>],
) -> (Vec<(i32, i32)>, Vec<Post>) {
    let st = &plan.stairs[k];
    let story = plan.story;
    let lvl = st.from + 1;
    let (Some(low), Some(fp)) = (plan.level(st.from), plan.level(lvl)) else {
        return (Vec::new(), Vec::new());
    };
    let body = plan.body;
    let ring = wall_ring(
        plan,
        &Rect::new(body.x0 + 1, body.z0 + 1, body.x1 - 1, body.z1 - 1),
    );
    let rises = st.rises();
    // Along the open side.
    let mut posts: BTreeSet<(i32, i32, i32)> = BTreeSet::new();
    for (&c, &(h, _)) in st.steps.iter().zip(&rises) {
        if h < 2 {
            continue;
        }
        for q in off_ring(plan, &ring, c) {
            if room_in(plan, low, q.0, q.1).is_none() {
                continue;
            }
            for dy in [h - 1, h] {
                if dy >= 1 && dy < story - 1 && !(dy < 2 && keeps[st.from].contains(&q)) {
                    posts.insert((q.0, dy, q.1));
                }
            }
        }
    }
    // Round the hole on the floor above.
    let holes: BTreeSet<(i32, i32)> = st.holes(story).into_iter().collect();
    let need = |j: usize| {
        if rises.get(j + 1).is_some_and(|q| q.1.is_some()) {
            3
        } else {
            2
        }
    };
    let at_cell = |c: (i32, i32)| {
        st.steps
            .iter()
            .enumerate()
            .filter(move |&(_, &q)| q == c)
            .map(|(j, _)| j)
    };
    let pit = |c: (i32, i32)| {
        holes.contains(&c)
            && at_cell(c)
                .map(|j| rises[j].0 - story)
                .max()
                .unwrap_or(-story)
                <= -2
    };
    let fence_in = |c: (i32, i32)| {
        holes.contains(&c) && c != st.approach && at_cell(c).all(|j| rises[j].0 + need(j) <= story)
    };
    // The way on from the landing: to the next flight up, and up it.
    let mut walkway: BTreeSet<(i32, i32)> = BTreeSet::from([st.landing]);
    for up in plan.stairs.iter().filter(|s| s.from == lvl) {
        walkway.insert(up.approach);
        walkway.extend(up.steps.iter().copied());
        if up.kind == StairKind::Wall {
            walkway.extend(ring_between(
                &ring,
                st.landing,
                up.approach,
                ring_dir(&ring, st),
            ));
        }
    }
    let stand = |c: (i32, i32)| room_in(plan, fp, c.0, c.1).is_some() && !holes.contains(&c);
    let may_fence =
        |c: (i32, i32)| !walkway.contains(&c) && !keeps[lvl].contains(&c) && !holes.contains(&c);
    let mut inside: BTreeSet<(i32, i32)> = BTreeSet::new();
    let mut outside: BTreeSet<(i32, i32)> = BTreeSet::new();
    for &c in &holes {
        if !pit(c) {
            continue;
        }
        for d in Dir::ALL {
            let (dx, dz) = d.step();
            let q = (c.0 + dx, c.1 + dz);
            if !stand(q) || inside.contains(&q) || outside.contains(&q) {
                continue;
            }
            if fence_in(c) {
                inside.insert(c);
                break;
            }
            if may_fence(q) {
                outside.insert(q);
            }
        }
    }
    // Close the rail's corners, where two fences meet diagonally.
    let pairs: Vec<((i32, i32), (i32, i32))> = outside
        .iter()
        .flat_map(|&a| outside.iter().map(move |&b| (a, b)))
        .filter(|&(a, b)| a < b && (a.0 - b.0).abs() == 1 && (a.1 - b.1).abs() == 1)
        .collect();
    for (a, b) in pairs {
        for q in [(a.0, b.1), (b.0, a.1)] {
            if stand(q) && may_fence(q) {
                outside.insert(q);
            }
        }
    }
    // Fences on the floor must not cut the landing off from the floor's doors.
    if !outside.is_empty() {
        let doors: BTreeSet<(i32, i32)> = fp.doors.iter().map(|d| (d.x, d.z)).collect();
        let reach = |fenced: bool| {
            let walk = |c: (i32, i32)| {
                !(inside.contains(&c) || fenced && outside.contains(&c))
                    && (stand(c) || doors.contains(&c))
            };
            let mut seen: BTreeSet<(i32, i32)> = BTreeSet::from([st.landing]);
            let mut queue = vec![st.landing];
            while let Some(c) = queue.pop() {
                for d in Dir::ALL {
                    let (dx, dz) = d.step();
                    let q = (c.0 + dx, c.1 + dz);
                    if walk(q) && seen.insert(q) {
                        queue.push(q);
                    }
                }
            }
            seen
        };
        let (before, after) = (reach(false), reach(true));
        if keeps[lvl]
            .iter()
            .any(|c| before.contains(c) && !after.contains(c))
        {
            outside.clear();
        }
    }
    (
        inside.into_iter().chain(outside).collect(),
        posts.into_iter().collect(),
    )
}

/// Puts every building's floor at the median of the ground under its walls (terrain v6: it
/// digs in, a foundation shows on the low side and the terrain cuts the high side back to the
/// floor), plus its `lift`; on stilts, above the highest ground under it. Moves the building
/// and everything in it. A ground-floor window on a wall whose cut would be deeper than
/// [`DEEP_CUT`] is left out (it would look into the bank), with what was attached at it.
pub(super) fn settle(p: &mut Placed<'_>, ground: &dyn Ground, dug: bool) {
    let shell = p
        .children
        .iter()
        .position(|c| matches!(c.thing, Thing::Shell(_)));
    if let Some(k) = shell {
        let (min, turn) = (p.children[k].min, p.children[k].turn);
        let Thing::Shell(plan) = &mut p.children[k].thing else {
            return;
        };
        let frame = crate::world::Frame::new(min, turn, plan.size);
        let at = |x: i32, z: i32| frame.column(x, z);
        let mut hs: Vec<i32> = plan
            .bodies()
            .iter()
            .flat_map(|b| {
                b.body
                    .cells()
                    .filter(|&(x, z)| b.in_body(x, z))
                    .collect::<Vec<_>>()
            })
            .map(|(x, z)| {
                let (wx, wz) = at(x, z);
                ground.stand_y(wx, wz)
            })
            .collect();
        hs.sort_unstable();
        if hs.is_empty() {
            return;
        }
        let level = match plan.foundation {
            Foundation::Stilts => hs[hs.len() - 1] + plan.lift.max(1),
            _ => hs[hs.len() / 2] + plan.lift,
        };
        if plan.foundation != Foundation::Stilts {
            // Where nothing is dug, a window looks out only over ground below it.
            let cut = if dug { DEEP_CUT } else { 1 };
            // The floor slab stands at `level - 1`.
            let depth = |w: &Window| {
                let (dx, dz) = w.dir.step();
                (1..=if dug { 3 } else { 1 })
                    .map(|k| {
                        let (wx, wz) = at(w.x + k * dx, w.z + k * dz);
                        ground.natural_y(wx, wz) - (level - 1)
                    })
                    .max()
                    .unwrap_or(0)
            };
            let buried = |pl: &Plan| -> Vec<Window> {
                pl.windows
                    .iter()
                    .filter(|w| w.floor == pl.cellars && depth(w) > cut)
                    .cloned()
                    .collect()
            };
            let main = buried(plan);
            let wings: Vec<Vec<Window>> = plan.wings.iter().map(buried).collect();
            if !main.is_empty() || wings.iter().any(|w| !w.is_empty()) {
                let pl = std::rc::Rc::make_mut(plan);
                drop_windows(pl, &main);
                for (wing, gone) in pl.wings.iter_mut().zip(&wings) {
                    drop_windows(wing, gone);
                }
            }
        }
        let delta = level - (min.y + 1);
        if delta != 0 {
            shift(p, delta);
        }
        return;
    }
    // The cases of a reactive `{% if %}` that the initial world doesn't show stand on the
    // ground too (their swap templates draw them there).
    for c in p.children.iter_mut().chain(p.cases.iter_mut().flatten()) {
        settle(c, ground, dug);
    }
}

/// How deep (blocks above the floor slab, within three blocks of a wall) the terrain may be
/// cut beside a ground-floor window before the window is left out.
pub const DEEP_CUT: i32 = 3;

/// Leaves windows out of a plan, and whatever an attachment put just outside them (a sill, a
/// pot of flowers).
fn drop_windows(plan: &mut Plan, gone: &[Window]) {
    if gone.is_empty() {
        return;
    }
    plan.windows.retain(|w| !gone.contains(w));
    let outside: Vec<(i32, i32, i32)> = gone
        .iter()
        .map(|w| {
            let (dx, dz) = w.dir.step();
            (w.x + dx, plan.floor_y(w.floor), w.z + dz)
        })
        .collect();
    let kept = |&(x, y, z): &(i32, i32, i32)| {
        !outside
            .iter()
            .any(|&(ox, oy, oz)| x == ox && z == oz && (oy..=oy + 2).contains(&y))
    };
    for bx in plan.attached.iter_mut().flat_map(Attached::boxes_mut) {
        bx.blocks.retain(|p, _| kept(p));
        bx.signs.retain(|p, _| kept(p));
        bx.paves.retain(kept);
    }
}

fn shift(p: &mut Placed<'_>, dy: i32) {
    p.min = BlockPos::new(p.min.x, p.min.y + dy, p.min.z);
    for c in p.children.iter_mut().chain(p.cases.iter_mut().flatten()) {
        shift(c, dy);
    }
}

/// The path of a building's shell leaf.
pub fn shell_path(building: &Path) -> Path {
    building.child("shell")
}

#[cfg(test)]
mod split_tests {
    use super::*;

    fn bedroom() -> Req {
        // A bed is 2 x 2: a block to pass it makes 3.
        Req {
            weight: 1,
            pref: 0,
            side: 3,
        }
    }

    fn widths(inner: Rect, reqs: &[Req], seed: u64) -> Vec<i32> {
        let mut rng = Rng::new(seed);
        let (rects, cuts) =
            split(inner, reqs, &BTreeSet::new(), &mut 0, &mut rng).expect("a split");
        assert_eq!(cuts.len(), reqs.len() - 1);
        rects.iter().map(|r| r.w().min(r.d())).collect()
    }

    /// Two equal bedrooms on a 10 x 8 house's upper floor (8 x 6 inside): 7 blocks either
    /// side of the cut, split 4 + 3 by weight; the jitter used to make it 5 + 2, a bedroom
    /// too narrow for its bed (jetty_probe, seed 1).
    #[test]
    fn a_weight_split_keeps_each_room_wide_enough_for_its_furniture() {
        let inner = Rect::new(1, 1, 8, 6);
        let mut seen = BTreeSet::new();
        for seed in 0..64 {
            let w = widths(inner, &[bedroom(), bedroom()], seed);
            assert!(w.iter().all(|&w| w >= 3), "seed {seed}: {w:?}");
            seen.insert(w);
        }
        // The jitter still moves the cut, within what the beds allow.
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            vec![vec![3, 4], vec![4, 3]]
        );
    }

    /// Where the floor can't give every room its furniture's width, the split still goes
    /// ahead at the smallest room (the furniture then reports what doesn't fit).
    #[test]
    fn a_floor_too_narrow_for_the_furniture_still_splits() {
        // 5 x 4: 4 blocks beside the cut, room for two 2-wide rooms but not 3-wide ones.
        let inner = Rect::new(1, 1, 5, 4);
        for seed in 0..16 {
            let w = widths(inner, &[bedroom(), bedroom()], seed);
            assert_eq!(w, vec![2, 2], "seed {seed}");
        }
    }

    #[test]
    fn an_empty_room_needs_only_the_smallest_room() {
        assert_eq!(room_side(&[]), MIN_ROOM);
    }
}
