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

## Built-ins

Supported: `party.say(text)` (chat to everyone), `player.actionbar(text)`, `party.title(title,
subtitle:)`, `sound(at, id, volume:, pitch:)` and `particles(at, id, count:, spread:)` at an
element's position (constant volume, pitch, count, spread; particles that need options are a
warning), `party.checkpoint(at)`, `command("...")` (a constant raw command), `quest.start()`,
`quest.complete()`, `chance(p)`, reading `#quest.done/.started/.active` and `#quest.step.done/
.active`.

`party.checkpoint(at)` sets every online player's spawn point to the road spot nearest the
element (elements are often solid; the road always has room to stand) and records it in
`#checkpoint`; players who join later are placed there. A checkpoint is reused when two
elements share the spot.

Not supported yet (a warning; the statement is left out): `choose`, `parallel`, `cutscene`,
`party.has/count/take`, `player.has/holds/take/count`, `party.near`, `party.fade_out/in`,
`party.effect`, entity and room methods (`walk_to`, `show_name`, `lock_doors`...), entity
fields (`.health`), `spawn_near`, `quest.advance/hint`, runtime `|` choices, lists, text
state. A left-out statement is a comment in the generated function too. Note that leaving out
an `if` whose condition is unsupported leaves out its branches as well, including guard
clauses like `if !player.holds(x) { return; }`.

## Quests

Each quest has `#<quest>.started` (from `active`, or `quest.start()`) and `#<quest>.done`;
each step `#<step>.done`. A step's `done={...}` is a value expansion computed (usually a
residual reading state). The compiler knows every assignment to state, so instead of polling,
each assignment to a score some `done` reads calls that quest's `.check`, which completes each
step whose condition holds (once) and then the quest when all its steps are done. Completing
a step re-checks the quests that read it. On load every check runs once. The quest log is
chat for now: `[<quest title>] Done: <step text>`, `Quest complete: <title>`, `New quest: <title>`.
A `done` reading something the runtime can't watch yet (`party.has(...)`) is a warning: that
step never completes by itself.

## Testing

- `src/script/ir/tests.rs`: expression exactness against the evaluator (see Numbers).
- `src/script/tests.rs`: small maps through the whole pipeline, run in the interpreter
  (`src/script/sim.rs`): state, `if` chains and `return`, loops, `wait` resuming as the player,
  calls waiting for waiting functions, `fork`, `emit`/`bubble`, dialogue, text with reals and
  bools, quests, checkpoints, `start`, warnings, determinism, and the tiny map's `light()`.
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
      --expect 'if score #script_probe/map/probe_room.pulls script_probe.state matches 102' \
      --expect 'if score #script_probe.heard script_probe.state matches 2' \
      --expect 'if score #script_probe.total script_probe.state matches 10' \
      --expect 'if score #script_probe.x script_probe.state matches 297' \
      --expect 'if score #script_probe.branch script_probe.state matches 2' \
      --expect 'if score #script_probe/map/probe/step.done script_probe.state matches 1' \
      --expect 'if score #script_probe.waited script_probe.state matches 11'
  scripts/smoke-test.sh --map examples/lamplighter/map.rml   # every generated function loads
  ```

  `tests/maps/script_probe.rml` exercises emits through a binding and `bubble`, a dialogue
  line, loops, real arithmetic, an `if` chain, text and a call that waits; the interpreter test
  `script_probe_runs_like_the_smoke_test_expects` checks the same numbers. The smoke test
  can't click as a player: that a real click fires the advancement is still **unverified in a
  client**.

## Open questions

1. **Concurrency.** A waiting function runs once at a time and ignores new starts (so two
   players can't both start an NPC's conversation). Is that the semantics we want, or should
   a second start queue, or restart?
2. **`emit` doesn't wait** for its handlers, and `on:x` bindings don't stop bubbling. The
   design doesn't say either way; these were the narrowest readings.
3. **Items in conditions** (`player.holds(oswins_lantern)`, `party.has(...)`): needs items to
   carry an identity (a `custom_data` tag written by realize) and the 26.3 form of
   `execute if items` (it changed to "slot sources" in 26.3; not yet researched). Until then the
   wayshrine's guard `if !player.holds(...)` is left out, which changes the puzzle.
4. **Dialogue pacing**: 32-block radius, one second plus a tick per character. Easy to tune;
   should a line wait for the *player* (click to continue) instead?
5. **`start` timing**: on the first tick with a player online, as the server. A cutscene in
   `on start` will want it per joining player, or after a short delay.
