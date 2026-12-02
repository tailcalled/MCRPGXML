# Audit of `late-placement.md` revision 4 (2026-12-02)

Read-only audit against master ac1c754, of what changed since revision 3. **Verdict: workable.**
§6 is feasible and smaller than it looks, as a handle rather than a side table; §1 is mostly
there already; four points need settling first. Line numbers are on ac1c754.

## Blocks

- **B1. Kept blueprints: a handle in `Value`, not a path-keyed side table.** Element values travel
  through code with no key: build locals (`interp.rs:211-215, 536-553`), lists (`eval.rs:259-261`),
  record fields, function arguments, `..rest` (`markup.rs:840-855`), native attrs
  (`markup.rs:771-774`); inherited properties have no instance path (`PropValue.set_at` is `None` for
  defaults). Use `Value::Markup { n, id }` with `id` into an arena of thunks held by the one shared
  expander: `'a` is `&'a Checked`, which outlives `compile_on`; environments are already `Rc`. `Clone`
  stays cheap; `Instance`, `Initial`, `Layout` keep no lifetime. Letting the tree borrow the source
  instead is L (lifetimes everywhere) vs S–M. Gap: `{road}` for a property holding an element places a
  *text* leaf today (`markup.rs:363-389`); the `Node::Expr` arm must place the handle's thunk via
  `pieces(...)` with the placement site's properties (that is also how late expansion works). Keep the
  handle out of `Debug`/`Display` (item ids hash `{:?}`, `items.rs:144-153`; explain goldens).
- **B2. The reference `place` returns has no channel to runtime code**: hooks return nothing, builds
  can't write state, properties are immutable; `Target` is only `Id`/`Ref`/`Inner`
  (`value.rs:83-92`). Options: (a) `place(..., ref: "x")` with a declared `late ref x: T` (or a list)
  the checker resolves in handlers; (b) a runtime `placed` list of the placer's late children; (c) drop
  the claim.
- **B3. Nothing is numbered in "tree order".** Room ids count rooms in path order
  (`script/tree.rs:273-295`), the static stand-in is the first instance in path order
  (`script/mod.rs:462-474`), `T.all` is in source order (`script/mod.rs:738-750`). Late paths sit under
  their placer, so they interleave. Fix: a reserved late path segment and explicit rules at each site
  (rooms: originals first, late ones offset; statics prefer originals; `records_of` and the report put
  late records last); the probe test asserts original numbering is unchanged.

## Decide

- **D1.** `contents`-root placers: §4 says `at` is in the placer's local frame, §5 gives the kept
  node no box, §3's hooks set an own footprint it doesn't have. Either no hooks/`place` on such
  components (an error), or they use the nearest placed ancestor's frame.
- **D2.** "Always keep a node" costs more than it buys: a new `Thing` variant (24 container sites,
  `fit_containers`, terrain units, overlaps, frames) or skipping it in `Tree::new` boxes (it would
  change `own_box`, regions and click boxes). Script already uses the *instance* tree for parents.
  Recommend: late nodes under the nearest placed ancestor; the spill stays as is.
- **D3.** Two options named "overflow" (§3 layout hook: error/visible/clip; §7 late placements:
  drop/override/error). Rename one.
- **D4.** The road style's reserved per-area instance (read by the terrain) should *be* the road's
  placer, else random params draw differently for the terrain's copy and the build's. It isn't in
  `Placed` (the late phase walks this side store too); its frame is the world frame, against §4's local
  frame and `BOX_LIMIT` 256 (`interp.rs:63`).
- **D5.** "Same placement" for the placement check: arena ids differ per look, comparing source plus
  captured environment gives false errors; compare the expanded subtrees ignoring paths (bags restored
  around looks). Name the read by searching one-digit changes from the initial look.
- **D6.** Measure and layout hooks reading runtime state: an error (or per look, reserving the
  largest, like `switch`).
- **D7.** Late buildings have no terrain site: no levelled entrance. Floor at the highest ground under
  the walls + `lift`, plinth filled down, no dig or `drop_windows`; entrance steps or not. They need a
  Measurer after layout fed by the appended `Builds`.

## Details

- `along`: in `PLACEMENT` (`layout/mod.rs:509`), read by `add_defaults`, declared at `prelude.rml:86`.
- One expander: `Expansion::finish` drops it (`expand/mod.rs:350-379`), `Builder::with_bags` starts a
  fresh one (losing `static_inits` and the `count` cap); keep it in `Expansion<'a>` and lend it to
  builds, layout (one trait for attachments and hooks), the late phase, then hand its bags to the script.
- Hooks inside `two_pass` and building attempts run twice: `checkpoint`/`rewind` must cover their bags
  and pending `place` requests.
- Hooks go in `items_of`'s component arms (`layout/mod.rs:773-879`): the measure hook grows `Item.size`
  after the kids are measured; the layout hook sets the packed block's offset and turn. Layout measures
  and arranges in one bottom-up pass, so both work in local coordinates (matches §3).
- `clip`: realize has none; ~16 write sites; needs an inherited world-space box on `Placed`, checked
  where `touch`/`set` write; entities, footings, click boxes need their own rule; terrain still levels
  under clipped children; `visible` still trips `check_overlaps`.
- Positioned builds run after `t.settle` (`compile.rs:574`), walking `children`, `cases` and the
  per-area road instances; a build that only places has no extent (`Builds::frame` → `None`): take the
  frame from its laid-out box.
- §1: ground = `terrain::build` + `settle` (heights, profile, water, forest wall, barriers, `occupied`,
  settle/dig); filler = `paint` inside realize (trees, ground cover, `seal`), reading only ground grids
  and the painted world. No ground step depends on filler output. Remaining: mark late footprints
  (hidden cases too) in `shaped.occupied` after the splice (needs `&mut` terrain; `ground: &dyn
  Ground` is held across `compile.rs:557-575`). Describe the filler as realize's paint step.
- Compile-time child reads: the `Builder` needs the instance tree; compile-time member access to an
  element value's params; `for c in children` (reuse `param_elements`); a record param holding an
  element returns the handle; checker permissions. Reading a blueprint's params = expanding a prototype
  against a restored bags snapshot.
- Records aren't listed among what may be placed; say so. BACKLOG "Builds that adapt to their markup"
  is superseded by §3 (`at=` on a component's own build marks can stay; builds still run first).
- Late subtrees across rounds: one `OnceCell<Vec<Instance>>` per round (fixed array up to the cap), so
  earlier rounds are borrowed while the next is added.

## Sizes (lines)

Handle S–M 300–600; compile-time child reads M 400–800; §1 XS 50–100; measure + layout hooks M
500–900; `clip` S–M 200–400; positioned build 500–1,000; `place` + requests + frames + `size` S–M
300–500; returned references S–M (B2); late buildings M 300–600; §5 items S each; `contents` node S if
dropped, M if kept. Audit 3's late-core and road-style totals otherwise stand.
