//! `at="hearth"`: a child placed at a named spot of its parent.
//!
//! A spot is a `box.mark` of a `build` prop laid out in the parent (the parent's own build,
//! for a component with both markup and `fn build`, or a build among its children). The child
//! stands with its footprint centred on the mark, turned the way the prop is turned (unless it
//! says `facing`), and may stand inside the prop's footprint. The built-in spots a layout
//! offers itself ([`super::spots`]: an area's `center` or `road_exit`, the `room` layout's
//! `wall`...) are not marks: the parent's layout handles them.
//!
//! An unknown mark is an error listing the spots the parent offers; inside a placeholder
//! (which has no spots until it is defined) it is a warning and the child is placed loosely.

use super::spots::{self, Point, Spot};
use super::{Item, Kid, Measurer, Thing};
use crate::expand::{Instance, Path};
use crate::syntax::diag::Diagnostic;
use crate::world::Turn;

/// A mark, in the frame of the container being laid out.
struct Mark {
    name: String,
    x: i32,
    y: i32,
    z: i32,
    owner: Path,
    turn: Turn,
}

/// Splits off the children whose `at` names a mark. `spots` are the built-in spots the
/// parent offers: children at those stay with the others (the layout places them). A
/// built-in name the parent doesn't offer is a warning (placed as if it had no `at`). In a
/// placeholder (`placeholder` is its name) children at marks stay too, with a warning.
pub(super) fn split<'t>(
    m: &mut Measurer<'_>,
    parent: &Instance,
    items: Vec<Item<'t>>,
    spots: &[Spot],
    placeholder: Option<&str>,
) -> (Vec<Item<'t>>, Vec<(String, Item<'t>)>) {
    let mut rest = Vec::with_capacity(items.len());
    let mut at = Vec::new();
    let attached = attachment_marks(m, &items);
    for item in items {
        let Some(name) = m.placement(&item, "at") else {
            rest.push(item);
            continue;
        };
        if spots.iter().any(|s| s.at && s.name == name) {
            rest.push(item);
        } else if spots::is_reserved(&name) {
            // In a placeholder: one warning per placeholder at the end (it may offer the
            // spot once it is defined with a layout that has it).
            if let Some(p) = placeholder {
                m.placeholder_spot(p, &name, parent.span);
            } else {
                let offered: Vec<&str> = spots.iter().filter(|s| s.at).map(|s| s.name).collect();
                let here = if offered.is_empty() {
                    format!("`{}` offers no built-in spots", parent.tag)
                } else {
                    format!("`{}` offers {}", parent.tag, spots::list(offered))
                };
                m.warn_once(
                    Diagnostic::warning(
                        item.inst.span,
                        format!(
                            "`at=\"{name}\"`: `{}` has no spot `{name}`; this is placed as if it had no `at`",
                            parent.tag
                        ),
                    )
                    .note(format!(
                        "{here}, and the marks (`box.mark`) of the builds in it"
                    ))
                    .note(format!(
                        "`{name}` is a spot of {}",
                        spots::offered_by_layouts(&name)
                    )),
                );
            }
            rest.push(item);
        } else if let Some((_, owner)) = attached.iter().find(|(n, _)| *n == name) {
            // A building's attachments are built in the middle of its layout, after its
            // rooms: their marks exist only once the building is laid out (and nothing here
            // places a thing in a laid-out building's frame yet).
            m.warn_once(
                Diagnostic::warning(
                    item.inst.span,
                    format!(
                        "`at=\"{name}\"` names a mark of the attachment {owner}: things can't be placed at an attachment's marks yet; this is placed as if it had no `at`"
                    ),
                )
                .note("attachments are built during their building's layout, after its rooms are furnished")
                .note("mark the spot in a `build` prop beside the building instead"),
            );
            rest.push(item);
        } else {
            match placeholder {
                Some(p) => {
                    m.warn_once(
                        Diagnostic::warning(
                            item.inst.span,
                            format!(
                                "`at=\"{name}\"`: `{p}` is a placeholder (not defined yet), so it marks no spots; this is placed loosely inside it"
                            ),
                        )
                        .note(format!("define `{p}` with a `build` that calls `box.mark(\"{name}\", x, y, z)`")),
                    );
                    rest.push(item);
                }
                None => at.push((name, item)),
            }
        }
    }
    (rest, at)
}

/// The marks (`box.mark`) of the attachments of the buildings among `items` (and in them)
/// that no `build` prop there marks too: name and the attachment's path.
fn attachment_marks(m: &Measurer<'_>, items: &[Item<'_>]) -> Vec<(String, Path)> {
    fn walk(
        m: &Measurer<'_>,
        item: &Item<'_>,
        built: &mut Vec<String>,
        out: &mut Vec<(String, Path)>,
    ) {
        match &item.thing {
            Thing::Shell(plan) => {
                for a in plan.bodies().into_iter().flat_map(|b| &b.attached) {
                    out.extend(a.bx.marks.keys().map(|n| (n.clone(), a.path.clone())));
                }
            }
            Thing::Built => {
                if let Some(bx) = m.builds.boxes.get(&item.path) {
                    built.extend(bx.marks.keys().cloned());
                }
            }
            _ => {}
        }
        for k in &item.kids {
            walk(m, &k.item, built, out);
        }
    }
    let (mut built, mut out) = (Vec::new(), Vec::new());
    for i in items {
        walk(m, i, &mut built, &mut out);
    }
    out.retain(|(n, _)| !built.contains(n));
    out
}

/// The marks of the builds among `kids`, as point spots (for `facing`).
pub(super) fn points(m: &Measurer<'_>, kids: &[Kid<'_>]) -> Vec<Point> {
    marks_of(m, kids)
        .into_iter()
        .map(|k| Point::cell(&k.name, k.x, k.z))
        .collect()
}

/// Every mark of the `build` props in `kids` (in tree order), in the container's frame.
fn marks_of(m: &Measurer<'_>, kids: &[Kid<'_>]) -> Vec<Mark> {
    fn walk(m: &Measurer<'_>, item: &Item<'_>, o: (i32, i32, i32), out: &mut Vec<Mark>) {
        if item.thing == Thing::Built
            && let (Some(bx), Some((lo, hi))) =
                (m.builds.boxes.get(&item.path), m.builds.extent(&item.path))
        {
            let frame = crate::world::Frame::of_extent(
                crate::world::BlockPos::new(o.0, o.1, o.2),
                item.turn,
                lo,
                hi,
            );
            for (name, &(x, y, z)) in &bx.marks {
                let (wx, wz) = frame.column(x, z);
                out.push(Mark {
                    name: name.clone(),
                    x: wx,
                    y: o.1 + y,
                    z: wz,
                    owner: item.path.clone(),
                    turn: item.turn,
                });
            }
        }
        for k in &item.kids {
            walk(m, &k.item, (o.0 + k.dx, o.1 + k.dy, o.2 + k.dz), out);
        }
    }
    let mut out = Vec::new();
    for k in kids {
        walk(m, &k.item, (k.dx, k.dy, k.dz), &mut out);
    }
    out
}

/// Places the `at` children at their marks among `kids`. `spots` are the parent's built-in
/// spots (for the "unknown spot" error). `frame` (an area's length and width) keeps them
/// inside a container that can't grow; otherwise the kids are shifted so none has a negative
/// offset.
pub(super) fn place<'t>(
    m: &mut Measurer<'_>,
    parent: &Instance,
    kids: &mut Vec<Kid<'t>>,
    at: Vec<(String, Item<'t>)>,
    spots: &[Spot],
    frame: Option<(i32, i32)>,
) {
    if at.is_empty() {
        return;
    }
    let marks = marks_of(m, kids);
    let mut used: Vec<(String, Path)> = Vec::new();
    let first = kids.len();
    for (name, item) in at {
        let found: Vec<&Mark> = marks.iter().filter(|k| k.name == name).collect();
        let Some(mark) = found.first() else {
            let mut offered: Vec<&str> = Vec::new();
            for k in &marks {
                if !offered.contains(&k.name.as_str()) {
                    offered.push(&k.name);
                }
            }
            let mut d = Diagnostic::error(
                item.inst.span,
                format!("there is no spot `{name}` here for `at` to name"),
            );
            d = if offered.is_empty() {
                d.note(format!(
                    "`{}` offers no marks: none of the `build`s in it calls `box.mark`",
                    parent.tag
                ))
            } else {
                d.note(format!(
                    "`{}` offers the marks {}",
                    parent.tag,
                    spots::list(offered)
                ))
            };
            let builtin: Vec<&str> = spots.iter().filter(|s| s.at).map(|s| s.name).collect();
            if !builtin.is_empty() {
                d = d.note(format!(
                    "`at` here also takes the built-in spots {}",
                    spots::list(builtin)
                ));
            }
            m.diags.push(d);
            continue;
        };
        if found.len() > 1 && !found.iter().all(|k| k.owner == mark.owner) {
            m.diags.push(
                Diagnostic::warning(
                    item.inst.span,
                    format!(
                        "{} things in here mark a spot `{name}`: the first is used",
                        found.len()
                    ),
                )
                .note(format!("used: the one of {}", mark.owner)),
            );
        }
        if let Some((_, other)) = used.iter().find(|(n, _)| *n == name) {
            m.diags.push(
                Diagnostic::error(
                    item.inst.span,
                    format!("two things are placed at the spot `{name}`"),
                )
                .note(format!("the other is {other}; give each its own mark")),
            );
            continue;
        }
        used.push((name.clone(), item.path.clone()));
        let t = m.facing(&item, mark.turn);
        let mut item = item.turned(t);
        item.at_owner = Some(mark.owner.clone());
        let (w, d) = (item.size.w, item.size.d);
        kids.push(Kid {
            dx: mark.x - w / 2,
            dy: mark.y,
            dz: mark.z - d / 2,
            item,
        });
    }
    match frame {
        Some((len, width)) => {
            for k in &mut kids[first..] {
                k.dx = k.dx.clamp(0, (len - k.item.size.w).max(0));
                k.dz = k.dz.clamp(0, (width - k.item.size.d).max(0));
            }
        }
        None => {
            let (mx, mz) = kids
                .iter()
                .fold((0, 0), |(x, z), k| (x.min(k.dx), z.min(k.dz)));
            for k in kids.iter_mut() {
                k.dx -= mx;
                k.dz -= mz;
            }
        }
    }
}
