# Proposal: road styles (2026-12-03)

Status: **under discussion** (user and main session). Replaces §9 and §10 of `late-placement.md`.
Needs late placement stage 3 (`place`, positioned builds). Syntax in examples is a sketch.

## Three layers

Most roads should be *configured*, not implemented (user): drawing a road that bends, climbs, crosses
water and meets other roads is hard, so it is written once.

1. **What the terrain needs to know** (native, `road_bed`): only what shapes the land and the route.
   - `width`;
   - how much it winds;
   - whether it is ground or a deck that crosses water (the land under a deck isn't held dry);
   - the room it needs beside it for things like benches.

   Not its blocks: the border and the paving are drawing (user).
2. **The core road** (std, `road`): one flexible implementation in RML on top of `road_bed`. It draws the
   surface, border and deck and places things along the road. Most designs are this component with other
   values. It is powerful, and so somewhat verbose.
3. **The default road** (std, `simple_road`): what an area gets if nothing is written. It reads inherited
   properties (`road.width`, `road.border`, `road.mix`, one thing to repeat and how often...) and
   configures the core road. This is what maps normally use: an area or a style sets a property or two.

An inherited property `road` holds the road element (`road={<road .../>}`), with `<simple_road/>` as its
default. A map author with unusual needs sets `road`; everyone else sets the simple properties.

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
in about 30 places in 5 files; it becomes a value per stretch of road.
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

## Road graphs

The hub and road-graph design (BACKLOG) comes later, and the core road must not stand in its way. So its build
gets a **network**, not one line: stretches (cells, direction, height, distance along) and the junctions where they
meet. Today's map road is a network of one stretch per area. With graphs there are more stretches and real
junctions, and only the core road has to handle them: which border stops where, what the middle of a
crossroads looks like, how far lampposts keep from it. Custom roads that only configure the core road get this for
free.

Open: whether one build draws a whole area's network, or is called per stretch and per junction. The first sees
everything, which spacing across a junction needs; the second is simpler to write. The proposal is the first.

## Decks and the Mirefen

- A road whose bed is a deck runs at one block above the water; where it meets ground there is a short ramp. The
  connecting roads between areas are always ground. The core road draws the deck and its posts.
- **The Mirefen** (design: Claude): shallow water, one block deep, nearly everywhere, with grassy hummocks standing
  out. The boardwalk is the dry way through; stepping off it isn't deadly, but wading is slow and the Murk is
  out there.
- **The wisp trail has no path:** players leave the boardwalk and wade after the wisps to the islet with the
  chest. The hummocks and the wisps have to make the direction readable.

## Order

1. Width as a value per stretch, with no change in looks (every map stays byte-identical at width 3).
2. `road_bed`, the core road and `simple_road`: surface and border, on every kind of road.
3. `along` with `place`, on the main road, side paths and access roads.
4. Decks; the Mirefen.
5. Lines for village streets.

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
