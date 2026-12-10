# Build, layout and realize (v0)

`rmlc build <file> --out <dir> [--seed N]` takes a map from source to a world folder that loads
on the 26.3 server. This file is about the stages after expansion: running `build` scripts,
layout v0, and realizing blocks. `docs/LANGUAGE.md` §8 is the design; where this file and the
design disagree, the design wins and the question is listed at the end.

```
expand ─► initial state (reactive.rs) ─► build scripts (build.rs, expand/interp.rs)
       ─► layout (layout/) ─► terrain (terrain/) ─► late placement (late/)
       ─► realize (realize.rs) ─► world folder + datapack (compile.rs)
```

Every stage is pure and seeded (layout by tree path, random expressions by shuffle bags in
traversal order: docs/EXPANSION.md, "Randomness"); `compile::write` is the only step that touches the
disk. A stage with errors stops the pipeline and reports all of them.

## The initial state (the reactive seam)

The reactive stage (LANGUAGE.md §9) will build the world once per combination of the state its
reactive values read. It doesn't exist yet, so everything after expansion sees **one** variant,
the initial state, from `reactive::Initial`:

- a component's `state` reads its initial value (per instance);
- a quest's `started`/`active` is its `active` attribute; `done` (of quests and steps) is false;
- anything else (entity health, `party.has(...)`) has no initial value; a condition reading it
  counts as false;
- a `Switch` (reactive `{% if %}`) becomes the children of its first case that holds
  (`Initial::children`, `Initial::case`). Layout still measures every case, to reserve room
  for the largest ("Reactive footprints").

So `<lamp_post lit={lamp_lit}/>` builds unlit, and the tiny garden's `{% if gloom > 0.5 %}`
cobweb is there (gloom starts at 0.8). Replacing `Initial` with one lookup per state combination
should be the only change the later stages need.

## `build` scripts

`fn build(box: Box)` runs at compile time in the instance's own box: (0, 0, 0) is the bottom
centre, and the build faces **forward**: its front is the -z side (see "Facing" below). The interpreter (`expand/interp.rs`) runs statements; expressions go through the
expansion evaluator, so `real` arithmetic, `~`, `|` and `chance` behave exactly as they do in
attributes.

- Statements: `let`, assignment (`=`, `+=`, `-=`) to `let` and loop variables, `if`/`else if`/
  `else`, `for` over a range or list, `while`, `return`, and expression statements.
- The `Box` API: `box.set(x, y, z, block)` (a registry-checked block, states allowed),
  `box.clear(x, y, z)` (removes a block the build placed), `box.mark(name, x, y, z)`.
  `box.size` needs `stretch`, which layout doesn't support yet (an error says so). There is no
  `box.light` in the prelude yet.
- `place(...)` asks for an element to be placed later ("Late placement", below).
- Of the elements placed in its own markup, a build reads the `pub let`s that don't follow the state
  (`for a in bed.children { ... a.every ... }`), and may loop over markup one of them says is to be
  placed (`for t in a.things { place(t, ...); }`).
- Errors: runtime-only statements (`wait`, `emit`, dialogue, `choose`, ...), calls to the
  component's own functions, assigning to params or state, values that can't be known at compile
  time, coordinates outside ±256.
- Caps: 10 000 iterations per loop, 1 000 000 statements and 200 000 blocks per build.
  A `box.fill` or `box.wall` over more blocks than that is an error before any is made.
- Randomness: shuffle bags, like markup (docs/EXPANSION.md, "Randomness"). Each random
  expression in a `build` body has one bag for the whole map, shared by every placed instance
  and loop iteration, so ten lamps of `3~5` come out 3, 4 and 5 in shuffled rounds. Builds run
  in tree order after expansion, continuing its bags; a reactive build's variants replay the
  initial run's draws.

The footprint is the bounding box of the placed blocks; the marks are kept (in world
coordinates after realize, turned with the build: `Realized::marks`, and in the build report).

**Reactive builds** (`build.rs`): a build whose params or properties read runtime true/false
or enum state (`<lamp_post lit={lamp_lit}/>`) runs once more per combination of their values
(at most 16 combinations, the limit `build_variants`; more is a warning and the rest stay at their
initial value). Its footprint is the union of every run's bounding box (`Builds::extent`); the
blocks kept and drawn are the initial run's, at their place inside that union. Errors any run
meets are reported once. A build that uses any other runtime value (an `int` counter, a `real`,
a true/false value computed from one) is an error, and so are `chance(...)` and `a~b` with
runtime arguments; every variant must make the same random draws as the initial run (the draw
check). docs/SCRIPT.md, "Reactive blocks", "What a build may read". Builds inside every case of
a reactive `{% if %}` run too, so layout can measure every case.

## Layout v0

Two passes, as §8 says. **Measure** (bottom-up) gives every spatial instance a footprint and
puts its children at offsets inside it. **Place** (top-down) turns offsets into world
positions. Everything is axis-aligned; things turn in quarter turns ("Facing", below).

Leaves: a vanilla block is 1×1×1, an entity 1×2×1, a `build` prop its bounding box, a marker
(below) 1×2×1. Items, quests, steps, rewards, drops, trades, lore and pages take no space.

| Element (its default layout) or layout | Layout |
|---|---|
| `<map>` | `route`: its children one after another, starting east (+x), joined by 12 to 24 blocks of connecting road; each area's road jogs up to 14 blocks sideways from the previous one (leaning back toward the line the stretch started on), and the connector eases between them. `<turn>` between areas changes the heading ("Turns"); a self-intersection check runs after layout. `layout` is only `route` (a checker error otherwise: a map needs roads between its areas). |
| `<area>` | `route` (below); inside another area, a side path ("Side paths"); `layout="village"` below |
| `<group>` (and a `{% pick %}`'s chosen branch, which leaves no node) | `contents`: the children join the parent's layout. `<group layout="...">` arranges them itself. |
| `layout="scatter"` | random spots with a free block between, in a square that grows until they fit (8 growths at most) |
| `layout="grid"` | equal cells in a square-ish grid; `spacing` free blocks between cells, `jitter` moves each child up to that many blocks inside its cell |
| `layout="stack"` | on top of each other, centred (on a `<group>`; a build with `<group layout="stack">` markup has its children on top of it) |
| `<building>`, `<wing>` | `building`: measured whole: footprint, floors on top of each other (cellars below), wings, stairs to every floor, then each floor's rooms and each room's furniture; its shell is a leaf (`Thing::Shell`) drawn at realize. Only `building` is allowed here. docs/STRUCTURES.md |
| `<floor>`, `<roof>` | `floor`: the footprint divided into rooms by `weight`, with inner walls and doors (done by the building's layout). Only `floor` is allowed here |
| `<room>` | `room`: its furniture at its spots (next row). Only `room` is allowed here |
| `layout="room"` (`<room>`'s default, `<group layout="room">` (with `size`: a fixed space), a build with `<group layout="room">` markup: a paved place) | things at `wall`, `corner`, `center`, `door`, `behind`, `floor`... of the space, keeping doors and stairs free and connected (docs/STRUCTURES.md) |
| `<area layout="village">` (the standard `village`) | the square in the middle, the rest gathered round it in rings facing it, a short street from it to the gate, a lane from every door, an outline for `walls`; the village turns as a whole to face its road (docs/STRUCTURES.md) |
| `layout="overlay"` | on a build with `<group layout="room">` markup: every child shares its footprint, each avoiding the earlier ones ("Overlay"); elsewhere packed in rows, one warning per layout |
| a component instance | its root element (one child: the component is the item, so its `side` counts; placement attributes on the root element count too). Rooted in a `contents` group (`<group>`), it is as transparent as its root: the group's children join the parent's layout, with the group's and then the component's placement attributes as their defaults |
| a component with markup and `fn build` | its blocks, with its markup children at its marks (`at="hearth"`) or packed beside it |
| a reactive `{% if %}` (`Switch`) | one item: its initial case packed in rows, in a footprint as large as its largest case (see "Reactive footprints") |
| a placeholder component | its children packed in rows next to a marker, inside a one-block margin; at least `size` (and `length` along x) if given |
| `<spawner>` | a marker naming what it holds (runtime machinery comes with the script compiler) |
| `<pickup>` | a one-block entity: an item display with a click box (docs/SCRIPT.md, "Pickups") |

Any other element packs its children in rows (`pack`: not a name `layout=` takes). A test
(`check::layout_table_tests`) reads the rows that give an element's default (`` `<tag>` | `name`: ``)
against `layout::spots::default_layout` and the checker's allowed layouts, here and in
LANGUAGE.md §8.

**An area** is `length` blocks along its road (x) by a width (z) that fits its children; the road
(3 wide unless `road.width` says otherwise: "The road's width") runs through it, each side as wide as its own deepest lane (plus margins; at least 6
blocks), so a village on one side doesn't widen the other (the terrain makes the unused side's
land scenery). `layout` is `route` or `village`; other natives take only the layouts their code
implements (a checker error lists them). Its children are:

- **along the road**, in source order: children with `side` (the route heads east, so `left` is
  north, `right` south, `center` and `across` on the road), and unsided children that are
  containers (sites, placeholders, nested areas), alternating left and right. Each starts no
  earlier than the one before it; consecutive things on one side keep 2 blocks apart, and
  `center`/`across` take the whole width. The road runs straight under what stands on it,
  through its middle row, or along its own road if it has one: a `<group layout="route">` on the
  road runs its road straight, as the parent's road under it (2026-12-10: its road bent on its
  own, and the Lamplighter's hall stood up to a few blocks off the road, past its doorways'
  frame; test `layout::tests::what_stands_on_a_route_group_stands_on_the_road`). A sea stack
  keeps its gap from the road past its ends too (docs/TERRAIN.md, "Sea stacks"). Things `at="road_entry"` go first and things
  `at="road_exit"` last, moved to the very end of the area (2 blocks from its east edge, even
  with a fixed `length`); both stand across the road (`side="across"`) unless they say `side`;
- **anchored**: loose props (blocks, `build` props, entities) with `at="center"` (beside the road
  at mid-length), `"edge"` or `"corner"`, at the free spot nearest that place;
- **scattered**: other loose props, at random free spots off the road, a block apart.

Without `length`, an area is as long as its road children need, and at least long enough for its
loose props (it grows by a quarter while they don't fit, 8 times at most). With `length`, the
width grows instead. Too little room is an error saying how much is missing ("3 thing(s) along
this area's road need 11 blocks of length, but `length` is 6: 5 missing"), except when the
misfit involves a placeholder, whose size is only a stand-in: then it's a warning and the area
grows. A final check reports any overlap of two leaves as a layout bug.

**Spare length** (`route::spread`, user 2026-12-02): an area whose `length` is more than the
things along its road need doesn't pack them at its start. Things abreast of each other (on
opposite sides, overlapping along the road) move as one group; those at `road_entry` and
`road_exit` keep to the ends.

- **With weights**: children with a `weight` (the placement attribute rooms use to share a
  floor) take all the spare length, each group in proportion to its largest weight. A
  stretchable thing grows along the road to fill its share: a landform (a hill, a marsh, a
  causeway's shallows), a placeholder's room, a plain container or a component around one
  (its children keep to the middle). Anything else (a building, a `build` prop, a side path)
  stands in the middle of its share, so `weight` on it gives it room either side.
- **Without weights** the spare length goes **between** the groups only, making their gaps
  even (flexbox's `space-between`, `route::even_gaps`): no gap before the first group or after
  the last, only the usual 2 blocks at the area's ends. Things at `road_entry` and `road_exit`
  are the first and last groups, so there is a gap between them and their neighbours. A single
  group stands in the middle of the road. With turns the gaps come out even over the whole
  road: a gap may span a turn, its curve included.
- Underground it is the same: the tunnel runs on between what stands on the road (the
  Underdelve puts `weight` on its last shrine, so the natural cave runs long either side of it).
- An area without `length` has no spare length (room grown for loose props is left as it is).

### The road's width

`road.width` is an inherited property: how many blocks wide the road is **paved**, 1, 3, 5 or 7
(3 by default). Any other number is an error where it is written (`layout/width.rs`): a road has a
centre line of blocks with the same number on each side, so its width is odd.

Every cell of a road carries its width next to the room beside it (`Reach`), as two numbers of
blocks on each side of the centre line (`RoadWidth`):

- the **paving** (`paved`): which columns get road blocks, slabs and steps, the width of a river's
  bridge, what a side path or an access road joins;
- the **bed** (`bed`): the strip the terrain levels and keeps clear. Everything that only needs to
  know where the road is goes by it: what stands beside the road starts beside the bed, loose
  things keep off it, the narrowest area is 5 blocks wider than it on each side, a curve keeps its
  inner edge at least 5 blocks from its middle, and the self-intersection check (and its picture)
  uses it;
- the **kerb** (`kerb`): the paving and its border, the bed without the verge's room for what stands
  along the road. A tunnel is carved round it (nothing stands along a road inside a mountain).

All come from the road's design ("Road styles", below): the bed is its `<road_bed>` with the widest
`<verge>` in it, the kerb the `<road_bed>` alone, the paving `road.width` as it is there. Nothing may assume that they are equal (they
are, unless the road has a border or things along it), or that the bed is at most 7 wide: at most 55.

| Road | Its width |
|---|---|
| an area's road, and a `<group layout="route">`'s | `road.width` as the area has it, 3 if nobody set it |
| the connecting road between two areas | each area's; where they differ it changes in the middle, a block on each side at a time with 4 cells of road between the steps (`width::between`) |
| an access road up a hill | `road.width` where it is set on the hill or anything round it, else 3 |
| a side path | `road.width` where it is set on the side `<area>` or anything round it, else one to two blocks, unevenly |
| a village's street (from its gate to its square), the way from there to the road, the gap in the enclosure, and the standard `gate` | `road.width` where it is set on the village or anything round it, else 3 |
| a village's lanes (from the street or the square to the doors) | `road.lanes`, 1, 3, 5 or 7; unset, about half the street: 3 wide for 5 and 7, else 1. The last steps to a door are 1 wide, and so is a lane that is hardly longer than it is wide |
| the bridge to a sea stack, a side passage underground | always 3 (a passage along a wider side path: the path and a block on each side) |

So setting it on `<map>` or an area reaches the side paths and villages in it too; set it again on
one of them to give that one its own (`<village road.width={3}>`). On a village it means the main street,
and the lanes follow:
```
<village road.width={5}>                    // a street of 5, lanes of 3
<village road.width={5} road.lanes={1}>     // the same street, footpaths to the doors
```
A component that builds
something as wide as the road reads `road.width` (std's `gate` and `causeway_bed`). A design that gives
its road another width than `road.width` says there (`<road width={5}/>`) counts as setting it, but
only for the road: set `road.width` and everything goes along.

What a design asks for beside the paving (`RoadWidth::beside`) goes on each side of side paths, access
roads and streets too, whatever their own width; lanes have only what it asks for them (`lane_width`,
`<verge lanes>`). `tests/maps/road_probe.rml` takes roads 7, 1 and 5 wide past all of these; tests:
`terrain/tests/widths.rs`.

### Road styles

What a road looks like, and what stands along it, is written in RML (`std/roads.rml`; the design and
its reasons: docs/proposals/road-styles.md). Three ways to say it, from the usual one to the rare one:

1. **Properties**, on an area, a map, a village, a style:
   ```
   <area road.width={5} road.border="stone_bricks" road.thing={<lamppost/>} road.every={14}>
   ```
   `road.width` (and `road.lanes`, "The road's width"), `road.border` (a block along both edges), `road.mix` and `road.mix_share` (other
   blocks in the paving; unset, side paths and streets get a little of what suits `palette.path`),
   `road.winding` (1 as usual, 0 straight), `road.thing` with `road.every` and `road.side`. They are
   built in: no import.
2. **`<road>`**, as the value of the inherited `road`: the same, and any number of `<along>`s.
   ```
   import "std/roads.rml";
   style high_street {
       road: <road width={5} border="stone_bricks">
                 <along every={14}><lamppost/></along>
                 <along every={14} first={0} side="alternate"><bench/></along>
             </road>,
   }
   ```
   On a village all that is its street's. **Lanes are plain paths**: `road.border` and `road.thing` aren't repeated on
   them, as a kerb on both sides of a footpath is wider than the path, and a lamp every few blocks before every
   door makes the street unreadable. `<road lane_border="..." lanes={3}>` and `<along lanes>` ask for them.
3. **A component of one's own** round a `<road_bed>`, whose `build` takes the area's roads. `<road>`
   itself is one.
   ```
   component plank_road() {
       <road_bed width={3} road.width={3}/>
       fn build(box: Box, roads: Roads) {
           for c in roads.cells { box.at(c).set(0, -1, 0, "spruce_planks"); }
       }
   }
   ```

**The design is an instance.** Every element with a road (an `<area>`, a `<group layout="route">`, a
landform with its access road) has
the inherited `road` expanded at `<area>/road=/...` (`expand::roads`, `Instance::road`), by default
`<simple_road/>`, which reads the `road.*` properties as they are there. It is not one of the element's
children: layout and the terrain read its `<road_bed>` (`Measurer::road_design`), the late phase runs its
build and, if it placed something or has state or handlers, makes it a child. `rmlc explain MAP
<area>/road=` shows it. `std/roads.rml` is part of every program (`check::check` adds it, the prelude
imports it), imported or not.

**`<road_bed width winding>`** is all the terrain needs: how wide a strip to level and keep clear (odd),
and how much the road winds. Two things add to it: `<verge width>` in it is that many blocks more on each
side (the widest counts; `<along>` is a record with one), and the paving is `road.width` at the
`<road_bed>`, which is why `<road>` sets it there. `deck` is the third ("Decks", below).

**The network** (`src/roads.rs`) is what a build sees. Each area draws **its own** roads, in one call:

- an area along the map's road: its stretch, its half of the roads to its neighbours, and the access
  roads off it; or a side path; or a village's street and its lanes;
- `roads.cells`: every column of the strip, along the road and from the middle out, each a `Spot`:
  `out` (0 on the paving, 1 the first column beside it...), `side` (left, right, center) and `edge` (paving with none
  beside it), `half` (the road is half a block up: it climbs, or is a deck), `bridge` (a river under it: draw its deck; there is one column of it beside the paving whatever
  the bed, for a rail), `deck` ("Decks", below), `distance` (how far along its stretch), `under` (inside a mountain), `water` (the block
  under it is water), `kind` (`road`, `access`, `path`, `street`, `lane`) and
  `clear`, the blocks along the road to the nearest thing that interrupts it: another road, something
  standing on it, a bridge, a tunnel's mouth, the ends of a village's street. A lane interrupts a street on
  its own side only, so there can be a lamp across from a door;
- `roads.stretches`: its lines, with `kind`, `start` and `end` in blocks along them. The map's road
  counts on from area to area, so `d % every` is evenly spaced across them. Every other line starts at 0: a side path and an
  access road where they leave the road, a village's street at its gate, a lane where it leaves the street. `s.at(d, side: "left",
  out: 2)` is the spot abreast of a distance, `none` where there is none;
- `box.at(spot)` is a box standing there with its front the way the road goes, to set blocks in (`y` -1
  is the ground's top block), and `place(thing, at: spot, facing: "west")` places something there
  (`north` is ahead, so `west` looks left).

A column is one road's: the map's road goes before side paths and streets, a street before its lanes, paving
before the strip beside another's paving. So a border is open where a path joins, without its design knowing
about junctions.

**What the terrain still decides**, because the land is shaped round it: how high the road is at every
column and where the half steps are, where it crosses a river (and that it keeps the deck's level), and
which of two areas a column of paving between them belongs to (each has its half, mixed over a few
blocks in the middle; what is beside the paving changes over at once). The blocks are all the design's:
paving, slabs on half steps, borders, a river bridge's deck and rails. Under a road the terrain puts soil;
where a design draws nothing the land's own surface stays. The bridge to a sea stack isn't a road, and
the terrain draws it.

The blocks of **all** roads are drawn together, on the finished ground before plants and the barrier fallback
(`Ground::paint`; fences and walls among them join their neighbours). Only a side path or a village in a case of
a reactive `{% if %}` is drawn with that (`Realizer::roads`), from the same list of blocks. A road is drawn once: its blocks
can't follow the state (an error), but what stands along it can.

**From layout to blocks** every road goes the same way: layout says where it runs (its line and widths, or a side
path's cells), the ground how high, `roads::networks` whose column is whose, the design's build which blocks. What
still differs between the kinds:

| | Lines and widths | Heights |
|---|---|---|
| the map's road | `route`, a width at every point | the terrain's profile; the land is shaped round it |
| access roads (up a hill, and from a village to the road beside it) | `landform`, `route` | graded between the road and the village's gate (`shape::access_routes`) |
| a village's street and lanes | `village`, `Paving::lines` | graded between their ends when the buildings stand (`terrain::streets`) |
| side paths | cells, one or two wide, or `road.width`; the line is traced through them | the ground as it is, no half steps (or a deck), until branches are full areas (docs/proposals/road-styles.md) |

**Things along a road** are ordinary late elements ("Late placement", below) under
`<area>/road=/.../late=/`: state, handlers, reactive blocks and all. `<along>` leaves out what has no
room (`blocked`), keeps `clear` blocks (4) away from what interrupts the road (half as many along a village's street, where doors are
close together), and places nothing inside a mountain. Off a road's edge by many blocks, things on the inside of a bend stand closer together: the
distance is the road's.

Tests: `src/roads/tests.rs`, `tests/maps/road_styles_probe.rml`.

### Decks

A road that crosses water on posts, with the water running on under it. Two ways to write one:

```
import "std/roads.rml";
<marsh><area road={<boardwalk/>}> ... </area></marsh>
<area road={<road deck width={5} planks="oak_planks" pile="stone_bricks" border="stone_bricks"/>}>
    <lake side="center" size={26x30}/>
</area>
```

- **`<boardwalk>`** is to `<road deck>` what `<simple_road>` is to `<road>`: it reads the same `road.*` properties, so
  the lamps of a map stand along it as they do along its other roads. Its wood is `palette.floor` (`planks`), what it
  stands on `palette.frame` (`pile`). As written it is clean and sound.
- **`<road deck>`** has the same and everything else `<road>` has. `planks` is also the deck of a river's bridge. A `border`
  is an edge on the deck, in slabs like the boards. Age is asked for: `worn` (0 to 1) takes a board or three away at one edge
  every now and then (never in the middle or on both sides, so there is always a way past on the level), breaks off some piles
  and leaves a length of railing (`rail`) standing here and there; `patch` is the one wood that a few boards in a row
  have been replaced with, every 20 to 35 blocks.
- Only water makes it a deck. On land the road is an ordinary one (`surface`...), and changes over at the shore. The road
  *between* two areas is always ground, so a deck ends at its area's edge. A river has its bridge, as ever.

**Half a block above the water.** The boards are bottom slabs resting on the water: their top is 1.5 above the bottom of the
topmost block of water, 0.6 above its surface. That is as high as somebody can climb out unaided. In water a player can't jump;
pushing against an edge with the jump key held throws them up (`LivingEntity.jumpOutOfFluid`) once there is no water 0.6 above
their feet, and they rise to between 1.59 and 1.89 whatever the water's depth: onto a slab always, onto a full block (2) never. `terrain/tests/player.rs`
(`out_of_water`) runs those rules tick by tick. So nobody falls in and has to look for a way back, and a missing board is no trap.

The deck is **level throughout**: worn boards are missing ones, never lower or higher ones. Half a block up or down is climbed
without a jump, but one sees and feels it; over a whole walk it is tiring.

**What the engine does** (`<road_bed deck>`, `Reach::deck`, `profile::deck_levels`, `shape::Decks`). A column of the road is a deck where
water is meant to be under it (a marsh, a lake the road crosses, shallows) and the road is above that water; everything else is
laid as ground, so nothing can go wrong where a height doesn't fit. The profile is worked out as if the road ran a whole
block above the water, like any road, and where that comes out it is lowered by half a block at the end. So land and deck
differ by half a block where they meet, and a climb to higher ground is a road's, half a block at a time. The shore's
few blocks at the deck's level are boards too. Nothing holds the land under it or beside it dry or level; it only
never stands higher than the water's surface there. A lake that a deck crosses has its water one below the road instead of two.

**What a design sees.** `c.deck` says that there is nothing under the column but what the build draws. Columns beside the paving have it too
where the land is lower than the deck: three at least, whatever the bed. `box.at(c)` stands on the water's surface there:
a deck's slab is `set(0, 0, 0, slab(planks))` (`c.half`), or a top slab at -1 on the few rows where it climbs. `c.water` says that a beam under it is in
water (`set(0, -1, 0, ..., waterlogged: true)`). `box.at(c).footing(0, 0, 0, pile)` is a post down to the bed, the one `box` function besides `set` and `clear`
that a road's build has. What stands in water holds it (a post of fence, a slab), without being told.
`place(thing, at: spot)` beside a deck stands it at the deck's level on posts down to the bed (its own block, if that can carry it).

**Side paths** of an area whose road is a deck are decks too, level with it (`Paving::deck`): a short
`<area side="right" length={8} road.width={1}>` with a hut in it is a hut with a plank walk. Access roads up hills are always ground.

**A road that isn't there.** A side path whose design draws nothing is a way without a path: the lamplighter's
`wisps_way` is a `<road_bed>` whose build only places a light every few blocks. Layout still puts what's in the area along it.

Tests: `terrain/tests/decks.rs`, on the finished blocks (`terrain/tests/player.rs` is the player): no two neighbouring
blocks of road are more than half a block apart from end to end, every board is at the one level, and one gets onto it from the
water beside any of them.

### Landforms: skirts and access roads (terrain v7)

A `<hill>` or `<mountain>` with things on it packs them on its top (plus 2 blocks of margin,
at least its `size`) and adds its **skirt** all round: the room its slope takes
(`terrain::features::skirt`: 2.4 blocks per block of `rise` for a hill, 1.6 × rise + 6 for a
mountain), so nothing beside it stands on its flank by accident. Children `at="slope"` go in
the skirt instead of on the top: halfway down, on a side picked at random (the front, toward
the road, a little more often), turned to face downhill, clear of each other and of the
access road. A childless hill or mountain is its `size` plus its skirt.

If its top holds a village (a `<village>`), it gets an **access road**: from where the
village's street ends (at its front edge) a few blocks straight out, then
**winding** down the front skirt to the landform's front edge (`landform::access_road`): across
the slope one way and back the other, a bend every ten rows or so, the sides and reaches keyed
by the landform's path. The bends swing 4 to 6 blocks or more, as wide as it takes to make the road
long enough for the climb (a block per 3 of road, with a third to spare); on a tall hill, where
they would double back too sharply, the whole road slants across the slope as well. It is a
`Paving` marked `access`; the area takes it out of the landform, carries it on to its road in a
curve that turns along it (`route::join_access_roads`, in front of its landform, where nothing
else stands) and the terrain lays it as a road
(docs/TERRAIN.md, v7), which is drawn with the area's other roads ("Road styles"; flat test ground has
none). A village right beside the road, without a hill, is joined to it the same way, as wide as its street;
nothing loose is scattered between it and the road.

### Side paths

An `<area>` inside another area (or inside a site along a route, like the lamplighter's hall
in a `<group layout="route">`) is a **side path** (`route::side_path`; LANGUAGE.md §8, "An
`<area>` inside a site is a side path off it"). It is placed on its `side` like any other
thing beside the road (unsided ones alternate), and it is a short winding path heading *away*
from the road:

- written facing forward like everything else: the path starts at its front edge (which the
  parent turns to face its road: a side path on the left heads north, on the right south) and
  winds on through control points every 6 to 10 blocks, up to 5 blocks sideways, never more
  than one block sideways per block along; one or two blocks wide, or `road.width` where that is
  set ("The road's width");
- its children go along it in order, from 5 blocks in: each beside the path, alternating
  sides and turned to face it (`side="left"`, `"right"` or `"center"` say which; `center` is
  on it); the **last child stands at its end**, where it leads. Underground everything stands
  on the path. `length` is the least length of the path;
- the path's cells are the area's `road` (they turn with it). The parent joins it to its own
  road (from the path's cell nearest the road straight across); path and join are a
  `Thing::Paving` on the real ground, drawn by the side area's road ("Road styles": its
  `palette.path`, with a little variety). The terrain keeps plants and trees off every paved cell (village streets too).
  Underground the tunnel's carving makes the passage instead (docs/TERRAIN.md).

So the lamplighter's `wisp_trail` is plain markup, `<area length={length}>` holding what's at its
end, with a road that draws no path, only wisps ("Decks", above).

### Turns

`<turn dir="left|right" angle={...}/>` (90 degrees if `angle` is left out; any angle; or a signed `angle` alone, negative left) or
`<turn align="left|nearest|right"/>` changes the route's heading for everything after it
(`layout/frame.rs`, `layout/canvas.rs`, `route::area`, `route::map`). It goes between the areas
of a map (a turn before the first area starts the road that way), or between the things along an
area's road (or a `<group layout="route">`'s), directly or in a `contents` group; anywhere else
it turns nothing (a warning). `align` turns until the road lines up with the block grid: to the
nearest of north, east, south and west, or the next one to the left or right; on the grid it
does nothing (a deliberate quarter turn is `dir`). `align` with `dir` or `angle`, and a turn
without either, are checker errors.

**Headings** are degrees clockwise from east (the same sense as `Turn`). They are known before
anything is laid out (they depend only on the turns), so the map tells each area the heading
its road starts at, and an area tells the map the heading it leaves at.

**Legs.** An area with turns is cut at them into *legs*. Each leg is laid out exactly like an
area without turns, running east in its own local frame (x along the road, z to its right), with
its own random key (the first leg's is the area's, so an area without turns lays out as it always
did). Unsided containers keep alternating sides across legs; things `at="road_entry"` go in the
first leg and `at="road_exit"` in the last. `length` is the whole road's: the spare length is
shared out among the legs (by the weights of their things, else by how many things each has,
plus one), each leg spreads its share as above, and the curves are measured again from the
re-laid legs (so the road may come out a block or two off `length`); a road that needs more is
the usual error. A `Canvas` then puts each leg down at
its heading:

- **On the grid** (east, south, west, north) everything maps exactly: positions by integer
  rotation, and every thing turned by the leg's quarter turn (`Item::turned`), so it still
  faces the road.
- **Off the grid** (any other angle) each thing's *centre* is mapped, and its shape keeps to the
  block grid, turned by the nearest quarter turn (so it stands a little askew to a diagonal
  road). Before the leg is laid out, every thing is padded to the room its turned shape needs
  at that angle (`canvas::padded`: `w cos + d sin` by `w sin + d cos`), so neighbours can't
  overlap once mapped. Things at a sibling's mark move with it exactly. Side paths' paving is
  mapped cell by cell. Sines and cosines come from a fixed polynomial (exact at multiples of 90),
  not the platform's maths library, so builds stay byte-identical everywhere.
- The **road** is each leg's centre line mapped and joined without gaps (8-connected), plus a
  curve between legs: a circular arc, its radius wide enough that the things on the inside of
  the turn near it don't run into each other (the deeper of them, plus 2; turning back, half the
  the two depths plus the terrain's gap; 6 to 48 blocks, and at least as much more than 6 as the road's bed is wider
  than an ordinary one's on each side).
- An **access road** off the grid eases from its landform's frame (kept to the block grid) at
  the village's gate to the leg's at the road, so it arrives at both.
- Each road cell carries its **reach** (the room to the area's edge on its left and right), so
  the terrain's playable strip follows each side of each leg.

At the map's level, a turn between two areas curves the connecting road instead of jogging it
(half its length straight, the arc, the rest straight), its radius from the two areas' room on
the inside of the turn; compass `facing`s on things along a turned road stay compass directions
(the leg's frame is undone). An underground area turns like any other (terrain v8): its tunnel,
rooms, side passages, forecourts and the mountain's mouths are carved along the road's frame
(docs/TERRAIN.md, "Underground"); v7 made a turn inside one, or one leaving it heading other
than east, an error.

**Self-intersection** (`layout/crossing.rs`) is checked once the map is laid out: the road's
corridor (in chunks of two cells, a block past its bed on either side) and every thing
along it are compared pairwise, each with the stretch of road abreast of it. It is an error when
two things overlap, when a thing stands on another stretch's road, or when two pieces whose road
*came back* toward each other (it turned 135 degrees or more between them, or 120 blocks of road
lie between) are less than 10 blocks apart (`route::TERRAIN_GAP`: room for a ridge or a band of
scenery and its barrier). The error names both elements (labels at their source), the overlap or
gap, which turn to change and how ("make the road before this turn 15 block(s) longer, or turn
the other way"), and attaches a top-down picture of every footprint with the problem in red,
which `rmlc build` and `rmlc render` write into their output folder as `self_intersection.png`.
The overlap check that guards against layout bugs stays quiet when this one has spoken.

### The spawn

`<spawn/>` (native, kind `Prop`) is where the players start and which way they face: a 1 x 2
zone laid out like a loose prop (beside the road with `side`, else at a free spot; at a mark
with `at`), turned like anything else; the players face its front. A map has at most one: two
`<spawn/>` tags in a map's world, or one in a component placed more than once or in a loop, is
a checker error; a layout error catches any left. Without one, players start at the beginning
of the road facing along it. The terrain moves the spawn with its site (`Terrain::settle`).
The lamplighter's `spawn_point` is a waystone with `<spawn at="stand"/>` in front of it.

## Late placement

`src/late/` (the phase), `src/expand/late.rs` (asking and expanding). What `place(...)` means is in
LANGUAGE.md §8, "Placing from a build"; the design and its reasons in
docs/proposals/late-placement.md. The phase runs between the terrain (`terrain::build` and
`Terrain::settle`) and the first stage that reads the whole map (`switches`).

**Asking.** A `place` call in a running `build` makes a `Request`: the one element (a kept
blueprint), its path (`<placer>/late=/<name>`, `#n` for the n-th of a name), the spot, turn, size and
`blocked`. Nothing is expanded or drawn then, so builds draw what they always drew. The element's
environment is the component's own (runtime values kept), with the `let`s as they were at the
call. Requests are kept per build (`Builds::places`), for a reactive build per look. An
attachment can't `place` yet (an error).

**Rounds.** `late::run` walks the placers in tree order, every case of a reactive `{% if %}`
included, and for each:

1. **A positioned build runs** (`RunsIn::Ground`), through the same `build_job` as every build:
   variants, draw check, bags. Its box (`layout::box_frame`) is the footprint of its first node,
   unturned, (0, 0, 0) at column `(w / 2, d / 2)` and at the level things stand at there (in a
   building: its floor). `GroundCx` holds the stand level of every column of the box and 64 blocks
   round it. Its blocks must stay in the footprint. With nothing in its markup, the footprint is
   the `size` of its `<group layout="room" size={...}/>`, or one block.
2. **The placement check**, for a reactive build: every look's requests must be the same (path,
   spot, turn, size, `blocked`, and the same element: written at the same place with the same
   `let`s, or else equal once expanded, the bags put back around it).
3. **Each request**, in the order asked: expanded under the placer (its properties, its nesting
   depth) with the one expander, so it draws from the same bags; refused if it shapes land, or names
   an `#id` that is taken; added to `Initial`; its sinks checked; its own builds run; measured by
   itself with layout's code (`layout::late`: attachments, buildings, reactive `{% if %}`s and
   all); turned with its placer; its own middle (a build's (0, 0), else the middle of its
   footprint) put at the spot; settled; and kept if its room is free.

What was kept may be a placer too: that is the next round. At most 12 rounds (the error shows who
places whom), 20 000 elements per map and 2 000 `place` calls per `build`; expansion's own caps hold
as well.

**The light settle** (`late/ground.rs`). Each rigid piece (as `terrain::units` splits them) stands at
the highest stand level under what it stands on, so nothing is buried. A foot (a block at its y 0)
that then hangs over lower ground, or stands in water, gets a **support**: the foot's own block
down to the ground or the bed if it can carry one (fences, walls, logs, full blocks; waterlogged
under water), else `palette.post`. On a deck (`Ground::deck`) nothing is needed. A column with a
`box.footing` is the build's own business. A **building** goes through `building::settle` like the
others (the median of the ground under its walls, plinth and steps down), but the terrain isn't
dug: windows looking into the slope are left out, and realize clears the ground above its floor
inside its walls.

**Room** (`late/spots.rs`). Taken: the boxes of every leaf layout placed and of every late one
before it, in three dimensions, `<spawn/>` and `<spawner>` included; not streets and roads (things
may stand on them). A leaf is its whole bounding box, so nothing is placed in a gate's opening. Not
counted: the builds and the building the placer itself is in, and anything in another case of the
same reactive `{% if %}`. Beyond the painted ground is blocked as well.

**The splice** (`late/splice.rs`), once, if anything was placed: the expanded tree is cloned with the
late elements after their placers' own children, the laid-out tree is tied to it (a late node sits
under its placer's node, in a hidden case too; a positioned build gets a node for its blocks), the
terrain notes their footprints as occupied (no trees or plants there), and a `<spawn/>` is looked
for again. Realize draws late elements after everything else (but those in a reactive `{% if %}`,
with it), so `override` wins. Everything else sees ordinary elements.

**Numbering.** The path level `late=` can't be a name or a loop level, and everything that counts or
lists puts elements without it first: room ids, the instance that stands for a type's `static`
members, `T.all`, the build report. A box made up from a node's descendants (`Tree::own_box`)
leaves late ones out. Only which tick a poll runs at may shift, as with any element added.

`explain` and the placeholder list show the tree before the late phase. The build's summary says
how many were placed and left out, and why. Tests: `src/late/tests.rs`; `tests/late_probe.rs`
(every stage handles a late element, on every example map).

### Overlay

`layout="overlay"` on a component whose build's markup is `<group layout="room">`
(`<fenced layout="overlay">` in the lamplighter's `dead_orchard`) gives every child the build's
whole footprint, laid out in order, each avoiding what the earlier ones placed (and the build's
own low blocks, a fence's posts): a child `<group layout="grid">` spreads its children evenly
over the space (each near its cell's middle, `jitter` blocks off), any other group scatters
its children at random free spots, and any other child goes at a random free spot. What doesn't
fit is an error.

A `<group layout="room" size={3x2}>` is a **fixed space**: its children are placed at its spots,
and what doesn't fit is an error, never growth. Written `at` a mark of a build (the
lamplighter's `wrecked_cart`: `<group layout="room" size={3x2} at="cargo">{children}</group>`
over a `box.mark("cargo", ...)` on its bed) it is a component with children of a fixed size.

### Facing (rotation)

Everything is written **facing forward: its front is the -z side** (north, before turning).
`world::Turn` is a number of quarter turns clockwise seen from above (north → east → south →
west, Minecraft's `CLOCKWISE_90` sense); a thing turned by `t` faces `t.dir("north")`.

- **Who turns what.** The parent chooses each child's turn while measuring, and turning an item
  turns its whole subtree (`Item::turned`: footprint, children's offsets, and the composed turn
  of every node). `Placed::turn` is the turn in the world. Areas and anything wrapping an area
  don't turn as items: an area is laid out in world orientation, its legs put down at their
  headings ("Turns").
- **In an area**: the left side (north of the road) turns half round, the right side (south)
  not at all, so both face the road; `center` and `across` turn a quarter anticlockwise (front
  west, towards whoever arrives along the road; an `across` gate written as a wall along x then
  spans the road). Loose props face the road from whichever side they landed on. Anything at a
  mark faces the way the marking build faces.
- **In other containers** (groups with a layout, placeholders, components with several
  children): children face the parent's front (no turn of their own), and turn with the parent.
- **`facing`** overrides it: `road` (the default), `away` (half round from the default),
  `north`/`east`/`south`/`west` in the parent's frame (for an area's children, the world), or
  a spot to look at (below, "Named spots").
- **Realize** turns what it draws: block states through `version::block_states::rotate`
  (`facing`, `axis`, the 16-step `rotation` of signs, banners and skulls, the four side
  properties of fences, walls, panes, vines and redstone, jigsaw/crafter `orientation`, rail
  `shape`; stair shapes, door hinges and halves are relative to `facing` and stay), filling in
  the default of a property the source left out (a bare `chest` faces north, so turned half
  round it becomes `chest[facing=south]`). The property names and values come from the 26.4
  data generator (`data/26.4/block_states.txt`, `scripts/gen-registries.sh`); a test fails if
  a block has a property with direction values that no rule covers, and every turned value is
  checked against the block's own list. Build blocks and marks move by `Turn::cell` inside the
  footprint, entities get the yaw of their front, and marker signs turn too.

### Named spots

`at=` and `facing=` name spots of the parent (user decision 2026-11-29). There are two kinds.

**Marks.** `at="hearth"` stands an element on the `box.mark("hearth", ...)` of a `build` in its
parent: the parent's own build (a component with both markup and `fn build`), or any build laid
out among the parent's children (a sibling: `<hut/><villager at="porch"/>`). The element's
footprint is centred on the mark, at the mark's height, after the build is turned, and it faces
the way the build faces. It may stand inside the build's footprint (the overlap check allows
it); two things at one mark are an error. In an area, a child at a mark is kept inside the
area's footprint. A building's attachments' marks aren't spots yet (they are built in the
middle of the building's layout, after its rooms): `at=` a name only an attachment marks is a
warning, and the element is placed as if it had no `at` (docs/STRUCTURES.md, "Attachments").

**Built-in spots** are offered by the parent's layout itself. They are declared per layout in
`layout/spots.rs`, which every message about spots reads:

| parent | `at` | `facing` (points) |
|---|---|---|
| `<area>` (`route`) | `center`, `edge`, `corner`, `road_entry`, `road_exit` | `center` (the area's middle), `road_entry`, `road_exit` (the ends of its road) |
| `room` layout (`<room>`, paved places) | `center`, `edge`, `corner`, `wall`, `floor`, `door`, `behind` | `center`, `door` |
| `village` (`<area layout="village">`) | `edge`, `road_entry`, `road_exit` (both: where the street leaves) | `center` (the square), `road_entry`, `road_exit` |
| a build with markup (`counter`) | `behind` (just behind its back), and its marks | `center` |
| `<hill>`, `<mountain>` (with things on it) | `slope` (on its flank, in the skirt round its top, facing downhill) | `center` (the middle of what is on its top) |
| any other container (`pack`, `grid`, `stack`, `scatter`, a component's children) | none | `center` (the middle of its children) |
| `<map>`, a placeholder | none | none |

Every built-in name is **reserved**: `box.mark("center", ...)` is an
error that lists the reserved names, since `at="center"` would never reach the mark. The
`facing` directions `road`, `away`, `north`, `east`, `south` and `west` are reserved too
(**implemented**): `facing` reads them as directions before spots, so `facing="north"` could
never face a mark called `north`; `box.mark("north", ...)` is an error ("`north` is a `facing`
direction: a mark can't use it") listing both sets of names (`spots::reserved_mark_names`).

**`facing` a spot** turns the thing to look at a point: the quarter turn whose front points
most toward it, whatever its shape (user decision 2026-11-29); ties keep the automatic
direction. The words `road`, `away` and the compass directions are read as directions first.
A quarter turn swaps a thing's width and depth, and where it should point is only known once
it is placed, so layout takes **two passes** (`Measurer::two_pass`):

1. The parent lays out its children with their unrotated footprints, and decides each
   spot-facing child's turn from where they landed (`spots::face`).
2. It lays them out again with those children turned beforehand (their rotated footprints),
   and keeps the turns decided in the first pass. The first pass's diagnostics are dropped,
   since the second gives them again.

Only containers with a spot-facing child that isn't square take the second pass, and only
when a decided turn is a quarter turn; every other subtree (and every square thing) is laid
out once, as before. Each pass is the container's ordinary layout, so both are bounded and
deterministic. **Accepted:** in the second pass the thing may land a little elsewhere (its
footprint changed, and so may its neighbours' places and the container's middle), so it can
face slightly off its spot, e.g. the quarter turn it keeps is no longer the very best one.
One corner case is decided again: a thing at a mark of a build that itself faces a spot
(the build's turn, and so the mark's, changed between the passes); if keeping its turn would
then change its footprint after placing, it turns only half round instead.

**Messages.** An unknown mark for `at` is an error listing the marks the parent offers and its
built-in spots; an unknown spot for `facing` is an error listing the directions and the point
spots; a built-in name the parent doesn't offer (`at="wall"` in an area) and `facing` a
stretch (`facing="edge"`) are warnings, and the automatic place or direction is used. Inside a
**placeholder**, which offers nothing until it is defined, a mark is a warning per element and
the built-in spots named inside it are one warning per placeholder ("`plaza` is a placeholder
..., so it offers no spots: its children at (or facing) `center`, `edge` use the automatic
place and direction"); the element is packed loosely with the placeholder's other children.

**How it worked out** (the user asked for an honest account). Marks are simple (one module,
`layout/marks.rs`) and work where the spot is a real point of a generated prop (tested: a
villager at a hut's hearth, turned with the hut; it would equally put a page on a chapel's
altar). Built-in spots fix the cases marks couldn't express: `road_exit` (a spot of the
village's road, not of any build) and `facing="center"`. In the lamplighter draft, though,
nearly all of them still sit in placeholders (`village`, `plaza`, `chamber`, `counter`), so
they're warnings; `behind` (Mira behind her counter) is relative to a sibling, which the
`room` layout defines. The examples don't yet have a component that is both
markup and `build`, the main case marks are for.

### Placement attributes nothing reads

(User, 2026-12-03; `src/layout/unread.rs`.) `side`, `at`, `facing` and `weight` may be written on
any element, as the layout around it decides what they mean; a layout that has no use for one would
ignore it silently. So layout notes each one it reads, and what was written and never read is a
build error naming what reads that attribute ("nothing reads `side` on this `<signpost>`"). It goes
by the place in the source: a component used in an area and in a room may set a `side` for the area.
An `<area>`'s `length` counts too (a village has no road). `length` is not a placement but a param
of `<area>`, so on anything that takes none it is a checker error. `along` is gone: nothing ever
read it.

### Reactive footprints

Layout measures every variant and reserves the largest (user decision):

- a reactive `{% if %}` is one item: every case is measured (packed in rows), and the item's
  footprint is the largest width, depth and height among them. It holds the initial case as
  its children (what the initial world draws) and every other case in `Item::cases`
  (`Placed::cases` once placed). It counts as a loose prop when every case holds only loose props;
- a reactive `build` takes the union of its variants' boxes (above);
- a building's reactive attachment grows the building's footprint and height to hold every look
  (`Attached::boxes`), and `drop_windows` edits every look.

So the tiny garden's cobweb sits in a 1 × 1 reserved spot, and an `{% if %}` whose `else` is a
3 × 3 grid reserves 3 × 3 even while it shows one lantern. Other reactive attributes don't
change sizes in v0 (vanilla blocks are always 1 × 1; a reactive `size` or `layout` isn't
handled). Every case is measured once, by the main layout: buildings get their attachments
(`Measurer::attach`), children face their spots, and the context (stilts, underground, a turned
stretch of road) is the switch's own. The hidden cases are turned and placed with the switch,
and settle with it: a switch that moves as one piece takes them along, buildings in them settle
on the ground (`building::settle`), and in a switch that splits (its one child is an area or a
group of sites) each rigid piece of a hidden case gets a site of its own from the terrain
(`terrain::hidden_units`) and settles at its level. The terrain is shaped once, for whichever
case shows (terrain v8): it digs round the hidden cases' buildings too (`terrain::dig`), and a
village in a hidden case on a hill gets its access road (`landform::entrance` and
`route::join_access_roads` look into the cases), laid from the start.
`layout::switch_cases` hands every case's placed children to `crate::switches` (docs/SCRIPT.md
"Reactive entities", "Reactive blocks"), so a swap template draws a case exactly as the initial
world would (tested: `switch_tests`; on terrain: `terrain::tests::hidden_cases_get_sites_digs_and_access_roads`).

**The ground** is behind `layout::ground::Ground` (`stand_y`, `surface_y`, `natural_y`,
`water_y`, `site`, `paint`). Layout is 2D: everything is placed at one stand level, then the
terrain engine (`src/terrain/`, docs/TERRAIN.md) is built from the layout and moves each site to
the ground level it chose (`Terrain::settle`). `FlatGround` (grass at y 64, gravel roads, a low
stone brick wall around the edge) is the stand-in tests use (`compile::compile_flat`).

**Landforms** (`layout/landform.rs`): a native terrain feature with children is a container,
packed like a placeholder plus 2 blocks of top all round (at least its `size`); around an area it
is a pure wrapper; a childless `shore`, `marsh` or `ridge` takes no space; a childless `river` (a
river) lies across the road; other childless ones take their `size`.

**Buildings** settle after the terrain: `building::settle` puts every building's floor at the
median of the ground under its walls, where the terrain then digs it in (docs/STRUCTURES.md,
"Ground contact"), with foundations, stilts and steps meeting the real ground. `layout::hills::Hills` is rolling test ground
(`rmlc render --ground hills`, tests).

**Spawn**: the map's `<spawn/>`, or the start of the road facing along it ("The spawn").

## Realize

In order: the ground and every road; each area's `biome` (filled over its footprint); a carpet
outline in the marker's colour around each placeholder that reserves space; then the leaves,
each turned as layout turned it ("Facing"):

- vanilla blocks (block states as written, then turned). Containers get their item children (vanilla items
  with `count`, `name` and `<lore>`; item components as their root item, with the use's
  `count`; at most the container's slots, counts clamped to 1..64; an item with `chance`
  below 1 was kept or left out by expansion, keyed by its path); signs get an empty waxed sign;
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
datapack, and the first block, container, `build` prop, entity and marker drawn, each with its
id and its full turned state) for
`scripts/smoke-test.sh --map FILE`, and a summary of the areas on stderr.

## What `examples/tiny` becomes (seed 0)

Two areas on one road, 10 blocks apart: the garden (22 × 13, its `length` 22 picked from
`20~30`) with three hay bales, the cobweb, the chest the `{% pick %}` chose and the unlit lamp post
(5 tall) scattered off the road, and the crossroads (10 × 13) with its sign and the 7-tall lamp
post. Turning: the chest landed north of the road, so it faces south (`chest[facing=south]`),
and the crossroads sign, also north of it, reads towards the road (`oak_sign[rotation=0]`); the
garden's lamp post and the things north of the road are turned half round too (symmetric, so
it doesn't show). The ground runs 8 blocks past both. The lamplighter map builds too: 5 areas over about
600 × 120 blocks, about a hundred markers, a few real blocks, lamp columns and villagers.

## Tests

- `build.rs`: the interpreter (loops, `while` with assignment, `if` chains, `clear`, `mark`,
  fixed-point arithmetic matching the evaluator, shuffle-bag draws shared across iterations and
  instances (and replayed by reactive variants), the loop cap, the
  box limit, runtime params at their initial value).
- `world/turn.rs`: quarter turns of directions, cells and rectangles; four turns are the
  identity; yaw.
- `version/block_states.rs`: hand-rotated references (stairs, logs, a bare chest, signs,
  banners, doors, fences, walls, rails, jigsaws, hoppers); four quarter turns are the identity
  for every turning property of every 26.4 block; every property with direction values has a
  rule.
- `layout/turn_tests.rs`: a build beside, across and `facing` the road matches its hand-turned
  blocks, states and marks; loose chests face the road and villagers look at it; four quarter
  turns of a laid-out tree are the identity; `at` at a parent's mark and at a sibling's mark
  (after rotation, facing the way the build faces); unknown marks list the offered ones, and
  placeholders warn; a reactive `{% if %}` and a reactive build reserve their largest variant.
- `layout/spot_tests.rs` and `layout/spots.rs`: `road_entry`/`road_exit` at the ends of an
  area's road (across it, or in their `side`'s lane; with and without `length`); `facing` the
  road's ends, a sibling's mark and a group's middle (entity yaw and chest state included);
  hand-worked turns toward a point (square and not, quarter and half turns only); a
  non-square thing facing a spot turns a quarter with its rotated footprint, as near the
  road as its lane neighbours and overlapping none; spot-facing layouts are deterministic;
  the examples lay out the same with the second pass switched off; unknown and unusable spots list what is
  offered; one warning per placeholder; `box.mark` with a reserved name or a `facing` direction
  is an error.
- `layout/tests.rs`: no overlaps and every leaf inside its area (several seeds); areas in route
  order and a road that only advances east; sided children keep order and sides; scattered props
  stay off the road; build props measured from their blocks; determinism and seeding; editing one
  element leaves the others in place; "missing" errors; placeholder markers and warnings;
  reactive `{% if %}` at its initial case; grid and stack; a side path heads away from the road
  on its side, its drawn path meets the road, and its last thing stands at its end.
- `tests/build_examples.rs`: tiny builds byte-identically twice (and differs by seed), its report
  matches the world; the lamplighter map builds without errors, mostly as markers.
- `scripts/smoke-test.sh --map examples/tiny/map.rml` loads the build on the real server and
  checks the datapack, the road at spawn, heightmaps, and the reported block, container, build
  prop (with their turned states, e.g. the chest's `facing`), entity and marker.

## Limits (v0)

- A deck stands over a marsh, a lake or shallows, not over the sea or a river (a bridge), and things stand along a village's streets
  not at all (docs/proposals/road-styles.md). `underground`
  puts everything on the road (docs/TERRAIN.md, "Underground").
- Things turn only in quarter steps (beside a diagonal road they stand a little askew). A
  thing facing a spot keeps the turn decided before its container's second pass, so it may
  face slightly off the spot. Built-in spots (`road_entry`, `center`...) of an area with turns
  are its legs': `facing="road_exit"` in the first leg faces that leg's end.
- Rivers, sea stacks' bridges, and an underground area's mouths and side passages take the
  road's direction snapped to the grid where they meet it.
- Only the initial state is drawn; reactive things reserve room for their other variants, but a
  reactive `{% if %}` packs each case as one unit (a case's children don't keep their own
  `side`s), and only boolean reads of a build are tried both ways.
- `at` knows an area's `center`, `edge`, `corner`, `road_entry`, `road_exit`, the `room`
  and `village` spots, and the marks of builds.
- A `build` component without markup drops the children it is given (nowhere to put them).
- Spawners are markers.

## Open questions

Each with the narrowest reading implemented now.

1. **Unsided children of an area.** §8 says children follow the route "with `side`", but most
   children in the examples have none. Implemented: containers alternate left/right along the
   road; loose props (blocks, build props, entities) are scattered off it. Should the default be
   one side, alternating for everything, or scatter for everything?
2. **`at` names things that don't exist yet.** **Decided (user, 2026-11-29):** `at="hearth"`
   names a `box.mark` of the parent; keep it only if it works out cleanly. **Implemented**
   ("Named spots", with an honest account of where it worked).
3. **Orientation.** **Decided (user, 2026-11-29):** layout turns `build` boxes and components
   automatically to face the road; they're written facing forward. **Implemented** ("Facing":
   forward is the -z side; block states, marks, entity yaw and footprints turn; `facing`
   overrides).
4. **Reactive footprints.** **Decided (user, 2026-11-29):** layout reserves room for the largest
   variant. **Implemented** ("Reactive footprints": the largest case of an `{% if %}`, the union
   of a build's variants).
5. **`overlay` and "no overlaps".** `overlay` gives every child the whole footprint (`dead_orchard`:
   a fence, a grid of trees and a scatter of hay in one space). That contradicts "no overlaps"
   unless later children treat earlier ones' blocks as obstacles. **Implemented** for a
   component whose build's markup is `<group layout="room">` (`<fenced layout="overlay">`):
   the children are laid out in order, each avoiding what the earlier ones placed ("Overlay").
   `layout="overlay"` elsewhere is still packed in rows (with a warning): only a build gives
   the shared space a size.
6. **`side` on a `contents` group.** `<group side="left">...</group>` adds nothing to the world,
   so its children join the parent's layout; does its `side` (or `at`) apply to each of them?
   **Decided (user, 2026-11-29; docs/proposals/structures.md):** yes, they are defaults for its
   children (`at`, `side`, `facing`; a child's own attribute wins). **Implemented**
   (`Item::defaults`, read by `Measurer::placement`): `counter` writes
   `<group at="behind">{children}</group>`.
7. **`length` on things that aren't areas**: each component decides (`<tunnel length=...>`, `<causeway length=...>`,
   `<wisp_trail length=...>` declare one); `length` itself is a param of `<area>`, an error on what takes none (user,
   2026-12-03). On a placeholder it is the extent along x.
8. **`box.clear`** removes a block the build placed. Once terrain exists, a build may want to
   carve (a tunnel mouth, a cellar): should `clear` place air over the terrain instead, or should
   carving be its own call?
9. **Spots that aren't marks.** **Decided (user, 2026-11-29):** layouts and native elements
   offer named spots of their own beside marks, and `facing` accepts a spot to face.
   **Implemented** ("Named spots": an area's `road_entry`/`road_exit`, `center` to face in any
   container; the `room` layout's spots came with that layout).
10. **Marks and anchors share `at`.** **Decided (user, 2026-11-29):** the built-in spot names
    are reserved, and so are the `facing` directions. **Implemented**: `box.mark` with one is an
    error listing them.
