# Proposal: the terrain system

Status: **for discussion** (2026-11-29). Partly decided, see "Answers so far" at the end. It starts from two questions:
what terrain control does an RPG adventure map actually need, and what terrain generators are
realistic for us to write? The design then tries to connect the two.

The problems it has to solve (user, 2026-11-29):
- Terrain shouldn't have to match the RPG's tree structure. It should blend between areas and
  exist outside them.
- But some relations really are structural: the lighthouse stands *on* the sea stack, and the
  village sits *on* the hill. `<sea_stack><lighthouse/></sea_stack>` reads right.
- A general-purpose `<terrain>` element feels inflexible, and maybe a natural terrain engine is
  inevitably somewhat inflexible. We should know which flexibility matters.

## 1. What an adventure map needs from terrain

Roughly in order of importance for gameplay:

| # | Need | Example in the lamplighter map |
|---|---|---|
| N1 | **A walkable route**: no unintended jumps, a sane gradient, readable as "the way" | the Old Lantern Road |
| N2 | **Containment**: natural barriers that keep players near the route | mountains along the road, sea cliffs |
| N3 | **Gates**: barriers with exactly one intended crossing | the river and its bridge, the flooded hall |
| N4 | **Ground for sites**: flat pads under buildings, slopes that meet them gracefully | the village, the stilt hut |
| N5 | **"On" relations**: a site sits on a landform | the lighthouse on the stack, the village on the hill |
| N6 | **Identity and transitions**: each area looks distinct and blends into the next | meadow, then marsh, then mountain, then shore |
| N7 | **Pacing in elevation**: climbs, descents, a summit or a vista point | the cliff path up to Gull's Tooth |
| N8 | **Water that behaves**: sea, lakes, rivers, marsh pools, and waterfalls that don't flow or flicker | Mirefen pools, the sea |
| N9 | **Underground**: tunnels, halls and cave mouths set into the surface | the Underdelve |
| N10 | **Scenery outside the playable strip**: distant peaks and the far shore, things to look at | the lighthouse visible across the bay |
| N11 | **Locality**: editing one area doesn't reshape terrain far away (the determinism rule, applied to terrain) | |

What an adventure map does **not** need: geological realism at large scale, infinite worlds,
biome placement by climate, or the terrain choosing where things go. Layout decides that.

## 2. What's realistic to build

| Technique | What it gives | Cost and risk |
|---|---|---|
| **2.5D heightfield** (one surface height per column, plus water levels) | most natural terrain; fast; easy to constrain | no overhangs, arches or undercuts |
| **Constraint interpolation (diffusion)**: fix heights and slopes at points and curves, then solve a smooth surface through them (Laplace/biharmonic on a grid, multigrid) | exactly "hints, not structure": smooth blending between and outside constraints; all terrain is consistent with them | needs a solver (well understood, ~a few hundred lines); results look smooth, so they need detail on top |
| **Shape primitives (signed-distance fields)**: cone, ridge, plateau, swept valley, cylinder, blended with smooth min/max | predictable, composable landforms with blend radii | many primitives look artificial without noise and erosion |
| **Noise detail**, modulated by fields (roughness, rockiness) | texture at small scale | uncontrolled at large scale; keep it small |
| **Hydraulic erosion** (simulated rain on a heightfield) | the biggest single jump in realism | slow-ish, can break constraints (so reapply them afterwards); optional polish |
| **3D density / SDF carving**, local only | caves, tunnels, overhangs, undercut stacks, arches | only where a feature asks for it; never global |
| Vanilla worldgen via datapack | free, natural | registry content (the "Experimental Settings" warning), and we can't control it; **ruled out** |
| Tile methods (WFC and the like) | good for built things | wrong for natural land |

All of the top rows are within reach. MCFantasyLife already has heightmap levelling, road
grading and stable water.

## 3. Proposed design: a feature skeleton, solved into a heightfield, with local 3D carving

The RPG tree doesn't build terrain. It produces **terrain features**, each anchored by layout,
and one engine turns all of them into a single landscape.

1. **Layout first** (unchanged): the route, areas and site footprints, from the element tree alone.
2. **Features.** Each one is a typed primitive with geometry from layout and a few parameters:
   - **points**: peak, pit, pillar;
   - **curves**: ridge, valley, river, shoreline, cliff line, and the route itself;
   - **regions**: plateau, basin, lake, sea, marsh;
   - **volumes**: tunnel, hall, cave mouth, overhang, arch, undercut.

   Each has a target elevation (absolute, or relative to the route), a slope or blend width,
   and a strength.
3. **Automatic constraints.** Nobody writes these:
   - the route corridor, with its climb profile and maximum gradient (N1);
   - a pad under every site footprint (N4);
   - the `edge` barrier: a ridge or cliff line on both sides of the route, beyond the areas' width (N2);
   - water rules: rivers flow downhill, sea level is global, and lakes have a level (N8).
4. **Solve** a smooth base heightfield through all constraints and features, by diffusion. This is
   what makes terrain blend between areas and continue outside them (N6, N10, N11): where no
   feature speaks, the land interpolates between the ones that do.
5. **Detail**: noise scaled by roughness and rockiness fields, then optional erosion, then the hard
   constraints reapplied exactly (pads, route, water).
6. **Local 3D pass**: volume features carve or add voxels on top of the heightfield. That covers
   caves, tunnels, the stack's undercut and overhangs. Underground areas are tunnels swept along
   their sub-route (N9).
7. **Surface painting** from fields: biome blend along the route, steepness (rock), height (snow),
   wetness (mud and moss), and distance to water (sand) (N6).

### How the language expresses it

- **Landforms are components whose root is a native terrain feature**, and they can be containers.
  `<sea_stack><lighthouse/></sea_stack>`: the stack is a *pillar* feature, and its children are
  placed on its top pad (N5). The feature's shape extends beyond its footprint by its blend width,
  so the land around it isn't confined to the element. So the tree expresses "on", and the
  terrain stays continuous.
- **Area attributes are ambience**: biome, roughness, wetness. They act as fields that fade along
  the route instead of stopping at the area's edge (N6).
- **Barriers and gates** are features too: `<river>` crossing the route makes a gate, and the
  route's crossing gets a bridge site automatically (N3).
- **Scenery** goes beyond the playable strip: `<scenery side="right" distance="far">` holds
  features (peaks, an island) placed outside the route's corridor (N10). Its layout is the one
  place where "far" makes sense.
- There is no general `<terrain>` element. The feature primitives are native elements
  (`<pillar>`, `<ridge>`, `<basin>`...) that a library wraps into named landforms
  (`component sea_stack(...) { <pillar ...>{children}</pillar> }`). The flexibility comes from
  composition, as everywhere else.

### Where it's inflexible, on purpose

- **One-way**: layout can't react to terrain, so a road won't reroute around a hill a feature made.
  The route is the skeleton; terrain is fitted to it.
- **No global intent** ("visible from the village"). Height and the absence of features in between
  usually give sightlines anyway; a `vista` feature could later lower the terrain along a line.
- **Large features are coarse**: elevation is controlled at points, curves and regions, and noise
  does the rest.

## 4. Open questions

1. Is "features anchored by layout, solved by diffusion" the right core? The alternative is pure
   shape blending (SDFs), which is simpler and more predictable but blends less naturally.
2. Should the route's climb profile come from areas (`climb="rising"`), or from features along
   it (the stack is high, so the route must rise to it)? If from features, layout and terrain
   must agree on height before the solve.
3. How far outside the route should the world exist? A margin (like 64 to 128 blocks of scenery,
   then the `edge` barrier) is cheap. More is a "world map" feel we probably don't need.
4. Erosion: worth it for the first version, or a later polish?
5. Which features first? A minimal useful set might be: route corridor, pad, ridge (edges),
   basin and sea, pillar, river, tunnel.

## Answers so far (user, 2026-11-29)

1. The core ("features anchored by layout, solved into a heightfield") is accepted for now.
2. Route height: **(b)**. Landforms carry heights (`<hill rise={12}>`, `<sea_stack height={35}>`),
   the route's height profile is derived from them with a gradient check (too steep is an error
   suggesting a longer road or explicit stairs), and `climb` is only an optional override. Order:
   2D layout, then the route profile from features, then the terrain solve.
3. Scenery: a margin outside the route (about 64 to 128 blocks), then the `edge` barrier.
4. Erosion: the user prefers something cheap, since terrain cost interferes with iterating on a
   map. Plan: start with noise tricks that look eroded, add simulated erosion later as an
   optional pass, cache terrain per tile by a hash of its inputs, and add a `--quick` switch.
5. First features: no strong opinion; start with the minimal set in question 5.

## Ground contact: how buildings meet terrain (user, 2026-11-29)

A guaranteed flat "pad" under every building looks artificial: hand-made maps never have them.
MCFantasyLife needed several rounds of feedback to fix this (its git history: "pads blend into
slopes instead of sheer box cuts", "smoothstep pad falloff from a rounded, noisy outline; grove
keeps natural ground", foundations stepping down slopes, stilts, "living mounds"). So these are
rules from the start:

1. **The building adapts first, the terrain second, and as little as possible.** A site picks the
   ground level that disturbs the least (e.g. around the median of the terrain under it), and its
   structure meets the real ground: foundations and plinths step down a slope, stilts or posts on
   steep or wet ground, a retaining wall or terrace where it cuts into a hillside, steps at doors.
2. **Terrain changes are soft constraints, not cuts.** What reshaping remains (a site needs *some*
   level floor) goes into the solver as a weighted, local target, and blends out with a smooth
   falloff from a **rounded, noisy outline**, never a rectangle and never a sheer edge.
3. **Leave natural ground alone** where nothing needs it: no levelling around a site beyond its
   foundation's needs, and vegetation and surface variety are kept right up to the walls.
4. **Exposure is fine and looks hand-made**: a visible stone plinth on the downhill side, a raised
   doorstep, a short stair. Prefer those over moving the ground.
5. Boundaries (edges of the playable strip) are natural features, never walls: dense forest or
   natural cliffs (MCFantasyLife's rule: two separate tools, never mixed in one place).

The world artist checks this by eye in renders (oblique views of sites on slopes) before calling
terrain or structures done.

