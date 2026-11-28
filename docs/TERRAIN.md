# Terrain (v1)

`src/terrain/` turns a laid-out map into a landscape: hills, a marsh, a coast, a river, the
valley the road runs along, and mountains or forest walling it in. The design and its decided
answers are in `docs/proposals/terrain.md`; this file says what is built, how, and what's
missing. `rmlc render <map> --out <dir>` shows it (`terrain.png` from above, `area<N>_*.png`
obliquely; docs/RENDER.md).

```
layout (2D) ─► skeleton (features.rs) ─► route profile (profile.rs) ─► shape (shape.rs:
solve.rs, noise.rs, water.rs) ─► settle the layout ─► realize paints it (paint.rs)
```

## In the language

**Landforms** are native elements of kind `Landform` (`src/check/prelude.rml`). A landform is a
**container**: what it holds stands on its top, and its shape blends out into the land beyond its
footprint. The checker treats the kind as transparent (`check/markup.rs`, `is_landform`): a
landform goes wherever what it holds may go, so `<pillar><lighthouse/></pillar>` sits in an area
and `<wetland><area>...</area></wetland>` sits in the map. Heights are blocks above the sea's
surface (y 62); ordinary land is 3 above it.

| Native | Kind of feature | What it does |
|---|---|---|
| `plateau(height, size?)` | region | a flat top with long smooth slopes |
| `peak(height, size?)` | point | a summit pad with steep, concave slopes |
| `pillar(height, size?)` | point | sheer sides and a short scree apron |
| `basin(depth, water, size?)` | region | an oval hollow; its water sits 2 below the road |
| `wetland(level)` | region | ground at its water level, pools below and hummocks above |
| `sea(toward)` | region (its edge is the shoreline curve) | the sea on one side of the road |
| `ridge(height, toward)` | curve | a crest along its area's side, beyond the lanes |
| `channel(width, depth)` | curve | a river across the road, under a bridge |

The route itself is the fourth curve (below). How each is laid out (`src/layout/landform.rs`):

- **with children** it's measured like a packed container plus 2 blocks of top all round
  (at least its `size`), and laid out beside the road like any site;
- **around an area** it's a pure wrapper: the map lays the area out as usual, and the landform
  shapes the whole area (`<marsh><area>`, `<shore sea="right"><area>`);
- **childless** `sea`, `wetland` and `ridge` take no space and shape the area they're written in;
  `channel` is a strip laid across the road (`side` defaults to `across`); the others take
  their `size` beside the road.

**`std/landforms.rml`** names them (RML components): `hill(rise)` (a plateau `rise` above
ordinary land), `mountain(height)`, `sea_stack(height)`, `marsh(level)`, `shore(sea)`,
`lake(depth, size)`, `river(width, depth)`. `examples/landforms/map.rml` walks past all of them.

**Ambience** comes from inherited properties of the areas: `biome`, `roughness` (new: 0 smooth
to 1 rugged, default 0.3), `edge` (new: `forest` or `cliffs`, default `forest`) and `palette.path`
(the road's block).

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
   error too. The profile is a slope-limited envelope of what is wanted, rounded, in **half
   blocks**: a half step gets a bottom slab, so the road never needs a jump.
3. **Background targets** (`shape.rs`), composited in priority order: behind the barrier,
   mountains (cliffs) or wooded hills (forest); the sea, deepening away from its shoreline;
   wetlands at their level; the route corridor at the road's level. Everywhere a weak pull
   toward the **ambient level** (a lower envelope of the road's level over about a hundred
   blocks, so a hill the road climbs over still stands above its surroundings) plus a gentle
   rise away from the road, so the road runs along a valley floor.
4. **Solve** (`solve.rs`): a screened membrane through those targets, at a quarter resolution,
   by cascadic multigrid (fixed sweep counts per level). Where a target is strong it is kept
   exactly (`lerp(solve, target, weight²)`); between and beyond targets the land interpolates
   smoothly, so terrain blends between areas and continues outside them.
5. **Landforms** are then blended in *locally*, each with its own falloff beyond its outline:
   plateaus a smoothstep skirt (reach 2.4 × its rise), peaks a concave one, pillars a sheer side,
   ridges a crest line, basins an oval bowl with a rim, wetlands pools from noise. Outlines are
   rounded and wobble by a low-frequency noise keyed by the landform's path.
6. **Detail**: "eroded" noise (octaves damped by the slope of the octaves before them, which
   looks like valleys and ridges shaped by water; no simulation), scaled by the area's
   `roughness`, fading out near the road and on landform tops, rising in the scenery.
7. **Rivers** are carved: a channel from one side of the playable strip to the other, meandering
   away from the road, its water stepping down in pools toward the lower end and passing under
   a bridge (a plank deck with fence rails) where the road crosses.
8. **The route** is laid exactly: its columns at the profile's level, shoulders easing into the
   land over 5 blocks.
9. **Sites** (ground contact, below), then the route again.
10. **Barriers**, then **water** (below).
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
- The reshaping is **soft and local**: inside a rounded, noisy outline 1 to 2.5 blocks beyond
  the footprint the land is at the level, and it eases back to the natural height with a
  smoothstep over 3 to 10 blocks (longer where the level differs more). Nothing beyond that is
  touched. Inside the footprint the ground is exactly the level (so nothing pokes into a floor).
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
(opening into bays and narrowing by noise), and 4 blocks around every site. Beyond it, after 3 to
17 blocks (a wobbling start), comes the **barrier band**, 7 blocks wide, then **scenery** to 80
blocks from everything placed.

- **Cliffs**: band columns rise at least 2 blocks (unjumpable) and up to 11 above the highest
  walkable land within 5 blocks behind them, varying along the band; mountains rise behind them.
  Sea cliffs too, where the band meets the coast.
- **Forest**: band columns are a thicket of leaves with trunks from the ground to at least 4
  blocks up and 3 above the land behind, crowns above, a fringe of 1-2 block bushes in front,
  dense forest behind.
- One or the other per place (an area's inherited `edge`), never both; the scenery's shape blends
  between them where areas with different edges meet.
- The sea leads nowhere: beyond the band its coasts are at least 2 above the water, and the world's
  rim is raised.

`terrain::walk::escape` checks it: a generous walker (jumps a block, falls any distance, swims on
the surface, walks through plants) floods from the spawn and must never land beyond the band. The
tests run it on several seeds of a map with every landform, and on the lamplighter map.

## Determinism, cost and locality

- All randomness is noise keyed by the seed and a **position** (or a landform's tree path), never
  a shared stream. Only IEEE-exact float operations (`+ - * /`, `floor`, `sqrt`); no `sin`/`exp`.
- Every loop is bounded (fixed sweep counts, BFS over a finite grid with a guard).
- **Cost**: the lamplighter map (about 640 × 120 blocks of route, 784 × 283 columns with scenery)
  builds in about 0.45 s in total on this machine (`rmlc build`, release; 1.5 s while a
  Minecraft server runs beside it), terrain included; the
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

- **2.5D**: no overhangs, arches, undercut stacks, caves or tunnels (the proposal's "volumes").
  `underground` areas are laid on the surface.
- **No `<scenery>`** element yet (features placed beyond the strip on purpose); the scenery is
  generated from the edge.
- `climb` (the optional override of the route's height) isn't read; there are no explicit stairs.
- Rivers are still pools with ledges (see Water), always run north-south across the road, and end
  inside the playable strip (spring and sink against the barrier) unless they reach the sea.
- A sea stack is joined to the land by the road climbing to its top (the road must reach it), so
  it reads as a headland; a causeway at low tide isn't modelled.
- The road is a 3-wide strip of `palette.path` with shoulders; `approach` and `path` are ignored.
- Biomes switch at 4-block resolution with a dithered, wandering border; the `trees` property is
  ignored (density comes from the biome).
- Sites are rigid units chosen by the rules in "How it works" §1; a large placeholder container
  is split into its children, so stand-in villages follow the ground piece by piece.

## Open questions

1. **`edge` and `roughness`** are new inherited properties in the prelude (`edge: Edge` with values
   `forest`/`cliffs`, replacing the draft's `"mountains"`; `roughness: real`). Keep the names?
   Should `edge` also offer `sea` for a whole coastal side?
2. **Heights are absolute** (above the sea), so `<hill rise={8}>` beside a road that is already high
   is barely a hill. Should landform heights be relative to the land around them instead? That
   would make the route profile depend on the solve (a loop) unless "the land around" is just
   the ambient route level.
3. **The road must reach every carrying landform's top along its whole stretch.** A village on a
   hill then has the road running along the hilltop beside it. Alternative: only the landform's
   entrance (one point) must be reached, and a short path climbs from the road. Needs a notion
   of entrances.
4. **Sea stacks as islands**: a real stack stands apart from the shore. That needs the road to end
   at a causeway or bridge to it (a landform-specific road shape).
5. **Fill under a footprint.** Inside a site's footprint the ground is exactly its level: cut
   on the uphill side, filled with soil on the downhill side, so nothing floats or pokes into a
   floor even before structures handle it. The rules prefer exposure (a plinth on the downhill
   side) to moving the ground: a structure can still draw its plinth over the fill, since
   `natural_y` and `SiteGround::natural_min` say where the natural ground was. Should the
   terrain leave the downhill gap open instead, once the structure library draws foundations?
6. **Locality** (above): accept that an edit changes the road's climb up to the neighbouring hard
   landforms, or pin the road's level at area borders (each area gets a fixed entry/exit level,
   at the cost of more climbs)?
