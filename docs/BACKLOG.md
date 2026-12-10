# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## The completeness pass (user's plan, 2026-12-04; some time later)
- An agent goes through all of Minecraft for features the language lacks and adds them. The checklist comes from the
  game: the data generator (`--reports`, as `scripts/gen-registries.sh` runs it) also dumps the tree of all commands.
- The commands say little about what goes into them, so the checklist also needs: item components, entity types with their data and
  attributes, block states, game rules, particles and sounds with options, and the kinds of datapack files (loot tables,
  advancements, enchantments, dialogs...).
- Every entry gets a verdict kept in the repo: covered by which language feature, planned, or left out on purpose with the
  reason (`/ban`). A test fails for an entry without one, so a new Minecraft version shows up as a list of new entries.
- Not one language feature per command: the language says what authors mean, the checklist only makes sure nothing is missed.
- Then raw `command(...)` goes (only the gallery uses it).
- After the script IR, if that is built, so that the many new built-ins are written against it. Popular needs first
  (`docs/research/datapack-survey.md`: things done to a player, item stats, per-player state, death and respawn); a few
  easy ones may come earlier.

## Runtime (script compiler)
- **Finish the IR's world side, as designed, with a structured-command stage** (found 2026-12-10; user, 2026-12-10;
  docs/proposals/script-ir.md: `runs_as`, `struct Cmd` / `enum Pre` / `enum Test` / `enum Act`): today world commands are
  `Op::Run` text lines with the entity selection baked in when the IR is built (`entities.rs` `ent_context`). Stages:
  the IR says *what* (program terms: "the entity of element P"), lowering produces **structured Minecraft commands**
  (functions of `Cmd`s: an `execute` chain as data, selectors as data; their syntax in the version layer), **optimisation
  passes** run over that across the graph of functions (first: "who is `@s` on entry", over all callers, then `@s` where it
  applies; the condition fusing `print.rs` does ad hoc today could move there), and the printer only writes text. **The
  dispatchers go through the IR too** (user, 2026-12-10: the line was drawn too far out; polls and handler dispatch are
  program logic); the frame runtime stays hand-written machinery, but it too produces the structured
  commands, not text (user, 2026-12-10): the printer is the only place that writes text. **The `@s` pass is shelved** (adversarial review,
  docs/reports/current/2026-12-10-at-s-review.md; user: not worth its complexity yet). A cleanup, not urgent.
- **Riders beyond text displays** (shades rework, 2026-12-09; awaiting the user's word on the design): an entity among an
  entity's children rides it, but only a `<text_display>` can yet, without handlers (a "not yet" error). A mob riding a mob
  (a jockey) needs its own watch marker (`hurt`/`death`), ids at birth (handlers of one of many), click boxes that follow,
  (a vehicle's death leaves its riders: user, 2026-12-10; the map removes them in `on:death` with `remove_riders()`).
- **`on join` can run before boot** (found 2026-12-05 with the first-load fix): the join script is part of `player/place`,
  which isn't gated on boot, so a player joining in the first ticks after a server start (2 ticks; 14 on a new world) runs
  `on join` before `when`s and frames are there. Gating it as it is would skip the join for good; it needs the join queued
  until boot.
- **`quest.hint(line)` does nothing** (std/quests.rml; the Lamplighter calls it, `areas/emberwick.rml`): it is
  an empty `pub fn` because text passed to a function isn't supported at runtime (a call is left out, with a
  warning). Blocked on text params in runtime functions; then give it a body (`party.say` with the quest's
  title). Its doc comment says so, so `rmlc api` shows it.
- **Resetting a place** (decided in outline, user 2026-12-03; design before implementing): `#arena.reset()`
  puts an element back as it was. State declared inside goes back to its initial value through ordinary
  assignments, so what depends on it follows; doors, levers, runtime `box` writes and mobs are put back;
  functions of elements inside that are waiting are cancelled. The boundary is what is declared inside:
  effects elsewhere stay (a quest the boss's death completed). Whether containers are refilled is a
  parameter of the call. It needn't be 100% exact. Also the answer to "everyone died in the boss room".
- **Runtime params in `give` and `spawn_near`** (decided, user 2026-12-03): `player.give(<x damage={n}/>)`, where
  `n` is state or a local, is a build error today. It should work, using **the values at the time of the
  call**: calling a function isn't reactive, and what a player holds isn't the map's any more.
  - Shown in the name, lore or count: filled in when given (as re-applied values get their numbers).
  - Read by the item's own handlers: the value travels in the stack's `custom_data` and is read back when
    the event fires. Build on the instance id (which stack came from which instance).
  - Deciding the item's structure (`{% if %}`): one prebuilt variant per value, so bool and enum only.
  - With `state` as well: allowed. State belongs to the place the item is written (one `give` call in one
    component instance), params to the stack, so two calls share the state, as a trade's results do.
  - **The same for items not given by a call** (user, 2026-12-03: "it doesn't update after `n` has been
    evaluated once"): today a chest's `<charm power={n}/>` whose handler reads `power` reads the live `n`,
    even once a player holds it, against the ownership rule. The value is written into the stack while the
    map still owns it (re-applied as it changes) and stays what it was when a player takes it.
  - `spawn_near` follows the same rule; an entity keeps its values itself. Related: markup given to a user
    function that runs in the game (Checker + script compiler).
- **Runtime references to elements** (decided as a design item, user 2026-12-01): values that pick
  one element out of a compile-time-known set at runtime (`by.room`, a non-player's room, "the
  chest this player opened", "the shrine lit last"): every referable element type gets ids (as
  rooms did), a runtime reference is a score, and a method call on one compiles to a dispatch over
  that type's instances (`by.room.lock_doors()`). Replaces the room-id special cases. Also what an
  attacker passed to a function taking an element needs (`greet(by)` with `who: ref Villager`). Open: whether
  to add an optimization pass over the script IR (`src/script/ir.rs`) so statically known cases
  compile to direct calls without separate code paths (user: maybe; might also make the
  simulator more realistic). Design before implementing.
- Done (2026-12-01): **`box` at runtime** (docs/SCRIPT.md, "`box` at runtime"). Left: an
  attachment's box at runtime (no frame: attachments are placed at a building's marks by
  layout, outside `Builds`), blocks chosen at runtime (a macro per block or state), and the
  other helpers (`wall`, `door`, `sign`...) at runtime, if a map needs them.
- `cutscene`, fades (`party.fade_out/in`): not compiled yet (a warning).
- **Particle shapes into std** (decided, user 2026-12-01: "a library feature unless it's a
  Minecraft built-in"; the `particle` command only has a spread box). Done so far: `sin`/`cos`
  (degrees) and `vec` with `particles(..., offset:)`. **Blocked on a language decision**: RML has
  no way yet to write `ring`/`disc`/`wave` as library code. (1) There are no free functions: a
  `fn` is a member of a component (a `static fn` needs a placed instance), so `std/effects.rml`
  has nowhere to put `fn ring(at, id, radius, ...)`. (2) A runtime function's number params are
  scores and a runtime `for i in 0..n` is a scoreboard loop, while each particle command needs its
  position as a constant. Options: (a) top-level `fn`s plus specialising a call on its
  compile-time-known arguments (as units already are on element arguments) and unrolling a `for`
  over a known range; (b) an effect *component* placed in markup (`<ring ref="wave"
  particle="end_rod" radius={24}/>` under the shrine, a `<record>` root so it takes no space),
  whose compile-time `let` computes its points and whose `pub fn play()` loops over them, with a
  runtime `for` over a compile-time list unrolled (today only element lists are); `kindle()`
  then runs `fork wave.play();`. Until decided, `ring:`/`disc:`/`wave:` stay in the engine
  (`src/script/particles.rs`).
- **Two containers that take turns in a nested `{% if %}`** (found 2026-12-03 while making regions follow
  their cases): a re-applied container checks only the outermost `{% if %}` around it
  (`Compiler::block_guard_score`, `sinks.rs`), so with both chests of `{% if a %}<stone/>{% if b %}<chest>{% if c
  %}<emerald/>{% endif %}</chest>{% else %}<chest>{% if c %}<diamond/>{% endif %}</chest>{% endif %}{% endif %}` at
  one spot, turning `c` on puts the emerald *and* the diamond into the chest that is there. Every switch
  around it should be at its case (`Compiler::shown_cases` does that for regions); signs and locks are
  written through the same guard.
- **A place that doesn't show still has a position** (found 2026-12-03, reading): `party.near(x, r)`, `party.any(near: x)`,
  `mob.teleport_to(x)` and `look_at(x)` with `x` a block or a place in a hidden case go by where it would be, and dialogue
  or sounds from it play there. (Entities, spawners, pickups, click boxes and who is inside a place
  do follow their case.) Design question: nobody is near what isn't there, but sending someone to a
  place and opening it in the same function reads naturally too.
- **A building that doesn't show at first counts as outdoors** (found 2026-12-03 in the gallery's built
  datapack, `whole_buildings`): `Tree` indexes the shells, roads and free cells of the initial case only (`tree.rs`,
  `walk()`), so a room of a building in another case gets the whole column over its footprint as its region
  (two floors of it are entered at once), and `teleport_to` its rooms and `lock_doors` don't find the
  building (docs/proposals/moving-things-audit.md, "Existing gaps"). Index every case's placed tree (`Switches::list[i].placed`).
- **The spent copy's look** (found 2026-12-03): after a right-click an item is put back as the first
  stack of its id in its initial look (`script::held`, `sys/items/restore_player`). Wrong for an
  item with only `static` handlers whose name or lore depends on its params (`<ticket n={2}/>` comes
  back as ticket 1; it has no id) and for one whose look follows the state. Needs one restore
  line per look, matched by the spent copy's name and lore, or a spent copy that keeps them.
- **A trade doesn't take an item from a reactive container** (found 2026-12-03, reading): such stacks
  carry `src:"<element>"` in `custom_data` and a trade's cost is compared exactly
  (`version::chunk::cost_nbt`), so only usable items (recognised by cooldown group) still pay. They also
  don't stack with the same item from elsewhere. Perhaps the tag can go once a player has the item.

- **Looted containers** (`<block loot>` warns at each use and the param audit allows it until
  then, `check::not_yet::NOT_YET`): `loot="marsh_trinkets"` needs a design first: loot the map
  defines (a loot table per name) or a vanilla table id.

## Coverage gallery (decided, user 2026-12-02)
- **The gallery as a demo** (user play-test, 2026-12-03; rebuilt 2026-12-04). Keep it up to date and let it cover even obscure
  features; error messages needn't be. It is a tour now: `<exhibit title shows todo file>` (`examples/gallery/lib.rml`) gives each
  exhibit its name over the path and a board, `<topic>` an arch, a guide and side paths.
  - **The rule**: whatever an exhibit does can be seen or heard where the player stands. Hidden counters are for
    the smoke lines only. Levers and buttons stand on a `<labelled>` (a test checks it).
  - Checked by hand (user, 2026-12-04, before the rebuild): keys, "On and off", "Levers and doors" work.
  - **To a topic quickly**: with `--debug` the book's "Places" list every topic; without it there is only the feather every visitor gets
    (a raw `effect give`). Missing: `player.teleport_to(#topic)` and `player.effect(...)` (the completeness pass has both); with
    the first, each guide could send visitors on. Real branches need the road graph.
  - **What can't be shown well with today's language**: a book to read on a lectern (`<lectern>` takes no book, so texts are cut to
    what signs hold); a number on a sign a `build` drew (only a building's `sign` follows the
    state); the `error`/`warning` of a library and the choice of seed (nothing in the game).
  - The `waiting` and `who_and_where` exhibits show more with two players.
  - **Topics as branches, after road trees** (user, 2026-12-05): a trunk road is the tour's order, each topic a branch off it that one
    walks in and back out of, with a signpost at each junction. That keeps in-order travel.
  - **The syntax exhibits are unclear** (user, 2026-12-05: string escapes and the like; reactive ones are visual enough). Their point
    is in the source, not the world: each board shows the line of source and what it became, e.g. a sign saying `He said "hi"` next to
    `"He said \"hi\""`. What can't be shown that way stays in the archive at the end.
- **The probes it makes redundant**: proposal in docs/COVERAGE.md, "The probes"; nothing removed yet.
- **What no map reaches**: docs/COVERAGE.md.
- The dead code found while reading: docs/COVERAGE.md, "Looks dead" (deletion approved, user 2026-12-03:
  look up why each was added first, keep what belongs to planned work, give a reason per deletion).
- **RML coverage** (`rmlc coverage <maps...>`): std components never placed, params never given a
  non-default value, `{% if %}` branches never taken; builds on provenance and the unread-params lint.

## Checker + script compiler
- **A bare component name as markup** (`road.thing={road_lamp}` for `{<road_lamp/>}`): shelved (user, 2026-12-05). The user would
  rather a component name be a value of its own, like an `ItemKind`, than a shorthand; that is a bigger addition, not needed yet.
- **A comment can reroll random draws** (2026-12-04, noticed in `std/roads.rml`): a random expression's bag is keyed by where it stands
  in its function's text (`src/expand/bags.rs`, offsets from the body's start), so an edit before it in the same function, even a comment,
  changes what it draws. The rule is that an edit reshuffles only later draws of the same expression. Key them by their order among
  the function's random expressions, or by the statement's path, instead. Changes every map once.
- **A binding on a component also hears a same-named event of what is written inside it** (a design question, found with
  `on:done` on `<quest>`, 2026-12-04): `<outer on:ping={f}><inner/></outer>` runs `f` for `inner`'s `ping` too if both emit one, though the
  checker checks `f` only against `outer`'s values (and refuses the binding if `outer` emits none). std's quests and steps have
  different names now, so nothing in the repo meets it. Options: a binding on a component hears only what that component
  emits (what the checker already assumes), or the checker asks `f` to fit every event that can arrive.
- **Markup given to a function that runs in the game** (`fn grant(x: Item) { party.give(x); }`,
  `grant(<emerald/>)`, found 2026-12-03): the statement is left out with a "not supported yet"
  warning (`party.give(<emerald/>)` directly works, as does `grant(gem)` for an item in the world).
  Needs the argument expanded at the call like `give`'s (`Expander::script_items`).
- **Self-placement** (decided, user 2026-12-02): only *unconditional* self-placement in markup (not
  under an `{% if %}`, `{% pick %}`, or a `{% for %}` that may run zero times) is a "places itself"
  error; recursion under a condition or through element values (`<road post={<road/>}/>`) is
  allowed and bounded by expansion's depth and instance caps (with a clear error when hit).
- Compile-time inspection of a child's **placement attributes** (`at`, `side`...) so a library
  can check its children itself: the `share` rule for std's `<reward>` is still the checker's
  (CHECKER.md, "`share`"). Markup only answers `x is T` (docs/proposals/blueprints-and-refs.md).
- The placement graph (2026-12-01) follows element values in markup and param multiplicity, but
  not an element value passed into a compile-time function (`post={wrap(<lamppost id="x"/>)}`:
  counted as placed once). What a `build` places counts once wherever the call is; the late phase
  finds an `#id` or `<spawn/>` placed twice.
- `place` in an attachment (`fn build(box: Box, shell: Shell)`) is an error: its blocks belong to the
  shell, and no node of the layout is its own to hang late elements under.

## Structures
- From structures v5: the climb side of a spiral is open to the room below (a drop of up to a
  story); radius-4 towers with two rooms a floor still climb by ladders; dormers are one size
  and only on gable/steep slopes (not hips); gnarled trees may read low and bush-like (user to judge in
  game).
- Jetties all round (2026-12-01): a chimney on a jettied gable stands outside the wall below and
  the jettied wall takes its place above (renders look fine; user to judge in game). A wing
  never jetties.
- From structures v3's report: `layout="overlay"` only works on builds with `<group layout="room">` markup
  (elsewhere packed in rows, warned); side paths on flat test ground are painted as 3-wide gravel
  (test renders only; the real map's terrain paints them properly).

## Layout
- **The road may brush a deep side path at the head of an area** (found by the gallery, 2026-12-04, in a map with a `<turn>`; seed 7
  before `road.winding` was halved there): "the route runs into itself: `<roofs>` and the road overlap by 3 x 1 blocks". The first side path
  stands abreast of the arch at `road_entry`, and the connecting road, 5 wide, still bends as it comes in. Either layout keeps the road's
  bed clear of what is at the very start of an area, or `layout/crossing.rs` lets a thing touch the stretch right before it.
- **Two landforms of one straight area "run into each other"** (same place; the gallery with seed 10): `<hill>` and `<mountain>` on
  the same side in `heights` are "2 block(s) apart; two stretches of road need 10 blocks of land between them", because their middles lie
  more than 120 blocks apart along the road (`FAR_ALONG`). Things along one leg of one area can't have come back toward each other.
- **Something `at` a sibling's mark fails in a map that has a `<turn>`** (found by the gallery,
  2026-12-03): "the route runs into itself: `<post>` and `<cow>` overlap by 1 x 1 blocks", in any area
  of such a map, also one before the turn. `layout/crossing.rs` (`check`) compares every two things
  along the road and doesn't know that one may stand inside the build whose mark it is at (the
  ordinary overlap check does, `at_owner`). A component whose own markup stands at its own mark
  works (the gallery's `lookout`). Example, an error with the `<turn>` and fine without:
  `component post() -> Prop { fn build(box: Box) { for x in 0..3 { box.set(x, 0, 0, "stone"); box.set(x, 0, 1, "stone"); }
  box.mark("post", 1, 1, 1); } } component m() { <map title="M"><area length={20}><lantern/></area>
  <area><turn dir="left" angle={30}/><post side="left"/><cow at="post"/></area></map> }`
- **Map layouts beyond `route`/`hub`** (user, 2026-11-30: attractive, low priority): `grid`,
  `scatter`, or dividing the map by `weight` on `<map>` need a road rule joining their areas (grid: neighbours; scatter:
  nearest). They break the 1-in-1-out assumption, as the hub does, so they come after it.
- **Block choices still in Rust** (user, 2026-11-30: a style should control them): the road's mixes and
  slabs are style data now (`road.mix`, std/roads.rml). Left: the terrain's stone, soil and plant mixes
  (`terrain/paint.rs`), a sea stack's bridge.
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
  side streets branching off the main road at the point nearest their heading; village hubs by
  exits on their edge.
- **Builds that adapt to their markup** (user proposal, 2026-11-29; *superseded by the measure and layout hooks in `docs/proposals/late-placement.md` §3, 2026-12-02*): lay out a component's markup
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

## Terrain (left from v6)
- **Tunnel mouths after the second revision** (user play-test, 2026-12-09; "still far from great", but other priorities
  first; docs/reports/done/2026-12-09-tunnel-mouths-3.md): the entry's depth is right but a triangular, roof-like
  ridge remains over it; the mountain over the Underdelve is smaller and more terraced than the far ones (the
  mountains north of Emberwick have large stone areas and snow on top; maybe natural variation); the exit still has a
  huge stone wall over it; the road at the exit sits on a rectangular platform standing on a U-shaped grass platform.
- Done (2026-11-30): terrain v6, the near/far model (docs/TERRAIN.md, v6); 2026-12-01: v8
  (small props and portals levelled under their foot only, docs/TERRAIN.md v8). Left:
  - Ground-floor windows facing a deep cut are dropped after settling (the plan was made before
    the ground was known); an attachment at such a window other than one just outside it
    (shutters beside it) would stay. Planning windows with the ground known needs layout and
    terrain interleaved.

## Reactive sinks (user 2026-11-30; LANGUAGE.md decision log "reactivity")
- Done (2026-11-30): the sinks (`check::places`, the docs table tested against it), re-applied
  entity names, data, settings (`ai`, `invulnerable`, `health`, `scale`,
  `knockback_resistance`, `speed`, `effects`; each field on its own, last writer wins),
  equipment, containers (element by element, `loot insert`), building signs, runtime whole
  numbers in names, signs, equipment and container items (macros), `slot=` inside `{% if %}`/
  `{% pick %}` (`script::sinks`; docs/SCRIPT.md "Where reactive `{% if %}` works"), drops,
  pickup items and spawner slots decided when they happen. Left, fixed (an error) until a
  completeness pass:
  - **Numbers elsewhere**: in entity settings (`max_health={hp}`: an attribute value can't be a
    text placeholder in our looks; a macro per setting would do it), drops and pickups (decided
    places would need the numbers at the moment), reals and text read from state anywhere.
  - **Other places that could be rewritten**: a villager's trades (`data merge entity`
    `Offers`), `tick`, `bossbar`, `profession`, a block's own settings (`locked`, `loot`), a
    drop's `chance`, a spawner's `respawn`/`leash`/`radius`, items given by a script (could be
    decided at the `give`, as drops are at the death), an item component's own markup (fixed
    wherever it goes, even in a chest).
  - **An item with runtime text passed to a component** (`<guard weapon={<stick name="S {n}"/>}/>`
    or `slot="weapon"`, found 2026-12-03): the checker calls it a stack made once, though the
    component may wear it (where it would be re-applied). An error, not a miscompile; the item
    should be judged after expansion, where it lands (`check::places` has no context for
    "handed to a component", so it takes the world's).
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
  - The fields of one of a spawner's many mobs (`.alive`, `.health` of a template), and
    `party.size()` (players joining and leaving: the `join` event and a leave poll would do),
    are errors in reactive values until needed.
  - `chance(...)` in a `for` member's `when` (lowered from source, not expansion) is still a
    draw each time: an error; it could take a draw per element like markup.
  - A pure function has no initial value (its case counts as false in the initial world; the
    load function corrects it at once). Running it at compile time with the initial state would
    draw the right case from the start.
  - Needs a client: a real player entering the probe's yard (the smoke server has no player).
  - Done (2026-12-01; docs/SCRIPT.md "Fields"): one field table for sinks, sources and initial
    values; one "can't observe" wording. Open (design): reading a re-applied field (`x.name`, `chest.locked`) would need
    a source kind first; a component whose root is an entity (`<guard ref="g"/>`, `g.health`)
    has no initial value for its fields (`Initial` keys fields by vanilla element).


## Reactive blocks
- Done (2026-11-29): per-chunk diff templates (docs/SCRIPT.md "Reactive blocks"). Left:
  - Done (2026-12-01): nested `{% if %}`s and builds inside an `{% if %}` (docs/SCRIPT.md,
    "Reactive blocks", "Nested"; at most 64 variants per unit).
  - **No int variants** (user, 2026-12-01: declared ranges are a can of worms; no inference from
    assignments): a few states are an enum; a varying number is updated with `box.set` from a
    handler. Done (2026-12-01; docs/SCRIPT.md "Reactive blocks", "What a build may read"): a
    build using a runtime value it can't vary on (a number, a bool derived from one) is an
    error, as are `chance`/`a~b` with runtime arguments in a build; enum reads make one variant
    per value; the draw check. Tightened (user, 2026-12-01; docs/SCRIPT.md "What a build may
    read", "`when` blocks"): the error is suppressed only for a read a `when <value> changes`
    block writing the box watches (`Checked::box_kept_reads`), no longer for any handler
    writing the box.
  - **`when ... changes` in a `for` member** compiles (one block per element) but has no
    initial value (expansion doesn't evaluate `for`-member values), so it starts from the value
    at the first load, and it doesn't keep a build's reads. Revisit if a list of builds needs it.
  - **Attachments in a reactive state**: an attachment's build is rerun by layout against its
    building's shell in the initial state only (`build::attachment_builder`), so a true/false or
    enum read there keeps its initial value without a warning. Needs a decision whether
    attachments get variants (layout runs them per shell) or such a read is an error; no
    example has one yet.
  - play-test with a client: a chunk visible before its markers load (old blocks for up to a
    second?), and how the 705-block hall drain looks (one tick, all loaded chunks at once).

## Terrain
- **Gallery play-test** (user, 2026-12-03), causes not looked into yet:
  - `<mountain>` doesn't look like a mountain (perhaps only its low height).
  - A sea stack's stairs run on far past the stack; the user's guess is that its height, the slope and its place
    are overconstrained.
- **The Lamplighter fails its checks at 3 of 21 seeds** (`terrain::tests::lamplighter_seed_sweep`, seeds 0-19 and
  42; 12 before the seed-sweep fixes of 2026-12-10: the grate, the causeway and the sea stack hold at every seed now).
  What is left is the checks asking more than the design gives, for the user to decide:
  - seed 5: the road inside spans 1.5 blocks, the check wants 2. The cave's humps are `floor(g / 16)` blocks over a
    natural stretch of g blocks (the steepest a bow can be at a block in 4), and at this seed the stretches beside the
    shrine are 19 and 9 blocks with the entry and the exit at one level. A hump shaped to use the slope fully (ramps of a
    block in 4 and a top) would give 2 blocks from 16 blocks of cave.
  - seed 8: beside the exit mouth (4 rows in, 9 to 12 blocks out) the mountain stands 3 above the road, the check wants
    4. There it is the far mountains' foothills (3 to 9 blocks over the land) on land 1 to 2 below the road, less the
    far detail (P.8).
  - seed 42: 2 blocks of fill beside Emberwick's access road (its downhill bank, 2.6 blocks wide per block of height,
    eases out past the 5 shoulder columns that are marked as road), 15 blocks from the nearest village site but inside
    the rectangle round the sites that `village_keeps_its_ground` measures.
- **Full steps on the road** (found 2026-12-03 while testing widths; at width 3 too, so fixing it changes
  every map): a road never needs a jump along its middle, but off it some neighbouring columns stand
  a whole block apart: on the inside of a bend, where the rows of one step and the next meet, and where a half
  step meets a river's deck, which has no half steps (the bridge's first row is a block up).
  `shape::lay_road` gives each column its nearest route point's level; it could ease the few columns
  that differ by a block. Test: `terrain/tests/widths.rs`, `walks_without_a_jump` (at most 3 % of them).
- **A swimmer can't climb out of a lake** (found 2026-12-04 with the careful walker of `terrain/tests/player.rs`): `shape::basin`
  eases the shore to a block above the water, two blocks above a swimmer's feet, all round; the shore of shallows the
  same. Water that a deck crosses and marshes are put right (`shape::free_the_stuck`); running it on every lake
  would do it for the rest, and changes every map with one, so it waits for a change that does that anyway.
- **An unlucky seed makes the Underdelve too long** (lamplighter, seed 101: 123 blocks needed, `length` drew 121 of `{120~150}`): its lower end
  is too low for the largest chambers it can draw.
- **Road styles**: docs/proposals/road-styles.md has the order. Left: road trees.
- **Side paths lie on the ground as it is**: no grading and no half steps, unlike every other road. Branches as full areas
  (road trees) settle it.
- **Villages**: one square and one street, no loops, lanes along the axes only; and the plot's slope isn't looked at
  (docs/STRUCTURES.md, "Limits").
- **A causeway is a block wider than the road's paving** (`causeway_bed`), not as wide as its bed: a road
  with a border or things along it crosses on narrower stones than the strip it comes on, and nothing
  stands along it there. A deck across shallows has neither problem; an embankment could become the core road's
  own drawing the same way.
- **A tunnel's mouth doesn't know the bed's width**: the lamplighter's `tunnel_mouth` is a block wider than
  the paving on each side; behind it the tunnel is as wide as the bed.
- **Emeralds past Emberwick have nowhere to go** (lamplighter content, 2026-12-01): the road's
  chests, each relit shrine and Hesper's lens pay a few emeralds, but the only traders are in
  Emberwick, so spending them means walking back. A design question for the user: a trader
  further on (a peddler at the Mirefen's or the Underdelve's shrine; Hesper is a witch, which
  can't trade), or let the later emeralds go. The numbers are in
  `tests/expand_examples.rs` (`lamplighter_economy_adds_up`).

## Lamplighter example content
- **A trader beyond Emberwick** (user, 2026-12-01): every trader is in Emberwick, so emeralds
  found later can only be spent by walking back; add one further along (e.g. at the Underdelve's
  exit or in Gull's Tooth).
- **The Great Hall's shake** (2026-12-02): `underdelve.rml`'s `drain()` called
  `great_hall.shake(3s)`, which no API defines; it passed only while the group-rooted `<hall>`
  had no kind (members of a placeholder are placeholders). With `<group>` typed as the union of
  its children it is a member of a user component, which is always checked, so the line is
  commented out (it was left out of the compiled map anyway). Needs a decision: a camera-shake
  built-in (`Element.shake(d)`, e.g. a short `screen_shake`-like effect from particles and
  sound), or drop the line.
