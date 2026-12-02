//! Locked doors (docs/SCRIPT.md, "Locked doors"): `lock_doors()` / `unlock_doors()` on a room,
//! a floor or a building.
//!
//! **Which doorways.** The doorways of a place are the building's doors (the plan's, every
//! level and wing) that open into exactly one of the place's rooms: all of a room's doors; a
//! floor's doors out of the floor (not those between two of its rooms); a building's outside
//! doors (not those between its own rooms). Stairs aren't doorways.
//!
//! **How.** The door block at a doorway is decided by realize (the style's door, its facing and
//! hinge), after the scripts compile. So the script compiler records each doorway it locks
//! ([`DoorSink`]) and emits `sys/doors/<i>`, which writes the doorway's look once its chunk is
//! loaded (else it waits for the reactive retry, as locked containers do); after realize,
//! [`door_functions`] reads the built block and writes `sys/doors/<i>.set`: locked, an iron door
//! in the same state (closed: no hand opens it); unlocked, the block as built. A doorway whose
//! built block isn't a door is an error naming the place, the room and the doorway: a door is
//! never added where the author didn't ask for one.
//!
//! Each doorway has `#door<i>.lock` in `<ns>.state` (1: locked); `lock_doors()` sets it for its
//! doorways and calls their functions. Nothing runs per tick.

use super::names::{Holder, Names};
use super::reactive::{RETRY, RETRY_TICKS, retry_arm};
use super::{Compiler, Unsup, timers::Job};
use crate::datapack::{Function, ResourceId};
use crate::expand::Path;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::version::commands as cmd;
use crate::world::{BlockPos, BlockState, World};

/// A doorway some script locks or unlocks.
#[derive(Clone, PartialEq, Debug)]
pub struct DoorSink {
    /// The door's lower half.
    pub lower: BlockPos,
    /// A room it opens into (the first, in path order) and which of that room's walls it is in.
    pub room: Path,
    pub side: &'static str,
    /// The first call locking it, and the place it was called on (for the error).
    pub span: Span,
    pub place: Path,
    pub lock: Holder,
    /// `sys/doors/<i>.set`, written after realize.
    pub set: ResourceId,
}

/// A doorway of a building: its lower half's world position.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Doorway {
    lower: BlockPos,
}

impl Compiler<'_> {
    /// The doorways of the building shell at `shell`: every level's doors and every wing's.
    fn shell_doorways(&self, shell: &Path) -> Vec<Doorway> {
        let Some((min, turn, plan)) = self.tree.shells.get(shell) else {
            return Vec::new();
        };
        let stand = min.y + 1;
        let frame = crate::world::Frame::new(*min, *turn, plan.size);
        let mut out = Vec::new();
        let mut plans = vec![plan.as_ref()];
        while let Some(p) = plans.pop() {
            for i in 0..=p.floors.len() {
                let Some(fp) = p.level(i) else { continue };
                let y = stand + p.level_y(i);
                for door in &fp.doors {
                    let (x, z) = frame.column(door.x, door.z);
                    out.push(Doorway {
                        lower: BlockPos::new(x, y, z),
                    });
                }
            }
            plans.extend(p.wings.iter());
        }
        out.sort();
        out.dedup();
        out
    }

    /// The doorways of the place at `p` (a room, a floor, a building, or a component around
    /// one): those opening into exactly one of its rooms, each with that room and the wall
    /// it is in.
    fn doorways_of(&self, p: &Path) -> Vec<(BlockPos, Path, &'static str)> {
        let rooms = self.tree.rooms_under(p);
        let mut shells: Vec<Path> = rooms
            .iter()
            .filter_map(|r| self.tree.shell_path(r))
            .collect();
        shells.sort();
        shells.dedup();
        let boxes: Vec<(&Path, BlockPos, crate::layout::Size3)> = rooms
            .iter()
            .filter_map(|r| self.tree.boxes.get(r).map(|(m, s)| (r, *m, *s)))
            .collect();
        let mut out = Vec::new();
        for sh in &shells {
            for dw in self.shell_doorways(sh) {
                let l = dw.lower;
                // The rooms a step through the doorway lands in, and from which side.
                let mut touching: Vec<(&Path, &'static str)> = Vec::new();
                for (dx, dz, side) in [
                    (-1, 0, "east"),
                    (1, 0, "west"),
                    (0, -1, "south"),
                    (0, 1, "north"),
                ] {
                    let (x, z) = (l.x + dx, l.z + dz);
                    for (r, m, s) in &boxes {
                        if (m.x..m.x + s.w).contains(&x)
                            && (m.z..m.z + s.d).contains(&z)
                            && (m.y..m.y + s.h.max(1)).contains(&l.y)
                            && !touching.iter().any(|(q, _)| q == r)
                        {
                            touching.push((r, side));
                        }
                    }
                }
                if let [(r, side)] = touching.as_slice() {
                    out.push((l, (*r).clone(), *side));
                }
            }
        }
        out
    }

    /// `x.lock_doors()` / `x.unlock_doors()`: each of `p`'s doorways locked or not.
    pub fn lock_doors_cmds(
        &mut self,
        p: &Path,
        lock: bool,
        span: Span,
    ) -> Result<Vec<String>, Unsup> {
        let found = self.doorways_of(p);
        if found.is_empty() {
            let what = self
                .tree
                .node(p)
                .map_or_else(|| p.to_string(), |n| format!("<{}> ({p})", n.tag));
            self.warn(
                span,
                format!("{what} has no doorways to lock"),
                Some(
                    "only doors count: a floor reached by stairs, or a building's inner rooms, have none of their own; this call does nothing"
                        .into(),
                ),
            );
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (lower, room, side) in found {
            let i = match self.doors.iter().position(|d| d.lower == lower) {
                Some(i) => i,
                None => {
                    let i = self.doors.len();
                    self.doors.push(DoorSink {
                        lower,
                        room,
                        side,
                        span,
                        place: p.clone(),
                        lock: self.names.global(&format!("door{i}.lock")),
                        set: door_id(&self.names, i, ".set"),
                    });
                    i
                }
            };
            let h = &self.doors[i].lock;
            out.push(cmd::score_set(&h.name, &h.obj, i32::from(lock)));
            out.push(cmd::call(&door_id(&self.names, i, "").to_string()));
        }
        Ok(out)
    }

    /// Each locked doorway's function (its look once its chunk is loaded) and its line in the
    /// retry.
    pub fn door_runtime(&mut self) {
        if self.doors.is_empty() {
            return;
        }
        let names = self.names.clone();
        let mut retry = Vec::new();
        for (i, d) in self.doors.clone().iter().enumerate() {
            let pending = names.global(&format!("door{i}.pending"));
            let mut f = Function::new();
            f.comment(&format!(
                "The doorway at {} {} {} (<{}>'s {} wall): locked or not as #door{i}.lock says, once its chunk is loaded.",
                d.lower.x,
                d.lower.y,
                d.lower.z,
                d.room.0.last().map_or("", String::as_str),
                d.side
            ));
            f.cmd(format!(
                "execute {} run {}",
                cmd::if_loaded(d.lower),
                cmd::return_run(&cmd::call(&d.set.to_string()))
            ));
            f.comment("Not loaded yet: try again later.");
            f.cmd(cmd::score_set(&pending.name, &pending.obj, 1));
            f.cmd(cmd::call(&retry_arm(&names).to_string()));
            f.cmd(cmd::return_value(0));
            let id = door_id(&names, i, "");
            self.emit_fn(id.clone(), f);
            retry.push(format!(
                "execute {} run {}",
                cmd::matches(&pending.name, &pending.obj, "1"),
                cmd::call(&id.to_string())
            ));
        }
        match self.timer_jobs.iter_mut().find(|j| j.path == RETRY) {
            Some(j) => j.entries[0].extend(retry),
            None => self.timer_jobs.push(Job {
                path: RETRY.into(),
                period: RETRY_TICKS,
                what: super::reactive::retry_what(),
                entries: vec![retry],
                from_load: false,
            }),
        }
    }
}

/// `sys/doors/<i><suffix>`.
fn door_id(names: &Names, i: usize, suffix: &str) -> ResourceId {
    names.id(&format!("sys/doors/{i}{suffix}"))
}

/// After realize: each doorway's `.set`, from the door realize built there; an error for a
/// doorway without a door.
pub fn door_functions(
    names: &Names,
    doors: &[DoorSink],
    world: &World,
    show: impl Fn(Span) -> String,
) -> (Vec<(ResourceId, Function)>, Vec<Diagnostic>) {
    let mut out = Vec::new();
    let mut errs = Vec::new();
    for (i, d) in doors.iter().enumerate() {
        let upper = d.lower.offset(0, 1, 0);
        let built = |p: BlockPos| world.block_state(world.get_block(p)).clone();
        let (lo, hi) = (built(d.lower), built(upper));
        let (Some(lo_locked), Some(hi_locked)) = (cmd::locked_door(&lo), cmd::locked_door(&hi))
        else {
            let room = d.room.0.last().map_or("", String::as_str);
            errs.push(
                Diagnostic::error(
                    d.span,
                    format!(
                        "the doorway in the {} wall of <{room}> ({}) has no door to lock",
                        d.side, d.room
                    ),
                )
                .note(format!(
                    "it is at {} {} {}, and the building has `{}` there; a door is never added where none was asked for",
                    d.lower.x, d.lower.y, d.lower.z, lo
                ))
                .note(format!(
                    "give the building a style whose `door` is a door, or don't lock {} ({})",
                    d.place,
                    show(d.span)
                )),
            );
            continue;
        };
        let pending = names.global(&format!("door{i}.pending"));
        let mut f = Function::new();
        f.comment(&format!(
            "The doorway at {} {} {}: an iron door (locked) or the door as built.",
            d.lower.x, d.lower.y, d.lower.z
        ));
        f.cmd(cmd::score_set(&pending.name, &pending.obj, 0));
        // Both halves without updates, so neither half breaks the other while they differ.
        let locked = cmd::matches(&d.lock.name, &d.lock.obj, "1");
        let open = cmd::not_matches(&d.lock.name, &d.lock.obj, "1");
        for (pos, state) in [(d.lower, &lo_locked), (upper, &hi_locked)] {
            f.cmd(cmd::when(&locked, &cmd::setblock_strict(pos, state)));
        }
        for (pos, state) in [(d.lower, &lo), (upper, &hi)] {
            f.cmd(cmd::when(&open, &cmd::setblock_strict(pos, state)));
        }
        f.cmd(cmd::return_value(1));
        out.push((d.set.clone(), f));
    }
    (out, errs)
}

/// The first locked doorway and its built lower half (the build report's `DOOR`, for the
/// smoke test).
pub fn first_door(doors: &[DoorSink], world: &World) -> Option<(BlockPos, BlockState)> {
    let d = doors.first()?;
    Some((d.lower, world.block_state(world.get_block(d.lower)).clone()))
}
