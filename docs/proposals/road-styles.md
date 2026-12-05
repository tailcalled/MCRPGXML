# Proposal: road styles (2026-12-03)

Status: **decided** (user, 2026-12-03); details may still change while it is built. Replaces §9 and §10 of `late-placement.md`.
Needs late placement stage 3 (`place`, positioned builds). Syntax in examples is a sketch.

## Three layers

Most roads should be *configured*, not implemented (user): drawing a road that bends, climbs, crosses
water and meets other roads is hard, so it is written once.

1. **What the terrain needs to know** (native, `road_bed`): only what shapes the land and the route.
   - `width`: the whole strip to level and keep clear. One number: how much of the strip is paved and how much
     holds benches is the road's own business (user);
   - how much it winds;
   - whether it is ground or a deck that crosses water (the land under a deck isn't held dry).

   Not its blocks: the border and the paving are drawing (user).
2. **The core road** (std, `road`): one flexible implementation in RML on top of `road_bed`. It draws the
   surface, border, decks **and bridges** (as wide as it likes: where there is no ground, the strip and the paving
   differ) and places things along the road. It computes the bed's width from its paved width and the room its
   things need (each `along` record says how much). Most designs are this component with other
   values. It is powerful, and so somewhat verbose.
3. **The default road** (std, `simple_road`): what an area gets if nothing is written. It reads inherited
   properties (`road.width`, `road.border`, `road.mix`, one thing to repeat and how often...) and
   configures the core road. This is what maps normally use: an area or a style sets a property or two.

An inherited property `road` holds the road element (`road={<road .../>}`), with `<simple_road/>` as its
default. A map author with unusual needs sets `road`; everyone else sets the simple properties.

**Names** (2026-12-04): the element property is `road`, the simple ones `road.width`, `road.border`... The checker reads
`road.width` as a member of `road` today; it should try the whole dotted name as a property first. Nothing is lost, since
markup has no members to read.

## Things along the road

`along` is an ordinary std record, not a language feature. The core road takes any number of them, so a road
can have lampposts and benches:

```
<road width={5} border="stone_bricks">
    <along every={12} side="both"><lamppost/></along>
    <along every={40} side="left" offset={2}><bench/></along>
</road>
```

The record holds its child as markup; the core road's build reads the records (its placed children) and calls
`place` in a loop. The placement attribute `along`, which nothing reads, is removed to free the name. Each
record says what happens when there's no room (`blocked`: drop by default).

## Width

Part of the first version (user). `ROAD_HALF` is a constant in `layout/route.rs` and `terrain/shape.rs`, used
in about 30 places in 5 files; it becomes a value per stretch of road: two, the bed (what the terrain levels) and the paving. `road.width`, which
map authors set, is the paved width.
- Odd widths first (1, 3, 5, 7): the road has a centre line of blocks. Even widths need a different centre.
- Where two areas' widths differ, the connecting road changes width over a few blocks.
- To follow the width: bridges, tunnels, gates, the causeway's bed, slabs on slopes, the self-intersection
  check, the keep-clear strip.

## Which roads

The surface (width, border, mix) applies to **every** road from the start: the main road, side paths, access
roads up hills and village streets. It needs only the road's cells.

Things *along* a road need more: a line to walk along, with a direction and a distance.
- The main road, side paths and access roads have one.
- **Village streets don't today:** the cluster layout produces a set of cells. It knows how it grew each street,
  so it can hand out lines as well; buildings stand right at the street, so there is little room beside it.
  This is the one part that may come second.

A street or side path can have its own style, since `road` is inherited and the village can set it for what it
holds.

## Road trees (user, 2026-12-03)

An `<area>` inside an area is a **branch**, written with nothing new: `<area side="left">`. Today it is a "side path":
1 to 2 blocks wide, drawn as paving, meant for something short like the wisp trail. A long one builds, but the
playable strip doesn't follow it: the treeline cuts across it, it runs on into the wild land, or it ends in a clearing
of its own (tried with branches of 30 and 50 blocks).

- A branch is a full area: its own road with the same three layers (width, style, things along it), spacing,
  landforms, `edge`, biome and further branches.
- **The playable land is a tree too** (user), not a strip: each branch has its own width of land round it, and the
  treeline, cliffs or shore follow the outside of the whole shape, into the forks and round each tip.
  - Every spot belongs to its nearest branch, which decides its height, biome and edge; at a fork, parent and branch
    blend as two neighbouring areas do today.
  - Between two branches the wild land comes back if there is room for it. A gap too narrow for that becomes shared
    playable land.
- Heights: the parent's road first; a branch starts at its parent's height and goes its own way.
- Not in the first version, each an error that says why: a branch into its parent's sea, and a river or another
  feature that crosses the whole map where it would cut a branch.
- It stays simple because it is a tree: each branch is laid out on its own, as a box, and joins its parent's road, as
  today. No cycles, so none of the road graph's questions about sizes and connections.
- A short branch that should look like a trail sets its road (narrow, winding); it isn't another kind of thing.
- A reminder for the checks: two branches mustn't overlap (the self-intersection check), and branches off a turned or
  diagonal road.

The coverage gallery wants this for its topics.

## Road graphs

The hub and road-graph design (BACKLOG) comes later, and the core road must not stand in its way. So its build
gets a **network**, not one line: stretches (cells, direction, height, distance along) and the junctions where they
meet. Today's map road is a network of one stretch per area. With graphs there are more stretches and real
junctions, and only the core road has to handle them: which border stops where, what the middle of a
crossroads looks like, how far lampposts keep from it. Custom roads that only configure the core road get this for
free.

One build draws the whole network (rather than one call per stretch and per junction): spacing things across a
junction, and drawing the junction itself, need to see all of it.

## Decks and the Mirefen

- A road whose bed is a deck runs at one block above the water (half a block since: see the end); where it meets ground there is a short ramp. The
  connecting roads between areas are always ground. The core road draws the deck and its posts.
- **The Mirefen** (design: Claude): shallow water, one block deep, nearly everywhere, with grassy hummocks standing
  out. The boardwalk is the dry way through; stepping off it isn't deadly, but wading is slow and the Murk is
  out there.
- **The wisp trail has no path:** players leave the boardwalk and wade after the wisps to the islet with the
  chest. The hummocks and the wisps have to make the direction readable.

## Order

1. Width as a value per stretch, with no change in looks (every map stays byte-identical at width 3). **Done.**
2. `road_bed`, the core road and `simple_road`: surface and border, on every kind of road. **Done.**
3. `along` with `place`, on the main road, side paths and access roads. **Done.**
4. Decks; the Mirefen (before the road trees since 2026-12-04: independent of them, and long awaited). **Done.**
5. Village streets as proper roads (moved up 2026-12-04, after the user saw them in the game):
   - the village layout must reserve the whole bed of a street, not only its paving (`cluster.rs` reads `design.paved`
     alone, so a border runs right along house walls);
   - the lanes to the doors follow a width too (always 2 today, though `road.width` allows only odd ones; "Step 1 as
     built" says what they need);
   - streets get lines, so that things can stand along them;
   - and with that the main road and the others are drawn by one piece of code. Today they share only the design: the
     map's road is drawn with the ground and the others on their own, which is how one could vanish without the other.
6. Road trees: branches as full areas, with the land following them.

Step 1 doesn't depend on `place` and can start first.

## Step 1 as built (2026-12-03)

`road.width: int = 3`, inherited: 1, 3, 5 or 7, anything else is an error. What it does is in
docs/LAYOUT.md, "The road's width"; a map that doesn't use it is byte-identical. Layout and terrain
carry two numbers per point of the road, the bed and the paving (`layout::RoadWidth`), equal for now.

**The uses of the old constant, sorted.**

- **Bed:** the lanes beside the road, where loose things may stand, `at="center"`, an area's least
  width (`route::leg`, `route::geometry`); a curve's radius; the self-intersection check and its
  picture; the room an access road keeps on its hill (`landform`); the levelled strip and its
  shoulders, the land the profile follows, the calm land beside the road, the playable strip and the
  barrier, the ridge between two stretches, the shoreline, the strip held dry over shallows, the
  strait cut round a sea stack and the first row of its bridge (`shape`); the tunnel's carving, its
  cutting, the mouths' recess, forecourts (`cave`). Tree clearance follows the shoulders.
- **Paving:** which columns get road blocks, slabs and steps; a river's bridge with its rails, and
  how far the river runs straight and low under it; the road on a tunnel's floor; what a side path
  and an access road join; a village's entrance street, its gap in the enclosure and `gate`; the road
  on the flat test ground.
- **Neither, quite:**
  - `causeway_bed`, the causeway's stones, is a block wider than the *paving* on each side. A wider
    bed would show as bare ground beside the stones (over shallows the bed is kept up). With
    `road_bed` the causeway should be the road's own drawing, like a deck.
  - A thing standing *on* the road (a gate, a portal) is recognised by the paving under it
    (`level_sites`), so one standing on the bed beside the paving counts as beside the road.
  - The tunnel mouth's arch (the lamplighter's `tunnel_mouth`) is a block wider than the paving on
    each side, but the tunnel behind it follows the bed. With a wider bed the component has to know
    the bed's width, and no property says it.

**Roads that don't follow it yet.**

- **A village's streets to its doors** are two blocks wide: a step and one block beside it. To take a
  width they need (a) free room round each building (`cluster::GAP`, 2) at least as wide as the
  street; (b) a search (`cluster::cheapest`) that goes where that width is free, as the entrance
  street's does (`wide_free`), instead of cutting off what doesn't fit; (c) a way to ask for a lane
  narrower than the entrance street: one property makes both as wide. Their lines are wanted for
  things along them anyway (step 5).
- **Side passages underground** are 3 wide (along a wider side path: the path and a block on each
  side). The straight piece joining one to what it leads off needs the side path's width, which
  `features::Underground` doesn't carry.
- **The bridge to a sea stack** is 3 wide. It isn't the road, so it needs a width of its own, and
  `shape::stack` has its lane and rails as numbers (`-1..=1`, `-2..=2`).
- **A side path's own default** (one to two blocks, unevenly) can't be asked for where `road.width` is
  set round it.

**For step 2.** A property called `road` hides the namespace: with `inherit property road` declared
too, the checker reads `road.width` as the member `width` of `road` and says it has none (tried).
Either the element's property gets another name, or the checker looks for a property with the whole
dotted name first.

## Steps 2 and 3 as built (2026-12-04)

How it works and how to use it: docs/LAYOUT.md, "Road styles". Here are the choices and what was learned.

**The interface of a road's build** is as small as `<road>` allows: the strip's columns (`roads.cells`)
and its lines (`roads.stretches`), each column a *spot* with six facts (`kind`, `out`, `half`, `bridge`,
`under`, `clear`), `stretch.at(distance, side, out)`, and the two things a build already had,
`box.at(...)` and `place(...)`, which take a spot. No junctions as things of their own: a column belongs
to one road and `clear` says how far the nearest interruption is, which is all a border and lampposts
want. A road graph can add lines without changing a design. What a crossroads looks like in its middle
may need more.

**One number for the bed, and where the paving comes from.** `<road_bed width>` is one number, as decided.
But the terrain needs the paving too (half steps are on it, rivers' rails beside it, side paths join it),
so it reads the inherited `road.width` *at the `<road_bed>`*. That is also what `gate`, a tunnel's mouth
and a causeway read, so there is one fact about a road's paving.

**The room for what stands along it** can't be computed in RML from the records (a component can't read
its markup while it is expanded), so it is a small native record, `<verge width>`, which `<along>` has and
any other record can. The bed is as wide as its widest verge on both sides.

**`along` is read in the build** (`for a in bed.children { ... a.step ... }`), which needed builds to read
the `pub let`s of what is placed in them. The alternative, an `<along>` with a build of its own that places
its things, needs no reading at all and would let others write such records; a record with a `Roads` build
works today in a design of one's own. Kept as decided.

**What moved out of the terrain:** road blocks, slabs, the look-alike slabs of ground blocks
(`version::families::slab_like`, so `slab("gravel")` gives andesite everywhere), river bridges' decks and
rails, the mixes of side paths and streets. **What stayed, and why:** heights and half steps (the land,
water and barriers are shaped round them), where the deck is, and which area a column between two belongs
to: that mixing is about two designs at once, and neither sees the other.

**Looks:** a map that sets nothing is byte-identical, with two exceptions: which blocks of a side path or a
village street are odd ones is another draw, and a road block in a tunnel is no longer overpainted with
rock where the road goes up a step.

**Villages** take a border on their streets, and things along the access road up to them, not along the
streets.

## Step 4 as built (2026-12-04)

How to write a deck and what it does: docs/LAYOUT.md, "Decks"; the marsh: docs/TERRAIN.md, "Marshes".

**Spelling.** `<road deck>` is a flag on the core road, and `<boardwalk>` the one to use, next to `simple_road`. The core road had a
param `deck` for the blocks of its river bridges; that is `planks` now, for decks and bridges alike. Considered: a separate core component
for decks. But a road that crosses a lake is one road, on land and on water, with the same things along it.

**Water decides, column by column**, not the author and not whole stretches. So the same design works in a marsh, over
a lake and on dry land, and a level that doesn't work out leaves ground there, never a gap.

**A block above the water**, the deck's blocks resting on its surface, with stairs out of it every few blocks; sunk and
broken boards; every board its own draw between four woods. The user walked it: stripey, clunky underfoot, too few posts. See below.

**One thing more than planned:** side paths are decks too. The hut on stilts needed a way to its ladder that isn't wading,
and a plank walk of its own is what one would build.

**The Mirefen.** Enter from the old road: at the marsh's edge the cobbles end and the boardwalk begins, patched, sagging, boards missing. Left and right is water to the
trees. Hesper's hut stands a plank walk away. The first wisp hangs a few blocks off the other side; from each one sees
the next, and the way goes between hummocks and past shades to the islet's chest. The glowcaps grow on mossy ground beside the boards. The chapel, with its shades,
stands on its own bit of land next to the boardwalk. The shrine is the last thing before the mountain, and lighting it clears the shades and drowned out of the water.
Nothing in it is a new mechanic: wading is slow in the game itself, and shades and drowned only live off the boards.

## The boardwalk again (2026-12-04, after the user's walk)

**Flat, in half-slabs, half a block above the water.** That is the highest one can climb out of water unaided (docs/LAYOUT.md, "Decks"), so the stairs
(`steps`) are gone. Level with the surface would do too,
but looks like a raft.

**Age is what is missing, not what is uneven.** The sunk boards (`worn`) are gone. Now `worn` takes boards away at one edge, breaks piles and leaves
bits of railing, some blocks apart.

**One wood.** `patches` and `patch_share` drew a wood for every row: stripes. `patch` is one wood, for three to five rows together.
Planks can't be turned in Minecraft (their grain always runs east to west), so boards across the walk show in what is
done to them: whole rows are replaced, and missing ones are missing from an edge inwards.

**Held up:** piles in pairs about every 4 blocks, on the same rhythm as the lamps, half a block above the boards, and a beam under each edge.

**Rot is the Mirefen's choice**, not the default: `<boardwalk/>` doesn't read `wear` any more.

**Left out:** moss and hanging roots. A carpet of moss floats half a block above a slab, roots under the boards are under water, and vines
on the piles would spread while people play.

**The wisps** are flames without a lantern: particles at a marker, and an invisible `light` block. Nothing new in the language.

## Step 5 as built (2026-12-04)

How villages are laid out: docs/STRUCTURES.md, "`cluster`"; what an author sets: docs/LAYOUT.md, "The road's width" and
"Road styles"; heights: docs/TERRAIN.md, "Streets and lanes".

**The street first, then the houses.** The old layout packed houses round the square and then looked for ways between
them, so a street could only take what they had left. Now a main street runs from the square to the gate before any house is placed, with
its whole bed, and a house is placed together with its lane or not at all. That gives room and reachability without
special cases, and it made the villages look like villages: houses line a street with a gate at its end.

**Revised (2026-12-05): villages grow round the square in rings.** Scored by how far down the street their door
was, a village lined its street: Emberwick read as a road town, and a village of thirty houses (`tests/maps/big_village.rml`)
was a long street with houses on both sides (user: a cluster should be roundish, in layers round the square). Now a
place is scored by how near its door is to the square as the crow flies, and a big village grows in rings round the
square: rings and ways out of the square are guides that houses keep off and lanes run along cheaply, so lanes exist
only where houses stand on them. (First built as arcs laid before the houses and cut back afterwards: a 15-house
village with 3-wide lanes became a cross of empty arcs, so they are guides now; docs/STRUCTURES.md, "`cluster`".) The street is still laid first, but the outline cuts it, so it runs only
from the gate to the square. A round village is wider along the road than a street town; its shape is not bent to
fit an area's `length` (user: `length` belongs to `layout="route"`): a village that doesn't fit is the area's
error, as before. Considered: a separate `layout="street"` for the street town. Not added: it didn't fall out as a
parameter once the street no longer guided placement.

**Lanes follow the street.** `road.width` on a village is its main street. Lanes are about half of that
(3 for 5 and 7, else 1), `road.lanes` says otherwise. Considered: a second element property `lane` with a road design of
its own. It would be more general, but one design has to see the whole network anyway (borders stop at
junctions), and the lanes' differences come down to a width, a border and whether things stand along them. So lanes
are a `kind` in the same network, and `<road>` has `lanes`, `lane_border` and `<along lanes>`.

**No border and no lamps on lanes by default.** A kerb on both sides of a footpath is twice as much kerb as path, and lamps at
every door hide which way the street goes.

**A lane interrupts only its own side of a street** (`Spot.clear`), and `<along>` keeps half its usual distance in a
street: with a door every ten blocks on both sides there would be no lamps otherwise.

**One list of columns, one drawing.** Layout gives lines with widths (a side path still its cells), the ground heights;
`roads::networks` makes the network of every area from them, the design's build draws it, and all blocks go onto the ground
together. Only a path or a village in a case of a reactive `{% if %}` is drawn with that case. What is left of differences is
in docs/LAYOUT.md ("From layout to blocks").

**For road trees and graphs.** A network is lines (points with a direction, a distance, a width) that start at a
junction with an earlier one; a village's are already a tree of streets of different widths, each with its own kind.
`paving::rings` gives strips their columns whatever the lines are. Side paths still have cells and no
half steps: as full areas they get lines of their own, and `Paving::streets`, `trace` and the widths of one to two
blocks can go.
