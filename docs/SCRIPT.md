# The runtime script compiler

`src/script/` turns component state, event handlers and the functions they call into
mcfunction in the map's datapack (LANGUAGE.md §9–§11). It runs in `rmlc build` after layout
(it needs positions for sounds, dialogue and click boxes) and before realize (which places
the click boxes it asks for). Like every stage it is pure: the same sources and seed give
byte-identical functions.

This file is the runtime model: how things are named, how events reach handlers, how a
function that waits is split up, and what is supported. Version-specific command syntax is in
`src/version/commands.rs`.

## Naming

Everything is named after tree paths (the paths `rmlc explain` prints), so a generated name
leads back to its source element, and the same sources always give the same names.

| What | Name | Example (`examples/tiny`) |
|---|---|---|
| Objectives | `<ns>.state` (state and progress), `<ns>.var` (function variables) | `tiny_hollow.state` |
| A component's state | holder `#<instance path>.<state>` in `<ns>.state` | `#tiny_hollow.lamp_lit` |
| Quest / step progress | `#<quest path>.started`, `.done`; `#<step path>.done` | `#tiny_hollow/map/first_light/step.done` |
| A function of an instance | `<ns>:<instance path>/<fn>` | `tiny_hollow:tiny_hollow/light` |
| An `on event` member | `<ns>:<instance path>/on.<event>` | `last_lamplighter:last_lamplighter/on.lit` |
| Pieces of a function | `<fn>.k<n>` (continuation), `.if<n>`, `.loop<n>`, `.body<n>`, `.next<n>`, `.wait<n>`, `.until<n>`, `.end` | `.../wayshrine/try_light.wait1` |
| Click dispatch | `<ns>:<element path>.click`, advancement `<ns>:<element path>` | `.../lamp_post.click` |
| Quest functions | `<quest path>.check`, `.start`, `.complete`; `<step path>.complete` | |
| Function variables | `#<function path>.<name>` in `<ns>.var` (`let`s, params, `ret`, `site`, `running`) | |
| Temporaries | `#t<n>` in `<ns>.var` (`#<function path>.t<n>` inside an expression that calls a function) | |
| Tags | `<ns>.use.<element path with dots>` (click boxes), `<ns>.p.<function path with dots>` (who a waiting function runs for) | |

Path segments are made valid resource paths: lowercase, `#n` (n-th sibling) and `=` (a
`{% for %}` level) become `-`, anything else outside `[a-z0-9_-]` becomes `_`. `.` is never
in a segment, so the suffixes above can't collide with a path. Score holders and objectives
have no length limit in 26.3 (read from the jar), so long paths are fine.

Every function of every component instance is compiled, even if nothing calls it, so
`/function <ns>:<instance>/<fn>` always exists (handy for testing by hand). A function taking an
element (`fn try_light(lamp: Prop)`) is compiled once per element it is called with.

## State

`int`, `real`, `bool` and enum state is one score per component instance: an `int` as is, a
`real` in hundredths, a `bool` as 0/1, an enum as its variant index. All of it is shared by the
party (LANGUAGE.md §11). The load function sets each state's initial value **only if it has
none yet**, so `/reload` doesn't reset the game; an initial value reading other state is
computed then. `text` and list state are not supported yet (a warning; assignments to them
are left out).

## Events

- **`use` and `talk`** (right-clicks). Realize places an `interaction` entity over the
  element, 0.05 bigger than its box so the click lands on it rather than on the block or mob
  (research minecraft-tech.md §15.5), tagged `<ns>.use.<element>`. A hidden advancement
  (`player_interacted_with_entity`, entity with that tag) runs `<element>.click` **as the
  clicking player**; it revokes the advancement so it fires again, then starts every `use`/
  `talk` handler bound to the element. The click box doesn't move: elements that walk around,
  and elements only a reactive `{% if %}` places, get no click box yet (a warning).
- **`start`**: every `on start` of every component instance, once per world, on the first
  tick with a player online (`#started` in `<ns>.state`). It runs as the server, so `player`
  is nobody there.
- **Custom events** are resolved at compile time, since expansion knows the whole tree. `emit
  x(v)` from a component instance arrives at the element where the instance was placed, and
  bubbles up through the markup of the component that placed it (skipping the insides of
  components hosting it in a slot), running each `on:x={f}` on the way; that component's `on x`
  members then catch it, and if it says `bubble x;` the event goes on from that component's
  own placement. Bindings don't stop the bubbling. Each receiver becomes a direct start of its
  function, with the emitted values computed once beforehand. A handler taking an element
  gets the element the event came from (the emitting component's placement).
- **Quest `done`**: `on:done={f}` on a step or quest runs when it completes.
- `enter`, `leave`, `tick`, `spawn`, `hurt`, `death` are **not supported yet**: a warning at
  the binding, and the handler never runs.

Events *start* their handlers: the event (or `emit`, or `fork`) doesn't wait for them.

## Statements and continuations

A function compiles to a tree of small functions in continuation-passing style. Every
generated function ends in an explicit `return`, so `return run function X` always returns X's
result and ends the caller right there; control flow is built on that (verified on the 26.3
server by the smoke test below).

- `if c { A } else if d { B } else { C }; REST`: `REST` becomes a function `J` (when not
  empty); each branch is a function ending in `return run function J`, started by
  `execute if <c> run return run function <branch>`; the `else` follows inline. Later
  conditions are only computed when the earlier ones failed, as in the source.
- `while c { BODY }; REST`: a loop function tests `c` and either runs `BODY` (which jumps
  back to the loop) or `REST`. `for i in a..b` (and `..=`) is a `while` over a counter; the
  bounds are computed once. A loop without a `wait` runs within one tick (the game stops a
  runaway function after 65 536 commands).
- `return e;` stores `e` in `#<fn>.ret` and finishes the function.
- `wait 2s; REST`: `schedule function <fn>.wait<n> 40t append`, and this piece returns.
  `.wait<n>` runs `REST` **as the player who started the function** (tagged `<ns>.p.<fn>` when
  it started) if they are still online, else as the server. `wait until c;` checks `c` at
  once and then every tick the same way. Durations must be known at compile time.
- **Calling a function that waits**: a function can wait if it has a `wait`, a `wait until`
  or a dialogue line, or calls one that can. Its caller then waits for it: the caller's `REST`
  becomes a continuation, registered as a numbered *site* of the callee; the caller sets
  `#<callee>.site` and jumps into the callee, whose epilogue `<callee>.end` resumes the site
  it was called from. So callers of waiting functions can wait too.
- `fork f();` and events start `f` without waiting for it.
- `emit x(v);`: see Events.
- `speaker: "line";` (dialogue) sends the line in chat to every player within 32 blocks of the
  speaker (`[speaker name]: line`; the name is the element's `name`, else its ref or id; a quoted
  speaker name speaks from the component's position), then waits for it to be read: one second
  plus a tick per character, at most ten seconds.
- `let x = e;` gives `x` a score (`#<fn>.x`, `#<fn>.x-2` for a second `x`); a `let` of an
  element or of constant text is known at compile time instead.
- Assignments: `=`, `+=`, `-=` to state or `let`s.

**Concurrency.** A function's variables are one score each (no stack), so a function that can
wait runs once at a time: it has a `running` flag, and events, `fork` and `start` don't start it
again while it runs (a second player talking to a busy NPC is ignored). Direct calls aren't
guarded. Recursion (a call that leads back to its caller) isn't supported: a warning, and the
call is left out.

## Numbers

Runtime arithmetic computes exactly what the compile-time evaluator does (the contract in
docs/EXPANSION.md, "Numbers"): 32-bit wrapping `+ - *`, floor `/` and `%`, division by zero
leaving the left operand, `int` widened to `real` (×100), `real * real` by the split contract,
`real / real` by quotient and remainder. Every operation computes into a temporary holding
its left operand first. `real * int` and `real / int` multiply or divide the hundredths
directly. `%` on reals is undefined (as in the evaluator). `a~b` with constant bounds is
`random value`; `chance(p)` draws 0..99. `&&` and `||` evaluate both sides, so a function call
on their right side is rejected (it would change when the call runs).

`src/script/ir/tests.rs` runs the generated commands in a test interpreter with the server's
scoreboard semantics and compares them with the evaluator on edge values and thousands of
random ones, for every operator and int/real mix.

## Text

Strings with `{...}` become chat components. An `int` is a score component. A `bool`, an enum
or a `real` needs formatting the chat can't do, so the command is emitted once per case under
an `execute if score` condition: `true`/`false`, the variant names, and for a real its sign
case, then the whole part and two decimal digits as score components (`-1.05`, `0.40`, as the
compiler prints reals). At most 16 cases per text (more is a warning).

## Items

**Identity.** Every stack of an item component (`component oswins_lantern() -> Item {
<lantern .../> }`) carries its component name in `minecraft:custom_data`:
`{rml:{item:"oswins_lantern"}}`, wherever the compiler makes one: chest contents, entity
equipment (`<oswins_lantern slot="mainhand"/>` in an entity), quest rewards (`crate::items`
builds the stack once for all of them; when one item component wraps another, the outer name
wins). Players can't edit `custom_data` in adventure mode, and a renamed item keeps it, so the
tag is the item's identity. Vanilla items carry no tag: `emerald` in a check means an emerald
that is *not* an item component's stack (`<emerald name="Coin"/>` placed plainly is still a
vanilla emerald, but the stacks of `component coin() { <emerald .../> }` are coins, not
emeralds).

**Checks** (each is one command; the predicate syntax is in minecraft-tech.md §18):

| Source | Means | Command |
|---|---|---|
| `player.holds(x)` | in **either hand** (main or off hand) | `execute if items entity @s weapon.* <pred>` |
| `player.count(x)` | anywhere in the player's inventory: 36 slots, armour, off hand, the 2x2 crafting grid and the cursor | `execute store result ... run clear @s <pred> 0` |
| `player.has(x)` | `player.count(x) >= 1` | |
| `party.count(x)` | the total over every online player | `clear @a <pred> 0` |
| `party.has(x)` | any player has one | `party.count(x) >= 1` |

`<pred>` is `*[minecraft:custom_data~{rml:{item:"x"}}]` for an item component (`~` is a
partial match, so other data on the stack doesn't matter) and
`minecraft:emerald[!minecraft:custom_data~{rml:{}}]` for a vanilla item. `clear ... 0` only
counts; with no player (a function running as the server, or nobody online) it fails and the
stored count is 0, so `player.has(x)` is false there.

**Takes** are all or nothing and return whether they took: `player.take(x, n)` counts first and
runs `clear @s <pred> n` only if the player has `n`. `party.take(x, n)` counts the party's
total; if it is at least `n`, the player who caused the event gives first, then every player in
turn (`execute as @a`), each giving what they can of what is still owed. A helper function
(`<ns>:rml.take/<c|v>.<item>.<p>`, one per item and size) does one player's part; `clear` takes
a literal count, so it removes the amount in powers of two (`p`, `p/2`, ... 1). `n` defaults to 1
and must be known at compile time. Takes can be statements (`party.take(glowcap, 5);`) or
conditions (`if party.take(glowcap, 5) { ... }`); like a call, a take can't sit on the right of
`&&`/`||` or inside an `if` expression, since it changes something.

**Quest steps** reading inventories (`done={party.has(oswins_lantern)}`, `party.count(glowcap)
>= 5`) can't be watched through assignments, so they are **polled**: `<ns>:quests.poll` runs
every 20 ticks (started on load with `schedule ... replace`, so `/reload` doesn't start a second
timer) and runs the check of each such quest that is started and not done. Cost: one command per
polled quest per second while it isn't active; while it is, its check (a `clear ... 0` per item
condition and a few score tests). Nothing runs per tick. A quest can be up to a second late.

**Rewards.** When a quest completes, each item in its `<reward>` is given with `give`:
`share="each"` (the default) to every online player, `share="one"` to the player who completed
it (`@s` in the `.complete` function: the player whose action finished the last step). A quest
that completed by itself (a polled step, or `start` running as the server) has no such player;
then a `share="one"` item goes to one random online player (`@r`). A full inventory drops the
rest at the player's feet.

Not done yet: `give(...)` in scripts (it needs the stack of a markup value like
`<oswins_lantern/>` made at runtime: expansion doesn't expand script expressions), `party.any(...,
holding:)`, `party.near(...)` as a receiver, and pickups, drops and trades (not realized yet;
when they are, they use `crate::items` and so get the tag).

## Built-ins

Supported: `party.say(text)` (chat to everyone), `player.actionbar(text)`, `party.title(title,
subtitle:)`, `sound(at, id, volume:, pitch:)` and `particles(at, id, count:, spread:)` at an
element's position (constant volume, pitch, count, spread; particles that need options are a
warning), `party.checkpoint(at)`, `command("...")` (a constant raw command), `quest.start()`,
`quest.complete()`, `chance(p)`, reading `#quest.done/.started/.active` and `#quest.step.done/
.active`, and the item checks and takes (`player.holds/has/count/take`, `party.has/count/take`;
see Items).

`party.checkpoint(at)` sets every online player's spawn point to the road spot nearest the
element (elements are often solid; the road always has room to stand) and records it in
`#checkpoint`; players who join later are placed there. A checkpoint is reused when two
elements share the spot.

Not supported yet (a warning; the statement is left out): `choose`, `parallel`, `cutscene`,
`give`, `party.near`, `party.any`, `party.fade_out/in`, `party.effect`, entity and room methods
(`walk_to`, `show_name`, `lock_doors`...), entity fields (`.health`), `spawn_near`,
`quest.advance/hint`, runtime `|` choices, lists, text state. A left-out statement is a comment
in the generated function too. Note that leaving out an `if` whose condition is unsupported
leaves out its branches as well, including guard clauses like `if boss.health < 160 { ... }`.

## Quests

Each quest has `#<quest>.started` (from `active`, or `quest.start()`) and `#<quest>.done`;
each step `#<step>.done`. A step's `done={...}` is a value expansion computed (usually a
residual reading state). The compiler knows every assignment to state, so instead of polling,
each assignment to a score some `done` reads calls that quest's `.check`, which completes each
step whose condition holds (once) and then the quest when all its steps are done. Completing
a step re-checks the quests that read it. On load every check runs once. The quest log is
chat for now: `[<quest title>] Done: <step text>`, `Quest complete: <title>`, `New quest: <title>`.
A step whose `done` reads inventories (`party.has(...)`) is polled once a second instead, and a
completed quest gives its `<reward>` items (see Items). A `done` reading something the runtime
can't watch yet (an entity's `health`) is a warning: that step never completes by itself.

## Testing

- `src/script/ir/tests.rs`: expression exactness against the evaluator (see Numbers).
- `src/script/tests.rs`: small maps through the whole pipeline, run in the interpreter
  (`src/script/sim.rs`): state, `if` chains and `return`, loops, `wait` resuming as the player,
  calls waiting for waiting functions, `fork`, `emit`/`bubble`, dialogue, text with reals and
  bools, quests, checkpoints, `start`, item checks, takes, polled steps and rewards (with a modelled inventory), warnings, determinism, and the tiny map's `light()`.
  The interpreter asserts the "explicit `return`" invariant.
- `tests/golden/tiny_datapack.txt`: the tiny map's functions and advancement
  (`UPDATE_GOLDEN=1 cargo test --test build_examples` rewrites it).
- On the real server (`scripts/smoke-test.sh`; `--use` runs the first `use`/`talk` handler
  from the console, `--call` a function, `--expect` waits for a condition):

  ```sh
  scripts/smoke-test.sh --map examples/tiny/map.rml --use \
      --expect 'if score #tiny_hollow.lamp_lit tiny_hollow.state matches 1' \
      --expect 'if score #tiny_hollow/map/first_light/step.done tiny_hollow.state matches 1' \
      --expect 'if score #tiny_hollow/map/first_light.done tiny_hollow.state matches 1'
  scripts/smoke-test.sh --map tests/maps/script_probe.rml --use --call script_probe:script_probe/go \
      --call script_probe:script_probe/check_party \
      --run 'execute as @e[type=minecraft:villager,tag=script_probe,limit=1] run function script_probe:script_probe/check_hands' \
      --run 'execute store result score #gems script_probe.var if items block {chest} container.* *[minecraft:custom_data~{rml:{item:"probe_gem"}}]' \
      --run 'execute store result score #plain script_probe.var if items block {chest} container.* minecraft:emerald[!minecraft:custom_data~{rml:{}}]' \
      --run 'item replace block {chest} container.20 with minecraft:emerald[minecraft:custom_name="Probe Gem",minecraft:lore=["For the smoke test."],minecraft:custom_data={rml:{item:"probe_gem"}}] 1' \
      --run 'execute store result score #given script_probe.var if items block {chest} container.* *[minecraft:custom_data~{rml:{item:"probe_gem"}}]' \
      --expect 'if score #script_probe/map/probe_room.pulls script_probe.state matches 102' \
      --expect 'if score #script_probe.heard script_probe.state matches 2' \
      --expect 'if score #script_probe.total script_probe.state matches 10' \
      --expect 'if score #script_probe.x script_probe.state matches 297' \
      --expect 'if score #script_probe.branch script_probe.state matches 2' \
      --expect 'if score #script_probe/map/probe/step.done script_probe.state matches 1' \
      --expect 'if score #script_probe.waited script_probe.state matches 11' \
      --expect 'if score #script_probe.held script_probe.state matches 1' \
      --expect 'if score #script_probe.seen script_probe.state matches 0' \
      --expect 'if score #script_probe.took script_probe.state matches 0' \
      --expect 'if score #gems script_probe.var matches 2' \
      --expect 'if score #plain script_probe.var matches 3' \
      --expect 'if score #given script_probe.var matches 3' \
      --expect 'if data block {chest} Items[{components:{"minecraft:custom_data":{rml:{item:"probe_gem"}}}}]'
  scripts/smoke-test.sh --map examples/lamplighter/map.rml   # every generated function loads
  ```

  `tests/maps/script_probe.rml` exercises emits through a binding and `bubble`, a dialogue
  line, loops, real arithmetic, an `if` chain, text and a call that waits; the interpreter test
  `script_probe_runs_like_the_smoke_test_expects` checks the same numbers. The smoke test
  can't click as a player: that a real click fires the advancement is still **unverified in a
  client**.

  For items (`{chest}` is the probe chest's position from the build report), the probe checks
  without a player: the chest's tagged stacks are stored with `custom_data` as written and match
  the component predicate (2), the negated vanilla predicate matches only the plain emeralds
  (3), a stack made from the item argument `give` uses (`item replace ... with`, the same
  parser) matches too (3), `player.holds` run as Mira sees the gem in her `equipment` main hand,
  and with nobody online `party.count` stores 0 and `party.take` returns false. Every function
  with `clear`, `give` and `if items` loads (the lamplighter map has them all). **Unverified
  without a client**: `clear` on a real player's inventory (counting, taking, the order of a
  party take), `give`, and the off hand for `holds` (Mira holds in her main hand). The
  interpreter tests (`src/script/tests.rs`, "items") model inventories to check the take
  arithmetic, the polling and the reward sharing.

## Open questions

1. **Concurrency.** A waiting function runs once at a time and ignores new starts (so two
   players can't both start an NPC's conversation). Is that the semantics we want, or should
   a second start queue, or restart?
2. **`emit` doesn't wait** for its handlers, and `on:x` bindings don't stop bubbling. The
   design doesn't say either way; these were the narrowest readings.
3. **Items** (see Items): `holds` means either hand; `has`/`count` count the whole inventory
   including armour, crafting grid and cursor; takes are all or nothing and return a bool (the
   prelude's `take` now returns `bool`); a `share="one"` reward of a quest that completed by
   itself goes to a random player. All narrowest readings; the design doesn't say. Should a
   self-completing quest's `share="one"` reward go elsewhere (the nearest player to the quest
   giver, say), and should `give(...)` in scripts take an `ItemType` and a count instead of a
   markup value (which would make it cheap)?
4. **Dialogue pacing**: 32-block radius, one second plus a tick per character. Easy to tune;
   should a line wait for the *player* (click to continue) instead?
5. **`start` timing**: on the first tick with a player online, as the server. A cutscene in
   `on start` will want it per joining player, or after a short delay.
