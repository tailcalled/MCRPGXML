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
| Pieces of a function | `<fn>.k<n>` (continuation), `.if<n>`, `.loop<n>`, `.body<n>`, `.next<n>`, `.until<n>`, `.branch<n>` (of a `parallel`); for one that waits `.begin` (its body), `.end` | `.../wayshrine/try_light.k2` |
| Frame functions of a function that waits | `<fn>` (start a call here), `.new`, `.frame`, `.resume`, `.go`, `.pcs`, `.after`, `.sleep`, `.call`, `.par`, `.par<n>`, `.newbranch`, `.done`; `<fn>.dequeue` (`queued`); dispatch splits `.d<lo>-<hi>` | `tiny_hollow:.../go.resume` |
| The frame runtime | `<ns>:sys/frames` (the dispatcher), `<ns>:sys/frame/<name>` | `sys/frame/drain` |
| Click dispatch | `<ns>:<element path>.click`, advancement `<ns>:<element path>` | `.../lamp_post.click` |
| Quest functions | `<quest path>.check`, `.start`, `.complete`; `<step path>.complete` | |
| Function variables | `#<function path>.<name>` in `<ns>.var` (`let`s, params, `ret`); `#<function path>.<param>.arg` (an argument on its way to a new frame) | |
| Frame runtime variables | `#sys.<name>` in `<ns>.var` (`frames`, `now`, `status`, `pc`, `ticks`, `new`, `fids`, `pids`...) | `#sys.frames` |
| Frame fields | objectives `<ns>.fid`, `.pid` (also on players), `.caller`, `.pc`, `.wake`, `.unit`, `.join`, `.r1`, `.r2`... (saved variables) | `tiny_hollow.wake` |
| Temporaries | `#t<n>` in `<ns>.var` (`#<function path>.t<n>` inside an expression that calls a function) | |
| Tags | `<ns>.use.<element path with dots>` (click boxes); on frames `<ns>.frame`, `<ns>.new` (due at once), `<ns>.q` (in a `queued` line), `<ns>.u.<function path with dots>` (calls of a function with a policy) | |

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
- A function **can wait** if it has a `wait`, a `wait until`, a dialogue line or a `parallel`
  holding one, or calls (as a statement) one that can wait. Each call of it runs on a *frame*
  of its own (see Frames). A piece that stops *yields*: it sets `#sys.status` (why), `#sys.pc`
  (the numbered resume point where `REST` goes on) and returns.
- `wait 2s; REST`: yields for 40 ticks; `REST` then runs **as the player who started the
  call** if they are still online. `wait until c;` checks `c` at once; if it doesn't hold, the
  call yields to a check that runs every tick on its frame. Durations must be known at compile
  time.
- **Calling a function that waits**: the caller puts the arguments in `#<callee>.<param>.arg`
  and yields; the callee runs on a frame of its own whose caller is this one, and the caller
  resumes at `REST` when it ends. So callers of waiting functions can wait too. A function
  that waits may call itself (each call has its own frame); one that doesn't can't.
- `fork f();` and events start `f` without waiting for it.
- `parallel { a; b; }`: each statement is a branch on a frame of its own, with a copy of the
  function's variables (a branch can read them; changing one is a warning, the change would be
  lost; so is `return` in a branch); the function resumes when every branch has ended. When the
  function can't wait, the statements just run one after another.
- `emit x(v);`: see Events.
- `speaker: "line";` (dialogue) sends the line in chat to every player within 32 blocks of the
  speaker (`[speaker name]: line`; the name is the element's `name`, else its ref or id; a quoted
  speaker name speaks from the component's position), then waits for it to be read: one second
  plus a tick per character, at most ten seconds.
- `let x = e;` gives `x` a score (`#<fn>.x`, `#<fn>.x-2` for a second `x`); a `let` of an
  element or of constant text is known at compile time instead.
- Assignments: `=`, `+=`, `-=` to state or `let`s.

Recursion of functions that never wait (a call that leads back to its caller) isn't
supported: their variables are one score each. A warning, and the call is left out.

## Frames

Calls run truly concurrently, like coroutines (LANGUAGE.md §10): two players talking to the
same NPC run two conversations, each with its own locals and its own `player`. `src/script/
frames.rs` is the runtime; a function that never waits doesn't use it (no frame, no cost).

**A frame is a `marker` entity** at the map's spawn block (centred), in the overworld. The load
function runs `forceload add` on that chunk, so frames keep running with no player near (a
dedicated server loads no spawn chunks by itself: minecraft-tech.md §8). Markers are never
sent to clients and do nothing per tick. A frame's scores hold the call:

| Field | Holds |
|---|---|
| `<ns>.fid` | the frame's id (`#sys.fids` counts up); a removed frame has none |
| `<ns>.pid` | the id of the player who started the call (0: the server). Players get an id (`<ns>.pid` on the player, from `#sys.pids`) the first time they start one |
| `<ns>.caller` | the frame waiting for this one (a call statement, a `parallel`), 0 for none |
| `<ns>.pc` | the resume point |
| `<ns>.wake` | the game time it is due (`time query gametime`); unset while it waits for other frames or in a `queued` line |
| `<ns>.unit` | which compiled function it belongs to |
| `<ns>.join` | how many frames it waits for |
| `<ns>.r1`, `.r2`... | its variables: params first, then `let`s and loop counters |

**Running a piece.** While a piece runs, the call's variables are the function's own scores
(`#<fn>.<name>`, as in a function that never waits). `<fn>.resume` runs *as the frame*: it
copies the saved variables in, runs the piece at `pc` as the player whose id is `pid` (`execute
as @a if score @s <ns>.pid = ...`; if they left, as the frame itself, so `player` is nobody:
player-only commands do nothing, as for the server), then `<fn>.after` acts on `#sys.status`:
*sleep* (save the variables, set `pc` and `wake`), *retry* (a `wait until` that doesn't hold:
`wake` next tick, nothing to save), *call* (save, start the callee with this frame as its
caller), *parallel* (save, start one frame per branch with a copy of the variables), or
*finished* (remove the frame; its caller counts one frame less, and at none it is due).

**Starting a call** (`<fn>.new`, after the arguments are in `#<fn>.<param>.arg`) applies the
policy and summons the frame, due at once (`wake` 0, tag `<ns>.new`). Every `.resume` ends by
running the frames due at once (`sys/frame/drain`), so a new call starts in the same tick, once
the piece that started it has yielded. It doesn't start *inside* that piece: the new call would
reuse the function's scores while the running call still needs its own (a `fork` of itself, or
an event it handles too). A start from outside any call (a click, `on start`, `/function
<ns>:<instance>/<fn>` by hand) runs at once: the click and `on start` functions, and the public
`<fn>` function, drain when they end. A start from a function that never waits, run by hand
from the console, begins at the next tick's dispatcher run.

**The dispatcher** (`<ns>:sys/frames`, from the tick function while `#sys.frames` > 0) reads the
game time and resumes each frame whose `wake` has come, once per tick (one selector; a frame
re-checks `wake` before it runs, since an earlier one may have changed it, so it doesn't matter
whether `execute` tests the condition for every frame before running any).

**Policies**, per function of a component instance (whatever elements its calls were given;
frames tagged `<ns>.u.<function path>`):
- `exclusive fn`: a call while one runs is ignored; a caller waiting for it goes on at once.
- `queued fn`: while one runs, a new frame waits in line (tag `<ns>.q`, no `wake`); when a call
  ends, the oldest in line (lowest id) is due.
- `restarting fn`: a new call first cancels the running one: its frame and every frame it waits
  for (callees, `parallel` branches, recursively). A caller waiting for the cancelled call goes
  on as if it had ended. A call cancelled while its own piece runs (it restarted itself) stops
  when that piece yields.
- The checker warns when the function never waits: the prefix would change nothing.

**Cost.** With no frames, the tick function tests one score. With `n` frames: `time query`,
one `execute as @e[type=marker,tag=<ns>.frame,x=..,y=..,z=..,distance=..0.5]` (with a position
the game only looks at the entity sections around it, so other entities don't count: [JAR]
`EntitySelector` then calls `getEntities(type, box, ...)`), and one score test per frame. A frame
that isn't due costs that test and nothing else. A frame that resumes costs about 20 commands
plus two per saved variable, plus its piece (the dispatch over resume points is a tree, at most
8 tests per level). A `wait until` that doesn't hold yet costs about 25 commands per tick plus
one per variable (it isn't saved again). Measured on the probe map on the 26.3 server: the 22
checks below pass with a clean log; per-tick timing wasn't measured (`/tick query` would show
it on a busy map).

Determinism: frame ids, pids and resume points are numbered in a fixed order (units sorted by
key, resume points in source order); nothing depends on wall-clock time.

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

Not supported yet (a warning; the statement is left out): `choose`, `cutscene`,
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
  bools, quests, checkpoints, `start`, item checks, takes, polled steps and rewards (with a
  modelled inventory), warnings, determinism, and the tiny map's `light()`. Frames:
  overlapping calls keeping their own locals and params, each policy (a caller of an ignored
  `exclusive` call going on, a `restarting` call cancelling what it waits for, and one
  restarting itself), `wait until` on each frame, a player leaving mid-wait, `parallel`,
  recursion of a waiting function, and every frame removed at the end. The interpreter models
  markers (summon, tags, kill) and runs `<ns>:sys/frames` each tick.
  The interpreter asserts the "explicit `return`" invariant.
- `tests/golden/tiny_datapack.txt`: the tiny map's functions and advancement
  (`UPDATE_GOLDEN=1 cargo test --test build_examples` rewrites it). The tiny map never waits,
  so it has no frame runtime; the probe below covers that on the server.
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
      --call script_probe:script_probe/gated \
      --call script_probe:script_probe/side_by_side --call script_probe:script_probe/side_by_side \
      --call script_probe:script_probe/alone --call script_probe:script_probe/alone \
      --call script_probe:script_probe/in_line --call script_probe:script_probe/in_line \
      --call script_probe:script_probe/over --call script_probe:script_probe/over \
      --call script_probe:script_probe/together --call script_probe:script_probe/together \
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
      --expect 'if data block {chest} Items[{components:{"minecraft:custom_data":{rml:{item:"probe_gem"}}}}]' \
      --expect 'if score #script_probe.both script_probe.state matches 12' \
      --expect 'if score #script_probe.solo script_probe.state matches 11' \
      --expect 'if score #script_probe.line script_probe.state matches 1212' \
      --expect 'if score #script_probe.again script_probe.state matches 102' \
      --expect 'if score #script_probe.gate script_probe.state matches 1' \
      --expect 'if score #script_probe.par script_probe.state matches 222' \
      --expect 'if score #sys.frames script_probe.var matches 0' \
      --expect 'unless entity @e[type=minecraft:marker,tag=script_probe.frame]'
  scripts/smoke-test.sh --map examples/lamplighter/map.rml   # every generated function loads
  ```

  `tests/maps/script_probe.rml` exercises emits through a binding and `bubble`, a dialogue
  line, loops, real arithmetic, an `if` chain, text and a call that waits; then frames: two
  overlapping calls (each keeps its own local: 12), `exclusive` (11), `queued` (1212),
  `restarting` (102), a `wait until` re-checked on its frame, and a `parallel` of two calls of
  the same function with different arguments, each run twice; at the end no frame is left. The
  interpreter test `script_probe_runs_like_the_smoke_test_expects` checks the same numbers. On
  the 26.3 server this verifies [SERVER] `execute in ... positioned ... summon minecraft:marker
  run function`, `kill @s` and `scoreboard players reset @s` on a marker, the positioned marker
  selector, `time query gametime` as a wake clock, and scores on markers. The smoke test can't
  click as a player: that a real click fires the advancement, and that a frame resumes as the
  player who started it (`execute as @a if score @s <ns>.pid = ...`), are still **unverified in
  a client** (the console's calls run as the frame).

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

1. **Frames: narrowest readings taken** (see Frames). A caller waiting for a call that
   `restarting` cancels goes on as if the call had ended (rather than being cancelled too); a
   caller of an ignored `exclusive` call goes on at once. A started call (`fork`, `emit`) begins
   once the starting piece yields, in the same tick, not inside it. A player who left: the rest
   runs with `player` meaning nobody (as the frame, like the server before). A `parallel` branch
   gets a copy of the function's locals and can't change them; `return` in a branch is a
   warning. Should a cancelled call's caller be cancelled too?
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
