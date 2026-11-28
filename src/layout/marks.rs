//! `at="hearth"`: a child placed at a named spot of its parent.
//!
//! A spot is a `box.mark` of a `build` prop laid out in the parent (the parent's own build,
//! for a component with both markup and `fn build`, or a build among its children). The child
//! stands with its footprint centred on the mark, turned the way the prop is turned (unless it
//! says `facing`), and may stand inside the prop's footprint. The layout anchors (`center`,
//! `edge`, `corner`, and `wall`, `behind`, `door`, `floor` for layouts not implemented yet) are
//! not marks: the parent's layout handles them.
//!
//! An unknown mark is an error listing the marks the parent offers; inside a placeholder
//! (which has no marks until it is defined) it is a warning and the child is placed loosely.

use super::{Item, Kid, Measurer, Thing};
use crate::expand::{Instance, Path};
use crate::syntax::diag::Diagnostic;
use crate::world::Turn;

/// `at` values that are layout anchors, not marks.
pub const ANCHORS: [&str; 7] = [
    "center", "edge", "corner", "wall", "behind", "door", "floor",
];

/// A mark, in the frame of the container being laid out.
struct Mark {
    name: String,
    x: i32,
    y: i32,
    z: i32,
    owner: Path,
    turn: Turn,
}

/// Splits off the children whose `at` names a mark. In a placeholder (`placeholder` is its
/// name) they stay with the others, with a warning.
pub(super) fn split<'t>(
    m: &mut Measurer<'_>,
    items: Vec<Item<'t>>,
    placeholder: Option<&str>,
) -> (Vec<Item<'t>>, Vec<(String, Item<'t>)>) {
    let mut rest = Vec::with_capacity(items.len());
    let mut at = Vec::new();
    for item in items {
        match m.placement(&item, "at") {
            Some(name) if !ANCHORS.contains(&name.as_str()) => match placeholder {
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
            },
            _ => rest.push(item),
        }
    }
    (rest, at)
}

/// Every mark of the `build` props in `kids` (in tree order), in the container's frame.
fn marks_of(m: &Measurer<'_>, kids: &[Kid<'_>]) -> Vec<Mark> {
    fn walk(m: &Measurer<'_>, item: &Item<'_>, o: (i32, i32, i32), out: &mut Vec<Mark>) {
        if item.thing == Thing::Built
            && let (Some(bx), Some((lo, hi))) =
                (m.builds.boxes.get(&item.path), m.builds.extent(&item.path))
        {
            let (w0, d0) = (hi.0 - lo.0 + 1, hi.2 - lo.2 + 1);
            for (name, &(x, y, z)) in &bx.marks {
                let (cx, cz) = item.turn.cell(x - lo.0, z - lo.2, w0, d0);
                out.push(Mark {
                    name: name.clone(),
                    x: o.0 + cx,
                    y: o.1 + y,
                    z: o.2 + cz,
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

/// Places the `at` children at their marks among `kids`. `frame` (an area's length and
/// width) keeps them inside a container that can't grow; otherwise the kids are shifted so
/// none has a negative offset.
pub(super) fn place<'t>(
    m: &mut Measurer<'_>,
    parent: &Instance,
    kids: &mut Vec<Kid<'t>>,
    at: Vec<(String, Item<'t>)>,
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
                    "`{}` offers no marked spots: none of the `build`s in it calls `box.mark`",
                    parent.tag
                ))
            } else {
                d.note(format!(
                    "`{}` offers: {}",
                    parent.tag,
                    offered
                        .iter()
                        .map(|n| format!("`{n}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            };
            m.diags.push(d.note(format!(
                "`at` also takes the layout anchors {}",
                ANCHORS[..3]
                    .iter()
                    .map(|n| format!("`{n}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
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
