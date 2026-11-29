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
- **Quests in std** (accepted in principle, `docs/proposals/quests-in-std.md` revision 2), now that
  optional values exist: `<record>` + record types named by their component (`quest.all`), `when`
  blocks on reactive values, compile-time `error(msg, at: value)` pointing at the user's span;
  then port quests to `std/quests.rml` with every existing quest test and error test unchanged.

## Structures
- From structures v2's report: round towers often get ladders; no dormers; the `hall` vs `hill`
  near-miss (STRUCTURES.md open question 2).
- From v2.1: the render colour table gives cobblestone, stone bricks and polished andesite
  nearly the same grey, so quoins and string courses barely show in renders (they do in game);
  stone walls have no mixed blocks beyond `wear`/`moss`; a wall run per upper floor (a jetty)
  has no mark.

## Structures v3 (user play-test of structures v2, 2026-11-29)
- **Woodsheds** sit one block off the wall with a window and sill between, and sometimes face
  backwards relative to the building's front.
- **Stairs blocked by the ceiling:** usually you can't go up because the floor above doesn't open
  early enough. The stair walk test must check headroom (2 free blocks above every step and the
  landing, a 3rd where the player steps up).
- **Chapel tower centering** has an even/odd problem. The tower shouldn't be climbable (nothing
  of interest up there): add a way to make a wing or floor have no stairs (e.g. `stairs="none"`),
  keeping it a real volume with its own roof.
- **Chimneys:** the user saw them centred on the roof and not joined to it. The structures
  follow-up moved them to the gable ends (built from the ground); the user should recheck. If any
  still sit on the ridge, they must join the roof properly.
- **Attachments resolve their own marks** (decided, user 2026-11-29): an attachment takes the mark
  name as a param (`<woodshed at="side_wall"/>`) and its build asks the shell: `shell.marks(at)`
  gives every matching mark (position, facing, neighbours), `shell.mark(at)` a single one (seeded),
  e.g. a chimney: `shell.mark("gable") ?? shell.mark("ridge")`; a sill loops over
  `shell.marks("window")`. No more automatic placement at every mark.
- **Woodsheds prevent windows** (user: every wall tends to have windows): attachments run before the
  shell plans its windows and can claim a stretch of wall (`shell.claim(...)`); the shell leaves
  claimed stretches without windows and spaces the others around them. No deleting afterwards.
- **`stairs="none"`** on wings and floors (decided): a real volume with its own roof, no way up.
- **`<wrecked_cart>` with children** (user): keep its fixed-size `build`, have it `mark` its cargo
  bed, and give it markup so children go `at="cargo"` (a fixed-size anchor group). Children that
  don't fit are an error, never auto-scaling. Then put the road's food chest back on the cart.
  Don't add anything hacky: if fixed-size components with children don't come naturally, report why.
- **`dead_orchard`** assumed `<fenced>` overlays its children: add `layout="overlay"` explicitly
  (and check other examples for the same assumption).

## Layout
- **Custom layout functions** (user idea, 2026-11-29; attractive, not urgent): today a component with
  both a `build` and markup runs `build` first (its blocks give the footprint and marks), then the
  engine lays out the markup children into that footprint; the component never sees its children's
  sizes. Proposal (precedent: CSS Houdini's Layout API): an optional `fn layout(kids)` receives the
  measured children (sizes, attributes), sets each one's local position and facing, and returns
  the component's footprint; `build` then runs knowing where the children went (a cart bed sized to
  its cargo, chairs around a table, shelves holding given items, a ring of stones). Fits measure →
  build → place; costs: rotation of custom positions, once per reactive variant (largest reserved),
  rerun in the two-pass facing, an iteration cap. Long-term payoff: `grid`, `scatter` and maybe
  `split` could move from native code to std RML.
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
- **Real side paths:** an `<area>` inside a site (or beside the route) should be a short winding
  path heading *away* from the road, with its children along it, joined to the road. Today side
  areas just sit beside the road. Then the lamplighter's `wisp_trail` (written in code, and running
  parallel to the road) can be plain markup going off into the marsh.

## Terrain v4 (after the underground work; user play-test of terrain v3)
- **Emberwick still flattens:** the cut-out is softer but still there, and buildings and the plaza
  sit on seemingly random "platforms" up to 2 blocks above the ground around them, which looks
  unnatural and is bad for pathing. Rethink with the structures' ground contact: let the ground stay,
  and have buildings meet it (plinths, steps) instead of raising pads.
- **The sea stack:** its outer half looks natural, its inner half (toward the land) is still a flat
  wall. Real stacks are undercut by waves (wider above than at the waterline, `\/` rather than `/\`).
- **Mountain → beach** looks less natural than mountain → sea (neither is great yet).
- **The treeline** still reads as one contiguous hedge, not as individual trees overlapping.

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
