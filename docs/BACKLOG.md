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

- **Locked and looted containers** (`<block locked>` and `<block loot>` warn at each use and the
  param audit allows them until then, `check::not_yet::NOT_YET`): `locked` writes a container lock no item matches
  (minecraft-tech.md §15.6, `lock:{predicates:{...}}`), `Prop.lock()`/`unlock()` set and remove
  it at runtime (`data modify block`), a reactive `locked={...}` follows its state; all three
  together, or Oswin's chest (`#oswins_chest.unlock()`) never opens. `loot="marsh_trinkets"`
  needs a design first: loot the map defines (a loot table per name) or a vanilla table id.

## Checker + script compiler
- Text markup in item names, lore, signs, books and `choose` option labels (only chat, titles
  and the action bar style it now; elsewhere tags show as written). Item names are text
  components already, so this is the version layer writing the same styled parts there.
- Compile-time inspection of a child element (its tag, its placement attributes) so a library
  can check its children itself: the `share` rule for std's `<reward>` is still the checker's
  (CHECKER.md, "`share` is required").

## Structures
- From structures v4: the spiral stairwell has no railing and floors can be open on up to 6 of
  the 8 cells round the newel (players can fall); round towers whose floors are split across the
  middle (the lighthouse's upper floors) still fall back to a wall flight or ladder; gnarled
  trees may now read low and bush-like (user to judge in game); ridge chimneys on cone roofs
  untested.
- From structures v2's report: no dormers; the `hall` vs `hill` near-miss (STRUCTURES.md open
  question 2).
- From v2.1: the render colour table gives cobblestone, stone bricks and polished andesite
  nearly the same grey, so quoins and string courses barely show in renders (they do in game);
  stone walls have no mixed blocks beyond `wear`/`moss`; a wall run per upper floor (a jetty)
  has no mark.
- From structures v3's report: `layout="overlay"` only works on builds with `<group layout="room">` markup
  (elsewhere packed in rows, warned); side paths on flat test ground are painted as 3-wide gravel
  (test renders only; the real map's terrain paints them properly).

## Layout
- **Map layouts beyond `route`/`hub`** (user, 2026-11-30: attractive, low priority): `grid`,
  `scatter`, or dividing the map by `weight` on `<map>` need a road rule joining their areas (grid: neighbours; scatter:
  nearest). They break the 1-in-1-out assumption, as the hub does, so they come after it.
- **Village streets use the main road system** (user, 2026-11-30): the same profile, slope rules,
  half-step slabs and paving, narrower by default; a village's streets are a small road graph
  inside a node. Do it with the road graph.
  Today there are two systems: the main road is painted by the terrain (`terrain/paint.rs`: wide,
  plain `palette.path`, slabs on half steps); offshoots (village streets, side paths) are
  `Thing::Paving` from `structure/paving.rs` (1-2 wide, on the ground as it is, no slabs, and an
  18% mix of other blocks). Unify them: one road system, width by kind.
- **Hard-coded block mixes move into palettes** (user, 2026-11-30): the paving's "a little
  variety" table (`structure/paving.rs`: packed mud gets mud/moss/coarse dirt, gravel gets
  cobblestone/coarse dirt...) becomes `palette.path_mix: [Block]` (plus a share, ~18% default)
  set by std's styles, so a style says it (`marsh_trail`) or turns it off (`[]`); applies to
  the unified road system, main road included. Sweep the Rust code for other block-choice tables
  a style should control (e.g. road half-step slab choice in `terrain/paint.rs`, stone mixes)
  and move them into palette properties with std defaults.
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
  **Interaction with marks (2026-11-30):** today a component's markup child can stand `at` a mark of
  the component's own build (the build runs first; `wrecked_cart`'s `at="cargo"`). Once markup is
  laid out before the build, that is circular: the build should place the laid-out markup itself
  (`box.place(contents, ...)`), so `at=` on the component's own build marks goes away; siblings'
  marks stay (resolved by staging, docs/LAYOUT.md). Also settle `at` on a box group ("place me")
  vs on a `contents` group ("default for my children").
- **An underground area doesn't turn** (route layout batch 1, 2026-11-30): a `<turn>` inside an
  `<area underground>`, or one that leaves its road heading other than east, is an error. The
  tunnel, its rooms, side passages, forecourts and the mountain's mouths (`terrain/cave.rs`) are
  carved along x and across z; turning them means carving along the road's frame (as the river
  and the sea stack's bridge now do, snapped to the grid). Not done in batch 1 to keep the
  Underdelve's tests as they are.

## Terrain (left from v6)
- Done (2026-11-30): terrain v6, the near/far model (docs/TERRAIN.md, v6). Left:
  - Small props (36 columns or fewer) and things on the road (a gate, a portal and its
    forecourt) still get their footprint levelled exactly; a forecourt could pave the ground
    (`box.pave`) and only the portal's row be levelled, which needs per-column knowledge of a
    build's solid blocks in the terrain.
  - Ground-floor windows facing a deep cut are dropped after settling (the plan was made before
    the ground was known); an attachment at such a window other than one just outside it
    (shutters beside it) would stay. Planning windows with the ground known needs layout and
    terrain interleaved.
  - The road still runs at a hill's top along its whole stretch (open question 3 in
    docs/TERRAIN.md); with hills now standing out, the road beside `examples/slope`'s hill is
    on a raised shelf with wide shoulders.

## Reactive sinks (user 2026-11-30; LANGUAGE.md decision log "reactivity")
- Done (2026-11-30): the sinks (`check::places`, the docs table tested against it), re-applied
  entity names, data, settings (`ai`, `invulnerable`, `health`, `scale`,
  `knockback_resistance`, `speed`, `effects`; each field on its own, last writer wins),
  equipment, containers (element by element, `loot insert`), building signs, runtime whole
  numbers in names, signs, equipment and container items (macros), `slot=` inside `{% if %}`/
  `{% pick %}` (`script::sinks`; docs/SCRIPT.md "Where reactive `{% if %}` works"), drops,
  pickup items and spawner slots decided when they happen. Left, fixed (an error) until a
  completeness pass:
  - **Numbers elsewhere**: in entity settings (`health={hp}`: an attribute value can't be a
    text placeholder in our looks; a macro per setting would do it), drops and pickups (decided
    places would need the numbers at the moment), reals and words anywhere.
  - **Other places that could be rewritten**: a villager's trades (`data merge entity`
    `Offers`), `tick`, `bossbar`, `profession`, a block's own settings (`locked`, `loot`), a
    drop's `chance`, a spawner's `respawn`/`leash`/`radius`, items given by a script (could be
    decided at the `give`, as drops are at the death), an item component's own markup (fixed
    wherever it goes, even in a chest).
  - **A reactive `ai` on a dormant mob**: a change of its condition while the mob is still
    dormant writes `NoAI` (last writer wins), waking it in effect; a newly made one stays
    dormant. Fine for now; revisit if a map wants "dormant until woken, then follows `ai`".
  - **A container that is full** when an element appears: `loot insert` drops what doesn't fit
    (lost until it goes and comes back) [JAR, unverified]; a play-test should say whether that
    needs a fallback (an item entity on top of the chest?).
  - **A building's sign drawn from the initial look only**: a look with text where the initial
    one has none gets no sign block (the shell draws none for empty text).
  - **Wandering targets**: an entity with AI that walked out of its anchor chunk (its placed cell,
    or its spawner's) into one that isn't loaded misses a change until the next one; a
    `spawn_near` mob has no anchor (written only where loaded at the change).
  - **Needs a client**: how a re-applied name, equipment, scale or effect change looks (no
    flicker expected: one command each), and a chest open while an element appears or goes.

## Reactive sources
- Done (2026-12-01; docs/SCRIPT.md "Reactive sources"): state, inventories, entity `alive` and
  `health`, `party.inside(x)` (region poll), pure functions (dependency sets, purity check),
  `chance(level)` / `a~b` split into a compile-time draw and a runtime comparison; anything else
  an error. Left:
  - **`party.inside(x)` is an implementer's name** for "is a player in X" (the language had no
    way to say it): confirm with the user, or pick another (`x.occupied`, `party.any(in: x)`).
  - A runtime room as a value (`by.room == hall`, a player's current room) isn't representable
    (a room is an element known when compiled; `x.room` is where it was placed). Needs a
    runtime element type if wanted; non-player entities' rooms would need a poll.
  - The fields of one of a spawner's many mobs (`.alive`, `.health` of a template), and
    `party.size()` (players joining and leaving: the `join` event and a leave poll would do),
    are errors in reactive values until needed.
  - `chance(...)` in a `for` member's `when` (lowered from source, not expansion) is still a
    draw each time: an error; it could take a draw per element like markup.
  - A pure function has no initial value (its case counts as false in the initial world; the
    load function corrects it at once). Running it at compile time with the initial state would
    draw the right case from the start.
  - Needs a client: a real player entering the probe's yard (the smoke server has no player).

- **Room ids** (decided, user 2026-12-01): every `<room>` (an element instance known when the map
  is compiled) gets a number; a player's current room is a score kept by the region enter/leave
  events, so `by.room == hall` (and a player's room as a value) compiles to a score comparison.
  Non-player entities' rooms stay an error until needed. `party.inside(x)` (applied) is confirmed.

## Reactive blocks
- Done (2026-11-29): per-chunk diff templates (docs/SCRIPT.md "Reactive blocks"). Left:
  - blocks of a reactive `{% if %}` nested in another, and reactive builds inside an `{% if %}`,
    change only with the outermost one (warned); needs variants per combination of switches.
  - reads that aren't true/false (an `int` state with a few values) don't make build variants.
  - play-test with a client: a chunk visible before its markers load (old blocks for up to a
    second?), and how the 705-block hall drain looks (one tick, all loaded chunks at once).

## Terrain
- **A sea stack still holds the road at its top abreast of it** (Gull's Tooth: up to 7 above
  the land; terrain v7 left it so: its bridge leaves from the road). Under v7's rule only
  its bridge's start needs the stack's height: a bridge (or steps) that climbs from the
  road's natural level to the stack's top. Not done in v7: it needs a climbing bridge.
- **Road styles** (designed with the user, 2026-12-01; the road is always `palette.path` today,
  each area's for its half). Three kinds of customization, each with its own mechanism:
  1. **material and shape: inherited properties** (style-bundled): width, a border block, the
     block mix (`path_mix`, see the road-system item), straightness/winding, slabs or not;
  2. **things along the road: a repeating child**, e.g. `<along every={12} side="both"><lamppost/>
     </along>` in an area: ordinary elements, placed, faced and grounded by the normal machinery;
  3. **structure: a road kind with its own build** (a boardwalk on posts, a plank bridge, a
     causeway): a road style names a component whose `build` is called per stretch of road
     (`road={boardwalk}`); the terrain asks it for its deck height and footprint (as `causeway`
     builds its embankment today).
  The lamplighter's `path="boardwalk"` (a placeholder property on the Mirefen) stays until 3 exists.
  **User feedback (2026-12-01), to discuss further:** 1 is fine. 2 may be the way, but it makes
  ordinary markup act as a loop (avoided elsewhere) and can't be set by a style. 3: a boardwalk
  might not need it (a log border plus log pillars repeated along the road, like lampposts going
  down), though scripting road styles in RML is attractive; the causeway is fixed to straight
  today, while real roads bend, climb and turn.
- **The Mirefen isn't wet where it matters** (user, 2026-12-01): the wetland's pools come from
  noise, the road corridor is held dry, and nothing guarantees water round an islet, so the road
  never crosses water and the wisp trail's islet is a small hill. A marsh is wet round its road
  (crossed on a boardwalk, road style kind 3, or short causeways between pools); an islet keeps a
  ring of shallow water a few blocks wide. After road styles. Maps shouldn't become boring.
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
