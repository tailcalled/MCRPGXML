# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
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
- **Quests in std: the port** (`docs/proposals/quests-in-std.md` revision 2). The general
  features are done (records, `when`, `error(..., at:)`); moving `<quest>`/`<step>`/`<reward>`
  to `std/quests.rml` with every quest test unchanged is blocked on the language decisions
  listed in the proposal's "Blockers found while implementing" (implicit std prelude, the `done`
  param/state clash, reading another component's state, steps by key, the `share="one"` rule,
  quest UI built-ins, golden output).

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
- **Areas are symmetric around the road** (user: Emberwick has lots of empty space to the left):
  `route.rs` sets `half = max(left depth, right depth)` for both sides, so the village's ~70-block
  depth on one side gives the other side 70 blocks too. Give the two sides independent widths;
  the unused side's land becomes scenery.

## Terrain v5 (left from v4)
- Shallows' sandbars barely break the surface (the flats read as open water); wet sand and
  mud patches on the flats, and the causeway's stones a little irregular in height.
- Props and stand-ins still get their footprint levelled exactly (docs/TERRAIN.md, open
  question 5): a `build` could say it meets the ground itself, as `box.pave` does for paving.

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
