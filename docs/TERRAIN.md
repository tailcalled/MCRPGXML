# Terrain (v9)

`src/terrain/` turns a laid-out map into a landscape: hills, a marsh, a coast, a river, the
valley the road runs along, and mountains, forest or open sea beyond it. The design and its
decided answers are in `docs/proposals/terrain.md`; this file says what is built, how, and
what's missing. `rmlc render <map> --out <dir>` shows it (`terrain.png` from above,
`area<N>_*.png` obliquely, `--look X,Z,R` for close-ups; docs/RENDER.md).

v2 (after the first full play-test, decision log 2026-11-29): **invisible barriers** wherever the
land alone wouldn't keep players in; `edge="sea"`, and edges per area with blended transitions;
sites level only around their footprints and leave more room before the edge; the route
**winds**; slabs only on the one row at each step, and the road follows the land; a **sea stack
stands in the water and a bridge reaches it**; rivers run in valleys and continue into the
scenery.

v3 (the review of v2, decision log "terrain v2 review"): v1's **mountains** are back (v2's
tiered foot made them sheer and grey), eased in from the meadow through foothills; the forest
edge is a **treeline of real trees** packed too tight to pass; the barrier fallback runs on the
painted world in 3D with the player's height; the **marsh** dries out before the treeline
instead of meeting it with cliffs; villages are grounded **building by building**
again; the sea stack has a ragged plan, ledged faces, an undercut and rubble, and its bridge an
**arch** and joined rails; **rivers fall** from pool to pool (stable falling and flowing water),
run on under bridges, and have soft banks you can climb out of; no water sits in a biome where
it would **freeze**.

v4 (the play-test of v3 and of the underground work): **buildings meet the ground as it is**
(their plinths step down the slope; the terrain no longer raises pads under them) and squares
are **paved ground** that follows it (`box.pave`); the sea stack's **land side** has the same
ledged faces as its sea side and the sea has **undercut** it all round; **mountains ease down to
the sea** (a low, rocky shore instead of a wall); the Underdelve's mountain is the **same
mountain** as the edge's, its mouths are **portals set in rock faces** (an exit portal too),
the road keeps one level through them, and the side chambers are **carved to their passages**;
the **treeline** is separate trees (trunks, domes and cones with sky between them) over a dense
understorey; the playable strip no longer reaches up mountain flanks (the barrier gaps); a
**causeway** carries the road over **shallows** (a new landform); the Great Hall is a
**cistern**. Measured on Emberwick (the village and 6 blocks round it, road excluded): v3
changed 1679 of 5510 columns (sum of changes 1793, raised up to 2, cut up to 2); v4 changes
125 (each by one block: the square eased toward its level), buildings none.

v5 (the play-test of v4): **no seams** (far from a winding road the land's level came from
the nearest road point, which jumps from bend to bend: steps of 1 to 3 blocks of bare rock
along lines across the land either side of Emberwick; it now comes from the road abreast,
averaged over a window as wide as the distance); **no walls round the sea** (the scenery's
coasts were raised two above the water: a stone rim round the water near Gull's Tooth; a
swimmer now meets invisible barriers on land); mountains meeting a valley come down in
**spurs and bays** (Emberwick sat in a smooth cut-out); the **treeline's trunks** never show on
the outside of the leaves; the Underdelve's **mouths are set in the mountain** (a face over each
portal, wings coming forward round the forecourt), its mountain rises in **ledges from a
wandering foot** (the entry was a plain wall), and its **road slopes** through natural cave,
level only under what stands on it; the cistern's steps are **waterlogged** while it is
flooded and its **grate closes the doorway** from wall to wall; the **shallows are a block
deep** (they read 3: a lake's default) with sand and mud flats, sandbars and seagrass; builds
on footings (std's well) **meet the ground as it is**.

v6 (the user's review of v5, the "Terrain v6" mission): a **new terrain model**. v5 targeted
the whole playable strip (the road's reach, up to 32 blocks of area width either side, 9 round
every site) at the road's level and let the edge begin only 6 to 20 blocks past it, so
Emberwick was one floor within 2 blocks of the village level for 140 blocks and all relief was
squeezed into a band climbing a block per block (the user's screenshot: equal terraces, stone
staircases, an abrupt meadow edge, like a quarry). Now:
- **Two layers.** The **near land** (where players walk) is a real target everywhere: the road's
  level (from the landforms that hold it at a water level only), a gentle valley rise away from
  the road, and a character of its own (`shape::near_relief`: rolling ground, the odd low knoll
  or hollow, benches), calm by the road (v9: only where something holds the road at a level). The **far terrain** (mountains, forest hills, the sea
  floor) stands on the near land past the **seam** (the band's start), and the two blend only
  over 3 blocks either side of it, so nothing stretches across a gap as an even ramp.
- **Mountains** rise gently at the foot and steepen toward the crests (`shape::mountain`; v1 to
  v5 rose at once and eased off higher up: a wall). v5's spurs and bays and the Underdelve's
  ledges are gone (the ledges were the terraces).
- **Hills and mountains are measured from the land around them**, in fixed passes: the base
  land (near and far, no hills); each `hill`/`mountain` measures the median of a ring of near
  land 4 to 14 blocks round its footprint, in tree order (one on another measures from the
  other's top), and its top is that plus its rise; then the road's profile and the rest. A hill
  never pulls higher ground down (v5's absolute top dug a stone-walled pit in the experiment).
  Emberwick's `<hill rise={8}>` now stands 9 above the land 15 to 30 blocks out (v5: 1).
- **The barrier is the seam**: for cliffs the ring is at the band's start (v5: 4 blocks up the
  foot), so nothing reachable lies in far terrain (test `no_climbing_the_mountains`, rewritten).
- **Buildings dig in** (Ground contact, below): they settle at the median of the ground under
  their walls (v5: the upper quartile plus a plinth course: several blocks above the land on
  a slope), the terrain cuts the uphill side back to the floor, and a ground-floor window that
  would look into a cut deeper than 3 blocks is left out.
- Smaller items: road shoulders widen where the land is far above or below the road (up to 12
  blocks; a road climbing a hill's flank was a stone dyke); the treeline's crowns are placed
  round their trunks (v5 swapped exposed logs for leaves); the Underdelve's entry is pushed
  back into the mountain (the wings either side of a mouth are the mountain's slope coming
  forward, sheer only round the portal); shallows on a stony shore are gravel; a wide prop or
  stand-in beside the road is eased toward its level, not levelled flat; a hill's `rise` in a
  marsh means its height above the marsh's water, not above ordinary land.

v7 (the user's review of v6, the "Terrain v7" items):
- **The road keeps to the land beside a hill.** Only a landform the road *crosses* sets its
  level (`profile::crossed`: route points inside the hill's or mountain's top, or the
  landform holds the road's area); v6 ran the road at the top of every hill or mountain
  beside it, pulling a strip of land up to Emberwick's hilltop with a hole between hill and
  road. The road now follows the natural land under the slope limit and cuts or fills only
  where it must. A sea stack still holds the road at its top abreast of it (its bridge leaves
  from there; see Limits). Measured (`terrain_report`, seed 42; "road vs land" is the road's
  level against the land before the road, along each area; earthwork is the sum of
  |surface − land| over road and shoulder columns): Emberwick max 6, p90 6 → max 0, p90 0,
  earthwork 3357 → 524 blocks; `examples/slope` max 4 → 0, 1980 → 0; `examples/landforms`'
  woods before the mountain max 14 → 0 (7189 → 0) and the mountain's own area max 13 → 7,
  p90 12 → 4 (8530 → 1085).
- **Access roads.** A village on a hill is reached by an access road from the road
  to its gate (one beside the road too, without a hill): layout runs it from the village's entrance down the hill's front skirt
  (`layout::landform::access_road`, winding across the slope and back, its bends as wide as a
  block of climb per 3 of road needs, with a third to spare; a straight slant until the user's
  critique of 2026-12-02; test `access_roads_wind_up_their_hills`) and the area
  joins it to its road (`route::join_access_roads`, a `Paving` marked `access`). The terrain
  lays it as a road after the main road (`shape::access_routes`): its centre line from the
  road to its far end, graded under the road's slope rules (`profile::grade`: exactly the
  road's level where it leaves the road and the land's at the gate, the land between, cutting
  bumps and filling dips by halves, a bottom slab on the row below each step), 3 wide
  (or `road.width` where that is set: docs/LAYOUT.md, "The road's width") in the
  area's `palette.path`, its shoulders easing into the hillside over wider banks than the
  main road's (a sunken lane, not a gully). The gate stands on it at its level.
  Emberwick's climbs from y 65 to y 75 over 50 cells, never more than a half block from one
  cell to the next nor a block in any 3.
- **Skirts.** A hill's or a mountain's slope takes room beyond its top (`features::skirt`:
  2.4 blocks per block of rise for a hill, 1.6 × rise + 6 for a mountain), and layout makes
  that room part of its footprint, so a sibling (the arrival, the thicket) never stands on its
  flank by accident; the terrain fits the slope inside it. A child placed there on purpose
  says `at="slope"` (a spot hills and mountains offer, docs/LAYOUT.md "Named spots"): it
  stands in the skirt, halfway down, facing downhill, on the natural slope with its own small
  local levelling like any site (`examples/slope`: three houses and trees on a hill's flank).
- **Hill shapes.** A hill's or a mountain's top is shaped from what stands on it
  (`features::outline`): the union of its contents' footprints (their leaves, a village's
  streets and palisade) grown by 2.5 blocks and smoothed by a closing of radius 5, with a
  noisy edge at two scales; a hill with nothing on its top is a superellipse of its `size`
  (between an oval and a box), not a rounded rectangle. Layout keeps rectangles. Emberwick's
  top covers 67% of its bounding rectangle (v6: the rectangle).
- **The flat shelf at the Underdelve's exit** (play-test of v6: south of the exit mouth, its
  south-east corner at (542, 87) with seed 42): not the mouth's forecourt (its footprint is
  6 × 11 and levelled only there) but the rock face round the mouth (`cave::mouth_faces`),
  which faded toward the road's level and so raised every lower column within 36 blocks of
  the mouth to it (a level shelf of land at y 65 over the low shore, and another north of
  the mouth). It now fades toward the land as it is. Test `no_flats_at_mouths` (both gone in
  v9: the mouth sits at the mountain's own foot).
- **No wall where the far terrain rises** (play-test of v7: seed 42, north of the road in the
  Mirefen, a long, straight, bare stone cliff; seed 0 has one along z ≈ -10, x 239 to 355).
  Not the near/far seam itself: there near and far agree (the hills and mountains start at
  the near land's level and rise from it). It was the **marsh's spread**: a marsh round a
  whole area levels the land 22 blocks (plus a wobble) beyond its area, which reaches 30 to
  40 blocks past the seam, and its edge eased back into the land in a fixed 10 blocks (16 for
  its background target), whatever stood there. Behind the Mirefen the forest hills stand 20
  above the marsh by then: a bank 2 to 3 blocks per block, as long as the marsh's straight
  side. Now a blend toward a level eases over a width that grows with the climb
  (`shape::ease_width`: 3 blocks per block of difference, at least the old width, at most
  60), so the hills rise out of the marsh in a long foot slope. Test
  `the_far_terrain_rises_from_the_seam_without_walls`: from 6 blocks inside the seam to 12
  past it (mountains, which steepen toward their crests past their foot, as v6 meant) or 40
  past it (forest hills, the sea floor), no stretch of more than 20 columns climbs more than
  8 blocks in 6 outward, on the lamplighter and the landforms at seeds 0 and 42. Longest
  such stretch, lamplighter seed 0: 925 columns → 0; seed 42: 0; landforms: 18 and 7 (a
  river valley's head and the end cap at the route's start). Renders: `out/terrain-seam/`
  (`before/` and `after/`; `look0_*` in `seed0/`, `seed42/` and `mountain/`).

v8 (the terrain leftovers of v6 and v7):
- **A climbing bridge to a sea stack.** A sea stack beside the road sets no level for it
  (`profile`: like a hill, only if the road crosses it), so the road keeps to the land abreast
  of it (v7 ran it at the stack's top along its whole stretch: Gull's Tooth's road stood up to
  7 above the land on a headland, the landforms map's up to 15). Its bridge climbs instead
  (`shape::bridge_climb`): straight out from the road at the stack's middle, from the road's
  level to the top, in half steps (a bottom slab of the deck's wood on every other row: the
  road's own way of climbing) where it has two rows per block of climb, else a stair on each
  row that climbs (a stepped bridge, `palette.floor`'s stairs facing the stack); where even a
  stair per row isn't enough, up to 4 steps are cut into the stack's rim (short of anything
  standing on top), the rock either side as their walls. A taller stack stands further out
  (`shape::stack_gap`: its height less 2, at least 8; the route layout reserves it), so its
  bridge has the rows. The arch under the open span is rampant: each half drops as far below
  the deck as its own end allows. Measured (`terrain_report`, seed 0; road vs land along each
  area): the landforms' shore max 15 → 0 (earthwork 6930 → 423 blocks), its mountain area
  (which the stack's climb pulled up too) max 7 → 0; the lamplighter's Gull's Tooth max 4 (on
  the causeway, which shallows hold a block over the sea), its bridge climbing 5 blocks in
  half steps over 13 rows. Test: `a_sea_stack_stands_in_water_and_a_bridge_reaches_it` (the
  road abreast within a block of the land, the bridge from the road's level to the top, a
  block a row at most, a stair or a slab on every step).
- **Underground areas turn.** The tunnel is carved from the route point nearest each column
  (its distance from the road decides the vault's shape), rooms and forecourts take the level
  of the road nearest them, side passages run from a side path to the road along the grid
  direction nearest the way there, and the mouths' faces and wings are set in the road's frame
  at each mouth (snapped to the grid, as a river's course and a sea stack's bridge); the
  mountain's stretch is route indices (`features::Underground::k_in..k_out`, the first and
  last things along the road found by the road abreast of them). So `<turn>` inside an
  `<area underground>` (or one leading into it heading any way) works; v7 made it an error.
  Rooms aren't carved past a mouth: an exit portal's forecourt is in the open (v7 carved it
  as part of the portal's room, so the mountain's cover roofed it over, the road painted on
  the rock above). Test: `an_underground_area_turns` (east in, south out past a worked vault,
  a gallery and a side chamber: enclosed, covered, walkable, mouths in rock, no flats round
  them), and the Underdelve's tests as before.
- **Props level the ground under their foot only.** A rigid piece's foot is the columns
  where it stands something on the ground (`SiteIn::stands`: its builds' blocks at y 0, or at
  y -1 when not `box.pave` paving, and its blocks and markers; unknown for a reactive
  `{% if %}`). A small prop or a thing on the road is levelled round its foot (the exact
  levelling and its soft falloff measured from the foot, not the footprint), and elsewhere in
  its footprint the ground is only kept from poking up into it (v6 levelled the whole
  footprint exactly: a flat pad). The lamplighter's `tunnel_mouth` paves its forecourt
  (`box.pave`), so only the portal's row is levelled and the rubble follows the ground. Test:
  `a_prop_is_levelled_under_its_foot_not_its_footprint`.
- **Hidden reactive cases** (docs/LAYOUT.md, "Reactive footprints"): the terrain is shaped
  once, for whichever case shows, so the pieces of a hidden case of a `{% if %}` that splits
  get sites (`terrain::hidden_units`) and settle at them, the terrain digs round hidden
  buildings too, and a village in a hidden case on a hill gets its access road. Test:
  `hidden_cases_get_sites_digs_and_access_roads`.
- Checked and dropped from the backlog: "the road still runs at a hill's top along its whole
  stretch" (v6's open question 3) no longer holds since v7; beside `examples/slope`'s hill the
  road is on the land (road vs land max 0, earthwork 0).
- Renders: `out/terrain-v8/` (`before/` and `after/`: `lamplighter/look0_*` Gull's Tooth's
  bridge, `look1_*` and `look2_*` the Underdelve's mouths; `landforms/look0_*` the tall
  stack's stepped bridge; `after/underground_turn*` the probe map `underground_turn.rml`).

v9 (docs/proposals/tunnel-mouths.md, accepted as a trial, then revised): **a tunnel mouth sits
at the foot of the mountain itself**. The mountain over an underground area is the far
mountains' kind (`shape::mountain`), its foot line pinned through each portal's plane; near
the mouth its foot rises faster, at the far mountains' steepest, until there is rock enough
over the opening; cover over the carved space is the mountain's own height. The cover cones,
the cutting, the mouth faces and their wings are gone (section "Underground", "The
mountain"). The trial's first version (one cliff for the map: a cliff at the mountain's foot,
a plateau behind it, crags on every cliffs edge) was dropped after the user's play-test: the
far mountains have no cliffs, only steep slopes with rock where steep. Second revision (the
user walked the first: "massive progress"; O.1 to O.6 in the proposal): the foot line 2 blocks
in front of the portal's face, the mountain's full height over the stretch by the sea, the
edge's range going on across the stretch, the far terrain's full detail on the mountain, the
cover's rock falling away round the portal instead of a wall at the foot, and the road level
only 4 points out of a mouth (`MOUTH_LEVEL`, 12 since v4).

v9, also (the user: the main road was "flat as a pancake" inside areas; investigation
`docs/reports/current/2026-12-08-flat-road.md`):
- **The road follows the land's own relief.** The profile's second pass follows the shaped
  land, but v6 to v8 pinned the land within 3 blocks of the road to the first pass's level (the
  corridor target at weight 1) and calmed `near_relief` and the detail noise there, so the
  land under the road was flat and the second pass gave the flat first pass back. Since v7 and
  v8 took away the hill and stack holds, nothing else gave the road any slope. Now
  `shape::free_road` says how free the road is per route point: **held** (0) where a landform
  holds it at a level (`profile::held`: a crossed hill's or mountain's top, shallows, a marsh's
  or a shore's water level, a deck over a lake and its shore), through a mountain and its
  mouths' level stretches (`MOUTH_LEVEL`); **free** (1) `FREE_EASE` (16) points away from all of them. Where it is free, the near land's
  relief and its full detail run on under the road, and the corridor target is the first pass's
  level plus that relief, so the second pass has relief to follow: it eases over knolls and
  through hollows under the slope rule (a block per 3, cutting and filling by halves), and the
  land beside it meets it as before (shoulders). Where it is held, nothing changed. Hills beside
  the road still set nothing (v7's reason stands).
- **Level where something meets the road.** Now that the road has steps, the second pass keeps it
  level (`profile`'s `level` stretches, `shape::level_stretches`) through what stands on it (a
  site its centre line crosses: a gate, a portal, the wrecked cart) and where an access road
  leaves it (its points nearest the access road's cells on it, and three more either way), at
  the ground's mean there as far as the landforms' levels allow, so neither sits on a step and
  the access road leaves at the road's own level (an access road starting on a slab row failed
  `access_roads_are_walkable`). The land round them keeps its relief: a junction on a knoll is
  a level stretch on the knoll's top.
- Measured (Lamplighter, seed 42; height changes along the road per 100 blocks / range in
  blocks): Emberwick 0 / 0 → 8.9 / 4 (y 63 to 67), the orchard road 1.6 / 1 → 1.6 / 1 (the
  land under it is nearly flat there at this seed, and the wrecked cart holds its end), the
  Mirefen, the Underdelve and Gull's Tooth unchanged (held: the marsh's level, the tunnel, the
  shore's level). Over seeds 0 to 19 and 42 (changes per 100 blocks, mean range): Emberwick 0.0, 0 →
  5.2, 2.7 (at most 4); the orchard road 2.5, 1.5 → 5.2, 2.0 (at most 5); the others unchanged. Test: `the_road_follows_the_relief_of_a_plain_area` (a plain area at three
  seeds: the road changes height at least half as often as the land 10 blocks either side of
  it, and stays within 2 blocks of the land under it; on v8 it measured 0 changes).

Underground (the first local 3D pass): an `<area underground>` runs its road through a **tunnel
inside a mountain**, with carved rooms for what stands along it and side passages to the areas
inside it; the mountain is raised over it so you can't see the dungeon from outside (section
"Underground").

```
layout (2D) ─► skeleton (features.rs) ─► route profile (profile.rs) ─► shape (shape.rs:
solve.rs, noise.rs, water.rs, cave.rs) ─► settle the layout ─► realize paints it (paint.rs)
```

## In the language

**Landforms** are native elements of kind `Landform` (`src/check/prelude.rml`). A landform is a
**container**: what it holds stands on its top, and its shape blends out into the land beyond its
footprint. `Landform` is a subkind of `Region`, like `Area` (docs/CHECKER.md, "Kinds"): a
landform goes where a region may, whatever it holds, so `<sea_stack><lighthouse/></sea_stack>`
sits in an area and `<marsh><area>...</area></marsh>` sits in the map, but no landform goes in a
room. A component rooted in one (std's `pool`) is a `Landform` too, so a slot that should take
one says `Region` (the lamplighter's `wisp_trail` holds a `<sunken_cache>`, a low hill). The
prelude is the one list of landforms; `terrain::features::NATIVES` maps each to its form (a test
keeps them in step). Heights are blocks above the
sea's surface (y 62), except a hill's `rise` and a mountain's `height`, which are measured from
the land around it (v6; a mountain's `height` is counted as from ordinary land, 3 above the
sea, so `height={30}` stands 27 above the land round it).
The natives carry the plain names (structures v2; before, `std/landforms.rml` wrapped natives
called `plateau`, `peak`, `pillar`, `basin`, `wetland`, `sea`, `channel`; the code still calls
the forms by those names, `terrain::features::Form`).

| Native | Form | Kind of feature | What it does |
|---|---|---|---|
| `hill(rise, size?)` | plateau | region | a flat top `rise` above the land round it, long smooth slopes |
| `mountain(height, size?)` | peak | point | a summit pad with steep, concave slopes, above the land round it |
| `sea_stack(height, size?)` | pillar | point | sheer sides and a short scree apron |
| `lake(depth, water, size?)` | basin | region | an oval hollow; its water sits 2 below the road |
| `marsh(level, wet)` | wetland | region | `wet` of it (0.75) under a block of water, hummocks between |
| `shore(sea)` | sea | region (its edge is the shoreline curve) | the sea on one side of the road |
| `ridge(height, toward)` | ridge | curve | a crest along its area's side, beyond the lanes |
| `river(width, depth)` | channel | curve | a river across the road, under a bridge |
| `shallows(depth, size?)` | flats | region (on the road) | tidal flats across the map, `depth` deep (1 by default: wadeable); the road crosses on what it holds |

The route itself is the fourth curve (below). How each is laid out (`src/layout/landform.rs`):

- **with children** it's measured like a packed container plus 2 blocks of top all round
  (at least its `size`), plus, for a hill or a mountain, its **skirt** all round (v7: the
  room its slope takes; children `at="slope"` stand in it), and laid out beside the road
  like any site; a childless hill or mountain is its `size` plus its skirt;
- **around an area** it's a pure wrapper: the map lays the area out as usual, and the landform
  shapes the whole area (`<marsh><area>`, `<shore sea="right"><area>`);
- **childless** `shore`, `marsh` and `ridge` take no space and shape the area they're written in;
  `river` is a strip laid across the road (`side` defaults to `across`); the others take
  their `size` beside the road.

**`std/landforms.rml`** keeps only compositions of them: `pool` (a small deep lake), `beach` (a dry hollow just above the water line) and
`causeway(length, surface, broken)` (shallows on the road holding a raised stone embankment the
road crosses on, a block wider than it on each side, its edges broken here and there; what's inside is anchored along it).
`examples/landforms/map.rml` walks past all the natives (renders: `out/terrain-v3/`; v3 and v4 side by side: `out/terrain-v4/`; v4 and v5: `out/terrain-v5/`; v5 and v6: `out/terrain-v6/`). `examples/slope/map.rml` puts houses on a hill's flank on purpose (`at="slope"`; ground contact on a slope). v6 and v7 side by side: `out/terrain-v7/`.

**Ambience** comes from inherited properties of the areas: `biome`, `roughness` (0 smooth to 1
rugged, default 0.3), `edge` (`forest`, `cliffs` or `sea`, default `forest`; set per area, e.g.
mountains for the map and `forest` around a marsh), `road.width` (how wide the road is paved, 3 by default; "Its width" below), `palette.path` (the road's block, with the other `road.*` properties read by the road's design: docs/LAYOUT.md, "Road styles"; on the connecting road between two areas, each area's for
its half, switching at the middle over a few dithered blocks) and, for
bridges, `palette.floor` (deck), `palette.post` (rails) and `palette.frame` (supports).

## How it works

1. **Skeleton** (`features.rs`). Everything "along the road" is in route indices: an area's
   stretch is its road's range in the route, a landform's the stretch abreast of its footprint
   (`features::abreast`: the points whose line across the road, snapped to the grid, meets it;
   on a road running east, the points within its x range), an underground area's the points
   of its tunnel. Layout has placed everything in 2D. The terrain reads the
   landforms with their footprints, the areas with their ambience, the route's centre line (its
   cells in order, each next to the one before: the route may turn any way, docs/LAYOUT.md
   "Turns") with the room on each side of each cell (its **reach**), and the **sites**: the rigid pieces of the tree (`terrain::units`). Areas,
   landforms, placeholders, groups and spread-out layouts (`scatter`, `grid`, `village`) split
   into their children; anything else (a leaf, a component with packed children, a building)
   stands as one piece.
2. **Route profile** (`profile.rs`, the proposal's option b). (v7: a hill or a mountain
   beside the road asks nothing of it; only one the road crosses does, `profile::crossed`.)
   (v6: first from the landforms
   that hold the road at a water level only, for the base land; the hills', mountains' and
   sea stacks' requirements join once the hills are measured, step 5.) A plateau, peak or pillar beside the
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
3. **Background targets** (`shape.rs`), composited in priority order: the **near land**
   everywhere (v6, weight 0.85: the base level, a valley rise and `near_relief`); past the
   seam, mountains (cliffs), wooded hills (forest) or the sea floor (sea) on top of the near
   land, blended over 3 blocks either side of the seam, by per-edge weights
   that ease over area borders and wander more the farther from the road; the sea, deepening
   away from its shoreline;
   wetlands at their level; the route corridor at the road's level (v9: plus the near land's
   relief wherever nothing holds the road at a level, `shape::free_road`). Everywhere a weak pull
   toward the **ambient level** (a lower envelope of the road's level over about a hundred
   blocks, so a hill the road climbs over still stands above its surroundings) plus a gentle
   rise away from the road, so the road runs along a valley floor.
4. **Solve** (`solve.rs`): a screened membrane through those targets, at a quarter resolution,
   by cascadic multigrid (fixed sweep counts per level). Where a target is strong it is kept
   exactly (`lerp(solve, target, weight²)`); between and beyond targets the land interpolates
   smoothly, so terrain blends between areas and continues outside them.
   Where the edge is cliffs the target is the **mountains** (`shape::mountain`, v6: rolling
   foothills of 3 to 9 blocks over the first twenty blocks past the seam, then a rise over 80
   blocks that is gentle at the foot and steepens toward ridged crests up to 60 above; v1 to v5
   rose at once and eased off higher up, a wall at the foot). The rise starts 10 blocks past
   the seam (`MOUNTAIN_FOOT`): v8 started it at the seam, and under a high crest the foothills
   and the rise climbed together, 8 or 9 blocks in 6 over stretches of 35 to 85 columns (behind
   Emberwick's village at seed 42 once Emberwick was longer, and where cliffs meet a forest edge
   north of Emberwick; test `far_terrain_kinds_blend_where_edges_change`).
   Rock shows only where the land is steep, so the lower slopes stay green. (v2 added a tiered
   "foot" of up to 22 blocks on top of everything behind the band: sheer and grey; the user
   preferred v1.) **By the sea** (v4) mountains ease down: their height above the land scales
   with the distance to the sea (none at the shore, all of it about 55 blocks inland, concave,
   the line wandering), and the land's own level sinks toward a low shore over the last 30
   blocks, so a mountain meets the sea (or a beach) in a low rocky shore with sand and gravel
   at the water, not a cliff.
5. **Landforms** are then blended in *locally*, each with its own falloff beyond its outline
   (v6: marshes, shallows, sea stacks and ridges first; then hills and mountains in tree order,
   each measuring the median of a ring of near land round its footprint and rising from there,
   never lowering what is higher; then the lakes, two below the road the landforms want):
   plateaus a smoothstep skirt (reach 2.4 × its rise; v7: fitted into the room layout left,
   less 2 for the edge's wobble; its outline shaped from what stands on it) and a top that
   swells gently toward the
   middle and rolls a little (not a table), peaks a concave one, pillars a broken superellipse
   outline with mostly sheer faces, ledges and a crumbling rim,
   ridges a crest line, basins an oval bowl with a rim, wetlands from noise (Marshes, below; a marsh's
   edge eases into the land over a width that grows with how far the land stands above it,
   `shape::ease_width`, v7). Outlines are
   rounded and wobble by a low-frequency noise keyed by the landform's path.
6. **Detail**: "eroded" noise (octaves damped by the slope of the octaves before them, which
   looks like valleys and ridges shaped by water; no simulation), scaled by the area's
   `roughness`, fading out near the road and on landform tops, rising in the scenery.
7. **Rivers**: a course straight across the road and meandering more and more away from it,
   running on 64 blocks past the edge into the scenery; a **valley** along it (a floor that
   only falls downstream, sides about one in two, as wide as the cut needs, pinching out
   toward the course's ends so it never ends in a cut-off edge), carved before the road's
   second profile so the road dips to the bridge (but stays two above the sea's level there);
   then the channel, its water stepping down in pools toward the lower end and **falling** at
   each step (Water), ending (sinking away) 24 blocks before the valley closes downstream. Its
   banks are at least the water's level and at most a block above it beside the channel,
   rising into the valley sides: soft grass and gravel, never rock. Where the road crosses, the
   water is two below the deck and the river runs on beside the road (the road's shoulders
   leave the channel alone), under a bridge (palette deck and rails).
8. **The route** is laid exactly: its columns at the profile's level, shoulders easing into the
   land over 5 blocks (up to 12 where the land is far above or below the road, v6).
9. **Sites** (ground contact, below), then the route again.
10. **Sea stacks** stand apart (below), the **forest band**, **water** (below), then
    **invisible barriers** (Boundaries).
11. **Settle**: every site moves to its level (`Terrain::settle`); something standing at a mark
    of a `build` moves with that build; buildings settle themselves and the terrain digs them
    in (`terrain::dig`); containers re-fit their children; roads and the spawn take the graded
    level.
12. **Paint** (`paint.rs`): rock under everything (a chunk-sized box at a time); per column
    three layers of subsoil and a surface chosen from fields: rock where the land is steep (a
    smoothed 5×5 gradient with a noisy threshold, so slopes don't stripe), sand or gravel near
    water (mud in a marsh), stone then snow high up, else the biome's soil with patches (coarse
    dirt, podzol, moss). Water, soil under the road, a sea stack's bridge
    (its steps the deck's own slabs and stairs); then the blocks the roads' own builds drew
    (docs/LAYOUT.md, "Road styles").
    Plants in drifts and patches, trees in groves (by biome, keeping off the road and site
    footprints but growing right up to them), vines in swamps; in a marsh reeds along the water, bushes with
   fireflies, rafts of lily pads, and dead wood standing and lying in it.
    **Biomes** per 4×4 column cell from the areas, blended along the route: the border between
    two areas wanders by up to 44 blocks away from the road, so biomes and edges don't change
    along straight lines.

## Underground

`<area underground>` (an attribute of `area`; `src/terrain/cave.rs`, docs/proposals/terrain.md
§3.6, the "local 3D pass"). The heightfield stays one surface per column; carving adds, per
column, one span of air above a floor (everything underground is at about the road's level),
and painting carves it out of the rock.

- **Layout** (`layout/route.rs`): inside an underground area everything without `at` goes
  *on* the road, in order (the rock beside it is solid): the road runs through a tunnel mouth,
  a gallery, a hall. A side area (`<area side="left">` inside it) is a side path (docs/LAYOUT.md,
  "Side paths") heading away from the road, its things on it, the last at its end.
  Things beside the road stand clear of what is on it (a hall's side chambers stand
  beyond the hall), and consecutive things on the road stay within a turn of each other (no
  jumps). `<group layout="route">` lays its children out like an area (the lamplighter's hall:
  its floor on the road, its four side areas beside it).
- **Where the mountain is**: from the back of the area's first thing along the road (if it
  starts within 12 blocks of the area's start: a tunnel mouth, whose back two rows are set into
  the cliff) to the front of its last (if it ends within 12 blocks of the area's end: an exit,
  `at="road_exit"`, whose front rows are set into the cliff), else two blocks before the area's
  end (`features::Underground`, route points `k_in..k_out`: the things are found by the road
  abreast of them, so the road may run any way and turn, v8). The lamplighter's
  `tunnel_mouth(exit)` is a dressed portal (`palette.stone`, a `palette.trim` lintel and
  keystone) round a 5 x 5 arch, ragged where the rock takes over, with a forecourt of rubble
  paving the ground (`box.pave`, v8); `exit` puts it at the front.
- **The road** inside is level **through each mouth** (4 points out of each, `MOUTH_LEVEL`,
  at the land's level there; a portal standing on it is level through its own footprint, and
  beyond, the land and the road's relief come in; v4 to v9's first revision kept 12, a flat
  platform before each mouth), so what stands at a mouth is level with the road through it, and level under
  everything standing on it (a gallery, the hall, a shrine: pieces closer than 4 blocks share
  a level); in the natural cave between them it slopes, at most a block in 4, taking the
  pieces from the entry's level to the exit's in proportion to the cave before each, and a
  stretch of cave 16 blocks or longer rises over a hump or dips through a hollow on the way
  (up to 3 blocks, as the slope allows; `shape::underground_levels`). v4 kept one level all
  through (play-test: the natural cave before the exit should slope). The profile's gradient
  rule still holds. The road is left out of the land's road corridor and laid on the tunnel's
  floor (road block, slab on a half step). A site standing on the road takes the road's level.
  (`climb` was a parameter of the lamplighter's `tunnel` that nothing read: removed, so writing
  it is an error; its last tunnel is now natural cave.)
- **Carving** (`cave::plan`): the tunnel along the road, 5 to 7 wide and 4 to 6 high (beside
  wider paving and border as much wider: the road's **kerb**, `RoadWidth::kerb`), its sides and
  vault ragged by noise, each column carved from the route point nearest it at its distance
  from the kerb (so it follows a turn; v8: v7 carved along x). Not from the bed: its verge is
  room for what stands along the road, and nothing does inside a mountain (v8 carved round the
  bed, so the Lamplighter's road lamps made its tunnel 9 wide, past the hall's doorway frame).
  So a room that frames its doorways from `road.width` and `road.border` shuts the tunnel
  (test `a_tunnel_meets_a_dressed_room_by_its_doorways`); a **room** for every
  site in the stretch (`SiteIn::room`): its footprint up to its highest block, not past a
  mouth (an exit portal's forecourt is in the open; v7 roofed it over); a building's walls
  meet the rock, a site whose inherited `cave` is `worked` gets dressed walls (`palette.wall`)
  and vault (`palette.stone`), others hewn rock a block larger with a lumpy ceiling; each
  **side area** gets a 3-wide passage along its path and a straight passage (along the grid
  direction nearest the way there) from where the path comes nearest what it leads off: the
  road, or the site beside it on the road (the hall's side chambers lead off the hall:
  `features::SideRoad::leads_off`); where the path starts beyond that site's end, the passage
  goes along the road into its span first and then across, round one corner (`cave::passage_legs`;
  2026-12-10: a chamber longer than the hall had its passage run straight to the road past the
  hall's far doorway, round the shut grate, at seed 1 and others; test
  `cave::tests::a_side_passage_joins_what_it_leads_off_round_its_corner`), and whatever stands within 10 blocks of a road inside gets the rock between it
  and the road carved straight across (a forecourt), so a side chamber's door opens onto its
  passage (play-test: the chambers stood sealed in rock).
- **The mountain** (`cave::mountain`, terrain v9; docs/proposals/tunnel-mouths.md, "Revision
  after the trial" and "Second revision"): the stretch is excluded from the playable strip and
  covered by **the far mountains' kind** (`shape::mountain`: the foothills, the rise, the
  ridged crests; rock where steep, as painting does everywhere) with the far terrain's full
  detail (by the road the land gets less; the mountain adds what it lacks, O.4), standing on
  the land and fading 60 to 110 blocks from the road, so it stands whatever the map's `edge` is.
  Behind its foot, where the edge's own range stands further into its profile (its distance
  past the seam), the range goes on across the stretch: the tunnel cuts through it (O.3).
  **Layout decides the mouth, the terrain follows**: the mountain's foot line runs across the
  land at each mouth 2 blocks (`FOOT_AHEAD`) in front of the portal's face (the face of the
  first route point inside), so the portal is set into the rock (O.1: on the face itself it
  stood a block out, under a ridge); square to the road there, easing into the route's frame
  further off; its wander (spurs and bays up to
  28 blocks, larger far from the road; v4's ran straight across the land) is pinned to zero
  there and blends to free between 8 and 56 blocks from the mouth. Away from the mouths, carved
  space keeps 6 blocks behind the line (a bay never opens a side chamber). **Its foot rises
  faster by the road**: there it climbs the mountains' profile 4 times as fast
  (`cave::STEEPEST` / `FOOT_SLOPE`: the far mountains' steepest slope, 3 blocks per block, the
  climb over 4 blocks being at most 12 in 999 places of 1000 behind a cliffs edge, over their
  foot's 0.75) until it has made up the 16 blocks' head start the v8 foot had there
  (`MOUNTAIN_LEAD`), then on at the ordinary rate; away from the road (8 to 56 blocks) the
  ordinary foot. Over the stretch it keeps its full height by the sea, easing down like the
  other mountains only beyond it, over the same 8 to 56 blocks (O.2; v4's exit stood beside a
  low shore). **Cover** (at least `COVER`, 4, blocks of rock over every carved column) is a
  condition on the mountain's height: where its own height still falls short over carved space
  (above all over the opening, where the mountain has only just begun), it rises from there at
  most `STEEPEST` blocks per block until there is rock enough (`COVER` and a block), with a
  broken top (up to 2 blocks more by noise). That rock never stands on what layout placed
  before a mouth (the portal's forecourt) or on the road, but beside them it falls away to the
  land in front of the foot line too (O.5): over the opening it stands straight up from the
  portal for what the mountain's slope doesn't cover (the opening's top and its cover stand at
  the portal's face), and to either side it slopes away. `cave::enforce` keeps the guarantee
  after rounding. **The road reaches the foot at the land's level**, with no cutting: nothing
  is raised over the road's approach.
  v5 to v8 built the mouth from five shapes taking the highest at each column (the mountain with
  its foot 16 blocks before the mouth, cover cones falling 2.2 per block with 4 to spare, a
  cutting for the road, a rock face with wings round each portal, the portal); every later fix
  patched their overlaps, and the result was a recess in a flat wall standing out of the
  mountain (user, 2026-12-08). All but the mountain and the portal are gone, with the rule that
  only existed for their overlaps (`no_flats_at_mouths`: the mouth face's fade raised a level
  shelf).
- **Paint**: air over each carved floor; the rock just over the air is stone (no subsoil in a
  ceiling); hewn walls and vaults in a mix of stone, andesite, tuff, cobblestone and mossy
  cobblestone with glow lichen here and there (light 7); dressed walls where asked. Only rock
  is dressed, so a mouth stays open. Structures are realized afterwards, into the carved space.
- **Ground**: `stand_y`, `surface_y` and `natural_y` answer with the carved floor where a column
  is carved; sites inside stand on it (`SiteGround` with the floor's level).
- **Keeping players in**: the walker reads carved columns from their floor; places in the
  carved air are part of the way, the mountain over them is past the ring, and so is its foot
  off the road (16 blocks before and after the mouths): the barrier flood and the 3D fallback
  seal anything that climbs onto it. An underground area's playable strip outside the mountain
  is only the road's reach, and things near a mouth keep 3 blocks of room, not 9 (v3 let its
  154-block width open a wide strip at both ends: the play-test's ways up the mountain beside
  the mouth and beside the treeline).
- **The Great Hall** (lamplighter, `hall_floor`) is a cistern: a walkway at the doorways'
  level round it (landings at both ends, a ledge along the sides where the side passages come
  in), the basin 4 below with steps down from each doorway and the pillars standing in it.
  Flooded, the water stands a block under the walkway, held by the basin's dressed walls, the
  steps under it waterlogged (`box.set(..., waterlogged: flooded)`), and a grate of iron bars
  fills the far doorway; each doorway is as wide as the road's paving and border (at least 5)
  and a dressed frame out to the widest and highest the tunnel beyond can be (the paving and
  border and two more blocks each side, a block more as the hall may stand a block off the
  road's middle; 8 high), from `road.width` and `road.border`, so nothing gets past the grate's
  sides or over it (v4's grate stood in the hall and you could walk round it; v8's frame was a
  fixed 7, and a tunnel carved round the lamps' verge ran round it). A hall too narrow for
  the frame is an error. Draining swaps the water and the grate away
  and dries the steps.
- **Supports keep clear**: a build's blocks overhead (a gallery's beams) take the floor cells
  under them for anything too tall to stand there; what doesn't fit between them stands anyway,
  and the build's overhead blocks inside its box are left out (`realize::anchored_in_builds`).
  (Play-test: the wayshrine stood through a tunnel beam.)

Tests (`terrain::tests`): on a small map with a mouth, a worked vault with a building and a
chest in side areas, and a gallery (cliffs and forest edges), and on the lamplighter: from the
middle of the road inside, the walker gets out of the carved space only at the mouths; every
carved column has `COVER` blocks over its air and they are solid; the road inside is carved,
has headroom in the tunnel and steps at most a block, and so does the road through every
mouth; everything standing inside can be walked to from the road (the side chambers); nobody
can walk onto the mountain over the carved space or anywhere more than 12 blocks above the
road outside what is placed (`no_climbing_the_mountains`; v3 failed it in 13 places on the
lamplighter); the road past the exit can be walked to from the spawn; same seed, same bytes;
supports give way to a shrine too deep to fit between them; each mouth sits at the
mountain's foot (`mouths_in_rock`, v9): the opening plus `COVER` of rock over the portal, the
mountain at least 4 above the road 9 to 12 blocks either side 4 rows in, the road within 2 of the land
as it was over the 8 points before the mouth, and nothing past the paving more than 2 above
both the land and the road 6 to 10 points out (no cutting; v5 to v8 checked the old face's 12
blocks and its wings); a shut grate (iron bars)
blocks the way through and the way is open without it; on the lamplighter the road inside
spans at least 2 blocks of height and is level under the hall and the shrine
(`cave_road_slopes`), and each side chamber is at the end of a corridor at least 7 blocks
from the hall (`side_chambers_have_corridors`: 8 today; side paths are as long as what is on
them, the pre-v3 layout's walk was longer). The drained cistern is walked across
(`script::reactive_tests`): down the steps, over the floor and up, a block at a time; the
steps are waterlogged under the flooded water and dry when drained.

Renders: `rmlc render <map> --look X,Z,R --cut Y` cuts the close-ups away above y (a plan of
the tunnels from above, a cross-section from the corners); `out/underground/`.

## Ground contact

The proposal's rules (docs/proposals/terrain.md, "Ground contact"), as built in v4 and v6.
Each rigid piece (`terrain::units`) meets the ground by its `Contact`:

- **A building** (a piece holding a shell) **digs in** (v6). It settles itself on the real
  ground (`layout::settle_buildings` after the terrain) at the **median** of the ground under
  its walls (v4 and v5: the upper quartile plus a plinth course, so on a slope it stood
  several blocks above the land; the user's turns-map review). Its stone foundation steps
  down the low side and steps lead from each door to the ground (docs/STRUCTURES.md, "Ground
  contact"). On the high side the terrain is **cut back** (`terrain::dig`, after settling):
  under the walls and over a margin of 1 to 3 blocks round them (rounded, noisy) the ground is
  at most the floor slab's level, so walls, windows and doors stand clear; beyond the margin
  the cut rises a block per block (a short bank, rock where it is steep). Each outside door of
  the ground floor gets a path 3 wide cut down to it, climbing a block in two. A ground-floor
  window whose wall faces natural ground more than 3 blocks above the floor slab within 3
  blocks is left out, with what was attached outside it (`layout::building::settle`,
  `DEEP_CUT`). On stilts nothing is cut. Only a building over planned water (a marsh, the sea)
  still gets an islet levelled under it. Measured (`terrain_report`, seed 42): Emberwick's
  houses had plinths of 1 to 2 and stood 1 to 2 above their highest ground (v5); now plinths 0
  to 1 and cuts 0 to 1. On `examples/slope`: plinths 2 to 3, cuts 1 to 4, and the ground
  against the walls never above the floor slab. Test: `buildings_dig_into_a_slope`.
- **Late elements** (what a `build` places, docs/LAYOUT.md "Late placement") change nothing: they
  stand on the finished ground, on supports where it is lower. `Terrain::occupy` marks their
  columns before anything is painted, so no plant or tree grows there.
- **Paving** (a build made of nothing but `box.pave`: `square`, `plaza`): the ground under it
  is only eased toward its level (55%, blending out softly), and the paving replaces the
  ground's top block wherever the ground is, so a square on a slope is paved ground. What is
  anchored on it (a well, a notice board) stands as a piece of its own, on its own ground.
- **A build on footings** (a `box.footing` under every column it stands on: std's `well`, the
  causeway's bed; `Contact::Footed`, v5): the ground stays as it is; it stands at the upper
  quartile of the ground under it (on the road, the road's level) and its footings reach down.
  Test: `a_build_on_footings_meets_the_ground_as_it_is`.
- **A building on stilts** (`Contact::Stilts`) leaves the ground as it is, under water too, and its ladder
  goes down to the bed. (Other buildings over planned water get an islet.)
- **Anything else** (a prop, a stand-in): its level is the one that disturbs least,
  the **median** of the ground under its footprint, never below water planned there (a site in
  a marsh or the sea gets an islet); on the road (a gate, a portal), the road's level. The
  reshaping is soft and local: inside a rounded, noisy outline half a block to 2 blocks beyond
  what it stands on the ground the land is at the level; beyond it the pull drops to 80% at
  once and eases off with a smoothstep over 3 to 10 blocks. For a small one (36 columns or
  fewer) or one on the road, "what it stands on the ground" is its **foot** (v8,
  `SiteIn::stands`: its builds' blocks at y 0, or at y -1 when not paving, its blocks and
  markers): the ground under the foot is exactly the level, and elsewhere in the footprint it
  is only kept from poking up into it (a portal's forecourt paving follows the ground; v6
  levelled the whole footprint exactly, a flat pad). Without a known foot (a reactive
  `{% if %}`) it is the whole footprint, exactly level. A wider one beside the road (a
  thicket, a patch, an orchard) is only eased toward the level over its footprint, like paving
  (v6: v5 levelled each exactly, a flat rectangle in the land). Tests:
  `a_wide_stand_in_is_eased_not_levelled`, `a_prop_is_levelled_under_its_foot_not_its_footprint`.
- Every site keeps 9 blocks of playable room around it before the seam (3 for a single block,
  or near a mountain over an underground area). That room is near land with its own relief,
  not a flat pad.
- Trees and plants keep off the footprint only, so they reach the walls.
- A **village** (`<village>`) is split into its pieces, so each building finds its own level.
- **Streets and lanes** (`terrain/streets.rs`) are laid last, when the buildings stand and are dug in: a lane has to
  end at the door as it is. Each is graded along the ground under it by the rules of every road
  (`profile::grade`: a block at a time with a slab before it, three blocks apart where there is room): from the level of
  what it leaves (the access road, the street, the lane), through a gate at the gate's level, to the ground at the
  square or the door. Its whole strip is level across, and the land beside it is banked, at most a block per
  block, except where something stands. Over water it is a dam. A village in a hidden case of a reactive `{% if %}`
  has its streets laid from the start too, but not under what stands in its place.
  Tests: `terrain/tests/streets.rs`, which walks from every gate to every door on the blocks.
- What a structure needs is on the `Ground` trait (`layout/ground.rs`): `stand_y`,
  `surface_y`, `natural_y` (before levelling), `water_y`, and `site(path) -> SiteGround` with
  the chosen `floor_y`, the footprint, the natural ground's `natural_min`/`natural_max` under it
  and `wet`. `box.footing` fills down to the ground's surface, through water to its bed (builds and
  buildings' attachments alike: `layout::ground::fill_footing`).
- Test: `village_keeps_its_ground` (on the lamplighter): no column round Emberwick's village
  is raised more than a block, and under a fifth of them change.
- Test: `hills_stand_out` (on the lamplighter): Emberwick's hill stands at least its rise less
  2 above the near land 15 to 30 blocks out; `far_terrain_rises_past_the_seam`: the near land
  is gentle up to the seam (no even ramp) and the mountains rise past it.

## Water

All water is **sources** (except where a river falls, below), and every source has water or solid ground on four sides and below
(docs/research/minecraft-tech.md §11, "still water"): no block update can ever change it.
`water.rs`: planned water (sea, lake, marsh pool, river) fills columns whose ground is below its
level; the sea floods low land connected to it; then one pass raises **banks** wherever water
borders lower dry ground or lower water (a marsh pool beside the sea; a river falls instead). The rim of
the written world is raised so no water touches the void. Tested on the terrain grids and on
every water block written to the world.

**Falls** (`water::falls`): where a river steps down, the lower pool's columns beside the higher
pool aren't banked up; they get falling water (`level=8`) from their surface up to the higher
pool's, and flowing water (`level=1`) on top, the lip: exactly what the game computes there, so
no block update changes it (the research note's waterfall and rapids layouts). A lip has one
source beside it and water under it, so it neither spreads nor becomes a source; falling water
stands on water and never spreads sideways; the one block of a fall just above the lower pool
stands on a source, so the higher pools' beds beside it are raised to it, and a column of a
one-block step may have only one higher neighbour (else it is banked up). A cascade of short
pools with a lip at each step reads as rapids; taller steps as waterfalls. Tested block by block
against vanilla's fluid rules (`rivers_fall_and_all_water_is_a_fixed_point`, also on the
lamplighter map): every source held on five sides, every flowing block at the level its
neighbours give it, none next to two sources on solid ground.

**No freezing** (`version::climate`, `data/26.4/biome_temperatures.txt` from the data pack by
`scripts/gen-registries.sh`): water freezes and snow settles where a biome's temperature is below
0.15, and it drops by 0.05 per 40 blocks above y 80 (plus noise worth about 8 blocks;
`frozen_ocean`'s `frozen` modifier freezes in patches regardless). Biome cells holding water get
a biome at least 0.3 at the water's height (else `ocean` for the sea, `river` otherwise), and
cells of the playable strip one that never snows at their height (else `plains`). Temperatures
(26.3, unchanged in 26.4; 26.4 adds ice_caves 0.0): frozen_peaks and jagged_peaks -0.7, snowy_taiga -0.5, snowy_slopes -0.3, grove -0.2,
frozen_ocean, frozen_river, ice_spikes and snowy_plains 0.0, snowy_beach 0.05, stony_shore and
windswept hills 0.2, taiga 0.25, oceans, river and meadow 0.5, forests 0.6 to 0.7, plains, beach
and swamps 0.8, deserts and savannas 2.0. Test: `no_water_freezes_and_no_snow_where_players_walk`.
(Under these rules the lamplighter's `stony_shore` water (0.2) shouldn't freeze at sea level, so
the ice seen in the play-test may have had another cause; the margin rules it out either way.)

**Marshes** (`shape::wetland`, 2026-12-04) are water a block deep over `wet` of their area, whatever the seed: the noise's
heights over the playable part are sorted and the water's edge is put at that share (v1 to v8 had a fixed level,
and were a third wet at best, with dry meadow round the road). What is above it is hummocks of a dozen blocks or two, up to two blocks over the water, more of them in some stretches
than in others. An eighth of the water is a block deeper, in pools away from a deck.

What grows and lies in it comes in groups, with open water between (`paint::marsh_water`; user, 2026-12-04: single lily pads, roots and stumps everywhere made
it messy): rafts of lily pads, reeds along parts of the shore, and here and there a drowned grove (snags, stumps, a fallen trunk). The bed is mud,
hardly ever clay: patches of two colours show through a block of water as a pattern.

- A road keeps a dry line through it, as anywhere. A **deck** (docs/LAYOUT.md, "Decks") doesn't: there the marsh is wettest, with few hummocks within a few blocks.
- What stands on **stilts** has open water round it too. Another **building** stands on a hummock of its own: the water comes up to its walls
  in some places and the land goes on for some blocks in others (`level_sites`).
- A **hill** in a marsh (`<hill rise={2}>`, an islet) rises from the water, its `rise` above it, with at least 4 blocks of open water all round its foot.
  A **lake** in one is a deeper pool at the marsh's level, without a rim.
- **Nobody gets stuck** (`shape::free_the_stuck`): spots from which a player couldn't climb back to the road, stepping up a block at most,
  get a shore: ground level with the water at the foot of what was too high. So does a lake or shallows that a deck crosses.
- Toward the edge of the playable land it dries out (Boundaries).

**Shallows** (`shape::flats`, `flats_out`; user 2026-12-02) span the map like a river: across
the road they reach the edge of the near terrain on both sides, ending about 3 blocks before
the band, so the treeline and the cliffs' foot stand on dry ground behind a shore at the
water's level. Where the edge is the sea they run on 14 blocks into it (they used to reach 16
blocks from the road, which left a thin gravel strip between Gull's Tooth's flats and the
sea). Where the sea beside them is deeper already (a `shore`) they are a shelf for about 16
blocks from the road and then its own floor. Along the road they keep their own length plus
up to 20 blocks, more or less from place to place: the ends are bays and points, not a cut
across the map. They stay 4 blocks off anything standing beside them. Test:
`shallows_reach_the_near_terrain_on_both_sides` (forest, cliffs and sea edges: both sides
reached, no strip of land, no tree in the water, still water, no way out).

## Boundaries and scenery

**Where a column is** (`shape::RouteFrame`), for a route that may turn: its nearest route
point and distance (a labelled distance transform), the **side** of the road it is on (the
sign of the cross product with the road's tangent there), and how far **along** the route it
is: the nearest point's index near the road, smoothed further out (a box blur at two scales,
blended in from 4 to 24 and 24 to 72 blocks out), so it doesn't jump where the nearest point
jumps from one bend, or one stretch, to another. Everything that used x as "where along the
road" reads `along` instead: the reference level abreast, the area (and edge, biome) a column
belongs to, the sea's shoreline, a ridge's crest, the shallows' ends, the mountain over a tunnel.

The **playable strip** is the road's reach (9 blocks), the area's own room on that side of the
road (its reach there, at most 32 blocks; opening into bays and narrowing by noise; only the
road's reach at an underground area's ends; on a connecting road, the area's at its nearer end),
and 9 blocks around every site (5 either side of an access road). An area whose things are all on one side is narrow on the other,
and the land there is scenery.

**The map's end**: past the end of the road the land stops soon. The strip runs on 5 to 9
blocks (`shape::END_REACH`, `END_WANDER`), as half an oval from its full width beside the road,
and the band starts after 2 to 8 blocks there (`END_BAND`: elsewhere 6 to 20), so the sea, the
mountains or the trees begin about 10 to 17 blocks past the road, along a curve. Sites, hills
and lakes near the end keep their own room. A sea's shoreline beside the last area runs on the
way the road was going. (It was as far as the area was wide, up to 60 blocks: Gull's Tooth's
headland ended in a bare point some 35 blocks out, cut off straight along the road's line.)
Test: `the_land_ends_soon_after_the_road`.

**Between stretches that come back** (a switchback, a loop): the **ridge** is the line where
neighbouring columns' nearest route points are far apart along the route (30 points or more)
and head opposite ways (or 200 points or more apart). The strip keeps 5 blocks from it (the road
and room round sites aside), and the band starts early enough there that the barrier ring is
on the ridge: so the land between the two stretches is a ridge of mountains or a band of
forest with its barrier, never one meadow. The layout's self-intersection check keeps the
stretches at least 10 blocks apart for this (docs/LAYOUT.md, "Turns"). Test:
`the_turns_map_follows_its_route` (no way out, still water, no seams or walls, nobody up the
mountains, and land that isn't playable midway between the village's road and the stretch
running back beside it). Beyond it, after 6 to
20 blocks (a wobbling start), comes the **band** where the edge begins, then **scenery** to 80
blocks from everything placed.

- **Cliffs**: the mountains' foothills rise from the seam (above) and the mountains behind
  them. Their foot is gentle (v6), so the barrier at the seam is what stops players.
- **Forest**: the band is a **treeline** of separate trees (v6: each crown is placed round its
  trunk: a tree stands only where the four columns beside it are treeline too, the trunk ends
  two under the crown's top with leaves over it, and boughs close round it on all four sides
  from the undergrowth up; v5 turned exposed logs into leaves instead; test
  `logs_inside_crowns`: v4 showed 231 of 985). Low down it is dense: undergrowth
  and low boughs from two blocks above the ground to the understorey's top, so the only gap is
  a block high (a player is 1.8 tall); that top is three above the ground at the front and
  rises behind to at least two above anything walkable within reach (nobody climbs onto it).
  Above it each tree has its own crown: trunks about four apart (one per 4x4 cell, jittered),
  oak (round domes), dark oak (broad and flat), birch (narrow and tall) and spruce (cones down
  to the understorey), each 2 to 8 above the understorey, with sky between the crowns; dense
  forest behind. Trees in front keep four blocks clear of it (their crowns would be a way up).
  Tests: `a_forest_treeline_alone_keeps_a_player_in` (no barriers at all), and the canopy
  dips at least two blocks under the crowns around in over a quarter of the band's columns.
- **Marsh** areas dry out toward the edge: from 5 blocks before the band their ground rises a
  little above the water and no pool is planned, so the treeline stands on dry ground and no
  water runs out under it (v2 had pools reach into the band, walled in by cliffs).
- **Sea**: the land runs down to a shore at the band and the sea floor deepens beyond it.
- One per place (the largest weight of the areas' inherited `edge`); the scenery's shape blends
  between them where areas with different edges meet (over about 50 blocks along the road,
  wandering far from it).
- **Invisible barriers** (`minecraft:barrier`): a flood from the spawn over what a player could
  reach (a block up, any drop, swimming on the surface, the forest band's height included); each
  dry column it reaches past the barrier ring (the seam itself for cliffs, v6: nothing reachable
  lies in far terrain; 1 for forest; 5 for sea) becomes a barrier column from the ground to 4 blocks above
  anything standable within 3 columns, and the flood stops there. Where the land is steep enough
  or the forest high enough nothing reaches the ring and no barrier is placed. Plants and trees
  keep off barrier columns.
- Barriers can't stand in water (a barrier can't be waterlogged: it would leave a seam in the
  surface), so water past the ring leads on; a swimmer who climbs out beyond the edge meets
  barriers on the land (v2 to v4 raised the scenery's coasts two above the water instead: a
  stone wall round the sea, play-test of v4). The world's rim is raised. Test (`no_walls`, on
  the lamplighter and the sea/forest/cliffs map): under 2% of shore columns stand two over the
  water with lower land behind (v4: 317 of 2744), and at most 20 columns anywhere are a ridge
  one or two wide standing two above both sides (the mountain over a tunnel and a sea stack's
  ledges aside).
- **No seams** (v5): the land's reference level away from the road comes from the road abreast
  (by how far along the route the column is, smoothed), averaged over a window 0.8 times as wide
  as the distance, blended in from 4 to 24 blocks out; v4 took the nearest road point's, which far from a winding road jumps from bend
  to bend along lines across the land (seams of 1 to 3 blocks of rock north of the road by
  Emberwick and the orchard). Test (`no_seams`): no straight line of more than 20 columns
  stepping 2 or more where the land either side is gentler (v4: 70 at x 134).

**The fallback on the painted world** (`walk::seal`, end of `paint`): the heightmap flood above
can't see trees, so after painting a walker floods from the road's start over the real blocks
and every dry column past the ring it reaches (over tree crowns, up a slope) gets barriers from
the ground to three above anything stood on beside it. Rivers and lakes beyond the edge keep
natural banks (only the sea's scenery coasts are raised two above the water); a swimmer who gets
there finds barriers on any bank they could climb.

`terrain::walk` is that walker, in three dimensions with the player's size: two free blocks to
stand in, a third above to jump a block up, leaves, logs, fences and barriers solid, plants
walked through, water swum (up through it too), any drop allowed. `escape` floods from the spawn
and must never land beyond the band; with barriers ignored it checks what the land and trees
hold alone. The tests run it on several seeds of a map with every landform, a map with sea,
forest and cliff edges, an all-forest map (no barriers), and the lamplighter map.

## Sea stacks

A `pillar` beside the road stands out from its lane across water as wide as its height less 2,
at least 8 (`shape::stack_gap`, reserved by the route layout; v8: always 8), measured against
the road that far past its ends too, so the strait is as wide where the road slants past its
corners (2026-12-10: the Lamplighter's road came within 4 blocks of the stack's corner at seeds
2 and 15, and the stack's own foot joined it to the road; test
`layout::tests::a_sea_stack_stands_its_gap_from_the_road_all_round`). Its plan is a
blob between a circle and a square, broken by noise at two scales into
bays, buttresses and spurs; its faces drop 1.5 to 11.5 blocks per block (here sheer, there a
steep slope) and stick at ledges every 3 to 6 blocks, flaring into a talus at the foot. Along
the waterline the sea has cut a **notch** under it in stretches (the face's rock overhangs a
two-block gap above the water) nearly all round, and behind it a lower notch a block further
in, so the stack leans out over the water, wider above than at the waterline (`\/`); fallen
**rubble** lies around the foot, a few blocks breaking the surface, and its lip juts out here
and there. By the sea, the strait between the stack and the road's shoulder (round the half of
the stack facing the road) drops to the sea floor and fills with sea, but the stack keeps its own
ledged face on that side too (`shape::pillar_face`; v3 cut it sheer along the strait),
and a **bridge** spans it straight out from the road at the stack's middle: a 3-wide deck
(`palette.floor`) **climbing** from the road's level to the stack's top (v8,
`shape::bridge_climb`: half steps, a bottom slab of the deck's wood on every other row, where
it has two rows per block of climb; else a stair on each row that climbs; up to 4 steps cut
into the stack's rim, short of what stands on top, where even that isn't enough), rails
(`palette.post`) joined to each other and to the solid blocks beside them (fences, walls and
panes alike, the next row's deck where it climbs), and under the open span a **rampant
arch** (`palette.frame`) whose crown is a block under the deck and whose feet bear on the rock
faces of the headland and the stack, each half as deep as its end allows; where the rock
reaches up under the deck, it is filled solid. A stack is reached **only by its bridge**:
round its other half too, land that comes within the strait's width of it (a point of the
shore, a beach beside it) is cut down to the sea floor, easing off into the shore (it used to
stay: on some seeds a spit joined the beach to the stack), and under its rim the face drops 3
blocks at once all the way round (`shape::RIM`), so its ledges and talus can't be climbed from
the water. Swimming up to its foot and standing on its ledges is possible. Tested on several
seeds with the walker (`stacks_are_reached_only_by_their_bridges`). The road beside it keeps to the land (v7 ran
it at the stack's top along its stretch, on a headland).

## The route (layout)

`src/layout/route.rs`: the map's areas follow each other along one road, starting east, turning
where the source says (`<turn>`, docs/LAYOUT.md "Turns"; a self-intersection check after layout),
and the road **winds**: inside an area an S-curve through control points on
alternating sides (keyed by the area's path, up to 13 blocks either way, at most 0.6 blocks
sideways per block), a slight drift in heading, and wider swings away from big things beside it
(a village, a hill) unless something on the other side is in the way; straight under things on
the road (a gate, a bridge). Things beside the road keep clear of it over their whole length.
Between areas, connectors of 12 to 24 blocks jog sideways, leaning back toward the start line.

### Its width

Layout says how wide the road is at every route point (`Skeleton::reach`; docs/LAYOUT.md, "The
road's width"): its **bed**, which the terrain levels and keeps clear, and its **paving**. Most of
the terrain looks at neither number: `shape::RoadDist` gives every column's distance from the road
**as if the road were an ordinary one, 3 wide** (the distance from its centre line less the blocks
by which it is wider than that at the nearest route point). So `dist <= ROAD_HALF + 0.5` is the
road's own columns whatever its width, and every rule written as a distance from the road (the
shoulders, the calm land beside it, the playable strip, the barrier, the sea's shoreline, a
tunnel's vault and cutting, a mouth's recess) follows it. There are two such grids:

- **`bed`**: the level strip and its shoulders, the land the road's profile follows (averaged
  across the bed and a block more on each side), the strip kept up over shallows, the tunnel's
  carving (a block or two past the bed on each side), the first row of a sea stack's bridge, and
  everything else that keeps a distance;
- **`paved`**: `Shaped::road` = 1 (where the road's blocks go, half steps), a river's deck with a rail on
  each side, the road on a tunnel's floor, where an access road starts. From it, every column of the
  road's strip goes to what draws it (`Shaped::roads`, `shape::road_columns`; docs/LAYOUT.md, "Road
  styles").

Where the width changes, the columns of two widths meet at an angle and one may stick out of the
edge or be missing from it: `shape::trim` puts those right.

A column of the bed that isn't paved would be level ground with the land's own surface: plants
grow on it, trees don't. Today the two are always equal and there is none.

## Determinism, cost and locality

- All randomness is noise keyed by the seed and a **position** (or a landform's tree path), never
  a shared stream. Only IEEE-exact float operations (`+ - * /`, `floor`, `sqrt`); no `sin`/`exp`.
- Every loop is bounded (fixed sweep counts, BFS over a finite grid with a guard).
- **Cost**: the lamplighter map (about 650 × 190 blocks of route, 807 × 354 columns with scenery)
  builds in about 3.2 s of CPU (`rmlc build`, release, measured with the machine at load 11;
  v2 took 2.1 s in the same runs, v1 was 0.45 s idle), terrain included. The extra is the
  3D flood of the barrier fallback over the painted blocks (only the strip, the band and the
  water are read). The terrain tests take about 5 s (optimised test profile). No caching or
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

- **2.5D outside the underground**: no arches, overhangs or natural caves elsewhere; a sea
  stack's lip is the one overhang. Underground carving is one span of air per column, so no
  passage runs over another; everything inside a mountain is at about one level (a room's
  floor is level where the road may climb a little near a mouth).
- Underground: side passages are straight where they join what they lead off (round one
  corner where a side path starts beyond the end of the site it leads off); a side area's
  road is as long as its own area (it reserves room on both sides); the road's slope inside
  is chosen by the terrain (no way to ask for a climb); an exit portal needs `at="road_exit"`
  (else the mountain ends two blocks before the area's end in a plain opening).
- **Shallows** are a block deep (sand, mud and clay showing through; sandbars breaking the
  surface, but beside their stretch of road only from 3 to 8 blocks past the road's bed on, so
  the water comes right up to the causeway's stones along its whole length: `shape::flats_bed`, 2026-12-10; a sandbar's noise
  ran 15 blocks along the Lamplighter's causeway at seeds 6, 10 and 16; seagrass); they go on the road and hold the road a block above the sea along what they carry.
  Their `size` across the road only reserves room: the water goes to the near terrain's edge.
- **No `<scenery>`** element yet (features placed beyond the strip on purpose); the scenery is
  generated from the edge.
- There is no override of the route's height and no explicit stairs.
- Rivers are cascades of still pools with falls between them (see Water), not long sloped
  flowing runs; they always cross the road north-south, and end in the scenery (spring and
  sink) unless they reach the sea.
- A sea stack's bridge climbs at most a block a row (a stepped bridge: steep for a tall stack,
  which stands further out for it); a causeway at low tide isn't modelled. The bridge goes
  straight out from the stack's middle, wherever the lighthouse's door is.
- Turns: a river crosses the road square to the grid direction nearest the road's there, and a
  sea stack's bridge, an underground area's mouths and its side passages run out the same way:
  beside a diagonal road they are a little askew to it. The forest or mountains between two stretches that come back are only
  as wide as the layout's 10-block gap allows (a band, not a mountain range) unless the source
  leaves more.
- The road is ground with shoulders, or a deck (docs/LAYOUT.md, "Road styles", "Decks"); no deck over the open sea.
- A marsh's reeds, lily pads and dead wood are the same in every biome, and there is no way to ask for more or fewer.
- Biomes switch at 4-block resolution with a dithered, wandering border; the `trees` property is
  ignored (density comes from the biome).
- Sites are rigid units chosen by the rules in "How it works" §1; a large placeholder container
  is split into its children, so stand-in villages follow the ground piece by piece.

## Open questions

1. **`edge` and `roughness`**: `edge: Edge` (`forest`, `cliffs`, `sea`; `cliffs` now means
   mountains with a broken foot, so `mountains` might be the better name).
2. (Answered in v6: a hill's and a mountain's heights are measured from the base land round
   them, in fixed passes; a sea stack's and a marsh's stay above the sea.)
3. (Answered in v7: a hill or a mountain beside the road sets nothing; a village on one is
   reached by an access road from the road to its gate.)
4. (Answered in v8: a sea stack sets nothing either; its bridge climbs from the road's level
   to its top.)
5. (Answered: buildings dig in (v4, v6); builds on footings meet the ground as it is (v5); a
   wide prop or stand-in beside the road is eased (v6); a small prop or a thing on the road is
   levelled under its foot only (v8).)
6. **Locality** (above): accept that an edit changes the road's climb up to the neighbouring hard
   landforms, or pin the road's level at area borders (each area gets a fixed entry/exit level,
   at the cost of more climbs)?
