# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
- **Outdoor regions cover the whole column** (decided, user 2026-11-30): an area's or outdoor
  element's `enter`/`leave` box spans from the world's bottom to its build limit over its
  footprint, so a player flying above it counts as in it. Indoor regions keep the full-story box.
  Test: a player high above an area triggers its `enter`.
- **Stagger periodic work** (user: one general timer can cause lag spikes): `sys/regions` (10t),
  spawners and entity checks (20t), `tick200`, the poll (unless `inventory_changed` replaces it)
  are all scheduled from load and can coincide on one tick. Give each periodic job its own
  offset, and split long lists (regions, spawners, polled checks) into buckets run on successive
  ticks, so the average cost stays and the peak drops by about the period. Measure and report the
  most commands run on any single tick over a 200-tick cycle (lamplighter), before and after, and
  add a test that no two timers share a tick offset.
- **Mobs `spawn_near` made in a reactive `{% if %}` stay when it turns false** (found with the
  spawner bug, 2026-11-29): the Foreman's and the Warden's summoned shades are built with the
  `{% if gloom > 0.5 %}` decided at the call, carry no switch tag, and nothing removes them when
  the gloom lifts (SCRIPT.md, "Spawners": "nothing removes them"). Needs a watcher per spawned
  switch (its condition's scores, like a switch's `update`) that removes the mobs tagged with it.
- Entities the runtime summons (reactive cases) or teleports don't stand on a bed or slab under
  them the way realize's do (`version::block_states::stand_height`); only matters for one placed
  `at` a bed's mark inside a reactive `{% if %}`.
- `lock_doors()`/`unlock_doors()` (needs door positions from structures v2), `cutscene`, fades.

## Checker + script compiler
- Text markup in item names, lore, signs, books and `choose` option labels (only chat, titles
  and the action bar style it now; elsewhere tags show as written). Item names are text
  components already, so this is the version layer writing the same styled parts there.
- Compile-time inspection of a child element (its tag, its placement attributes) so a library
  can check its children itself: the `share` rule for std's `<reward>` is still the checker's
  (CHECKER.md, "`share` is required").

## Structures
- From structures v2's report: round towers often get ladders; no dormers; the `hall` vs `hill`
  near-miss (STRUCTURES.md open question 2).
- From v2.1: the render colour table gives cobblestone, stone bricks and polished andesite
  nearly the same grey, so quoins and string courses barely show in renders (they do in game);
  stone walls have no mixed blocks beyond `wear`/`moss`; a wall run per upper floor (a jetty)
  has no mark.
- From structures v3's report: a ridge chimney sits on the ridge block (the shell wins every
  cell, so it can't sink into the roof); `layout="overlay"` only works on builds with anchor markup
  (elsewhere packed in rows, warned); side paths on flat test ground are painted as 3-wide gravel
  (test renders only; the real map's terrain paints them properly).
- **Gnarled trees can be too tall and not branchy enough** (user play-test of structures v3): lower
  them (fewer tall trunks) and give them more, longer, twistier branches. (Wisps and bare birches
  look fine, user.)

## Layout
- **`layout=` on `<map>` is silently ignored** (found 2026-11-30: `<map layout="grid">` checks
  with 0 errors and still lays out a route). Only `route` (and `hub`, once it exists) is allowed
  there: anything else is a checker error naming what is allowed. Check other natives for the
  same gap (a `layout` value an element's layout code doesn't implement).
- **Map layouts beyond `route`/`hub`** (user, 2026-11-30: attractive, low priority): `grid`,
  `scatter`, `split` on `<map>` need a road rule joining their areas (grid: neighbours; scatter:
  nearest). They break the 1-in-1-out assumption, as the hub does, so they come after it.
- **`layout="hub"`** (user idea, 2026-11-30; after turns, which it builds on). **Build it as a
  general road graph** (areas with any number of exits, joined by connecting roads; terrain,
  barriers and the self-intersection check working on the graph), not a hub special case, so the
  map layouts above only add a placement and a connection rule: the first child is
  the hub (e.g. a town), placed in the centre; the others are **free spokes** (an area or a route
  of areas) leaving the hub's edge and heading outward, spread evenly over the free directions in
  source order (clockwise), or `heading="north"` / `heading={135}`; spokes too close together are a
  checker error. The hub's road layout gets an exit on its edge toward each spoke. **Fixed
  spokes:** a hub inside a route has the **entry** (the road from what comes before it; the
  layout can't move it) and the **exit** (what comes after it in the route), whose direction comes
  from the `<turn>`s inside the hub's first node (straight across without turns); the free spokes
  keep clear of both. Allowed on `<map>` too (no entry spoke unless a route precedes it).
  Terrain between spokes separates them (ridges, forest, water); barriers along each spoke's
  outer sides; spokes may use `<turn>`, and the self-intersection check (text + PNG) covers spoke
  vs spoke and spoke vs hub. Spokes are dead ends (walk back; waypoint fast travel later); gating a
  spoke is script, not layout.
  **Information flow (decided with the user, 2026-11-30):** spoke directions are decided from the
  markup alone before any sizes (entry fixed; exit = entry + the sum of `<turn>`s in the hub's
  route; free spokes in the gaps or by `heading=`), so layout never iterates. The hub is then laid
  out with its exits as **named spots** (the spoke's `ref`/`#id`; defaults `entry`, `exit`, the
  spoke's component name), used by existing mechanisms only (`at=`, `facing=`, two-pass facing).
  **Nothing else crosses from the spokes into the hub**: no spoke list at expansion (a std town
  can't decorate exits by itself; the author writes `<signpost at="mirefen">`). No `along=`: an
  element on the road to a spoke belongs at the start of that spoke. Route hubs join free exits by
  side streets branching off the main road at the point nearest their heading; cluster hubs by
  exits on their edge.
- **The player spawn is real** (user: the lamplighter's `<spawn_point>` looks like it sets the
  spawn but is a decoration; the engine always spawns at the first road block): a native
  `<spawn/>` element whose position (and facing) is the player spawn; more than one is a checker
  error; without one, the start of the road (the entry). The lamplighter's waystone becomes a
  component containing `<spawn/>`.
- **Builds that adapt to their markup** (user proposal, 2026-11-29): lay out a component's markup
  first, the normal way, as one block; then run `build` knowing that block's size
  (`contents.size`), so the build sizes itself around it and places the whole block where it wants
  (`box.place(contents, x, y, z)` or at a mark) instead of at the origin. The build never moves
  individual children. Example: a cart bed or fenced plot that grows with its cargo. Mostly a change
  of order (markup before build) plus one handle; reactive variants reserve the largest block.
- **A component whose root is a `contents` group doesn't spill** (user question, confirmed in
  `src/layout/mod.rs`): the group returns its children as separate items, but the component node
  around it then sees several children and packs them into one container (`packed(inst, None,
  kids)`), undoing `contents`. A component should be as transparent as its root: return the items
  directly, with the component's placement attributes (`side`, `at`...) as their defaults, like
  the group's. Add a test (a component rooted in `<group>` placing two things beside the road).
- **`<turn dir="left|right" angle={90}/>`** (user idea, 2026-11-29; agreed in principle): changes the
  route's heading for everything after it (between areas, or between sites in an area's route), with
  a natural curve; zero size otherwise. Allows switchbacks, a road curling round a lake, maps that
  come back toward their start (today the route only bends ~30° and always heads one way).
  Self-intersection is checked after layout (two legs' corridors, side lanes and terrain margins
  must not overlap; parallel legs need terrain between them). **Any angle** (user: very attractive)
  for the road; layout places things in the road's local frame and maps *positions* to the world,
  while buildings keep grid-aligned *shapes* snapped to the nearest quarter turn (slightly askew to
  a diagonal road; acceptable); overlap checks in world coordinates. **The error** (user: ASCII can't
  show real overlaps) names the overlapping elements with their source spans and the overlap size,
  says how to fix it ("make the road before the turn 12 blocks longer, or turn the other way"),
  and writes a top-down PNG of all footprints with the overlap in red, giving its path. Terrain
  follows automatically (edges along each leg's outer side, a ridge or scenery between parallel
  legs). Do it together with asymmetric widths.
  **`align="left|nearest|right"`** (user, 2026-11-30): instead of `dir`/`angle`, turn until the
  road lines up with the block grid (N/E/S/W): `nearest` to the closest axis, `left`/`right` to
  the next axis that way; already aligned, it does nothing (a deliberate 90° is `dir`). Writing
  `align` together with `dir` or `angle` is a checker error. Use: straighten the road before a
  village so grid-snapped buildings sit flush.
- **Areas are symmetric around the road** (user: Emberwick has lots of empty space to the left):
  `route.rs` sets `half = max(left depth, right depth)` for both sides, so the village's ~70-block
  depth on one side gives the other side 70 blocks too. Give the two sides independent widths;
  the unused side's land becomes scenery.

## Terrain v6 (left from v5)
- **Behind Emberwick the mountain reads as a terraced quarry** (user screenshot, 2026-11-30,
  south-east of Emberwick; the user will write up the full list of problems: **don't start
  terrain v6 until the user approves its mission**): (1) equal-height ledges following the contour exactly, each a
  stone riser with a grass strip and an exposed dirt edge, repeated all the way up; (2) the bay
  is a smooth round bowl; (3) steep bare stone is a perfect 1-block diagonal staircase; (4) the
  flat meadow meets the first riser abruptly (no foot slope, scree, boulders or bushes);
  (5) nothing grows on the slope. Fix: ledges vary in height and width with noise and break off
  along the slope rather than ringing it; gullies and rocky ribs in bays; rough rock on steep
  faces (outcrops, small overhangs, boulders) instead of clean steps; a foot zone of scree,
  boulders and bushes; scattered trees and shrubs on ledges. Compare renders against the
  screenshot's view.
  **Root cause (user's reading, checked 2026-11-30 against the built world's heights, seed 42):**
  the screenshot's terraces and staircases are symptoms. Emberwick's whole area rectangle
  (x ~-20..120, z ~36..172) is one floor within ±2 blocks of the village level, ~140 blocks wide,
  interior included; at its edge the land climbs ~1 block per block for 30+ blocks (north: +2 to
  +36 in 36; south: +3 to +33 in 24; the south-east spur 0 to +48 in ~40). Cause: the playable
  strip (road reach + up to 32 blocks of area width each side + 9 around every site; Emberwick's
  sites spread over ~140 blocks, partly the symmetric-width layout issue) is targeted at the road's
  level, and the edge may only begin 6-20 blocks past it, so all relief is squeezed into a narrow
  band. The user's model: reserve footprints (+ a small margin) and walkable connections like any
  other reservation; elsewhere the natural land, rising toward the mountains gradually from well
  inside the area, not from a line round everything. **On hold: the user is reviewing the rest of
  the map and will approve the mission.**
  **Experiment (2026-11-30, unmerged branch `worktree-agent-a6c4fc60aab7aab2e`, renders in
  `out/terrain-experiment/`):** without the flat strip target the land between road and mountains
  becomes one continuous hillside (much better), but the `<hill>` carves a stone-walled pit
  (its absolute top pulls higher ground down) and the slopes are even ramps.
  **Design notes with the user for the mission:**
  1. Landforms rise relative to the land around them, without circularity: solve a **base land**
     without landforms; each landform measures its rise from the base around its footprint (ring
     median; nested ones in tree order); then road profile and final solve. Fixed passes, no
     iteration. A landform never pulls higher ground down.
  2. Two layers: **near terrain** (natural rolling land with its own generated relief around the
     road's level: low hills, hollows, benches; a real target everywhere) and **far terrain**
     (mountains, forest, sea). The solver blends only at the seam, so far terrain no longer
     stretches across the gap. No mountain-specific profile. Reserve only footprints + margins
     and walkable connections.
  3. **The barrier is the seam between near and far terrain**, not a height or distance rule; the
     Underdelve's mountain above ground is far terrain. The climbing test becomes "nothing
     reachable lies in far terrain".
  4. Test a site deliberately placed on a slope (plinth depth, cut).
- Emberwick's valley floor is still a broad, nearly flat meadow inside the spurs; the
  playable strip's width (up to 32 blocks either side) is all open grass.
- Spurs can bring the barrier ring (invisible) onto a spur's low foot in an open meadow.
- Props and stand-ins without footings still get their footprint levelled exactly.

## Reactive blocks
- Done (2026-11-29): per-chunk diff templates (docs/SCRIPT.md "Reactive blocks"). Left:
  - blocks of a reactive `{% if %}` nested in another, and reactive builds inside an `{% if %}`,
    change only with the outermost one (warned); needs variants per combination of switches.
  - reads that aren't true/false (an `int` state with a few values) don't make build variants.
  - play-test with a client: a chunk visible before its markers load (old blocks for up to a
    second?), and how the 705-block hall drain looks (one tick, all loaded chunks at once).

## Terrain

## Lamplighter example content
- **Lighting a shrine must be obvious** (user: the soul-lantern → lantern change is barely
  noticeable, the lanterns are out of sight): braziers or campfires round the plaza going from cold
  to lit, light, a flame burst. **The gloom lifting must be seen:** the murk tangles are before the
  shrine, so a player hurrying on misses them. Put them around and beyond the shrine, in view
  after lighting, and add a visible wave (particles spreading out from the shrine).
- **A debug build** (proposed): `rmlc build --debug` adds a debug book: teleport to each area and key
  spot (lamp room, hall, shrines), show quest steps and state, force events (wake the Warden, drain
  the hall). Play-testing then doesn't need climbing towers in creative mode.
- **The economy** (user: you can't afford food once you've bought sword and shield; Nell's
  glowcap trades need backtracking): a few emeralds in chests along the road, small emerald
  rewards (each lit wayshrine, Hesper's lens quest), Nell's bread cheap (about 3 for 1 emerald).
- The tavern's own innkeeper (`std/rooms.rml` `common_room`, `keeper`) can't be given trades
  from a use of `<tavern>`, so the food seller is a second villager, Nell (play-test fix,
  2026-11-29). For the structures work: let `<tavern>` pass a keeper in (or `keeper={false}`).
