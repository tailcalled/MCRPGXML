//! Reactive blocks: what changes in the world when a reactive `{% if %}` shows another case or
//! a reactive build is built another way (LANGUAGE.md §9; docs/SCRIPT.md, "Reactive blocks").
//!
//! Realize draws every variant of each unit ([`crate::switches`]: an outermost switch with
//! blocks, or a reactive build outside every switch) into the room layout reserved for it, and
//! keeps the cells each variant would have where any of them drew ([`Drawn`]). [`diff`] turns
//! that into a [`Swap`]: the positions where some variant differs from the initial world, and
//! each distinct *result* (variants that look alike share one). The runtime places one
//! structure template per (result, chunk): every changed position of that chunk with the
//! result's block, air included, so placing a result's templates gives that result's world
//! from any other (idempotent, order-free). Positions that never change aren't listed, and
//! `place template` leaves unlisted positions alone.
//!
//! Pure: positions are sorted, results are numbered in variant order.

use std::collections::BTreeMap;

use crate::expand::Path;
use crate::nbt::Compound;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::version::block_states::holds_water;
use crate::version::structure::{TemplateBlock, may_waterlog, template};
use crate::world::{BlockEntity, BlockPos, BlockState, WorldError};

/// A swap placing more blocks than this is a warning: a change of about 10k blocks in one tick
/// is expected to be a visible hitch (tens of milliseconds; docs/research/rpg-runtime.md §4,
/// unmeasured), though only the loaded chunks change at once. One placing more than
/// [`crate::limits::SWAP_BLOCKS`] is an error: ten times the hitch, and its templates take
/// megabytes. Something that large is terrain shape or a whole area, which isn't reactive
/// (LANGUAGE.md §9).
pub const WARN_BLOCKS: usize = 10_000;

/// Blocks per part of [`SwapReport::looks`]: one `execute` with a chain of 1600 `if block`s
/// overflows the server's stack while parsing (seen on the 26.3 server: `StackOverflowError`
/// in `CommandDispatcher.parseNodes`, which recurses once per argument).
pub const LOOK_PART: usize = 64;

/// A block with its block entity.
#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub state: BlockState,
    pub entity: Option<BlockEntity>,
}

/// Which unit a swap belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    /// A switch, by index in [`crate::switches::Switches::list`]. Variant `k` is case `k`; the
    /// number of cases is "no case holds".
    Switch(usize),
    /// A reactive build, by index in [`crate::switches::Switches::builds`]. Variant `k` is the
    /// combination of its reads ([`crate::build::Variants`]).
    Build(usize),
}

/// What realize drew for one unit.
#[derive(Debug, Default)]
pub struct Drawn {
    /// The initial world at every position any variant drew.
    pub base: BTreeMap<BlockPos, Cell>,
    /// Each variant's cells where it drew (and where the initial variant drew); `None` for the
    /// initial variant and for variants drawn exactly like it.
    pub variants: Vec<Option<BTreeMap<BlockPos, Cell>>>,
}

/// The blocks of one unit that change at runtime.
#[derive(Clone, Debug)]
pub struct Swap {
    pub unit: Unit,
    /// The switch's or the build's path.
    pub path: Path,
    pub span: Span,
    /// How many variants the unit has, and which is initial.
    pub variants: usize,
    pub initial: usize,
    /// The result each variant shows.
    pub result_of: Vec<usize>,
    /// Every position some variant changes, sorted.
    pub positions: Vec<BlockPos>,
    /// `results[r][i]`: the cell at `positions[i]` in result `r`.
    pub results: Vec<Vec<Cell>>,
    /// `dry[r]`: the positions (indices into `positions`, sorted) where result `r` has a block
    /// that can hold water but doesn't, and that `place template` may fill with water anyway:
    /// some look has water there or beside it (`version::structure::may_waterlog`). The
    /// runtime sets them again after placing the template (`version::structure::set_strict`).
    pub dry: Vec<Vec<usize>>,
}

/// The changed positions of a swap in one chunk column, and the template box around them.
#[derive(Clone, PartialEq, Debug)]
pub struct Piece {
    pub chunk: (i32, i32),
    /// The template's origin (its lowest corner) and size.
    pub min: BlockPos,
    pub size: [i32; 3],
    /// Indices into [`Swap::positions`].
    pub cells: Vec<usize>,
}

impl Piece {
    /// A name for the piece inside its swap (`c3_-2`).
    pub fn name(&self) -> String {
        format!("c{}_{}", self.chunk.0, self.chunk.1)
    }
}

/// The swap of a unit from what realize drew: changed positions, results, and which variant
/// shows which. `variants` must have one entry per variant (the initial one `None`).
/// `water_at` says whether the world holds a water source at a position the unit doesn't
/// change (for [`Swap::dry`]).
pub fn diff(
    unit: Unit,
    path: Path,
    span: Span,
    initial: usize,
    drawn: &Drawn,
    water_at: &dyn Fn(BlockPos) -> bool,
) -> Swap {
    let cell_of = |v: usize, p: &BlockPos| -> &Cell {
        drawn.variants[v]
            .as_ref()
            .and_then(|m| m.get(p))
            .unwrap_or(&drawn.base[p])
    };
    let n = drawn.variants.len();
    let positions: Vec<BlockPos> = drawn
        .base
        .keys()
        .filter(|p| (0..n).any(|v| v != initial && *cell_of(v, p) != drawn.base[*p]))
        .copied()
        .collect();
    let mut results: Vec<Vec<Cell>> = Vec::new();
    let mut result_of = Vec::with_capacity(n);
    for v in 0..n {
        let cells: Vec<Cell> = if v == initial {
            positions.iter().map(|p| drawn.base[p].clone()).collect()
        } else {
            positions.iter().map(|p| cell_of(v, p).clone()).collect()
        };
        let r = match results.iter().position(|r| *r == cells) {
            Some(r) => r,
            None => {
                results.push(cells);
                results.len() - 1
            }
        };
        result_of.push(r);
    }
    let dry = dry_cells(&positions, &results, water_at);
    Swap {
        unit,
        path,
        span,
        variants: n,
        initial,
        result_of,
        positions,
        results,
        dry,
    }
}

/// [`Swap::dry`]: per result, the dry waterloggable blocks that `place template` may fill,
/// because some look (any result, or the world outside the unit) has a water source there or
/// at a position the command looks at beside it.
fn dry_cells(
    positions: &[BlockPos],
    results: &[Vec<Cell>],
    water_at: &dyn Fn(BlockPos) -> bool,
) -> Vec<Vec<usize>> {
    let index: BTreeMap<BlockPos, usize> =
        positions.iter().enumerate().map(|(i, p)| (*p, i)).collect();
    let wet = |p: BlockPos| match index.get(&p) {
        Some(&i) => results.iter().any(|r| holds_water(&r[i].state)),
        None => water_at(p),
    };
    results
        .iter()
        .map(|r| {
            (0..positions.len())
                .filter(|&i| may_waterlog(&r[i].state, positions[i], &wet))
                .collect()
        })
        .collect()
}

impl Swap {
    /// Whether anything changes at all.
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// The changed positions by chunk column, in chunk order.
    pub fn pieces(&self) -> Vec<Piece> {
        let mut by_chunk: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        for (i, p) in self.positions.iter().enumerate() {
            by_chunk
                .entry((p.x.div_euclid(16), p.z.div_euclid(16)))
                .or_default()
                .push(i);
        }
        by_chunk
            .into_iter()
            .map(|(chunk, cells)| {
                let ps = cells.iter().map(|&i| self.positions[i]);
                let lo = ps
                    .clone()
                    .fold(BlockPos::new(i32::MAX, i32::MAX, i32::MAX), |a, p| {
                        BlockPos::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z))
                    });
                let hi = ps.fold(BlockPos::new(i32::MIN, i32::MIN, i32::MIN), |a, p| {
                    BlockPos::new(a.x.max(p.x), a.y.max(p.y), a.z.max(p.z))
                });
                Piece {
                    chunk,
                    min: lo,
                    size: [hi.x - lo.x + 1, hi.y - lo.y + 1, hi.z - lo.z + 1],
                    cells,
                }
            })
            .collect()
    }

    /// The template of result `r` in `piece`.
    pub fn template(&self, piece: &Piece, r: usize) -> Result<Compound, WorldError> {
        let blocks: Vec<TemplateBlock<'_>> = piece
            .cells
            .iter()
            .map(|&i| {
                let p = self.positions[i];
                let c = &self.results[r][i];
                TemplateBlock {
                    pos: [p.x - piece.min.x, p.y - piece.min.y, p.z - piece.min.z],
                    state: &c.state,
                    entity: c.entity.as_ref(),
                }
            })
            .collect();
        template(piece.size, piece.min, &blocks)
    }

    /// Templates the swap needs: one per result and piece.
    pub fn templates(&self) -> usize {
        self.results.len() * self.pieces().len()
    }
}

/// What the build report says about each swap.
#[derive(Clone, PartialEq, Debug)]
pub struct SwapReport {
    pub path: String,
    /// "if" (a reactive `{% if %}`) or "build" (a reactive build).
    pub kind: &'static str,
    pub variants: usize,
    pub results: usize,
    /// Blocks a change places.
    pub blocks: usize,
    pub chunks: usize,
    pub templates: usize,
    /// The first changed position, and its block in each result (for tests and the smoke
    /// test's `{swap:...}`).
    pub probe: Option<(BlockPos, Vec<String>)>,
    /// Per result, `execute` conditions that hold when every changed position shows that
    /// result with its whole state (`if block <pos> <state> if block ...`), in parts of at most
    /// [`LOOK_PART`] blocks separated by ` | `: the smoke test's `{swaplook:...}`.
    pub looks: Vec<String>,
}

impl SwapReport {
    pub fn new(s: &Swap) -> SwapReport {
        SwapReport {
            path: s.path.to_string(),
            kind: match s.unit {
                Unit::Switch(_) => "if",
                Unit::Build(_) => "build",
            },
            variants: s.variants,
            results: s.results.len(),
            blocks: s.positions.len(),
            chunks: s.pieces().len(),
            templates: s.templates(),
            probe: s.positions.first().map(|p| {
                (
                    *p,
                    s.results.iter().map(|r| r[0].state.to_string()).collect(),
                )
            }),
            looks: s
                .results
                .iter()
                .map(|r| {
                    let conds: Vec<String> = s
                        .positions
                        .iter()
                        .zip(r)
                        .map(|(p, c)| {
                            let s = crate::version::block_states::full(&c.state);
                            format!("if block {} {} {} {s}", p.x, p.y, p.z)
                        })
                        .collect();
                    conds
                        .chunks(LOOK_PART)
                        .map(|c| c.join(" "))
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .collect(),
        }
    }
}

/// The size budget: a warning for a swap over [`WARN_BLOCKS`], an error over the limit.
pub fn budget(swaps: &[Swap]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for s in swaps {
        let n = s.positions.len();
        let what = match s.unit {
            Unit::Switch(_) => "this reactive `{% if %}`",
            Unit::Build(_) => "this build, which reads runtime state,",
        };
        let note = format!(
            "{n} blocks in {} chunk(s); only decor, light, water and blocks inside sites should depend on runtime state (LANGUAGE.md §9)",
            s.pieces().len()
        );
        let max_blocks = crate::limits::get(crate::limits::SWAP_BLOCKS);
        if n > max_blocks {
            out.push(
                Diagnostic::error(
                    s.span,
                    format!(
                        "{what} changes {n} blocks when the state changes; at most {max_blocks} can swap"
                    ),
                )
                .note(note),
            );
        } else if n > WARN_BLOCKS {
            out.push(
                Diagnostic::warning(
                    s.span,
                    format!(
                        "{what} changes {n} blocks when the state changes (more than {WARN_BLOCKS}: the game may stutter for a moment)"
                    ),
                )
                .note(note),
            );
        }
    }
    out
}

/// Blocks that change by themselves: a warning for a swap that places one (unwaxed copper).
/// The game ages such a block while its chunk ticks, so the world stops showing the look the
/// unit placed: `copper_bulb[lit=true]` becomes `exposed_copper_bulb[lit=true]`, and every
/// change of the state then swaps in a fresh block next to aged ones. The waxed twin looks
/// the same and never ages.
pub fn weathering(swaps: &[Swap]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for s in swaps {
        // Distinct ids, sorted (deterministic output).
        let aging: std::collections::BTreeMap<String, String> = s
            .results
            .iter()
            .flatten()
            .filter_map(|c| {
                let id = crate::version::families::base(c.state.id());
                crate::version::families::unweathering_of(id).map(|w| (id.to_string(), w))
            })
            .collect();
        let Some((id, waxed)) = aging.iter().next() else {
            continue;
        };
        let what = match s.unit {
            Unit::Switch(_) => "this reactive `{% if %}`",
            Unit::Build(_) => "this build, which reads runtime state,",
        };
        let others = if aging.len() > 1 {
            format!(
                " (and {})",
                aging
                    .keys()
                    .skip(1)
                    .map(|k| format!("`{k}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            String::new()
        };
        out.push(
            Diagnostic::warning(
                s.span,
                format!(
                    "{what} places `{id}`{others}, which ages by itself (copper turns green over time), so the blocks stop matching the state they show; use `{waxed}`"
                ),
            )
            .note("a waxed copper block looks the same and never ages"),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(id: &str) -> Cell {
        Cell {
            state: BlockState::new(id),
            entity: None,
        }
    }

    fn span() -> Span {
        Span {
            file: crate::syntax::FileId(0),
            start: 0,
            end: 0,
        }
    }

    /// A lamp (one block) that is a soul lantern initially and a lantern lit; a cobweb that
    /// goes; a stone that no variant changes.
    fn drawn() -> Drawn {
        let p = |x, y, z| BlockPos::new(x, y, z);
        let base: BTreeMap<_, _> = [
            (p(0, 70, 0), cell("soul_lantern")),
            (p(17, 70, 0), cell("cobweb")),
            (p(1, 70, 0), cell("stone")),
        ]
        .into_iter()
        .collect();
        let lit: BTreeMap<_, _> = [
            (p(0, 70, 0), cell("lantern")),
            (p(17, 70, 0), cell("air")),
            (p(1, 70, 0), cell("stone")),
        ]
        .into_iter()
        .collect();
        Drawn {
            base,
            // Variants 1 and 2 look alike.
            variants: vec![None, Some(lit.clone()), Some(lit)],
        }
    }

    #[test]
    fn the_diff_lists_changed_positions_and_distinct_results() {
        let s = diff(
            Unit::Build(0),
            Path::default(),
            span(),
            0,
            &drawn(),
            &|_| false,
        );
        assert_eq!(
            s.positions,
            [BlockPos::new(0, 70, 0), BlockPos::new(17, 70, 0)]
        );
        assert_eq!(s.result_of, [0, 1, 1]);
        assert_eq!(s.results.len(), 2);
        assert_eq!(s.results[1][0].state.id(), "minecraft:lantern");
        assert_eq!(s.results[1][1].state.id(), "minecraft:air");
        // Two chunk columns, one template per result in each.
        let pieces = s.pieces();
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].name(), "c0_0");
        assert_eq!(pieces[1].name(), "c1_0");
        assert_eq!(pieces[1].min, BlockPos::new(17, 70, 0));
        assert_eq!(pieces[1].size, [1, 1, 1]);
        assert_eq!(s.templates(), 4);
        let r = SwapReport::new(&s);
        assert_eq!(r.blocks, 2);
        assert_eq!(
            r.probe,
            Some((
                BlockPos::new(0, 70, 0),
                vec!["minecraft:soul_lantern".into(), "minecraft:lantern".into()]
            ))
        );
    }

    #[test]
    fn dry_blocks_that_held_water_or_stand_by_it_are_noted_per_look() {
        // A flooded step (waterlogged stairs, water above) that drains (dry stairs, air), and a
        // fence beside the world's own water that a variant puts up dry.
        let p = |x, y, z| BlockPos::new(x, y, z);
        let state = |s: &str| Cell {
            state: BlockState::parse(s).unwrap(),
            entity: None,
        };
        let base: BTreeMap<_, _> = [
            (p(0, 60, 0), state("stone_brick_stairs[waterlogged=true]")),
            (p(0, 61, 0), state("water")),
            (p(5, 60, 0), state("air")),
        ]
        .into_iter()
        .collect();
        let drained: BTreeMap<_, _> = [
            (p(0, 60, 0), state("stone_brick_stairs")),
            (p(0, 61, 0), state("air")),
            (p(5, 60, 0), state("oak_fence")),
        ]
        .into_iter()
        .collect();
        let d = Drawn {
            base,
            variants: vec![None, Some(drained)],
        };
        let pond = p(6, 60, 0);
        let s = diff(Unit::Build(0), Path::default(), span(), 0, &d, &|q| {
            q == pond
        });
        assert_eq!(s.positions, [p(0, 60, 0), p(0, 61, 0), p(5, 60, 0)]);
        // Flooded: nothing dry to keep dry. Drained: the step and the fence.
        assert_eq!(s.dry, [vec![], vec![0, 2]]);
        // Without the pond, the fence is safe.
        let s = diff(Unit::Build(0), Path::default(), span(), 0, &d, &|_| false);
        assert_eq!(s.dry, [vec![], vec![0]]);
    }

    #[test]
    fn a_unit_whose_variants_look_alike_changes_nothing() {
        let mut d = drawn();
        d.variants = vec![None, Some(d.base.clone())];
        let s = diff(Unit::Build(0), Path::default(), span(), 0, &d, &|_| false);
        assert!(s.is_empty());
        assert_eq!(s.result_of, [0, 0]);
        assert!(budget(&[s]).is_empty());
    }

    /// The gallery's bulb (`copper_bulb`, lit when the state is true) warns; its waxed twin and
    /// a unit without copper don't.
    #[test]
    fn unwaxed_copper_in_a_swap_warns() {
        let bulb = |unlit: &str, lit: &str| {
            let p = BlockPos::new(0, 70, 0);
            Drawn {
                base: [(p, cell(unlit))].into_iter().collect(),
                variants: vec![None, Some([(p, cell(lit))].into_iter().collect())],
            }
        };
        let swap = |d: &Drawn| diff(Unit::Build(0), Path::default(), span(), 0, d, &|_| false);
        let d = weathering(&[swap(&bulb("copper_bulb", "copper_bulb[lit=true]"))]);
        assert_eq!(d.len(), 1);
        assert!(!d[0].is_error());
        assert!(d[0].message.contains("`copper_bulb`"), "{d:?}");
        assert!(d[0].message.contains("use `waxed_copper_bulb`"), "{d:?}");
        let waxed = bulb("waxed_copper_bulb", "waxed_copper_bulb[lit=true]");
        assert!(weathering(&[swap(&waxed)]).is_empty());
        assert!(weathering(&[swap(&drawn())]).is_empty());
    }

    #[test]
    fn big_swaps_warn_and_huge_ones_fail() {
        let mut s = diff(
            Unit::Switch(0),
            Path::default(),
            span(),
            0,
            &drawn(),
            &|_| false,
        );
        s.positions = (0..WARN_BLOCKS as i32 + 1)
            .map(|i| BlockPos::new(i % 16, 70 + i / 256, (i / 16) % 16))
            .collect();
        let d = budget(std::slice::from_ref(&s));
        assert_eq!(d.len(), 1);
        assert!(!d[0].is_error());
        s.positions = (0..crate::limits::SWAP_BLOCKS.default as i32 + 1)
            .map(|i| BlockPos::new(i % 16, 70 + i / 256, (i / 16) % 16))
            .collect();
        let d = budget(&[s]);
        assert!(d[0].is_error(), "{d:?}");
    }
}
