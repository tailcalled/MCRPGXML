# Terrain (v2)

`src/terrain/` turns a laid-out map into a landscape: hills, a marsh, a coast, a river, the
valley the road runs along, and mountains, forest or open sea beyond it. The design and its
decided answers are in `docs/proposals/terrain.md`; this file says what is built, how, and
what's missing. `rmlc render <map> --out <dir>` shows it (`terrain.png` from above,
`area<N>_*.png` obliquely, `--look X,Z,R` for close-ups; docs/RENDER.md).

v2 (after the first full play-test, decision log 2026-11-29): the edge is mountains rising in
broken tiers instead of a cliff wall, with **invisible barriers** wherever the land alone
wouldn't keep players in; `edge="sea"`, and edges per area with blended transitions; sites level
only around their footprints and leave more room before the edge; the route **winds**; slabs
only on the one row at each step, and the road follows the land; a **sea stack stands in the
water and a bridge reaches it**; rivers run in valleys, meander and continue into the scenery.

```
layout (2D) ─► skeleton (features.rs) ─► route profile (profile.rs) ─► shape (shape.rs:
solve.rs, noise.rs, water.rs) ─► settle the layout ─► realize paints it (paint.rs)
```

## In the language

**Landforms** are native elements of kind `Landform` (`src/check/prelude.rml`). A landform is a
**container**: what it holds stands on its top, and its shape blends out into the land beyond its
footprint. The checker treats the kind as transparent (`check/markup.rs`, `is_landform`): a
landform goes wherever what it holds may go, so `<sea_stack><lighthouse/></sea_stack>` sits in
an area and `<marsh><area>...</area></marsh>` sits in the map. Heights are blocks above the
sea's surface (y 62), except a hill's `rise` (above ordinary land, which is 3 above the sea).
The natives carry the plain names (structures v2; before, `std/landforms.rml` wrapped natives
called `plateau`, `peak`, `pillar`, `basin`, `wetland`, `sea`, `channel`; the code still calls
the forms by those names, `terrain::features::Form`).

| Native | Form | Kind of feature | What it does |
|---|---|---|---|
| `hill(rise, size?)` | plateau | region | a flat top `rise` above the land, long smooth slopes |
| `mountain(height, size?)` | peak | point | a summit pad with steep, concave slopes |
| `sea_stack(height, size?)` | pillar | point | sheer sides and a short scree apron |
| `lake(depth, water, size?)` | basin | region | an oval hollow; its water sits 2 below the road |
| `marsh(level)` | wetland | region | ground at its water level, pools below and hummocks above |
| `shore(sea)` | sea | region (its edge is the shoreline curve) | the sea on one side of the road |
| `ridge(height, toward)` | ridge | curve | a crest along its area's side, beyond the lanes |
| `river(width, depth)` | channel | curve | a river across the road, under a bridge |

The route itself is the fourth curve (below). How each is laid out (`src/layout/landform.rs`):

- **with children** it's measured like a packed container plus 2 blocks of top all round
  (at least its `size`), and laid out beside the road like any site;
- **around an area** it's a pure wrapper: the map lays the area out as usual, and the landform
  shapes the whole area (`<marsh><area>`, `<shore sea="right"><area>`);
- **childless** `shore`, `marsh` and `ridge` take no space and shape the area they're written in;
  `river` is a strip laid across the road (`side` defaults to `across`); the others take
  their `size` beside the road.

**`std/landforms.rml`** keeps only compositions of them: `islet` (a low hill in a marsh or a
lake), `pool` (a small deep lake) and `beach` (a dry hollow just above the water line).
`examples/landforms/map.rml` walks past all the natives (renders: `out/terrain-v2/`).

**Ambience** comes from inherited properties of the areas: `biome`, `roughness` (0 smooth to 1
rugged, default 0.3), `edge` (`forest`, `cliffs` or `sea`, default `forest`; set per area, e.g.
mountains for the map and `forest` around a marsh), `palette.path` (the road's block) and, for
bridges, `palette.floor` (deck), `palette.post` (rails) and `palette.frame` (supports).

## How it works

1. **Skeleton** (`features.rs`). Layout has placed everything in 2D. The terrain reads the
   landforms with their footprints, the areas with their ambience, the route's centre line (one
   point per x), and the **sites**: the rigid pieces of the tree (`terrain::units`). Areas,
   landforms, placeholders, groups and spread-out layouts (`scatter`, `grid`, `cluster`) split
   into their children; anything else (a leaf, a component with packed children, a building)
   stands as one piece.
2. **Route profile** (`profile.rs`, the proposal's option b). A plateau, peak or pillar beside the
   road is a *hard* requirement: along the stretch of road beside it, the road runs at its top.
   A wetland or sea around a whole area is *soft*: the road keeps to its level where it can.
   Elsewhere the road wants ordinary land and eases between requirements. The road never climbs
   more than 1 block per 3 of road: two hard requirements too close for their difference in
   height are an error ("the road is too steep here: it must climb 20 blocks to reach this
   pillar but has only 10 blocks of road since the plateau before it ... about 50 more blocks
   of road are needed"), and two at once beside the same stretch at different heights is an
   error too. The profile is a slope-limited envelope of what is wanted, in whole blocks; the
   one row of road just below each one-block step gets a bottom slab (uphill or down), so the
   road never needs a jump and slabs never run along it. It is computed **twice**: from the
   landforms alone (it shapes the valley), then again after the land is shaped, wishing for the
   land's own height wherever no landform asks for a level, and meeting it halfway between
   cutting and filling, so the road follows the ground instead of digging in.
3. **Background targets** (`shape.rs`), composited in priority order: beyond the edge,
   mountains (cliffs), wooded hills (forest) or the sea floor (sea), blended by per-edge weights
   that ease over area borders and wander more the farther from the road; the sea, deepening
   away from its shoreline;
   wetlands at their level; the route corridor at the road's level. Everywhere a weak pull
   toward the **ambient level** (a lower envelope of the road's level over about a hundred
   blocks, so a hill the road climbs over still stands above its surroundings) plus a gentle
   rise away from the road, so the road runs along a valley floor.
4. **Solve** (`solve.rs`): a screened membrane through those targets, at a quarter resolution,
   by cascadic multigrid (fixed sweep counts per level). Where a target is strong it is kept
   exactly (`lerp(solve, target, weight²)`); between and beyond targets the land interpolates
   smoothly, so terrain blends between areas and continues outside them.
   Then the **foot of the mountains** where the edge is cliffs: steep, broken slopes in three
   tiers (ledges with rock faces between, wandering risers, crags), from 2 to 22 blocks high
   and 4 to 14 wide, varying along the band (never out in the sea).
5. **Landforms** are then blended in *locally*, each with its own falloff beyond its outline:
   plateaus a smoothstep skirt (reach 2.4 × its rise) and a top that swells gently toward the
   middle and rolls a little (not a table), peaks a concave one, pillars a broken superellipse
   outline with mostly sheer faces, ledges and a crumbling rim,
   ridges a crest line, basins an oval bowl with a rim, wetlands pools from noise. Outlines are
   rounded and wobble by a low-frequency noise keyed by the landform's path.
6. **Detail**: "eroded" noise (octaves damped by the slope of the octaves before them, which
   looks like valleys and ridges shaped by water; no simulation), scaled by the area's
   `roughness`, fading out near the road and on landform tops, rising in the scenery.
7. **Rivers**: a course straight across the road and meandering more and more away from it,
   running on 28 blocks past the edge into the scenery; a **valley** along it (the land comes
   down toward a floor that only falls downstream), carved before the road's second profile so
   the road dips to the bridge; then the channel, its water stepping down in pools toward the
   lower end, under a bridge (palette deck and rails) where the road crosses.
8. **The route** is laid exactly: its columns at the profile's level, shoulders easing into the
   land over 5 blocks.
9. **Sites** (ground contact, below), then the route again.
10. **Sea stacks** stand apart (below), the **forest band**, **water** (below), then
    **invisible barriers** (Boundaries).
11. **Settle**: every site moves to its level (`Terrain::settle`); something standing at a mark
    of a `build` moves with that build; containers re-fit their children; roads and the spawn
    take the graded level.
12. **Paint** (`paint.rs`): rock under everything (a chunk-sized box at a time); per column
    three layers of subsoil and a surface chosen from fields: rock where the land is steep (a
    smoothed 5×5 gradient with a noisy threshold, so slopes don't stripe), sand or gravel near
    water (mud in a marsh), stone then snow high up, else the biome's soil with patches (coarse
    dirt, podzol, moss). Water, the road (`palette.path`, slabs on half steps), bridge decks.
    Plants in drifts and patches, trees in groves (by biome, keeping off the road and site
    footprints but growing right up to them), lily pads on marsh water, vines in swamps.
    **Biomes** per 4×4 column cell from the areas, blended along the route: the border between
    two areas wanders by up to 44 blocks away from the road, so biomes and edges don't change
    along straight lines.

## Ground contact

The proposal's rules (docs/proposals/terrain.md, "Ground contact"), as built:

- A site's level is the one that disturbs least: the **median** of the ground under its footprint,
  never below water planned there (a site in a marsh or the sea gets an islet).
- The reshaping is **soft and local**: inside a rounded, noisy outline half a block to 2 blocks
  beyond the footprint the land is at the level; beyond it the pull drops to 80% at once and
  eases off with a smoothstep over 3 to 10 blocks (longer where the level differs more), so
  the land around never fully flattens. Nothing beyond that is touched. Inside the footprint
  the ground is exactly the level (so nothing pokes into a floor).
- Every site keeps 9 blocks of playable room around it before the edge can begin (3 for a
  single block), so slopes up to the mountains start well away from buildings.
- Trees and plants keep off the footprint only, so they reach the walls.
- What a structure needs is on the `Ground` trait (`layout/ground.rs`), for the structure
  library: `stand_y`, `surface_y`, `natural_y` (before levelling), `water_y`, and
  `site(path) -> SiteGround` with the chosen `floor_y`, the footprint, the natural ground's
  `natural_min`/`natural_max` under it (how far a foundation must step down, how deep it cut in)
  and `wet` (stilts look right). Exposure (a plinth on the downhill side, a raised doorstep) is
  the structure's job; the terrain doesn't hide it.

## Water

All water is **sources**, and every water block has water or solid ground on four sides and below
(docs/research/minecraft-tech.md §11, "still water"): no block update can ever change it.
`water.rs`: planned water (sea, lake, marsh pool, river) fills columns whose ground is below its
level; the sea floods low land connected to it; then one pass raises **banks** wherever water
borders lower dry ground or lower water (a river's steps become rock ledges, weirs). The rim of
the written world is raised so no water touches the void. Tested on the terrain grids and on
every water block written to the world.

Rivers step down in still pools with ledges between them, not flowing water: stable without any
fluid ticks, at the cost of looking like a chain of pools rather than a current.

## Boundaries and scenery

The **playable strip** is the road's reach (9 blocks), the area's own width around the road
(opening into bays and narrowing by noise), and 9 blocks around every site. Beyond it, after 6 to
20 blocks (a wobbling start), comes the **band** where the edge begins, then **scenery** to 80
blocks from everything placed.

- **Cliffs**: the mountains' broken foot rises from the band (above) and the mountains behind
  it. No wall: where the foot is steep, it stops players by itself.
- **Forest**: band columns are a thicket of leaves with trunks from the ground to at least 4
  blocks up and 4 above the land behind, crowns above, a fringe of 1-2 block bushes in front
  (only on gentle ground, so they never make a stair), dense forest behind.
- **Sea**: the land runs down to a shore at the band and the sea floor deepens beyond it.
- One per place (the largest weight of the areas' inherited `edge`); the scenery's shape blends
  between them where areas with different edges meet (over about 50 blocks along the road,
  wandering far from it).
- **Invisible barriers** (`minecraft:barrier`): a flood from the spawn over what a player could
  reach (a block up, any drop, swimming on the surface, the forest band's height included); each
  dry column it reaches past the barrier ring (4 blocks past the band's start for cliffs, partway
  up the foot; 1 for forest; 5 for sea) becomes a barrier column from the ground to 4 blocks above
  anything standable within 3 columns, and the flood stops there. Where the land is steep enough
  or the forest high enough nothing reaches the ring and no barrier is placed. Plants and trees
  keep off barrier columns.
- Barriers can't stand in water (a barrier can't be waterlogged: it would leave a seam in the
  surface), so water past the ring leads on, and the coasts of the scenery are 2 above the water:
  nobody climbs out beyond the edge. The world's rim is raised.

`terrain::walk::escape` checks it: a generous walker (jumps a block, falls any distance, swims on
the surface, walks through plants, reads the real blocks, barriers included) floods from the
spawn and must never land beyond the band. The tests run it on several seeds of a map with every
landform, a map with sea, forest and cliff edges, and the lamplighter map.

## Sea stacks

A `pillar` beside the road stands 8 blocks out from its lane (`STACK_GAP`, reserved by the route
layout). By the sea, the ground between it and the road's shoulder drops to the sea floor
(steeply from the shoulder, sheer at the stack) and fills with sea, and a **bridge** spans the gap
straight out from the road at the stack's middle: a 3-wide deck at the road's level
(`palette.floor`), rails (`palette.post`) and supports every few blocks down to the bed
(`palette.frame`). Its lip juts out over the face here and there (loose blocks, a cheap undercut
look). The road beside it still runs at the stack's top along its stretch, on a headland.

## The route (layout)

`src/layout/route.rs`: the map's areas stay in order eastwards (one road point per x, so it can
never cross itself), but the road **winds**: inside an area an S-curve through control points on
alternating sides (keyed by the area's path, up to 13 blocks either way, at most 0.6 blocks
sideways per block), a slight drift in heading, and wider swings away from big things beside it
(a village, a hill) unless something on the other side is in the way; straight under things on
the road (a gate, a bridge). Things beside the road keep clear of it over their whole length.
Between areas, connectors of 12 to 24 blocks jog sideways, leaning back toward the start line.

## Determinism, cost and locality

- All randomness is noise keyed by the seed and a **position** (or a landform's tree path), never
  a shared stream. Only IEEE-exact float operations (`+ - * /`, `floor`, `sqrt`); no `sin`/`exp`.
- Every loop is bounded (fixed sweep counts, BFS over a finite grid with a guard).
- **Cost**: the lamplighter map (about 650 × 190 blocks of route, 807 × 354 columns with scenery)
  builds in about 0.8 to 1.0 s in total on this machine (`rmlc build`, release, measured with
  other agents loading it to 20; v1 was 0.45 s idle), terrain included; the
  whole test suite's terrain tests take about 2 s (optimised test profile). No caching or
  `--quick` switch is needed yet.
- **Locality**, honestly: the solve is global, but screened (a feature's pull fades over about 40
  blocks), and the landforms, sites, rivers and barriers are local. What isn't local is the
  **route profile**: changing a landform's height changes the road's climb back to the previous
  and on to the next *hard* landform (a plateau, peak or pillar beside the road), and the ambient
  level smooths over about 80 blocks of road. Tested: changing the pillar at the far end of a
  map changes 12% of all columns (around the pillar and the road's climb to it) and none at the
  plateau before it. Where there's no hard landform in between, an edit's reach along the road
  is as long as the climb it changes. Layout itself isn't local either: a longer area moves
  everything after it along x.

## Limits (v1)

- **2.5D**: no arches, caves or tunnels (the proposal's "volumes"); a sea stack's lip is the one
  overhang. `underground` areas are laid on the surface.
- **No `<scenery>`** element yet (features placed beyond the strip on purpose); the scenery is
  generated from the edge.
- `climb` (the optional override of the route's height) isn't read; there are no explicit stairs.
- Rivers are still pools with ledges (see Water), always cross the road north-south, and end in
  the scenery (spring and sink) unless they reach the sea.
- The road still runs at a stack's top along its whole stretch (a headland); a causeway at low
  tide isn't modelled. The bridge goes straight out from the stack's middle, wherever the
  lighthouse's door is.
- The route always heads east: it bends up to about 30 degrees but never turns north or back.
- The road is a 3-wide strip of `palette.path` with shoulders; `approach` and `path` are ignored.
- Biomes switch at 4-block resolution with a dithered, wandering border; the `trees` property is
  ignored (density comes from the biome).
- Sites are rigid units chosen by the rules in "How it works" §1; a large placeholder container
  is split into its children, so stand-in villages follow the ground piece by piece.

## Open questions

1. **`edge` and `roughness`**: `edge: Edge` (`forest`, `cliffs`, `sea`; `cliffs` now means
   mountains with a broken foot, so `mountains` might be the better name).
2. **Heights are absolute** (above the sea), so `<hill rise={8}>` beside a road that is already high
   is barely a hill. Should landform heights be relative to the land around them instead? That
   would make the route profile depend on the solve (a loop) unless "the land around" is just
   the ambient route level.
3. **The road must reach every carrying landform's top along its whole stretch.** A village on a
   hill then has the road running along the hilltop beside it. Alternative: only the landform's
   entrance (one point) must be reached, and a short path climbs from the road. Needs a notion
   of entrances.
4. **Sea stacks** now stand apart with a bridge (above); the road still runs at their top beside
   them. Only the bridge's start (one point) needs the stack's height (question 3).
5. **Fill under a footprint.** Inside a site's footprint the ground is exactly its level: cut
   on the uphill side, filled with soil on the downhill side, so nothing floats or pokes into a
   floor even before structures handle it. The rules prefer exposure (a plinth on the downhill
   side) to moving the ground: a structure can still draw its plinth over the fill, since
   `natural_y` and `SiteGround::natural_min` say where the natural ground was. Should the
   terrain leave the downhill gap open instead, once the structure library draws foundations?
6. **Locality** (above): accept that an edit changes the road's climb up to the neighbouring hard
   landforms, or pin the road's level at area borders (each area gets a fixed entry/exit level,
   at the cost of more climbs)?
