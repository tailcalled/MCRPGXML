# Findings for the review of reference.md and conventions.md (2026-12-07)

Facts for `docs/proposals/reference-review.md` (the user's table), checked against master 5d993be. Probes were
small files run through `rmlc check` and `rmlc build`; each finding gives its evidence (`file:line` in this
tree). Recommendations say *doc fix*, *compiler fix* or *language question*; nothing here is decided.

## Part 1: the "check" items

### C1: reals with more than two decimals
- **Compiler:** a real literal with more than two decimals is an **error**, not floored: `check/expr.rs:1575-1583`
  ("`0.255` has more than two decimals", note "`real` is fixed-point with two decimals"). Probe: `x = 0.255;`,
  `-0.255`, `1.999` are all errors. `Fixed::parse` (`expand/value.rs:35-60`) refuses them too.
- **Arithmetic** results are floored (toward minus infinity, not truncated toward zero): `real * real` and
  `real / real` floor to hundredths (`expand/value.rs:705-708, 800-806`; docs/EXPANSION.md:147-173).
- **The game agrees:** scoreboard `/=` is `Math.floorDiv` and `%=` `Math.floorMod` (docs/research/minecraft-tech.md:1036-1038,
  verified on 26.3), and `data get ... <scale>` floors (`version/commands.rs:479-483`, the health read). Java's
  `/` truncates, but no command the compiler uses does that. A runtime `7 / 0` gives 7 (the score is left as it
  was); a constant `7 / 0` in runtime code is folded to 7 with no diagnostic (probe p2: `scoreboard players set ...
  7`).
- **Recommend:** doc fix. reference.md:40 "(two decimals are kept; more are floored)" is false: "more are an
  error". Worth adding one line: "results are rounded down (toward minus infinity), as the game does".

### C2: why `x.children` skips text and what is under a reactive `{% if %}`
- `Instance::placed_children` (`expand/mod.rs:367-371`) drops `Kind::Text`, `Kind::Switch` and `Kind::Case`;
  `Compiler::elements_of` (`script/mod.rs:877-893`) uses it; the loop is **unrolled when compiled**, one copy per
  element path (`script/flow/stmt.rs:603-614`).
- **Text:** the list is `[ref Element]` (prelude `Element.children`); a text child is no element, has no path and no
  members. Nothing to unroll over.
- **Reactive `{% if %}`:** the unrolled loop has a fixed list of paths; an element in a case may not exist at the
  moment the loop runs, and every member read on it would need an "is this case shown" guard. Leaving it out was the
  simple choice (commit cad5e86, "Blueprints and refs"). Nothing in BACKLOG or the proposals argues for it.
- **Recommend:** keep as is (doc says it), or a compiler fix: unroll every case's elements with a guard on the
  switch's `#shown` score (the spawners already guard on it, `script/spawners.rs:13-17`). Small, if wanted.

### C3: why an item's name, or an item a script gives, can't follow state
- Sinks (`check/places.rs:1-29`): a value reading state is allowed only where the place can change. An item stack is
  `Sink::Fixed(Fixed::Item)` (`check/places.rs:241`), with the reason in `fixed_words` (`:356-358`): "a stack in an
  inventory never changes". In a container or an entity's equipment the same item **can** follow state (re-applied,
  `Reapply::Container`/`Equipment`); a probe chest with `<paper name="Chest {lit}"/>` builds.
- **Why:** once a stack is in a player's inventory, it moves (other slots, chests, ender chests, other players, the
  ground) and no command finds every copy to rewrite it.
- **But "an item a script gives"** could be decided **when given**, as drops are decided at the death and pickups at
  the click (`Sink::Decided`, `check/places.rs:236-239`): `give` would build the stack then, with a macro for the
  numbers. Today it is an error (probe c3: `player.give(<paper name="Given {lit}"/>)`).
- Two inconsistencies found: `player.give(<token n={lit}/>)` where `token`'s `name="Token {n}"` passes `rmlc check`
  and fails only in `rmlc build` (the value reaches the place through a param); and a `<drop>` item with a runtime
  number in its name is "not yet" (`Drop {lit}`: only a choice between compile-time values works), though drops are
  decided at the death.
- **Recommend:** doc fix now (say "a stack, once made, never changes; in chests and equipment it follows"); compiler
  fix possible: a "decided when given" sink for `give`, and numbers in decided sinks via macros.

### C4: why `count` arguments must be known when compiled
- `const_int` (`script/flow/native.rs:797-802`) accepts only a constant: used by `give`'s count (`:328`), particles'
  `count` (`:393`), an effect's `level` (`:541`); `take` (`script/flow/expr.rs:2184-2187`, "taking a count computed
  at runtime"). `const_real` (`native.rs:777-795`): `sound`'s volume and pitch, particles' `spread`, `ring`, `disc`.
- "Known when compiled" means a **literal or constant expression**: even `let k = 2; player.give(paper, k);` is
  dropped with "a count computed at runtime isn't supported" (probe c3). Locals aren't folded.
- **Why:** `give`, `clear`, `particle`, `effect`, `playsound` take literal numbers. A runtime number needs a macro
  function (`$give @s ... $(n)`), which the compiler already uses for re-applied names, `box.set` and timers
  (`script/sinks.rs:11-12`, `script/boxes.rs:87-125`, `script/timers.rs:347`). Cost: about 3 commands per call
  (store the score into storage, call the macro, the macro line).
- **Recommend:** compiler fix (macros for counts, levels, volume, pitch); until then a doc fix: "a number written in
  the call, not a variable".

### C5: does the 65 536-command limit stop functions that wait?
- The limit is per **chain**: one run of the tick function, one scheduled function, one advancement reward, one
  command (docs/research/minecraft-tech.md:1544; the simulator uses the same cap, `script/sim.rs:342-343`).
- A function that waits is cut into pieces at its waits. A piece runs in the chain of whatever resumes it: the
  frame dispatcher `sys/frames`, called from the tick function (`script/frames.rs:298`; docs/SCRIPT.md:315). So a
  loop **with** a wait in each turn is safe however long it runs; the limit counts only the work between waits.
- Two catches: (1) **all frames resumed in one tick share one chain** with the rest of the tick function, so many
  busy waiting functions in the same tick add up; (2) some "waits" don't yield: `wait 0t` (`stmt.rs:700`) and a
  `wait until c` whose `c` already holds (`stmt.rs:743-746`), so `while x { wait until c; ... }` with `c` true runs
  in one chain.
- **Recommend:** doc fix: "A loop without a wait runs within one tick, where the game stops after 65 536 commands;
  the code between two waits counts, and everything resumed in the same tick shares that budget."

### C6: `islet`
- Not dropped. `std/landforms.rml:8-11`: a thin wrapper, `<hill rise={rise} size={size}>{children}</hill>` with
  defaults (`size` 5x5 | 6x5 | 5x6, `rise` 2). The water ring round it is the terrain's rule for any hill in a marsh
  (docs/TERRAIN.md:619), not the wrapper's.
- History: "possibly remove the `islet` component (a thin `<hill>` wrapper)" (docs/proposals/build-order-and-roads.md:124,
  2026-12-01); never acted on. Used in `examples/lamplighter/areas/mirefen.rml:89` and `examples/gallery/terrain.rml:35,93`.
- **Recommend:** language question (remove, and write `<hill rise={2}>`; three uses to change); the doc is right
  about today.

### C7: what `<building>` hardcodes against `layout="building"`
- The layout is chosen by **tag**, not by the word: `Kind::Native(n) if n == "building"` (`layout/mod.rs:777`);
  floors, roofs and wings by tag inside it (`layout/building.rs:340-390`). `layout="building"` and `layout="floor"`
  on anything else are errors (`check/markup.rs:92-98, 1730-1755`), and `<building>`, `<wing>`, `<floor>`, `<roof>`
  accept only their own word (`check/markup.rs:66-72`). So the two words name nothing one can choose: writing them is
  either redundant or an error.
- Hardcoded in the building generator (`layout/building.rs:1-35`): footprints from rooms (grow at most `MAX_GROW`
  times), room splits by `weight` with one-block inner walls and a door in every cut, wings against a shared wall,
  outside doors (`door="street"`, ground floor always), stairs per `Stairs`, windows, the shell's marks for
  attachments, the room layout of each room, ground contact (`settle`). Looks from `palette.*`, `wear`, `moss`,
  `walls`, `windows`, `story`.
- **Recommend:** doc fix (say that `<building>` *is* the generator; drop `building` and `floor` from the layout
  table, or mark them "what `<building>`/`<floor>` do, not choosable"); compiler: remove the two from `enum Layout`
  (prelude.rml:58) when L4 is decided.

### C8: an `<area>` inside an `<area>`
- `layout/mod.rs:790-806`: `let side = self.in_area && n == "area"`. Any `<area>` met while inside an area (also
  inside a landform, building or group in it, and inside a `<group layout="route">`, `:821`) is a **side path**
  (`route::side_path`, `layout/route.rs:985`), whether or not it has `side`. `side` only says which side of the
  parent's road the path leaves from (unsided ones alternate). An `<area layout="cluster">` is the exception: it is
  dispatched before (`layout/mod.rs:771-775`), so std's `<village>` in an area is a village, not a side path.
- A side path differs from an area in a map (probe c8, and docs/LAYOUT.md:394-417): a path 1-2 blocks wide (or
  `road.width`), winding away from the road; children alternate beside it and **the last one stands at its end**;
  `length` is its least length, not its exact road length; `<turn>` is ignored with a warning ("a side path doesn't
  turn"); it offers **no `at` spots** (`at="road_exit"` warns "`area` has no spot `road_exit`; placed as if it had no
  `at`", `layout/marks.rs:55-75`); no `weight` spreading; it lies on the ground as it is, no grading (docs/BACKLOG.md:375).
- The user's ruling already exists: **road trees** (docs/proposals/road-styles.md:74-96, user 2026-12-03): "An `<area>`
  inside an area is a branch... a full area: its own road with the same three layers, spacing, landforms, `edge`,
  biome and further branches." Not implemented; docs/BACKLOG.md:373 lists it as what is left of road styles.
- **Recommend:** compiler fix (road trees, as decided); meanwhile reference.md:246-247 should list the differences above.

### C9: what in "Placement and layout" is really `route`'s
In the engine the route behaviour is picked by **tag** for `<map>` and `<area>` (`layout/mod.rs:790`) and by the word
only for `<group layout="route">` (`:816-834`). Rule by rule in reference.md §8.1:

| Rule | Really belongs to |
|---|---|
| `side` = left/right/center/across, unsided containers alternate, loose props at spots or scattered, facing the road | the `route` layout (`route::area`, also a route group) |
| `at="road_entry"/"road_exit"`, the spots table row "`<area>` (route)" | `route` (`layout/spots.rs:40-46, 98-102`); a cluster offers them too |
| `<turn>` | `route` (map, area, route group; not a side path) |
| `length`, spare length, `weight` along a road | `<area>`'s param (prelude.rml:170) used only by `route`: an error on a route group ("`<group>` takes no `length`") and meaningless with `layout="cluster"` (`layout/unread.rs:35`) |
| an area in an area is a side path | `<area>` inside any route |
| `<spawn/>` | the map (one per map, `check/events.rs:615-640`) |
| `edge` | a property read by the terrain |
| `underground`, `walls` | `<area>`'s params (walls also read by `cluster`) |
| `<map>` lays areas "along a winding road, joined by connecting road" | the map's own route (connectors, jogs), `route.rs:4-7`; a map takes only `route` |

- **Recommend:** doc fix: split §8.1 into "the `route` layout" (side, spots, turns, side paths) and "`<area>`"
  (length, weight, underground, walls). Engine change if wanted: make `length`/`weight` the route layout's (so a
  route group takes them too, and `length` on a cluster area is an error by type), and dispatch `route` by the word
  everywhere.

### C10: `volume`/`pitch`
- Not note blocks: they are the named arguments of `sound(at, id, volume: 1.0, pitch: 1.0)` (prelude.rml:370-371),
  read by `const_real` (`script/flow/native.rs:256-257, 777-795`; "a volume, pitch or spread computed at runtime").
  RML has no note-block attributes (`note_block` appears only in a version test list, `version/moving.rs:232`).
- **Why compile time:** `playsound` takes literal floats. A macro makes them runtime (store the hundredths with
  `execute store result storage ... double 0.01`, then `$playsound ... $(v) $(p)`): about 3 commands per call.
- **Recommend:** compiler fix (with C4's macros) if wanted; doc fix either way (reference.md:624 doesn't say where
  volume and pitch come from).

### C11: `wait until` against `when`
- `wait until c` (`script/flow/stmt.rs:741-762`): checks `c`; if it holds, goes on without waiting; else the frame
  sleeps one tick (`Wake::Ticks(1)`) and re-checks every tick (`Wake::Retry`). It **polls**: about 25 commands per
  tick per waiting frame, plus one per saved variable (docs/SCRIPT.md:343-344). It may read anything: probe c3's
  `wait until player?.holds(paper) ?? false` compiles, though `holds` is unobservable in a `when`.
- `when c` doesn't poll: it is compiled as an update run by `c`'s **sources** when they change (state assignments,
  the inventory poll, the entity health poll, the region poll; docs/SCRIPT.md:1895-1909, `script/sources.rs`). That
  is why a `when` must read watchable values: it runs forever, for every instance, with no frame to poll on, and
  "turns true" needs the change noticed.
- **Would the reactive machinery help `wait until`?** Yes, for watchable conditions: a frame waiting at a
  `wait until` could be registered with `c`'s sources and woken by their update (a tag on waiting frames per resume
  point, and a check in the update). Savings: the ~25 commands per tick per waiting frame disappear while nothing
  changes (most of the time), and the wait ends in the same tick as the change instead of the next. Cost: the
  restriction to watchable values, or a fallback to polling for the rest (keeping `holds`, `near` usable).
- **Recommend:** compiler fix (reactive wake with polling fallback), no language change needed; doc fix now: say
  that `wait until` polls every tick and may read anything, unlike `when`.

### D13: the key idiom and `.open()`
- There is no `.open()`. `open` is a **field**: `native let Prop.open: bool;` (prelude.rml:461), readable and
  assignable from a script (`door.open = true;`; fields `check/fields.rs:292`). Probe d13 builds clean:

  ```
  <iron_door ref="door" on:use={try_open}/>
  fn try_open() {
      if door.open { return; }
      if player.take(cellar_key) { door.open = true; player.actionbar("The key turns."); }
      else { player.actionbar("Locked. It needs a key."); }
  }
  ```
- The door's own state remembers it, so the `opened` state is redundant, also when the key is consumed (`take`
  returns whether it took). The difference: `open={opened}` follows the state (re-applied when its chunk loads, last
  writer wins), `door.open = true` sets it once; for an iron door nobody can open by hand, the two behave the same.
- **Recommend:** doc fix: conventions' idiom with `door.open` and `player.take` (or `holds`, for a key that stays).

## Part 2: independent review

Things the user's table doesn't cover, or new facts for an item it does.

### False claims
1. **reference.md:40** reals "more are floored": an error (C1).
2. **reference.md:113** "a `bool?` as a condition (none is false)": an error (`check/expr.rs`, probe p2: "expected
   `bool`, found ... `bool?`"). L2 decided the compiler is right; the doc must follow, and the error's note should
   offer `== true` (it offers `b ?? default` and `!= none`).
3. **reference.md:337-338** and **conventions.md:210** "a build may read `bool` and enum values; an `int` read there is
   an error": what counts is the **state** the value depends on, not the type read. Probe p6: a build reading the
   `int` property `level={if up { 3 } else { 1 }}` (`up: bool`) builds; reading an `int` *state* fails ("a build is
   drawn in every state of the true/false and enum state it reads, but not of numbers or values computed from
   them"). conventions' own `tangle` reads the `real` `gloom` and passes for the same reason.
4. **reference.md:619** and **conventions.md:336-337** "`quest.hint` does nothing" because text can't be passed: its
   body is empty (`std/quests.rml:100`, `pub fn hint(line: text) { }`). It would do nothing anyway.
5. **reference.md:277** "An unknown [`at`] name is an error listing what is offered": only for a name that is neither
   a built-in spot nor a mark. A built-in spot the parent doesn't offer is a **warning**, placed as if it had no `at`
   (`layout/marks.rs:28-75`; probe c8).
6. **reference.md:14-15** "More than one [map] is an error": `rmlc check` accepts two map components; only `build`
   fails, and adds a wrong second error, "this file has no map" (probe ids/map.rml).
7. **reference.md:418** `on name { }` "handles ... custom events from its markup; the broadcasts": `on use { }` (any
   built-in element event) is accepted by check and build, compiled, and **never called** (probe p5: `m/on.use`
   exists, nothing calls it). Should be an error.
8. **reference.md:622-623** "no optional function results or handler params": handler params like `by: ref Entity?`
   work (reference's own §11.2 example). What fails is an optional *custom-event value* and `fn -> int?` returning
   `none` ("`none` as a number isn't supported", probe p5). Say exactly that.
9. **reference.md:262-263** layout table "`cluster` ... Default of (`<area layout="cluster">`, std's `<village>`)":
   it is nobody's default; it is chosen.
10. **conventions.md:51-52** and **reference.md:27-28**: right today, but they say *build* reports layout problems
    "too": `rmlc check` misses whole classes of errors that `build` finds (C3's param case, the int-state build of
    false claim 3, two maps). An author must run build; D2 will fix the advice.

### Contradictions
1. **reference §4 vs the api:** §4 (lines 105-106) says `ref T` is "an element in the world", while
   `Room.random_edge() -> ref Element` returns a *spot*, not an element, and `by: ref Entity?` may be a player or a
   mob from outside the map (S1 below).
2. **reference §8.1 vs Side enum:** `side` takes `left right center across`; the enum also has `front`, `back`
   (prelude.rml:56; for wings). An LLM reading the api will try `side="front"` on a barrel.
3. **reference §11.9 vs the code:** `stack` 1 to 99, but `count` is silently clamped to 1..64 (`items.rs:27,37`), so
   `<paper count={80} stack={99}/>` makes 64. `count={0}` makes 1, silently.
4. **reference §11.9 "`emerald` counts only plain emeralds"** vs trades: a vanilla trade cost accepts an item
   component's stack of that item ("any emerald pays, even an item component's", `version/chunk.rs:893-899`). So a
   custom "Gold Token" on an emerald pays an emerald trade. Also vanilla crafting and brewing treat them as the base.
5. **conventions §2 "A boss fight"**: its `hurt` handler is `concurrent` and speaks a line, so two hits in quick
   succession both run it; the phase is set before the line, so the line is said once per phase, but the comment
   ("every hit counts, also while the Warden speaks") is the only hint why it isn't `exclusive` like a talk handler.
6. **conventions §1 Names "Events: past tense"** vs std's own `progress` and `done`.
7. **reference §11.2 events table vs checker:** built-in events are untyped by element kind. Probe p8: `on:talk` on an
   `<area>` (compiles to an interaction on the area), `on:enter` on a `<lever>` (works on its one block),
   `on:pickup` on a `<zombie>` (nothing, silently); only `on:hurt` on a lever warns, at build. See L4.

### Gaps (an author needs it, neither doc says it)
1. **No `break`, `continue`, `*=`, `/=`** (probe p7: "unknown name `break`", "expected an expression, found `=`").
   An LLM will write them; one line saves a round trip.
2. **Text `+` concatenates** (`"a" + "b"` gives `tellraw @a "ab"`, probe p7); the types table and operators don't
   say so.
3. **`Party.checkpoint(at)`**, `party.near(...)`, `party.inside(...)`, `Player.room`: in the api, missing from the
   reference's script overview (§11). At least `checkpoint` matters to map design (respawn points).
4. **Compile-time recursion depth 32** (`expand/interp.rs:52-53`) next to the build limits in §8.9.
5. **Side paths** (C8): no turns, no spots, last child at the end, `length` is a minimum.
6. **`wait until` polls and may read anything** (C11); `wait 0t` and a holding `wait until` don't wait (C5).
7. **"Known when compiled" means written in the call** (C4): not a `let`, not a param.
8. **`count` of an item is 1..64** (contradiction 3).
9. **Two diagnostics passes:** which errors only `build` finds (false claim 10).
10. **The `Event` value type** (api value types) is not in reference §4's table.
11. **`<area layout="cluster">` inside an area is not a side path** (C8), the one way to put a village in an area.

## Part 3: background for the "decide" items

### S1/S2: what `ref T` denotes, how refs are numbers, what stops state from holding them
- **What a `ref T` value can be today** (`script/flow/expr.rs:45-69`, `script/flow/mod.rs:513-528`):
  - a **tree element**, known when compiled (`V::Elem(Path)`): refs, `#id`s, `here`, `T.all`, `x.children`, a
    handler's element. Runtime code is specialised per element path (one compiled "unit" per element a function is
    given), so no number is needed;
  - **one of an element's many entities** (`Local::Ent(Path, Holder)`): a spawner's or `spawn_near`'s mob, in its
    own handler; its number is the entity's `<ns>.eid` score, counted up in `#sys.eids` when the runtime makes it
    (docs/SCRIPT.md:1066-1072);
  - **any entity or none** (`AnyEnt`): an attacker `by`, possibly a player, possibly a vanilla mob from outside the
    map; given an eid on first sight (`sys/ent/attacker_id`, docs/SCRIPT.md:1083-1089). 0 is none;
  - **a room** as a number: `Player.room` / `by.room`, room ids 1.. in path order (docs/SCRIPT.md:1035-1060);
  - **a spot**, not an element: `Room.random_edge() -> ref Element` (`V::Spots`).
  Players are a separate type (`Player`), with their own number (`pid`, `script/frames.rs:6`) used by frames.
- **What stops state from holding them:** state is one score per instance and only `int`, `real`, `bool` and enums
  are scores (`Compiler::num_of`; anything else is "state of type `...` isn't supported at runtime yet",
  `script/mod.rs:1222-1230`). Holding a tree element at runtime needs (a) a number per element of the type (as room
  ids), and (b) **dispatch** at every use: each member read or method call on the value becomes a branch over every
  element that could be there, since all runtime code is compiled per element. Entities need (c) liveness: an eid
  whose entity died or is unloaded names nothing (`@e[...] if score @s eid = n` simply finds none). Mixed types
  (`ref Entity` covering a placed NPC, a spawner mob and an attacker) need one numbering for all: e.g. eids for every
  entity (placed ones given theirs at set-up) and path indices for other elements.

### S3/S4: runtime text and lists
- **Text today** is compile-time pieces; at runtime only shown (tellraw/title JSON with score components for
  numbers). Passing it to a function, `text` state, optional text are unsupported (reference §12).
- **What runtime text needs:** NBT strings or text components in storage. Per component instance (state): a fixed
  path in `<ns>:state` (one `data modify` to set, one to copy). Per call (locals, params of a waiting function):
  frames are marker entities, and a marker has a free `data` compound, so `data modify entity @s data.t ...` while
  the frame runs as its marker; non-waiting functions can use a storage stack, as the score stack already does
  (`<ns>:rt stack`, docs/SCRIPT.md "Liveness"). Showing: `{"storage":..,"nbt":..,"interpret":true}`, one command,
  same as now. Building from pieces with numbers: a macro (`$data modify ... set value "...$(n)..."`), about 3
  commands. Equality: copy and `execute store success ... data modify ... set from`, 2-3 commands. Rough cost:
  a few commands per text operation; the work is in the compiler (a new register kind, saved on frames).
- **Lists:** NBT lists in storage: append 1 command, length 1 (`data get`), constant index 1, runtime index a macro
  (~3), iteration by copy-and-pop (~4 per element plus the body). Numbers are easy; lists of elements need S2's
  numbering and dispatch. Today's only runtime lists (`T.all`, `x.children`) are unrolled when compiled.

### S5: custom items and their base
- An item component's stack is its root item's, tagged with the component's name in `custom_data` (`items.rs:1-20`;
  "when an item component wraps another, the outermost name wins"). RML's checks match by that tag:
  `party.has(lamp_oil)` is `*[custom_data~{rml:{item:"lamp_oil"}}]` (any base id), `party.has(honey_bottle)` is
  `honey_bottle[!custom_data~{rml:{}}]` (plain ones only) (`version/commands.rs:1174-1183`).
- So in RML they are unrelated: `honey_bottle` doesn't count lamp oil; a component wrapping `lamp_oil` doesn't count
  as `lamp_oil` either. There is no subtyping between `ItemType` values (they are values, not types).
- In the **game** a lamp oil is a honey bottle: it keeps the base's behaviour unless switched off
  (`consumable={false}`, `equippable={false}`; `items.rs:9-12`), crafting and brewing accept it, and a vanilla trade
  cost accepts it (Part 2, contradiction 4).

### L4: how `layout` and events are typed today
- **`layout`** is a fixed attribute (`check/env.rs:22`), not a param; its value is typed as the prelude's
  `enum Layout { route, cluster, building, floor, room, stack, contents, grid, scatter, overlay }`
  (prelude.rml:58; `check/markup.rs:1721-1729`). On top, hardcoded tables: which words each native element takes
  (`native_layouts`, `check/markup.rs:52-83`), landforms none (`:86-89`), `building`/`floor` only on their own
  elements (`:92-98`). The engine dispatches by tag (`<map>`, `<area>`, `<building>`, landforms) and by the word for
  `<group>` and other natives (`layout/mod.rs:771-835`; defaults `layout/spots.rs:81-90`). The params a layout reads
  are the element's: `size`, `spacing`, `jitter` on `<group>` whatever its layout; `length` on `<area>` only.
- **Events:** built-in names are a fixed list (`check/events.rs:22-27`), their values typed by `builtin_values`
  (`:34-45`); every element may carry any built-in event in the checker (probe p8). Custom events have no
  declaration: their value types come from the `emit`s that can arrive (`check/events.rs:79-143`), a handler must
  take a prefix that fits (`:271`), and an `on:x` nothing emits is an error ("no component emits an event", `:346`).
  The type `Event` exists only as "the name of an event". A typed design could declare events per kind in the
  prelude (`event Entity.hurt(by: ref Entity?, amount: real)`) and per component (`event opened(n: int)`).

### L6: renaming `cluster` to `village`
- Language-visible string `"cluster"`: prelude enum and comment (`check/prelude.rml:58,166`), `check/markup.rs:63`,
  `layout/mod.rs:772`, `layout/spots.rs:97`, `terrain/mod.rs:253`, `api.rs:724`, `layout/unread.rs:35,120`,
  `std/places.rml:18`, tests (`check/tests.rs`, `layout/structure_tests.rs`, `terrain/tests*`), comments in
  `tests/maps/big_village.rml:2`, `examples/lamplighter/areas/emberwick.rml:27`, `std/rooms.rml`.
- Internal names (module `layout/cluster.rs`, `CLUSTER`, "clusters" in `compile.rs`, `paving.rs`, `world/frame.rs`)
  may stay or follow. Docs: reference, LAYOUT, STRUCTURES, TERRAIN, ARCHITECTURE, CHECKER, LANGUAGE, COVERAGE,
  BACKLOG and four proposals (about 60 mentions in all; the proposals are history and can stay).
- No clash: `village` would be an enum value, std's `<village>` a component (`<area layout="village">` inside
  `component village`). Small: an hour's work, mostly docs.

### L22: spawns and their bounds today
- **`<spawner>`**: one mob per slot (each entity child); bounded by its slots: a dead slot is made again after
  `respawn`, never more than its slots alive (`script/spawners.rs:5-11`). At most 16 slots (`MAX_BATCH`, `:37`,
  a warning past it). Leashed (`leash`), stops while its reactive case is hidden (`:13-17`).
- **`spawn_near(at, <x/>)`**: makes the element's mobs at once, at most 16 per call (a warning past it,
  `script/spawners.rs:440-447`). **No bound across calls**: each call adds more; only mobs under a reactive
  `{% if %}` case are removed when it stops showing (`:529-540`).
- All map mobs are summoned with `PersistenceRequired` (`realize.rs:1458`, `make_entity`), so the game never
  despawns them either; peaceful difficulty removes hostile ones.
- So the only bounds are per-call (16) and per-spawner (slots). A loop like the Lamplighter's `summoning`
  (`gulls_tooth.rml:235-246`) grows without limit while the boss lives. Bounding features that would be cheap: a
  `max` on `spawn_near` counting the mobs of that element still alive (a selector count, 1 command), or making a
  `<spawner>` startable from a script (`sp.start()`) so summons reuse its slots, or killing a boss's summons when it
  dies (tag them with the summoner).
