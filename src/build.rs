//! The build stage: runs `fn build(box)` for every component that has one, in the initial
//! world (LANGUAGE.md §8, "Generated props measure themselves").
//!
//! Each build runs in its own local box ((0, 0, 0) is the bottom centre). Layout measures the
//! footprint from the blocks placed ([`crate::expand::interp::BuildBox::bounds`]) and keeps the
//! marks for layout and script. The interpreter itself is [`crate::expand::interp`].

use std::collections::BTreeMap;

use crate::check::Checked;
use crate::expand::interp::{BuildBox, Builder};
use crate::expand::{Instance, Kind, Path};
use crate::reactive::Initial;
use crate::syntax::diag::Diagnostic;

/// Every build's output, by the instance's path.
#[derive(Debug, Default)]
pub struct Builds {
    pub boxes: BTreeMap<Path, BuildBox>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Builds {
    pub fn errors(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.is_error()).count()
    }
}

/// Runs the build of every `build` component in the initial world under `root`.
pub fn run(checked: &Checked, seed: u64, root: &Instance, initial: &Initial) -> Builds {
    let mut builder = Builder::new(checked, seed);
    let mut out = Builds::default();
    let lookup = |r: &crate::expand::value::Read| initial.lookup(r);
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Kind::Component { build: true, .. } = n.kind {
            let (bx, diags) = builder.run(n, &lookup);
            out.boxes.insert(n.path.clone(), bx);
            out.diagnostics.extend(diags);
        }
        // Reverse, so builds run (and report) in tree order.
        let kids = initial.children(n);
        stack.extend(kids.into_iter().rev());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expand::interp::BoxPos;

    /// Checks and expands a one-file program whose map is `tiny` and runs its builds.
    pub(crate) fn builds_of(src: &str, seed: u64) -> (Builds, Instance) {
        let checked = crate::check::check_str(src);
        assert_eq!(
            checked.errors(),
            0,
            "{}",
            checked.program.render_diagnostics()
        );
        let exp = crate::expand::expand_map(&checked, seed);
        assert_eq!(exp.errors(), 0, "{:?}", exp.diagnostics);
        let root = exp.root.expect("a map");
        let initial = Initial::new(&root);
        let b = run(&checked, seed, &root, &initial);
        (b, root)
    }

    fn one_box(body: &str, params: &str, seed: u64) -> (BuildBox, Vec<Diagnostic>) {
        let src = format!(
            "component thing({params}) -> Prop {{ fn build(box: Box) {{ {body} }} }}\n\
             component m() {{ <map title=\"t\"><area><thing/></area></map> }}"
        );
        let (b, _) = builds_of(&src, seed);
        let bx = b.boxes.values().next().cloned().unwrap_or_default();
        (bx, b.diagnostics)
    }

    fn blocks(bx: &BuildBox) -> Vec<(BoxPos, &str)> {
        bx.blocks
            .iter()
            .map(|(p, b)| (*p, b.block.as_str()))
            .collect()
    }

    #[test]
    fn set_loops_and_lets_place_blocks() {
        let (bx, d) = one_box(
            "let top = h + 1; for y in 0..h { box.set(0, y, 0, \"oak_log\"); } \
             box.set(0, top, 0, \"lantern\"); box.mark(\"lamp\", 0, top, 0);",
            "h: int = 2",
            0,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            blocks(&bx),
            [
                ((0, 0, 0), "oak_log"),
                ((0, 1, 0), "oak_log"),
                ((0, 3, 0), "lantern")
            ]
        );
        assert_eq!(bx.marks.get("lamp"), Some(&(0, 3, 0)));
        assert_eq!(bx.bounds(), Some(((0, 0, 0), (0, 3, 0))));
    }

    #[test]
    fn while_assignment_if_and_clear() {
        let (bx, d) = one_box(
            "let x = -2; while x <= 2 { if x == 0 { box.set(x, 0, 0, \"stone\"); } \
             else if x > 0 { box.set(x, 1, 0, \"dirt\"); } else { box.set(x, 0, 1, \"sand\"); } \
             x += 1; } box.clear(2, 1, 0);",
            "",
            0,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            blocks(&bx),
            [
                ((-2, 0, 1), "sand"),
                ((-1, 0, 1), "sand"),
                ((0, 0, 0), "stone"),
                ((1, 1, 0), "dirt")
            ]
        );
        assert_eq!(bx.bounds(), Some(((-2, 0, 0), (1, 1, 1))));
    }

    #[test]
    fn real_arithmetic_matches_the_evaluator() {
        // 7 / 2 floors to 3; 0.33 * 0.5 floors to 0.16, so the comparison is true.
        let (bx, d) = one_box(
            "let n = 7 / 2; if 0.33 * 0.5 == 0.16 { box.set(n, 0, 0, \"stone\"); }",
            "",
            0,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(blocks(&bx), [((3, 0, 0), "stone")]);
    }

    #[test]
    fn random_draws_are_keyed_per_iteration_and_seeded() {
        let body = "for x in 0..64 { if chance(0.5) { box.set(x, 0, 0, \"stone\"); } }";
        let (a, _) = one_box(body, "", 1);
        let (b, _) = one_box(body, "", 1);
        assert_eq!(a, b, "same seed, same box");
        let n = a.blocks.len();
        assert!(
            n > 10 && n < 54,
            "each iteration draws separately: {n} of 64"
        );
        let differs = (2..6).any(|s| one_box(body, "", s).0 != a);
        assert!(differs, "the seed changes the draws");
    }

    #[test]
    fn properties_and_params_are_visible() {
        let (bx, d) = one_box(
            "box.set(0, 0, 0, palette.stone); box.set(1, 0, 0, if lit { \"lantern\" } else { \"soul_lantern\" });",
            "lit: bool = true",
            0,
        );
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            blocks(&bx),
            [((0, 0, 0), "cobblestone"), ((1, 0, 0), "lantern")]
        );
    }

    #[test]
    fn endless_while_hits_the_cap() {
        let (_, d) = one_box("let x = 0; while x < 1 { x += 0; }", "", 0);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("ran 10000 times"), "{}", d[0].message);
    }

    #[test]
    fn coordinates_outside_the_box_are_errors() {
        let (_, d) = one_box("box.set(0, 300, 0, \"stone\");", "", 0);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].message.contains("outside the build box"));
    }

    #[test]
    fn runtime_state_uses_its_initial_value() {
        let src = "component lamp(lit: bool = false) -> Prop { fn build(box: Box) { \
                   box.set(0, 0, 0, if lit { \"lantern\" } else { \"soul_lantern\" }); } }\n\
                   component m() { <map title=\"t\"><area><lamp lit={glow}/></area></map> \
                   state glow: bool = true; }";
        let (b, _) = builds_of(src, 0);
        assert!(b.diagnostics.is_empty(), "{:?}", b.diagnostics);
        let bx = b.boxes.values().next().unwrap();
        assert_eq!(blocks(bx), [((0, 0, 0), "lantern")]);
    }
}
