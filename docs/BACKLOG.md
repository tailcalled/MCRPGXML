# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
- **A spawner's mobs outlive it** (user play-test): when a spawner disappears (e.g. Murk Shades'
  spawner in `{% if gloom > 0.5 %}` once a shrine lifts the gloom), the mobs it spawned stay. The
  entities work claimed removal with the spawner and tested "removal with a reactive `{% if %}`";
  find why it fails in play (the test may cover only the simplest case, or the reactive-blocks
  rework of reactive units may have broken it), fix it, and add a smoke `--expect` on the
  lamplighter: light the Mirefen shrine from the console and expect no Murk Shade left near it.
- **The Murk Warden doesn't wake in play** (user, twice; no chat line, AI off): the lamp room's
  `enter` → `wake_warden` → `warden.wake()` chain works from the console at the spawn, at the lamp
  room's position, and as an entity standing there (smoke-tested 2026-11-29). So the region check
  (`sys/regions`, every 10 ticks, box over the lamp room floor) seemingly never fires for a real
  player. **Update:** it later woke normally, so it's intermittent. Most likely the ~3-block-tall
  region box (see "Region boxes" below): a player arriving by the stairs can stand on the top steps
  or in the stair hole, outside the box, until stepping fully onto the floor. Fix the box height,
  and ask the user to report if it recurs.
- **Pip doesn't read like a real baby villager** (user: wrong proportions) although his NBT is the
  standard baby set (`Age` -24000, `AgeLocked`, `IsBaby`, `src/version/chunk.rs`). Check against the
  26.3 jar how baby villagers are represented and rendered now, and whether anything else we write
  (attributes, scale, NoAI) changes their look. **He also floats half a block above his bed**: an
  entity placed `at="bed"` must stand on the bed's surface (beds are 9/16 tall) or beside it.
- **Runtime `|` choices** (not supported yet; needed in general, e.g. a random line of dialogue
  each time).
- **A spawner's children are its slots** (decided, user 2026-11-29; replaces `count`): each child
  is one mob, re-summoned in its own slot when it dies, keeping that child's own compile-time random
  picks. Several are written with `{% for %}` inside the spawner; mixed groups are just different
  children. No implicit loop. Shades sharing a name was the semantics working as designed (a param
  default is picked once per placed `<murk_shade>`); the example moves the `true_name` pick into the
  per-slot child (e.g. a `shade_body` component) so each shade gets its own name. Update the
  examples and probes that use `count=`.
- **Region boxes are only ~3 blocks tall** (`enter`/`leave`): e.g. the lamp room wakes the Warden
  only for players standing on its floor; a player flying through above it (creative) never
  triggers it. Consider covering the room's full height.
- `lock_doors()`/`unlock_doors()` (needs door positions from structures v2), `cutscene`, fades.

## Checker + script compiler
- **Quests in std: the port**, per `docs/proposals/quests-in-std.md` revision 3 (decided).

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

## Terrain v5 (user play-test of terrain v4, 2026-11-29)
- **Emberwick's mountain** still looks like an Emberwick-sized chunk was cut out of it, smoothly.
  The village interior blends well now; the surrounding mountain should flow round it naturally.
- **Treeline logs** show on the outermost layer of leaves: trunks and branches must sit inside the
  crowns, as in real trees.
- **The Underdelve's entry cliff** is much sharper, plainer and smoother than the exit cliff and the
  far cliffs: make it as natural as those.
- **Tunnel mouths** still look like something next to the mountain, not in it (the exit most).
  The portal itself reads fine (user); the mountain must wrap round and over it.
- **The cistern stairs** down into the hall aren't waterlogged when flooded.
- **The sluice grate** is misplaced: you can walk round it. It must close the way completely.
- **The valve chambers** are now right next to the hall, where they used to be a bit of a walk:
  check whether structures v3's side paths plus terrain v4's 10-block carving collapsed the side
  corridors; if so, restore the walk.
- **The underground road** needn't be flat everywhere: natural cave stretches slope gently (the
  final stretch from the wayshrine to the exit mouth looks like a natural cave). Keep the hall and
  built parts level. The last `<tunnel climb="rising">` is an artificial feature: make it a natural
  passage that slopes, and make sure `climb` isn't silently ignored (error or honoured).
- **The shallows** read as open water (user can't see a distinction): make tidal flats visible
  (sandbars breaking the surface, wet sand, seagrass) or drop the distinction.
- **A 2-high stone wall around the water near Gull's Tooth**, presumably blocking pathing: remove
  it. We dropped walls; barriers are invisible barrier blocks only where reachable. Add a test
  that no generated wall rings water or land edges.
- Left from v4: props and stand-ins still level their footprint exactly.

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
