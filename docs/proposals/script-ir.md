# An intermediate representation for the runtime script compiler: design and verdict (2026-12-04)

Status: **accepted** (user, 2026-12-04) with the changes under "Decisions" below, which override the rest, and **implemented**
(2026-12-05: `src/script/flow/`, docs/SCRIPT.md "Statements and continuations"; the old path is deleted). The design is
by an agent that only read the code.

## Decisions (user, 2026-12-04)

- **Build it: a clean, complete implementation.** No legacy code stays in the repo: no second path, no switch between old and
  new, nothing kept to test against. For comparisons while building, use a binary built from the old commit.
- **Not in many small steps** (section 7 is superseded): one piece of work on one branch, which deletes the old path before it is
  merged. Run the full test suite when it tells something, not after every step. The estimates in section 7 are too high.
- **The safety net** (section 6.2): the reference interpreter over the syntax tree, the program generator with the shrinker, poison mode,
  and the server run that calibrates the simulator. The bugs of section 1.2 aren't fixed in the old compiler; each becomes a
  test of the new one.
- **Order of evaluation:** strictly left to right, each thing read when it is reached. `x += f()` is exactly `x = x + f()`. `&&`, `||`, `??` and
  `if` run only the side they need.
- **Code that can wait says what overlapping calls do** (user, 2026-12-03, restated 2026-12-08). Code that can wait or block
  (`wait`, `wait until`, `choose`, a call to such code; `when` blocks and handlers too) needs `concurrent`, `exclusive`,
  `queued` or `restarting`: that is what keeps two players from starting one conversation twice. **Code that comes back to
  itself without waiting** (recursion, or through a `when` or an `emit`) needs no word: it follows its policy if it has
  one, else `concurrent`. (Revised 2026-12-08: a requirement for that case had crept in from these notes, not from the
  user; it made the one-shot `when c && !done { done = true; }` need a word.) `concurrent`: each call has its own
  variables. `exclusive`: the inner call is ignored. `queued`: it runs afterwards. `restarting`: the function starts over. A
  function with a result that comes back to itself can only be `concurrent`.
- **A question inside a function that locks** (`choose` in an `exclusive` or `queued` fn; 2026-12-04). Calling one while it runs starts
  nothing new (or waits its turn), as before; **if the running call is waiting for an answer, the question is shown again**, to
  whoever called. The reason: the open question is what the lock is waiting for, so it must not get lost.
  - It also holds when the question is asked in a function that the locking one waits for. `concurrent` and `restarting` don't lock, so
    nothing changes for them.
  - Everyone who was shown the question may answer, and the first answer counts. After the `choose`, `player` is who answered.
  - The same player is shown it again after a second or so at the earliest.
  - **The answer is shown like a spoken line**, with the player's name, to everyone who hears the conversation.
  - Then a conversation with a question is one plain `exclusive fn` again: Mira's `talk` and `offer` become one, and so do the gallery's.
  - Questions for one particular player only: not until a map needs them.
- **Raw `command(...)`** stays until the completeness pass and is an opaque step until then.
- After the language batch (block states, `concurrent`) is merged.

## Rulings on the safety net's edge cases (main session, 2026-12-05)

The safety net's agent listed what the language left open (docs/SCRIPT.md, "The safety net"). Decided for what is uniform and simple to
compile; the reference interpreter follows these, and the new compiler is judged by them.

- **Starts run in place.** A `fork`, an event's handler, a `when`: the started call runs at once, up to its first wait, whether or not it
  ever waits; then the starter goes on. A call from the console between ticks likewise. (The old runtime deferred starts of waiting
  functions to the end of the piece; that difference goes.)
- **`restarting` stops the old call at once**, waiting or not: nothing more of it runs once the new call has started, including what it
  was waiting for.
- **`queued`**: the queued call runs as soon as the running one ends, before that one's caller goes on.
- **Several `when`s on one state** run in tree order, then source order. A `when` reads every state its condition names, both sides of
  an `if` included.
- **`player` after a `choose`** is whoever answered, in the call the `choose` is in; a caller keeps its own `player`.
- **The echoed answer** is shown like a spoken line, without a reading pause.
- **A newer question to the same player** replaces the open one outside a lock; inside a lock it doesn't (the lock re-shows its own).
- **Calls due in the same tick** run in no promised order; calls ready at once run oldest first.
- **Comparing an int with a real is exact** for all six comparisons (user, 2026-12-05). Today `==`/`!=` are exact but
  `<`, `>`, `<=`, `>=` widen the int (x100), which wraps for large ints.


Everything is under `/home/carl/GitHub/MCRPGXML`; paths below are relative to `src/script/` unless they start with another folder. Line numbers are master at `41c66a1`. **[read]** = seen in the code or in the gallery datapack already built in `out/play/`. **[inferred]** = my reasoning. I ran no builds, so the bugs listed are found by reading; each needs a failing test first.

## 0. Verdict

**Rebuild the part that compiles functions and values (about 6,900 of 18,054 lines). Leave the runtime machinery alone. Build the safety net first; it pays off even if the rewrite is dropped.**

- **The strongest reason is correctness.** Today every emitting function must remember that "this value sits in a score something else may overwrite". The recent bugs all came from forgetting it. I found more of the same kind still in master (1.2).
- **Speed is a weak reason.** The gallery has 1,274 functions and 6,553 commands. Pointless temporary traffic (copies out of temporaries, constants loaded into temporaries, stored booleans) is about 172 commands, **2.6 %** [counted in the built pack]. Ticks go to entity selectors and polls, which an IR doesn't touch.
- **"Several hundred lines of unsupported" is mostly not the missing IR's fault** (section 8).
- **The total code won't shrink** [inferred]. What shrinks is the cost and risk of the next feature.

Terms:
- **IR** (intermediate representation): the program as data between syntax tree and output.
- **Basic block**: steps that always run start to end, with a jump or branch only at the end.
- **Register**: a compiler-internal variable, given a real score name late.
- **Pass**: one rewrite over the IR.
- **Live**: a value is live at a point if something later may still read it.

## 1. Inventory

### 1.1 Mechanisms [read]

| Mechanism | Where (lines) | General or special | In an IR |
|---|---|---|---|
| Number expressions | `ir.rs` (925) | general, well tested arithmetic | operators become ops; the arithmetic recipes stay |
| Source → values | `lower.rs` (2096) | one front door, 14 kinds of result (`RVal`, :100-125) | builds ops directly instead of trees |
| A second front door for values from expansion ("residuals") | `lower.rs:1758-2043` | calls, item checks, `party.inside`, `if` written again | same builder, two thin readers |
| Statements and control flow | `stmt.rs:303-1269` | general | blocks and block ends |
| Built-ins as statements | `stmt.rs:1391-1931` | two large `match`es on name strings | a table plus one op |
| `choose`, `box` calls | `choose.rs`, `box_stmt.rs` (726) | special; writes its own poll loop | "offer options", "read answer", an ordinary wait |
| Waits: frames, policies | `frames.rs` (961) | general, good | **stays**; gets its inputs from the IR |
| Call graph | `calls.rs` (275) | a third walk over the syntax tree | read off the IR |
| Dependency sets | `sources.rs:219-379` | a fourth walk, re-declaring locals by hand | read off the IR |
| Case split of text | `text.rs` (438) | general | pieces hold registers; splitting stays |
| Watchers (checks run after an assignment) | `stmt.rs:632`, `entities.rs:1594` | general idea; calls pasted in while compiling | added by a late "link" pass |
| "Choose a case into a score" | written out 6 times: `reactive.rs:394-408, 540-554, 596-608`, `sinks.rs:396-426`, `locks.rs:160-173`, `stmt.rs:1172-1189` | same thing copied | one `Select` helper |
| "Set if unset, else compute" on load | `mod.rs:1120-1141`, `when.rs:260-271` | copied | one helper |
| Macro functions (text filled in at run time) | `boxes.rs`, `sinks.rs`, `timers.rs`, `held.rs` | 4 hand-written versions | one "command with holes" |
| Chunk check and retry | `retry.rs` (178) | general | stays |
| Entity polls, drops, boss bars, spawners | `entities.rs`, `spawners.rs` | hand-written runtime | mostly stays |
| Block swaps, timers, doors, bound items | `reactive.rs:751-919`, `timers.rs`, `doors.rs`, `held.rs` | hand-written runtime | stays |

Size of the string habit: ~614 places append a command string, ~84 spell `execute` by hand, 15 create an expression emitter, 84 write `return 1`.

### 1.2 What is wrong, bluntly

**Likely miscompiles still in master** (found by reading; write the test first).
**All eight are real and have a test** (2026-12-04): 1, 2, 3, 5 and 6 in `tests/scripts/`, 4, 7, 8 and 6 with an inventory in
`src/script/net/by_hand.rs`. The net found seven more, also in `tests/scripts/`:

- 9. **A stored `a && b` with a false `a`** (`false_and_anything`): `execute store success score t if a if b` stores nothing when `a` fails; the temporary
  keeps what it held before, which then is the result. The old simulator stored 0.
- 10. **A waiting `when` that holds from the start** (`when_true_on_load`): the load function runs the checks before it makes the frames' objectives, so the
  call is never resumed, and an `exclusive` block is busy for ever.
- 11. **`3~3`** is 0 (`range_of_one_number`): `random value 3..3` is an error in the game.
- 12. **Arguments** are computed in the order of the params, not as written (`named_arguments`).
- 13. **Several `when`s on one state** are checked in the order of their names, `when-2` before `when` (`watchers_in_source_order`).
- 14. **A real divided by more than 214 748.36** is wrong (`real_divided_by_a_large_number`): `100 * remainder` overflows; docs/EXPANSION.md left the
  two `×10` steps for later.
- 15. **`real / int` with an int beyond 21 474 836** (`real_and_a_large_int`): the evaluator widens the int first (and that wraps); the compiled code
  divides by the int as it is, and gets something else again.

1. **`real * real` and `real / real` with two calls.** `half(a) * half(b)` computes `half(b)²`. The fix in `3f0a72b` covered comparisons, arguments and text, not `ir.rs:742-745` and `:770-773`, which use a call's result score directly.
2. **Text with a state followed by a call that changes it**: `"{n} {bump()}"` shows the new `n`. `text.rs:402-407` copies calls but not state reads; arguments copy both (`ir.rs:686-691`).
3. **`x += f()` when `f` changes `x`** adds to the new `x`; `x = x + f()` uses the old one (`ir.rs:490-506` against `:707`). The language never says which is right.
4. **Shared temporaries around calls.** Every other site that may call a function asks for private temporaries; `spawners.rs:466` and `mod.rs:1126` forget to.
5. **A function that re-enters itself through a `when` or an `emit`.** A function that never waits has one score per local. The recursion check follows only written calls (`calls.rs:104-119`; `emit` adds no edge, `:188-192`; watchers are unknown to it), but handlers and `when` blocks that don't wait run **inline** (`events.rs:92-94`). Example: `fn add(n: int) { total += n; r = r*10 + n; }` with `when total changes { if total < 3 { add(2); } }`: the outer call goes on with the inner call's `n`. Forbidding it isn't an option: std's quests rely on it (`std/quests.rml:36`, `advance` → `begin` → `when` → `advance`), and it works only because `advance` keeps no runtime locals.
6. **`wait if a {..} else if b {..}`** computes every condition, last first (`stmt.rs:1178-1187`), so a `party.take` in the second one always takes.
7. **Wrong title in dialog mode.** What follows an `if` is compiled before the branches (`stmt.rs:923`, then `:928`), so a `choose` in a branch shows the last line *after* the `if` as its title (`choose.rs:293`).
8. **A hole in the frames' own rule.** "A start from inside a call doesn't run there and then" (`frames.rs:19-26`), but a `spawn` handler that waits, fired by `spawn_near` in the middle of a piece, is started as top-level and drains the queue inside that piece (`entities.rs:557`, `:1330-1331`).

**Hacks:**
- Commands are read back as text. `as_picked` prefixes every line it finds (`stmt.rs:491-526`); the frames pop a function's last line and put it back (`frames.rs:234-250`); timers parse lines to guess costs (`timers.rs:211-228`); negation is `replacen("if ", "unless ", 1)` (`ir.rs:808, 894`, `boxes.rs:100, 112`).
- `choose` uses temporaries number 89 and 90+, "above the ones expressions use" (`choose.rs:219, 309`).
- `used_again` searches the source text for a word to decide whether a local is used twice (`stmt.rs:470-487`).
- Output depends on compile order. An entity is named through its rider marker only if something compiled *earlier* asked for `.alive` (`entities.rs:200`, set at `:416`). `run()` must register all watchers "before anything that assigns is compiled" (`mod.rs:555-563`).
- Execution context is a convention. After a wait a piece runs `at` the player (`frames.rs:682`); an `enter` handler runs `as` the player but at no particular place (`entities.rs:1467`). Nothing records or checks this.

**Sound, keep:**
- The arithmetic contract, folding with the evaluator's own operators, and their tests.
- Frames, policies, dispatcher.
- Naming after tree paths, and the rule that every generated block ends in `return`.
- Static event resolution (`events.rs:98-142`).
- The field and source tables; "unsupported means a warning, never silence"; the retry pattern; timer placement; block swaps.

## 2. The IR

### 2.1 How many levels: two, and the second is small

1. **Flow IR**: per function, registers, blocks and simple ops. No command text. Here order, effects, waits and liveness are decided.
2. **Structured commands**: today's `datapack::Function` holding `Cmd` values instead of strings, with a `Raw(String)` escape. Here a comparison is fused into `execute if`, small blocks are inlined and score names are printed. Because `Raw` exists, every file not yet converted keeps working.

One level isn't enough: "does this call change that state?" can't be asked of command text, and "put these conditions before that command" isn't a question about program flow. A third level has no job.

**Not SSA** (a form where every variable is assigned once and joins need special merge steps). Scores are mutable, functions are small, and leaving SSA reintroduces copies, where exactly our kind of bug lives. Mutable registers plus liveness are enough.

### 2.2 Flow IR

```rust
struct Func {
    name: FnPath, src: Span, what: String,        // "fn kindle (lamplight.rml:196)"
    runs_as: Exec,                                // Server | Player | MaybePlayer | Entity(elem)
    at: Pos,                                      // Executor | Unknown: what "here" means
    policy: Option<Policy>,                       // exclusive, queued, restarting, concurrent
    params: Vec<Reg>, ret: Option<Ty>,
    regs: Vec<RegInfo>,                           // type, source name (for score names and comments)
    blocks: Vec<Block>,                           // numbered in source order
}
struct Block { ops: Vec<(Op, Span)>, end: (End, Span) }

enum Ty { Int, Real, Bool, Enum(EnumId), Ent, Elem(Class) }   // Ent/Elem: an id, 0 = none
enum Arg { Const(i32), Reg(Reg) }                 // never a state: reading one is an op

enum Op {
    Set(Reg, Arg),
    Math(Reg, Arith, Arg, Arg),                   // includes RealMul, RealDiv as one op
    Compare(Reg, Cmp, Arg, Arg), Not(Reg, Arg),
    Load(Reg, Cell), Store(Cell, Arg),            // Cell: a state, a runtime flag, an entity's score
    Draw(Reg, i32, i32),                          // a random number
    Call { f: FnId, args: Vec<Arg>, ret: Option<Reg> },            // never waits
    Start { f: FnId, args: Vec<Arg> },            // fork, event, emit: not waited for
    CallOne { class: Class, member: Member, which: Arg, args: Vec<Arg>, ret: Option<Reg> },
    World { what: Builtin, cx: Cx, args: Vec<BArg>, out: Option<Reg> },
}
enum End {
    Jump(Blk), Branch(Arg, Blk, Blk), Switch(Arg, Vec<(i32, Blk)>, Blk),
    Return(Option<Arg>),
    Wait(Wake, Blk),                              // the block to go on at
}
enum Wake { Ticks(Arg), Call { f: FnId, args: Vec<Arg> }, Parallel(Vec<Blk>), Poll }
```

How it covers the list:

- **Optionals**: two registers (value, "is there"). No optional type in the IR; a constant "there" folds away. Entities and element references use id 0.
- **Enums**: their index. **Text**: a list of parts, some holding registers; the case split happens when commands are made. Text is never in a register, so text state stays unsupported, as today.
- **Execution context**: `runs_as` and `at` belong to the function; `cx` on a `World` op lists the steps from there (`As(entity)`, `At(entity)`, `In(dimension)`, `Positioned(p)`). `@s` is written only by the printer. A checker between passes rejects a player action in a function that runs as the server.
- **Calls**: the result lands in a fresh register, so two calls can't share one (bugs 1 and 2 can't be written). **Recursion** and re-entry, see 2.4.
- **Waits**: `End::Wait`. `wait until c` = compute `c`, branch to the rest or to `Wait(Poll, same block)`. Dialogue = `World(Say)`, then `Wait(Ticks)`. `choose` = `World(Offer)`, `Wait(Poll)`, `Load` the answer, `Switch`. `parallel` = `Wait(Parallel)`.
- **Policies** are a field of the function, read only by `frames.rs`; `concurrent` is one more value.
- **`emit` and bubbling**: the receiver list stays in `events.rs`; the IR gets one `Start` per receiver, with arguments computed once.
- **Watchers**: a plain `Store`. After everything is built, the link pass adds the calls of the checks behind each store. This removes the "before anything is compiled" ordering.
- **Built-ins**: one row per built-in (name, arguments, which must be known when compiled, effect, context, printer). It replaces the `match`es in `stmt.rs`.
- **Loaded-chunk checks**: a `World` op guarded by a place; the printer uses `retry::when_loaded`. Most users are in files that stay.
- **Macro functions**: an argument with a hole. The printer folds it if constant, else copies it to storage and calls a macro function: one implementation.
- **Comments**: every op and block end has its source span; printed when the statement changes, as today. `rmlc ir <function>` prints the IR.
- **Names**: states, public functions, `.click`, `.enter`, frame scores and locals (`x`, `x-2`) stay as documented. Blocks and temporaries are numbered by position in the function, so output is deterministic. No HashMaps.
- **`command(...)`**: not in the design. If it stayed: one opaque op meaning "may read and change anything", nothing moved or merged across it, and `at` would have to be defined for every handler. About 20 lines and one more rule, no change in shape.

### 2.3 Structured commands

```rust
struct Cmd { pre: Vec<Pre>, act: Act }
enum Pre  { If(Test), Unless(Test), As(Sel), At(Sel), In(Dim), Positioned(P), On(Rel), Store(Dst, What) }
enum Test { Matches(Score, Range), Score(Score, CmpOp, Score), Entity(Sel), Items(..), Loaded(P), Raw(String) }
enum Act  { Set, Add, Operation, Reset, Get, Call(ResourceId, Option<MacroArgs>), Return(i32), ReturnRun(Box<Act>), Raw(String) }
```

The spelling of each stays in `src/version/commands.rs`. `sim.rs` can run these directly instead of re-splitting text.

### 2.4 Re-entry and recursion

After linking, the call graph includes watchers and started handlers. For each `Call`, `Start` or watcher call that can lead back to the same function, the registers live after it are pushed onto a list in command storage before and popped after: about two commands per live value each way. Functions where this can't happen, or where nothing is live (std's `advance`), pay nothing. This fixes bug 5 and also gives recursion of functions that don't wait. It needs liveness, which the current design can't compute.

### 2.5 Three real examples

**A. A wait** (`examples/gallery/scripts.rml:167`; `concurrent` is the coming prefix):
`concurrent fn side_by_side() { calls += 1; let mine = calls; wait 10t; both = both * 10 + mine; }`

```
func waiting/side_by_side   runs_as MaybePlayer   policy concurrent
b0: t1 = load calls;  t2 = add t1, 1;  store calls, t2
    t3 = load calls;  mine = t3
    wait ticks 10 -> b1                  ; live in b1: mine  -> the frame saves exactly mine
b1: t4 = load both;  t5 = mul t4, 10;  t6 = add t5, mine;  store both, t6
    return
```
`.begin` comes out as today. The second piece (`.k1`), today [read] 7 commands plus 2 in `.end`:
```
#t0 = #both / set #t1 10 / #t0 *= #t1 / #t2 = #t0 / #t2 += #mine / #both = #t2 / return run function ....end
```
(shorthand for `scoreboard players ...`). New:
```
scoreboard players operation #t0 gallery.var = #gallery/map/waiting.both gallery.state
scoreboard players set #t1 gallery.var 10
scoreboard players operation #t0 gallery.var *= #t1 gallery.var
scoreboard players operation #t0 gallery.var += #gallery/map/waiting/side_by_side.mine gallery.var
scoreboard players operation #gallery/map/waiting.both gallery.state = #t0 gallery.var
scoreboard players set #sys.status gallery.var 0
return 1
```
9 commands in two functions become 7 in one. The frame glue (9 more functions, about 25 commands per resume) is unchanged: that is where a wait costs.

**B. A reactive assignment** (`examples/gallery/reactive.rml:45`): `fn flip() { day = !day; }`

```
b0: t0 = load day;  t1 = not t0;  store day, t1
    call building.rupdate;  call if-2.update;  call if.update;  call lamp.update    ; added by the link pass
    return
```
```
execute store success score #gallery/map/on_and_off.day gallery.state unless score #gallery/map/on_and_off.day gallery.state matches 1
function gallery:gallery/map/on_and_off/exhibit/area/building.rupdate
function .../if-2.update
function .../if.update
function .../lamp.update
return 1
```
7 → 6 commands. The gain isn't speed: the watchers come from one place, and "a watched store may not be dropped or merged" is a stated rule.

**C. A condition and an early return** (`examples/gallery/items.rml:150`, the same shape as the Lamplighter's `wayshrine.try_light`):
`fn try_key() { if !player.holds(key) { refused += 1; return; } if spend { player.take(key); } opened = true; }`, here with `spend` known to be false.

```
func brass/try_key   runs_as Player
b0: t0 = world holds(brass_key);  branch t0, b2, b1
b1: t1 = load refused;  t2 = add t1, 1;  store refused, t2;  return
b2: store opened, 1;  call <watchers of opened>;  return
```
Today [read] three functions: `try_key` tests and jumps to `.if1` or `.k1`. New, two:
```
execute unless items entity @s weapon.* *[minecraft:custom_data~{rml:{item:"brass_key"}}] run return run function .../try_key.b1
scoreboard players set #gallery/map/keys/exhibit/area/brass.opened gallery.state 1
function <watchers of opened>
return 1
```
`t0` disappears into the branch: it is computed once, used once, and nothing runs in between.

## 3. Control flow in mcfunction

- **Blocks as functions.** A block is an `.mcfunction` ending in `return`; a jump is `return run function X`, which ends the caller with X's result. Today's scheme, verified on the server. Keep it.
- **Short-circuiting.** `if a && b` becomes `branch a -> (compute b; branch b -> yes, no), no`. If computing `b` needs no commands of its own, the printer joins both into `execute if a if b run ...`, which also stops at the first failure. Otherwise `b`'s commands get their own block, run only when `a` holds. Then `b` may call anything, and the "pure calls only" rule goes away.
- **When to inline a block:**
  - Reached by one plain jump: append it to its caller. 90 of 1,274 gallery functions [counted].
  - One command besides its `return`, and the branch may fall through: `execute if c run <command>`. Up to 99 candidates.
  - Never inline a block that other code names (resume points, public functions).
  - Don't copy a block to several callers in the first version.
- **Fall-through instead of a join function.** When a branch can't return early or wait, `execute if c run function branch` and then simply going on replaces the `.k<n>` function. The block ends say when that is allowed.
- **Cost of a call against a prefix.** [inferred from how vanilla runs functions since 1.20.3; not checked in the 26.3 jar or measured] A call is one more queued step and one more counted command; an `execute if score` prefix is one score lookup. Both are cheap next to `@e[...]`, `data get` or a text line, so inlining is for readable output and fewer files. Measure with `/tick query` before claiming speed.
- **The command limit.** A chain started by one tick, click or scheduled function stops after 65,536 commands (docs/SCRIPT.md:195). The rest is silently dropped, and the frame runtime is left half-updated. An IR doesn't fix that, but can warn when a loop's count is known. The simulator allows 200,000 (`sim.rs:184`), so a test can pass where the game cuts off.
- **Waits cut blocks.** A wait is a block end and its target becomes a numbered resume point, as now. A loop with a wait in it needs nothing special.
- **What a frame saves.** Today every `let`, loop counter and param is saved at every wait and loaded at every resume (`stmt.rs:236`, `frames.rs:155-178`), used later or not. With liveness: the registers live at some resume point. A second version can load only what *this* resume point needs, which matters for `wait until` (about 25 commands per tick plus one per variable).

## 4. Passes

| Pass | Needs to know | Brings | When |
|---|---|---|---|
| **Verify** (run after every other pass in tests) | types, every register set before use, context fits, every block ends | bugs found at the pass that made them | first |
| Constant folding while building | constants; the evaluator's operators | as today; unreachable branches never built | first |
| Conditions to branches | nothing | short-circuiting | first |
| Link watchers, find re-entry | all stores, all reads, the call graph | no compile-order rules; bug 5 | first |
| Copy propagation in one block | no `Store`, `Call` or effect between | most pointless copies | first |
| Dead code | liveness; which ops have no effect | unused loads, unused draws | first |
| Fuse a comparison into a branch | used once, nothing between | `execute if score ...` | first |
| Choosing temporaries | liveness; which ops call something | replaces "shared or private" and numbers 89/90 | first |
| Frame saves from liveness | liveness at resume points | smaller frames | first (one set per function) |
| Inline single-jump and one-command blocks | who jumps where | ~15 % fewer functions | first |
| Copies across blocks; changing a state in place; shared constants; load sets per resume point | more analysis | a few per cent | later, if ever |
| One body for identical functions of several instances | comparing bodies | smaller packs; harder to read | later, only if pack size hurts |

**What may never be moved or merged.** Simple rule: **no pass reorders anything.** Passes may only delete an op without an effect whose result is unused, replace an argument by an equal one, or fold a single-use comparison into its user. Each op declares what it reads and writes; anything not in the built-in table counts as "reads and changes everything".

Barriers: a `Store` to a watched state (`x = 1; x = 0;` is two changes a `when` may see); calls and starts; world changes and text; draws (count and order); item takes; a chunk check and the write it guards; every wait (others' state may change, the player may leave). `World` reads (holds, health) are repeatable only until the next effect.

## 5. Reactive parts and entities

**Generate IR** (they compute values from state, where today's copies and temporary mistakes are):
- the updates of reactive `{% if %}`s and builds up to the point where `want` is known (`reactive.rs:389-417, 535-566, 586-613`) and `bupdate`;
- `rupdate` and look numbers (`sinks.rs:396-426, 875-924`);
- `when` checks; reactive `locked`; the choices made at a death, click or spawn; `spawn_near`'s conditions; state initial values.

All become "a small function without params returning a number", built by one helper. The sources they watch are the `Load`s in that function, so `sources.rs`'s tree walk and `poll_guard`'s trial compilation (`when.rs:84-93`) go.

**Stay as they are, at most with structured commands:** `swap_functions`; summoning and removing cases (`.apply`); writing looks, containers and signs; the health, region and follow polls; spawner fill, respawn and leash; drops; doors; bound items; timers and their placement; the frame runtime. These are fixed command recipes with jar-verified details. Putting them through an IR adds risk for nothing.

**Simpler afterwards:** naming an entity is decided at print time, so it no longer depends on compile order; handler dispatch is `Start` ops; `top_level` becomes a property of a function instead of text surgery.

## 6. Where an IR could be less robust, and the safety net

### 6.1 New ways to fail

| Risk | Why worse than today | Test |
|---|---|---|
| **Liveness misses a value**, so it is lost over a wait | today everything is saved, which is wasteful but safe | **poison mode** in the simulator: after every piece that yields, overwrite all that function's scores with garbage; only saved values survive. Today's compiler should pass it, so it can exist before the rewrite |
| Temporaries reused too early | names are shared more cleverly | poison every temporary at every call |
| A pass is wrong | today's bugs are local; a wrong pass breaks every function | every program compiled with passes off, all on, and each alone off: same behaviour. `--no-opt` stays in the product |
| An effect declared wrongly in the built-in table | today nothing is optimised, so nothing can be mis-declared | for each row: run it in the simulator, compare what changed with what it declares; the default is "everything" |
| A condition fused behind `as`/`at` is tested as someone else, or the body runs once per entity | today such checks always go to a temporary first (`ir.rs:113-118`) | keep that: only tests that don't change the executor are fused; generated programs with `x?.`, `party.any` |
| A state changed in place, seen half-done by a watcher | new optimisation | not in the first version; then only for unwatched states |
| Short-circuiting changes how many draws and takes happen | intended | tests written against the language rule, not old output |
| Output further from the source | fused lines | comments per statement; `rmlc ir`; `--no-opt` output is one op, one command |
| Whole-program linking: one function's mistake reaches others | units are compiled separately today | the verifier names the function; old-against-new on every map |
| Determinism | new numbering | the existing byte-identical tests |

### 6.2 Three judges, because the simulator alone isn't enough

**Built** (2026-12-04): docs/SCRIPT.md, "The safety net". Different from the plan below: no comparison of old against new (the decisions
rule it out), and one switch (`script::net::REWRITTEN`) that makes everything count which the current compiler can't pass.

1. **The reference**: a small interpreter over the *syntax tree* (not the IR, so it can't share its mistakes), using the evaluator's own operators. Says what the source means. ~500 lines [inferred]; also the seed of `rmlc test`, which the language design already describes this way (docs/LANGUAGE.md, "Tests").
2. **The simulator**: what we believe the commands do.
3. **The real server**: what they do. It calibrates the simulator.

Reading a mismatch: reference ≠ simulator is a compiler *or* a simulator bug; the same program on the server says which. One caveat: the generated programs, the reference and the compiler share our reading of the language, so questions like bug 3 must be decided by the user, not by the tests.

**The generator** writes RML source (not IR), so the whole pipeline is tested. Each program is one component rooted in `<record>` (takes no space) with its own states, so many fit in one map compiled once (`compile_flat`). Covered:
- int, real, bool and enum locals and states; optionals; shadowed names;
- `if`, bounded loops, early `return`; calls with results, nested and in every operator;
- `when` and `when ... changes`, `emit` with handlers that don't wait, re-entry;
- waits, `wait until`, `parallel`, `fork`, all policies; later `choose`.

Every program also updates one state `trace = trace * 31 + k` at each step: the **order** of effects becomes a single number, so nothing has to be read from chat.

Hard caps: 12 statements, depth 3, loops of at most 5 turns, 200 ticks, 20,000 commands per program.

- **Draws**: the generated run uses fixed rolls (all low, then all high; the simulator's default is already low, `sim.rs:1089`), so order and number of draws don't matter. Distribution stays with today's tests.
- **Several players**: two players and the server start the same function at overlapping ticks; one may leave. Programs never depend on the order of two frames due in the same tick (the game doesn't promise one): overlapping calls either have states of their own or differ in their due tick.
- **Old against new**: during the port, both compilers' packs run in the simulator and are compared on states, trace and chat lines (not function names), also on every example and probe map. Differences are allowed only for a written list (the bugs in 1.2, short-circuiting).

**(a) On the real server** (a script beside `scripts/smoke-test.sh` with its lock and RAM rule; never in `cargo test`):
- One datapack with about 500 generated programs without draws, plus about 60 hand-written **command facts**: one tiny function per thing the simulator assumes (comparing an unset score, `execute store` when the selector finds nothing, `return run` of a failing command, a function without `return`, the order when `execute as` finds several, two frames due in one tick, the command limit).
- **Kept apart**: each program has its own component path, so its own scores, tags and policy scope. First run: staggered, a few programs per tick, each its own command chain. Second run in the same session: all overlapping. Passing the first and failing the second means the shared frame runtime is at fault.
- **Read out**: a collecting function copies each program's scores into command storage (`execute store result storage fuzz:out p0417.trace ...`), with a "was set" flag and a "finished" counter so a chain cut off by the limit isn't taken for a result. The console runs `data get storage` in groups of 50 and the script reads the values from the server log. The generating test wrote the simulator's values beside the pack; the script diffs and lists every mismatch, not just the first.
- **How often**: after changing `sim.rs`, the generator or the Minecraft version; at the end of each port step; before the old path is deleted. A few minutes [inferred].
- **What it can't judge**: anything needing a player (inventories, clicks, `player` after a wait). The smoke server has none. That stays with play-tests, as today.

**(b) In the normal test run**: one test, fixed seed, **200 programs in one map**, each compared with the reference, all-low and all-high rolls, poison mode on. Goal about one second; if it is slower, reduce the count. `RML_FUZZ_SEED` and `RML_FUZZ_COUNT` for larger runs on demand. A failure prints the seed, program number and source.

**(c) Shrinking.** On a failure, make every one-step-smaller program (drop a statement, replace an `if` by a branch, an expression by a part or a constant, a loop by one turn), put all of them into *one* map, compile once, keep the smallest that still fails, repeat at most 10 rounds. Only the shrunk program becomes a permanent test: an `.rml` file with its expected values in one folder, all run by one test. Random ones are never kept.

### 6.3 What `sim.rs` knowingly simplifies [read]

**Done** (2026-12-04) for the first table: the command limit, places and dimensions, commands that fail with nobody to get them, functions without a
`return`, the real tick function (before the scheduled ones, and before the clock). What the server run corrected besides is in
docs/research/minecraft-tech.md, section 29. "Features" below is as it was.

**Matters for judging compiled code:**

| Simplification | Where | Do |
|---|---|---|
| 200,000 commands allowed, the game stops at 65,536 | :184 | lower it, and fail loudly |
| `in`, `at`, `positioned`, `align` are skipped; distances ignored; entities (and players without a set position) match every position and dimension | :654-656, :1298-1305 | model dimension and position for frames at least: the runtime *finds* frames by position (`frames.rs:117`), and the simulator can't notice a wrong one |
| `effect`, `bossbar`, `tellraw`, `tp`, `place`... always succeed, also on nobody | :1007-1011, :1107-1115 | fail when the selector finds nothing; panic if an unmodelled result is stored |
| A function without `return` yields 0 | :733-736 | decide by a command fact; research says it was never checked |
| Frames due together run in creation order; scheduled functions in the order they were added | :596-617, :483-491 | never depend on it |
| Only `sys/frames` runs each tick, not the real tick function | :244-246 | run the real one |
| Syntax isn't checked, only recognised | whole file | the server load is the judge |

**Matters for features, less for compiled logic:** `if block`, `if data entity`, `if items block` are always false (:1177-1203, :1408); `@r` is the first player (:600); one flat inventory, no off hand (:1484-1494); no armour, deaths or movement. **Doesn't matter:** particles, sounds, how things look.

## 7. The way there

Sizes [inferred]: S = one agent session, M = two or three, L = four to six.

| Step | Contents | Size | Parallel with other work? |
|---|---|---|---|
| 0 | Failing tests for 1.2; fix 1, 2, 4, 6, 7, 8; decide 3; for 5 a warning when a param or local would really be overwritten | S | yes, after the language batch merges |
| 1 | Reference interpreter, generator, shrinker, poison mode; simulator fixes from 6.3 | M | yes, touches tests only |
| 2 | Server run with command facts | S–M | yes |
| **Gate** | Look at what steps 1–2 found, then decide on the rest | | |
| 3 | Structured commands inside `datapack::Function`, `Raw` for everything else; **output byte-identical** | M | yes, nearly mechanical |
| 4 | Flow IR, verifier, printer with few passes; the new path compiles functions without waits, the old one the rest | L | no one else in `lower.rs`/`stmt.rs` |
| 5 | Values: updates, checks, looks; link pass; dependency sets from the IR | M | as 4 |
| 6 | Waits, `parallel`, policies, dialogue, `choose`; frame saves by liveness; re-entry | M–L | as 4 |
| 7 | Built-ins into the table, text, `box`, runtime entities | M | rows can be split among agents |
| 8 | New path for everything; server run; delete the old one | S | |
| 9 | Further passes, short-circuiting everywhere, lifted restrictions | S each | yes |

- **Why every step leaves a working compiler**: both paths use the same calling convention (arguments in `#<fn>.<param>`, result in `.ret`, `#sys.status`/`pc` for waits), so a map can mix functions from both. An internal switch chooses per function; "the new path can't do this yet" falls back to the old one.
- **Goldens and tests**: there is one datapack golden (`tests/golden/tiny_datapack.txt`, 699 lines). About 50 assertions in 13 script test files look at command text; most of the ~230 script tests check behaviour. In step 3 nothing may change. Before step 4, turn text assertions that aren't about syntax into behaviour checks. Afterwards regenerate the golden once per step and read that diff by hand. Smoke tests survive as long as state, function and event names stay; write down that list as a contract.
- **Deletion point**: when the new path takes every function of every example, probe and test map, old and new agree on everything but the listed differences, and one server run is clean. Then delete at once. If step 8 isn't reached within about two weeks of step 4's start, stop and reconsider: two half-used compilers are the worst outcome.
- **Timing**: after the language batch (`concurrent`, blocks with their own state), before "resetting a place", runtime references and `test` blocks.

**Alternative 1: extend only today's expression IR.** Make every read and call copy unless proven safe, give every emitter private temporaries, let an expression open helper functions for `&&`. S–M. Removes the known expression bugs and most restrictions on calls. Doesn't give liveness, so no proper re-entry or recursion and no smaller frames; nor explicit context, nor an end to the order rules; the tree walks stay. Perhaps half the benefit for a fifth of the work.

**Alternative 2: leave it and fix the worst.** Steps 0–2. S + M. The compiler then works, well guarded; each new feature costs what it costs today, with the generator catching the combinations.

**If it were mine:** steps 0–2 now, without condition. Then go on with 3–8, because the next three backlog items (runtime references, reset, `test` blocks) all want "which values, whose context, what calls what" as data, and because re-entry through `when` is an intended pattern that can't be made right without liveness. I would not do it for speed, and I would not touch section 5's "stay" list. If steps 1–2 found nearly nothing beyond 1.2 and those three features were far off, I'd take alternative 1 instead.

## 8. What it unlocks

| Feature | Easier? | Why |
|---|---|---|
| Short-circuiting; any call on the right of `&&`, inside `if`, `??`, `\|` | **yes, directly** | branches; about 4 restrictions disappear |
| Recursion and re-entry of functions that don't wait | **yes** | liveness plus a storage stack |
| Optional state; optional results and handler params | **yes, moderately** | a pair of cells through the same ops; needs one watcher call per assignment, not per half |
| Runtime references to elements | **yes, the compiling half** | `CallOne` becomes a `Switch` over ids, or a direct call if the id is known. Which classes get ids, and how "the room an entity is in" is tracked, is as much work as before |
| Using the result of a function that waits | **yes** | store it on the caller's frame when it resumes |
| Resetting a place | partly | "which states and waiting calls are inside" can be read off; putting blocks and mobs back can't |
| Runtime params in `give` and `spawn_near` | **mostly not** | the one macro helper helps; values in `custom_data`, reading them back and prebuilt variants are work in `items` and expansion |
| Runtime numbers in commands (count, volume, radius, duration) | a little | a hole in the table row instead of hand-made macros; ~20 messages could go one by one |
| `test` blocks | partly | the reference interpreter is the beginning; IR and passes don't help |
| Performance per tick | **barely** | 2.6 % of commands; `wait until` gets cheaper. Polls, selectors and text are untouched |
| The "isn't supported" lines | **few** | of ~197 places, roughly 6 are about order and recursion, 20 about constants in commands, 15 about runtime entities and elements; most of the rest are "can't happen" checks or missing features [rough count from the messages] |

## 9. Decisions for the user

1. **Do it, and how?** Recommended: bug fixes and safety net now (steps 0–2); then decide with their results, leaning to the rebuild of functions and values only, after the language batch.
2. **Order of evaluation.** Recommended: strictly left to right, each thing read when it is reached; `x += f()` means exactly `x = x + f()`; `&&`, `||`, `??` and `if` run only the side they need. The checker's rule about side effects already assumes this. It changes results where today's order is accidental (bugs 2, 3, 6).
3. **A function that comes back to itself without waiting** (recursion, or through a `when` or `emit`). Recommended: allow it, each call with its own variables, once the new path exists; until then a warning only where a variable would really be overwritten.
