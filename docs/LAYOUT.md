# Build, layout and realize (v0)

`rmlc build <file> --out <dir> [--seed N]` takes a map from source to a world folder that loads
on the 26.3 server. This file is about the stages after expansion: running `build` scripts,
layout v0, and realizing blocks. `docs/LANGUAGE.md` §8 is the design; where this file and the
design disagree, the design wins and the question is listed at the end.

```
expand ─► initial state (reactive.rs) ─► build scripts (build.rs, expand/interp.rs)
       ─► layout (layout/) ─► realize (realize.rs) ─► world folder + datapack (compile.rs)
```

Every stage is pure and seeded by tree path; `compile::write` is the only step that touches the
disk. A stage with errors stops the pipeline and reports all of them.

## The initial state (the reactive seam)

The reactive stage (LANGUAGE.md §9) will build the world once per combination of the state its
reactive values read. It doesn't exist yet, so everything after expansion sees **one** variant,
the initial state, from `reactive::Initial`:

- a component's `state` reads its initial value (per instance);
- a quest's `started`/`active` is its `active` attribute; `done` (of quests and steps) is false;
- anything else (entity health, `party.has(...)`) has no initial value; a condition reading it
  counts as false;
- a `Switch` (reactive `{% if %}`) becomes the children of its first case that holds.

So `<lamp_post lit={lamp_lit}/>` builds unlit, and the tiny garden's `{% if gloom > 0.5 %}`
cobweb is there (gloom starts at 0.8). Replacing `Initial` with one lookup per state combination
should be the only change the later stages need.

## `build` scripts

`fn build(box: Box)` runs at compile time in the instance's own box: (0, 0, 0) is the bottom
centre. The interpreter (`expand/interp.rs`) runs statements; expressions go through the
expansion evaluator, so `real` arithmetic, `~`, `|` and `chance` behave exactly as they do in
attributes.

- Statements: `let`, assignment (`=`, `+=`, `-=`) to `let` and loop variables, `if`/`else if`/
  `else`, `for` over a range or list, `while`, `return`, and expression statements.
- The `Box` API: `box.set(x, y, z, block)` (a registry-checked block, states allowed),
  `box.clear(x, y, z)` (removes a block the build placed), `box.mark(name, x, y, z)`.
  `box.size` needs `stretch`, which layout doesn't support yet (an error says so). There is no
  `box.light` in the prelude yet.
- Errors: runtime-only statements (`wait`, `emit`, dialogue, `choose`, ...), calls to the
  component's own functions, assigning to params or state, values that can't be known at compile
  time, coordinates outside ±256.
- Caps: 10 000 iterations per loop, 1 000 000 statements and 200 000 blocks per build.
- Randomness: keyed by the instance's path, then `build@<offset of the expression in the body>`,
  then the loop indices (`/y=3`, `/while@40=2`), then the operator's offset. Every placed lamp
  builds its own way, each loop iteration draws separately, and editing another element never
  changes this one.

The footprint is the bounding box of the placed blocks; the marks are kept (in world
coordinates after realize: `Realized::marks`, and in the build report).

## Layout v0

Two passes, as §8 says. **Measure** (bottom-up) gives every spatial instance a footprint and
puts its children at offsets inside it. **Place** (top-down) turns offsets into world
positions. Everything is axis-aligned and nothing is rotated.

Leaves: a vanilla block is 1×1×1, an entity 1×2×1, a `build` prop its bounding box, a marker
(below) 1×2×1. Items, quests, steps, rewards, drops, trades, lore and pages take no space.

| Element | Layout |
|---|---|
| `<map>` | `route`: its children one after another eastwards (+x), joined by 6 to 12 blocks of connecting road; each area's road jogs up to 10 blocks north or south of the previous one, and the connector eases between them. The road always advances east, so it never crosses itself. |
| `<area>` | `route` (below) |
| `<group>` (and a `{% pick %}`'s chosen branch, which leaves no node) | `contents`: the children join the parent's layout. `<group layout="...">` arranges them itself. |
| `layout="scatter"` | random spots with a free block between, in a square that grows until they fit (8 growths at most) |
| `layout="grid"` | equal cells in a square-ish grid; `spacing` free blocks between cells, `jitter` moves each child up to that many blocks inside its cell |
| `layout="stack"` | on top of each other, centred |
| `anchor`, `split`, `cluster`, `overlay` (and `<room>`, `<floor>`, which default to the first two) | not implemented: children packed in rows, one warning per layout |
| a component instance | its root element (one child: the component is the item, so its `side` counts) |
| a placeholder component | its children packed in rows next to a marker, inside a one-block margin; at least `size` (and `length` along x) if given |
| `<spawner>`, `<pickup>` | a marker naming what they hold (runtime machinery comes with the script compiler) |

**An area** is `length` blocks along its road (x) by a width (z) that fits its children; the road
(3 wide) runs along its middle. Its children are:

- **along the road**, in source order: children with `side` (the route heads east, so `left` is
  north, `right` south, `center` and `across` on the road), and unsided children that are
  containers (sites, placeholders, nested areas), alternating left and right. Each starts no
  earlier than the one before it; consecutive things on one side keep 2 blocks apart, and
  `center`/`across` take the whole width;
- **anchored**: loose props (blocks, `build` props, entities) with `at="center"` (beside the road
  at mid-length), `"edge"` or `"corner"`, at the free spot nearest that place;
- **scattered**: other loose props, at random free spots off the road, a block apart.

Without `length`, an area is as long as its road children need, and at least long enough for its
loose props (it grows by a quarter while they don't fit, 8 times at most). With `length`, the
width grows instead. Too little room is an error saying how much is missing ("3 thing(s) along
this area's road need 11 blocks of length, but `length` is 6: 5 missing"), except when the
misfit involves a placeholder, whose size is only a stand-in: then it's a warning and the area
grows. A final check reports any overlap of two leaves as a layout bug.

**The ground** is behind `layout::ground::Ground` (`stand_y`, `paint`). The stand-in,
`FlatGround`, is grass at y 64 over dirt and stone, gravel roads, and a two-block stone brick
wall 8 blocks outside everything, so nobody walks off into the void. The terrain engine
(`docs/proposals/terrain.md`) replaces it.

**Spawn** is on the road at the start of the route, facing east.

## Realize

In order: the ground and every road; each area's `biome` (filled over its footprint); a carpet
outline in the marker's colour around each placeholder that reserves space; then the leaves:

- vanilla blocks (block states as written). Containers get their item children (vanilla items
  with `count`, `name` and `<lore>`; item components as their root item, with the use's
  `count`; at most the container's slots, counts clamped to 1..64); signs get an empty waxed sign;
  other blocks can't hold items (a warning);
- `build` output, with an empty block entity on any container or sign it placed;
- entities: `name` (shown), `ai={false}` (no AI, invulnerable), `silent`, always persistent,
  tagged with the map's namespace, UUIDs keyed by path;
- **markers** for placeholders: a wool block in a colour fixed per component name, with a sign
  on top (both faces) reading `<name>` and the placeholder's text children, so they show up
  in-game and in renders.

The datapack has one load function (`#minecraft:load`) that sets `#loaded` in the objective
`<namespace>.state` to 1. Handlers aren't compiled yet. The namespace is the map component's
name.

`rmlc build` prints `KEY=value` lines (spawn, the road block under it, the ground's extent, the
datapack, and the first block, container, `build` prop, entity and marker drawn) for
`scripts/smoke-test.sh --map FILE`, and a summary of the areas on stderr.

## What `examples/tiny` becomes (seed 0)

Two areas on one road, 10 blocks apart: the garden (24 × 13, its `length` 24 picked from
`20~30`) with two hay bales, the cobweb, the chest the `{% pick %}` chose and the unlit lamp post
(5 tall) scattered off the road, and the crossroads (11 × 13) with its sign and the 7-tall lamp
post. The ground runs 8 blocks past both. The lamplighter map builds too: 5 areas over about
600 × 120 blocks, about a hundred markers, a few real blocks, lamp columns and villagers.

## Tests

- `build.rs`: the interpreter (loops, `while` with assignment, `if` chains, `clear`, `mark`,
  fixed-point arithmetic matching the evaluator, per-iteration seeded draws, the loop cap, the
  box limit, runtime params at their initial value).
- `layout/tests.rs`: no overlaps and every leaf inside its area (several seeds); areas in route
  order and a road that only advances east; sided children keep order and sides; scattered props
  stay off the road; build props measured from their blocks; determinism and seeding; editing one
  element leaves the others in place; "missing" errors; placeholder markers and warnings;
  reactive `{% if %}` at its initial case; grid and stack.
- `tests/build_examples.rs`: tiny builds byte-identically twice (and differs by seed), its report
  matches the world; the lamplighter map builds without errors, mostly as markers.
- `scripts/smoke-test.sh --map examples/tiny/map.rml` loads the build on the real server and
  checks the datapack, the road at spawn, heightmaps, and the reported block, container, build
  prop, entity and marker.

## Limits (v0)

- Flat ground; `edge`, `relief`, `water`, `underground`, `approach` and `path` are ignored.
- No rotation: builds, signs and buildings all face the same way, whatever side of the road.
- Nested areas sit beside the road like any other child; nothing connects them (no side path).
- Only the initial state is laid out and drawn; a reactive build or `{% if %}` that changes size
  can overlap its neighbours in another state.
- `at` only knows `center`, `edge` and `corner`, and only for loose props in an area.
- Written books get no pages; villagers no profession; spawners and pickups are markers.

## Open questions

Each with the narrowest reading implemented now.

1. **Unsided children of an area.** §8 says children follow the route "with `side`", but most
   children in the examples have none. Implemented: containers alternate left/right along the
   road; loose props (blocks, build props, entities) are scattered off it. Should the default be
   one side, alternating for everything, or scatter for everything?
2. **`at` names things that don't exist yet.** The examples use `at="altar"`, `"hearth"`,
   `"anvil"`, `"bed"`, `"road_exit"`, `"behind"`, `"floor"`: spots inside other elements. A
   natural reading is that `at` names a `box.mark` or a child `ref` of the container, with
   `center`/`edge`/`corner`/`wall`/`door` as built-in spots. Implemented: only the three
   geometric ones, in areas.
3. **Orientation.** Layout never rotates, so a build can't know which way the road is (a sign
   or door facing the road needs it). Options: layout rotates the box (and block states) so its
   -z side faces the road; or `build` gets a `facing` param. Which?
4. **Reactive footprints.** Builds and `{% if %}`s are measured in their initial state. §9 wants
   both variants built; layout should reserve the union (EXPANSION.md question 12). Is the union
   right, or should a reactive subtree be required to keep its footprint?
5. **`overlay` and "no overlaps".** `overlay` gives every child the whole footprint (`dead_orchard`:
   a fence, a grid of trees and a scatter of hay in one space). That contradicts "no overlaps"
   unless later children treat earlier ones' blocks as obstacles. Proposal: overlay children are
   laid out in order, each avoiding what the earlier ones placed. Not implemented (packed).
6. **`side` on a `contents` group.** `<group side="left">...</group>` adds nothing to the world,
   so its children join the parent's layout; does its `side` (or `at`) apply to each of them?
   Implemented: ignored.
7. **`length` on things that aren't areas** (`<tunnel length=...>`, `<causeway length=...>`,
   `<wisp_trail length=...>`): implemented as the placeholder's extent along x, which matches
   "the length of road it takes". Confirm that `length` is always "extent along the parent's
   route".
8. **`box.clear`** removes a block the build placed. Once terrain exists, a build may want to
   carve (a tunnel mouth, a cellar): should `clear` place air over the terrain instead, or should
   carving be its own call?
