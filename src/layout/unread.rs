//! Placement attributes nothing reads (docs/LAYOUT.md, "Placement attributes nothing reads"). `side`,
//! `at`, `facing` and `weight` may be written on any element, as the layout *around* it reads them; a
//! layout that has no use for one would ignore it silently. So every read is noted where it is made
//! ([`super::Attrs::value`]), and what was written and never read is an error, by the place in
//! the source: a component placed in an area and in a room may have a `side` for the area.
//!
//! An `<area>`'s own `length` counts too (an area that is a cluster has no road to be long).

use std::collections::BTreeSet;

use super::Measurer;
use crate::expand::{Attr, Instance, Kind, Provenance, Role};
use crate::syntax::diag::Diagnostic;

/// Whether layout alone decides what `a` (written on `inst`) means.
pub(super) fn is_placement(inst: &Instance, a: &Attr) -> bool {
    a.role == Role::Placement
        || (a.name == "length" && inst.kind == Kind::Native("area".into()) && a.span.is_some())
}

/// What reads each, for the note.
fn readers(name: &str) -> &'static str {
    match name {
        "side" => {
            "`side` is read along a road: by an `<area>` (and a `layout=\"route\"`), by a side path, and for a `<wing>`"
        }
        "at" => {
            "`at` names a spot of the layout around the element (an area, a square, a room) or a mark of a build or building beside it; rows, grids and stacks have none"
        }
        "facing" => "`facing` turns what a layout places one by one; an area's road keeps its way",
        "weight" => {
            "`weight` shares out the spare length of an `<area>` with a `length`, and a floor among its rooms"
        }
        _ => {
            "`length` is the length of an area's road; an area with `layout=\"cluster\"` is as large as what is in it"
        }
    }
}

/// The errors, once the initial world is measured (the other cases of reactive `{% if %}`s are
/// measured later, so nothing is said about them). Not after another error: what was left out
/// then read nothing.
pub(super) fn check(m: &mut Measurer<'_>, map: &Instance) {
    if m.diags.iter().any(Diagnostic::is_error) {
        return;
    }
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    let mut todo = vec![map];
    while let Some(n) = todo.pop() {
        todo.extend(m.attrs.initial.children(n).into_iter().rev());
        for a in &n.attrs {
            let Some(span) = a.span else { continue };
            if a.from != Provenance::Written
                || !is_placement(n, a)
                || m.attrs.was_read(span)
                || !seen.insert((span.file.0, span.start))
            {
                continue;
            }
            found.push(
                Diagnostic::error(
                    span,
                    format!("nothing reads `{}` on this `<{}>`", a.name, n.tag),
                )
                .note(readers(&a.name))
                .note("leave it out, or write it on the element whose layout it is for"),
            );
        }
    }
    m.diags.extend(found);
}

#[cfg(test)]
mod tests {
    use crate::check::check_str;
    use crate::compile::compile;

    const PARTS: &str =
        "component post() -> Prop { fn build(box: Box) { box.set(0, 0, 0, \"oak_fence\"); } }
component yard(children: [Prop] = []) { <group layout=\"room\" size={7x7}>{children}</group> }
component moor(..rest) { <area {..rest}><lantern side=\"left\"/></area> }
component pair() { <group><post side=\"left\"/><post/></group> }
component heath() { <area><lantern side=\"left\"/></area> }
";

    /// The errors of the map holding `markup`, from the checker, else from the build.
    fn errors(markup: &str) -> Vec<String> {
        let c = check_str(&format!(
            "{PARTS}component m() {{ <map title=\"M\">{markup}</map> }}"
        ));
        let from = |d: &[crate::syntax::diag::Diagnostic]| {
            d.iter()
                .filter(|d| d.is_error())
                .map(|d| format!("{}\n{}", d.message, d.notes.join("\n")))
                .collect::<Vec<_>>()
        };
        if c.errors() > 0 {
            return from(&c.program.diagnostics);
        }
        compile(&c, 0).err().map(|d| from(&d)).unwrap_or_default()
    }

    #[test]
    fn a_placement_nothing_reads_is_an_error() {
        for (markup, want) in [
            (
                "<area><yard><post side=\"left\"/></yard></area>",
                "nothing reads `side` on this `<post>`",
            ),
            (
                "<area><yard><post weight={2}/></yard></area>",
                "nothing reads `weight` on this `<post>`",
            ),
            (
                "<area><yard>{% if true %}<post side=\"left\"/>{% endif %}</yard></area>",
                "nothing reads `side` on this `<post>`",
            ),
            (
                "<area layout=\"cluster\" length={60}><post/></area>",
                "nothing reads `length` on this `<area>`",
            ),
        ] {
            let e = errors(markup);
            assert!(e.len() == 1 && e[0].contains(want), "{markup}: {e:#?}");
        }
    }

    #[test]
    fn a_placement_something_reads_somewhere_is_fine() {
        for markup in [
            "<area length={40}><post side=\"left\" weight={2}/><yard side=\"right\"><post at=\"corner\" facing=\"center\"/></yard></area>",
            // One place in the source, in a road and in a room: the road reads it.
            "<area><pair/></area><area><yard><pair/></yard></area>",
        ] {
            let e = errors(markup);
            assert!(e.is_empty(), "{markup}: {e:#?}");
        }
    }

    #[test]
    fn only_an_area_takes_a_length() {
        // Passed on by `..rest`, or written on the area.
        for ok in [
            "<moor length={60}/>",
            "<area length={60}><post side=\"left\"/></area>",
        ] {
            assert!(errors(ok).is_empty(), "{ok}: {:#?}", errors(ok));
        }
        let e = errors("<heath length={60}/>");
        assert!(
            e.len() == 1
                && e[0].contains("`<heath>` takes no `length`: only an `<area>` does")
                && e[0].contains("component heath(..rest) { <area {..rest}>...</area> }"),
            "{e:#?}"
        );
        let e = errors("<area><lantern length={3} side=\"left\"/></area>");
        assert!(
            e.len() == 1 && e[0].contains("`<lantern>` takes no `length`"),
            "{e:#?}"
        );
    }
}
