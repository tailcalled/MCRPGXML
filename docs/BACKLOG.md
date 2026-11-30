# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
- **Drops, pickup items and spawner slots decided at runtime** (from the `{% if %}` audit,
  2026-11-30, SCRIPT.md "Where reactive `{% if %}` works"): an `{% if %}` reading state
  inside an entity's `<drop>`s, a `<pickup>` or a `<spawner>` is a checker/expansion error
  now, though each could be decided when it happens (at death, at the click, when the slot
  spawns; `script::spawners::spawn_jobs` already does it for `spawn_near`). Lift the error
  for each once its runtime choice is implemented, if a map wants it.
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
- **The differently coloured block above doors** (a lintel/trim block) nearly always looks bad
  (user, 2026-11-30): drop it, or make it read as part of the wall (same material family, or a
  proper lintel spanning the frame) only where a style asks for it.
- **The chapel tower's wall pokes through the tower's roof** (user, turns map).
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
  **Revised (user, 2026-11-30): a node's size never depends on its connections**, or scatter/grid
  maps would be circular (their connection directions come from positions, which come from
  sizes). For every road-graph layout, hub included: (1) measure each node with its own layout,
  knowing nothing of exits; (2) place the nodes; (3) connect: a connecting road ends at the node's
  edge and joins the node's own road network at the nearest road cell (as side paths join
  today), moving nothing inside the node; (4) a second pass resolves exits as named spots
  (`at="mirefen"`, `facing=`), whose elements must fit in space the node already reserved. So no
  side streets laid out toward exits inside the hub, and `heading=` is only a placement hint. The
  paragraph below is superseded where it conflicts.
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
- **Builds that adapt to their markup** (user proposal, 2026-11-29): lay out a component's markup
  first, the normal way, as one block; then run `build` knowing that block's size
  (`contents.size`), so the build sizes itself around it and places the whole block where it wants
  (`box.place(contents, x, y, z)` or at a mark) instead of at the origin. The build never moves
  individual children. Example: a cart bed or fenced plot that grows with its cargo. Mostly a change
  of order (markup before build) plus one handle; reactive variants reserve the largest block.
- **An underground area doesn't turn** (route layout batch 1, 2026-11-30): a `<turn>` inside an
  `<area underground>`, or one that leaves its road heading other than east, is an error. The
  tunnel, its rooms, side passages, forecourts and the mountain's mouths (`terrain/cave.rs`) are
  carved along x and across z; turning them means carving along the road's frame (as the river
  and the sea stack's bridge now do, snapped to the grid). Not done in batch 1 to keep the
  Underdelve's tests as they are.

## Terrain v6 (left from v5)
- **User review of terrain v5 (2026-11-30):** (a) treeline logs were hidden by turning exposed
  trunk blocks into leaves, not fixed: place each crown around its trunk so the trunk sits deep
  inside the leaves, and undo the log-to-leaf swap; (b) the entry cliff: the user would rather
  push it back into the mountain face (v5's wandering foot and ledges are acceptable for now);
  (c) a flat dirt plane south of the exit mouth; (d) the shallows are sand while the rest of the
  shore is gravel: match the surrounding shore. The seams are gone (confirmed).
- **Behind Emberwick the mountain reads as a terraced quarry** (user screenshot, 2026-11-30,
  south-east of Emberwick): (1) equal-height ledges following the contour exactly, each a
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
  inside the area, not from a line round everything. **Mission approved by the user, 2026-11-30.**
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
  5. (User, 2026-11-30.) Authored landforms stay the author's way to give near terrain character;
     the **unwritten near land gets a default character** (mild generated relief: rolling ground,
     the odd low knoll or hollow), which landforms then sit on, measured from it.
  6. (User, 2026-11-30, from the turns map: a big building stood several blocks higher than
     natural.) Buildings settle at the **median** of the ground under them, not the upper
     quartile + a plinth course: they dig in a bit. The uphill side is cut back to the floor level
     over a 1-3 block margin (a low retaining edge or short slope), so walls, windows and doors
     stay clear; where the cut would be deeper than ~3 blocks the shell plans no windows on that
     wall (as an attachment's claim does); a door on the uphill side gets a path cut down to it.
     Measure plinth heights and cut depths before/after.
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
