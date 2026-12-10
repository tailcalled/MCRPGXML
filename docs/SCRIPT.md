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
| Quest / step progress (std/quests.rml's `pub state`) | `#<quest path>.started`, `.completed`; `#<step path>.active`, `.completed` | `#tiny_hollow/map/first_light/parts/lamp.completed` |
| A function of an instance | `<ns>:<instance path>/<fn>` | `tiny_hollow:tiny_hollow/light` |
| An `on event` member | `<ns>:<instance path>/on.<event>` | `last_lamplighter:last_lamplighter/on.lit` |
| `static` members (of a component type) | functions `<ns>:static/<component>/<fn>`, `.../on.<event>`; state `#static/<component>.<state>` in `<ns>.state` (`static/<component>#2` for a second component of that name) | `tiny_hollow:static/quest/on.join` |
| Pieces of a function | `<fn>.b<n>`: block `n` of its IR (docs/SCRIPT.md, "Statements and continuations"; numbered in the order they were built), for one that waits the body is `.b0` (resume point 1); `<fn>.wave<n>`, `<fn>.spawn<n>.near<k>` (built-ins' own) | `.../wayshrine/try_light.b4` |
| A function that comes back to itself, with a policy | `<fn>` is a wrapper, the body `<fn>.b0`; `<fn>.enq`, `.deq` (`queued`: storage `<ns>:rt q.u<n>`), `.stop`, `.cut` (`restarting`); `#sys.run.<fn>`, `#sys.runc.<fn>` (the running call, its chain), `#<fn>.#me` (a `restarting` call's number) | |
| What outlives a call | storage `<ns>:rt stack` (what a call that can come back, or runs a waiting call in place, would overwrite: saved around it), `cuts` (stopped calls' chains); `#sys.chain`, `#sys.chains`, `#sys.cut`, `#sys.cutchain`; `sys/cut/set`, `sys/cut/end` | |
| Real arithmetic | `sys/math/rmul`, `sys/math/rdiv` (with `digit`, `step`, `carry`) on `#sys.ma`, `#sys.mb` into `#sys.mr` | |
| Values of the runtime machinery | `<host>.v<n>` (a value of several blocks, its result `#<host>.v<n>`), what outlives a call in it `#sys.<host>.#t<n>`; a state's initial value computed on load `sys/init/<n>`; a `when ... changes`'s first value `<check>.init` | |
| Frame functions of a function that waits | `<fn>` (start a call here), `.new`, `.frame`, `.resume`, `.go`, `.pcs`, `.after`, `.sleep`, `.call`, `.par`, `.par<n>`, `.newbranch`, `.done`, `.again`, `.again2` (its question shown again); `<fn>.dequeue` (`queued`); dispatch splits `.d<lo>-<hi>` | `tiny_hollow:.../go.resume` |
| The frame runtime | `<ns>:sys/frames` (the dispatcher), `<ns>:sys/frame/<name>` | `sys/frame/drain` |
| Click dispatch | `<ns>:<element path>.click`, advancement `<ns>:<element path>` | `.../lamp_post.click` |
| Blocks with a state | `<block path>.<field>.hand`, `.write`, `.set`, `.follow`; `#<block path>.<field>`, `.want`, `.pending`, `.now` in `<ns>.state` (`field`: `powered`, `open`) | `.../valve.powered.hand` |
| `when` blocks | the block `<instance path>/when` (`when-2`... for later ones), its `.check` and `.rise` (a `when ... changes` has no `.rise`); the last value `#<instance path>.when` in `<ns>.state` (for `changes`, the value itself); in a `for` member, per element `when-2.e1.check`, `.rise`, `#<instance>.when-2.e1` (numbered by position in the list) | `tiny_hollow:tiny_hollow/map/first_light/when-2.e1.check` |
| Quests (std code) | the quest's and steps' functions like any component's: `<quest path>/start`, `/advance`, `/complete`, `/next_step`...; `<step path>/begin`, `/finish` | `tiny_hollow:tiny_hollow/map/first_light/advance` |
| Joining (`on join`) | `<ns>:sys/join/first` (from `player/place`), `sys/join/again`; objective `<ns>.left` (`leave_game`) | |
| Using items | advancement and function `<ns>:item/<item component>` (`-2`, `-3`... for further distinct instances); `sys/items/restore`, `sys/items/restore_player`; `inst:"<id>"` in the stacks' `custom_data` | `tiny_hollow:item/quest_journal` |
| Bound items | `<ns>:sys/bound/wait`, `/drops`, `/thrown`, `/claim`, `/back`, `/pid`, `/boxes`, `/again`, `/box`, `/unbox` (macro), `/ender`, `/unender` (macro); objective `<ns>.bound` (`deathCount`), `<ns>.pid` (also the frames'); tags `<ns>.kept` (item entities), `<ns>.bound_me`, `<ns>.inv` (players whose inventory changed), `<ns>.unbox`; `#sys.bound_pid`, `#sys.bound_n` | |
| Watching inventories | `<ns>:sys/poll`; advancement and function `<ns>:sys/inventory` | |
| Chosen players (`party.random()` in a `let` used twice) | tag `<ns>.r.<function path with dots>.<name>` | |
| Attackers (`hurt`/`death`) | `<ns>:sys/ent/attacker`, `sys/ent/attacker_id`; `#sys.by`, `#sys.by_player`, `#sys.ent_eid`, `#sys.hp_lost`; tag `<ns>.known` on attackers; `<element>.hurt` | |
| `choose` | trigger `<ns>.choice`; records of who was shown which question: markers tagged `<ns>.asked` (`<ns>.free` outside a lock) at the frames' spot; frames tagged `<ns>.ask` (waiting for an answer), `<ns>.lock` (inside a lock), `<ns>.qnext`; `sys/q/ask`, `/record`, `/drop`, `/online`, `/here`, `/again`, `/again1`, `/fresh`, `sys/frame/again`; `#<fn>.#fid` (the waiting frame's id), `#sys.q*` | |
| Pickups | `#<pickup path>.taken` in `<ns>.state`; `<pickup path>.click` | |
| Function variables | `#<function path>.<name>` in `<ns>.var` (`let`s, params, `ret`); `#<function path>.<param>.arg` (an argument on its way to a new frame) | |
| Frame runtime variables | `#sys.<name>` in `<ns>.var` (`frames`, `now`, `status`, `pc`, `ticks`, `new`, `fids`, `pids`...) | `#sys.frames` |
| Frame fields | objectives `<ns>.fid`, `.pid` (also on players), `.caller`, `.pc`, `.wake`, `.unit`, `.join`, `.r1`, `.r2`... (saved variables) | `tiny_hollow.wake` |
| Temporaries | `#t<n>` in `<ns>.var` (register `n` of the function, while nothing runs in between that could overwrite it); `#<function path>.#t<n>` when it must outlive a call (the `#` keeps it apart from a local called `t0`) | |
| Tags | `<ns>.use.<element path with dots>` (click boxes); on frames `<ns>.frame`, `<ns>.new` (due at once), `<ns>.q` (in a `queued` line), `<ns>.u.<function path with dots>` (calls of a function with a policy) | |
| Entities | tag `<ns>.e.<element path with dots>` on every entity of an element; `<ns>.dead`, `<ns>.mob` (made by the runtime), `<ns>.sp.<spawner>`, `<ns>.init` (to set up), `<ns>.fresh`; players inside an element `<ns>.in.<element>`; objectives `<ns>.eid`, `<ns>.hp`; `#<element>.dead`, `#<spawner>.done/.n/.next/.k` in `<ns>.state` | `tiny_hollow.e.tiny_hollow.map.cat` |
| Entity functions | `<element>.on.<event>` (dispatch), `.watch`, `.died`, `.summon`, `.born`, `.init`, `.drop<n>`, `.enter`, `.leave`; `<spawner>.check`, `.fill`, `.one`, `.leash`; `<switch in a spawned element>.spawned`, `.gone<k>`; `sys/stand`; boss bars `<ns>:<element path>` | |
| Timers | `sys/ent/watch`, `sys/ent/tick<n>`, `sys/ent/init`, `sys/ent/follow`, `sys/regions`, `sys/spawners`, `sys/spawned`, `sys/reactive/retry` (a long one split into buckets `<timer>/<i>`); each with `<timer>.at` (macro), the retry with `.arm`; `sys/timer/delay`; `#sys.tnow/.tphase/.tperiod` in `<ns>.var`, storage `<ns>:timers` | `sys/spawners/0` |
| Locks | `<container>.lock`, `.lockset`, `.locked` (a reactive `locked`); `#<container>.lock`, `.lpending` in `<ns>.state` | |
| `box` at runtime | storage `<ns>:box` (`q` the queue, `d` being drained, `w` the write); `sys/box/drain`, `/next`, `/set`, `/fill` (macros); `#sys.box_ok` in `<ns>.var` | |

Path segments are made valid resource paths: lowercase, `#n` (n-th sibling) and `=` (a
`{% for %}` level) become `-`, anything else outside `[a-z0-9_-]` becomes `_`. `.` is never
in a segment, so the suffixes above can't collide with a path. Score holders and objectives
have no length limit in 26.3 (read from the jar), so long paths are fine.

**Static members** (LANGUAGE.md §5) are compiled once per component type that the map uses,
named after `static/<component>` instead of an instance path (`crate::expand::static_path`;
`static` is a keyword, so no map, and no instance path, starts with it). The script compiler
stands the type's first instance (path order) in for it where it needs an instance (its
component, the items its scripts give); the checker guarantees a static member reads nothing
of that instance. A call or event reaching a static member through any instance becomes the
one unit (`Compiler::canon`); a broadcast (`start`, `join`) runs a static handler once. A
static state is one score, initialised once; expansion gives every instance the same initial
value (computed at the first), and reads of it, inside or through an instance (`#c.total`),
go to that score. Through the type name (`note.tally()`, `note.count`; LANGUAGE.md §5) the
name lowers to the static path (`flow::expr`'s `elem_of`, `NameRef::Type`), so the call or read is the
same unit or score; a component the map never places has no stand-in instance and no compiled
static members, so such a use is a warning and the statement is left out. A **`static when`**
is one check for the type (`static/<component>/when.check`, its last value
`#static/<component>.when`), lowered from the value expansion computed at the first instance
(it reads nothing of it).

Every function of every component instance is compiled, even if nothing calls it, so
`/function <ns>:<instance>/<fn>` always exists (handy for testing by hand). A function taking an
element (`fn try_light(lamp: ref Prop)`) is compiled once per element it is called with.

## State

`int`, `real`, `bool` and enum state is one score per component instance: an `int` as is, a
`real` in hundredths, a `bool` as 0/1, an enum as its variant index. All of it is shared by the
party (LANGUAGE.md §11). The load function sets each state's initial value **only if it has
none yet**, so `/reload` doesn't reset the game; an initial value reading other state is
computed then. `text` and list state are not supported yet (a warning; assignments to them
are left out).

## Events

Each event has two halves (`script/events.rs`): **detection**, how the runtime notices it,
which differs per event (below), and **dispatch**, who hears it, which is one walk for every
event, worked out when compiled (the expanded tree is known).

**The walk** (`Compiler::walk`; user, 2026-12-08, docs/proposals/one-event-dispatcher.md):
from the element the event fires at, up through the markup of the component that element is
written in, running each `on:x={f}` on the way, then that component's `on x` members; out of
the component only with `bubble x;`, from the component's own placement, and so on. Nothing
stops it before the component's edge. A custom `emit` fires at its component's placement. A
built-in event fires at the element in the world it happened to (the click box's, the poll's,
the pickup's), which is also the event of each component instance it is the root of (through a
reactive `{% if %}` at the root): their members hear it, the bindings on those instances too,
and it goes on from the outermost one's placement without `bubble`. An item's `use` happens in
a hand, so it leaves the item component only with `bubble use;`. Each receiver becomes a direct
start of its function; a handler taking an element first gets the element the event came
through, in the markup of the handler's component (the unit is compiled per element).

**What is noticed**: an element sends a built-in event when something listens to it
(`Compiler::fired`): a binding on it (or on a component instance it is the root of), or an `on`
member the walk reaches, if its kind sends the event. A member listens to every element of its
markup, but a right-click on a place (an area, a building, a floor, a room) is noticed only
where it is bound on the place: a click box over a place would catch every click inside it
(`check::sends_unbound`). Once sent, the bindings around the element hear it too. Only events
something listens to are noticed: no click box, poll or dispatch function otherwise.

- **`use` and `talk`** (right-clicks). Realize places an `interaction` entity over the
  element, 0.05 bigger than its box so the click lands on it rather than on the block or mob
  (research minecraft-tech.md §15.5), tagged `<ns>.use.<element>`. A hidden advancement
  (`player_interacted_with_entity`, entity with that tag) runs `<element>.click` **as the
  clicking player**; it revokes the advancement so it fires again, then starts every receiver
  of the element's `talk`, then of its `use`. The element is the one in the world: a component
  instance's root (`<npc on:talk={f}/>` is the villager's box). A handler doesn't make its entity stand still or
  unhurtable (see Entities, "Only what is written"); the box follows an entity with AI, and
  `teleport_to` takes it along.
  An element in a reactive `{% if %}` gets its box with the case: summoned and
  removed with its entity (see Reactive entities).
  **A villager with trades gets no box** (it would keep the trade screen from opening): the
  advancement matches the villager itself, which carries the click tag. Opening the trade
  screen is a successful interaction, which fires the trigger [JAR `Villager.mobInteract`
  returns `SUCCESS` after `startTrading`; `ServerGamePacketListenerImpl` fires
  `player_interacted_with_entity` on any `InteractionResult.Success`], so one right-click opens
  the trades **and** runs `talk`. (A baby villager or one without offers also succeeds, but only
  traders are clicked directly.)
  **A block that answers a hand gets no box either** (a lever, a button, a bell, a door that opens
  by hand): see "Blocks with a state of their own".
- **`start`**: every `on start` of every component instance, once per world, on the first
  tick with a player online (`#started` in `<ns>.state`). It runs as the server, so `player`
  is nobody there.
- **`join`** (`on join(first: bool)`, a broadcast like `start`): every `on join` of every
  component instance, as a player who joins the map. `first` is true on their first join: the
  datapack's `player/place` (which places a player the map hasn't placed, tagged
  `<ns>.placed`) runs `sys/join/first`. It is false each time they come back: the
  `leave_game` statistic (`<ns>.left`, `minecraft.custom:minecraft.leave_game`) counts their
  leaves, and the tick function runs `sys/join/again` (which resets it) as any player whose
  count is set (one selector per tick, only in a map with `on join` or something watching
  inventories, which is checked after a join too). A `static on join` runs once per join (std's
  quests give the journal this way). [SERVER: the objective and functions load; a real leave
  and rejoin needs a client.]
- **Custom events**: `emit x(v)` from a component instance fires at the element where the
  instance was placed and takes the walk (skipping the insides of components hosting it in a
  slot). The emitted values are computed once beforehand. A custom event may have a built-in's
  name (`emit talk;`): one more sender of `talk`, reaching the same handlers.
- **Quests**: `on:done={f}` on a quest runs when it completes, `on:progress={f}` when one of its
  steps does, `on:completed={f}` on a step when that step does (std code: `emit`s).
- **`pickup`**: right-clicking a `<pickup>` picks it up (see Pickups); that is its `use`, then
  its `pickup`, each taking the walk from the pickup.
- **Entity events** `hurt`, `death`, `tick`, `spawn` and **region events** `enter`, `leave`:
  polled, see Entities; `<element>.on.<event>` starts the receivers. A binding of an entity
  event on an element that isn't an entity, or of a region event on one that takes no place,
  is a warning (the handler never runs).

**What a handler can take** (user, 2026-11-29; the checker validates it, CHECKER.md
"Events"): the element the event happened to (a first param it fits), then any prefix of the
event's values, in order. Custom events send what `emit` gives; built-in ones: `hurt(by:
ref Entity?, amount: real)`, `death(by: ref Entity?)`, `join(first: bool)`, the others nothing. **`player` is the player
who caused the event**: who clicked (`use`, `talk`, `pickup`), who entered or left, who
joined (`join`); for `hurt`
and `death` the attacker when it is a player (see Entities); nobody for `tick`, `spawn`,
`start`, a quest's and a step's events.

Events *start* their handlers: the event (or `emit`, or `fork`) doesn't wait for them.

Where `player` may be nobody the checker types it `Player?` (CHECKER.md, "Optional values"):
the handlers above without a player, `hurt`/`death`, a custom event's handlers, `pub fn`s,
`when` blocks, and anywhere after a wait (the player may have left), so an action on it is
written `player?.give(x)`. A function that needs a player takes a **`Player` param**
(`pub fn gift(p: Player)`): the call runs as its caller, so the argument must be `player`
itself (`gift(player?)` runs only if there is one, like any `x?` argument), and `p` lowers to
`@s`, like `player`. After a wait in the callee `p` is the player the call started with (the
frame resumes as them while they are online; `p.give(...)` then gives nothing once they left).

## Optional values

`src/script/flow/expr.rs`, `src/script/flow/stmt.rs`. The checker marks every member access or call that
may not run (`FileTables::guarded`); for one, the compiler collects what it tests (the `x` of
each `x?` before `.` or among the arguments, and the optional a read reads through) and
lowers each to a presence test:
- an `Entity?` (an id score): the selector finds it, `as @e[tag=<ns>.known] if score @s
  <ns>.eid = <id>` (the same test that runs commands on it; id 0, none, matches nothing);
- `player`: `if entity @s[type=minecraft:player]` (a frame resumed after its player left runs
  as the marker, so this fails);
- an optional number: its "set" score; `none`: never; anything else known at compile time:
  always (a constant test is folded: never there skips the statement with a comment).

A **call statement** (`by?.effect(...)`, `mark(by?)`) compiles like an `if` around it: the
call goes into a block of its own, run when the tests hold, so a call that waits still resumes the
rest. A **value** (`by.health`, `player?.holds(x)`) is
an optional number: its presence and its value. It works with `x ?? d` (`d` computed only when `x`
is none), `x == none` / `x != none`, `x == 3` (equal only when there), as a
condition (`if by.alive`: present and true), and in a `let` (`let h = by.health;` keeps the
value and a `<name>.set` score, saved on the frame like any local). The **type** decides that
a `let` is held this way, not the value it starts with: `let x: int? = 5;` has both scores, so
`x ?? 7`, `x != none`, `x = none;` and `x = y;` work on it like on any other. A param `n: int?`
is the same two scores (an argument left out is none). Two optional numbers are equal when both
are there with one value, or neither is. Where the checker narrowed it, its value is used
directly. `??` and `== none` on a value that is always there are decided when the map is
compiled. Text, elements and lists that may be none at runtime aren't supported, nor are a state
or a function's result that may be none, or a handler's param (a warning, like other unsupported
values).

## Statements and continuations

`src/script/flow/` (docs/proposals/script-ir.md). Every function, and every value the runtime
machinery computes from state, is built as an **IR**: *registers* (compiler-internal variables,
named only when printed) and *blocks* (ops that always run start to end, with a jump, a branch, a
return or a wait only at the end). The ops: `Set`, `Math` (add ... rem, `real * real`, `real /
real`), `Cmp`, `Not`, `And`, `Or`, `Select` (of operands without effects), `Load` (a state or a score
the runtime sets), `Store` (a state: the link pass adds what watches it), `Draw`, `Chance`, `Test`
and `Query` (checks of the world), `Take`, `Call` (a function that never waits), `Start` (`fork`,
`emit`, a handler), `Run` (a built-in's commands, with operands in them), `Text`, `Each` (a
sub-routine run as each entity a selector finds). Block ends: `Jump`, `Branch`, `Return`, `Wait`
(ticks, retry, a call that waits, `parallel`), `Leave`, `JumpAs` (going on as another player).
`rmlc` has no IR printer of its own yet; the comments in the output name each statement.

- **Building** (`flow::stmt`, `flow::expr`): strictly left to right, each name read where it is
  reached (a `Load` there), each call made there: `x += f()` is exactly `x = x + f()`, a text
  shows each value as it is when reached, arguments are computed in the order they are written
  (defaults after). `&&`, `||`, `??`, `if` and `|` compute only the side they need: a side whose
  ops have no effect is computed as it stands (both sides, one op combining them), a side with
  effects (a call, a take, a draw) gets blocks of its own. Constants fold with the evaluator's
  own operators. A statement the runtime can't do is a warning, and what was built for it is
  taken back.
- **The call graph** (`flow::link`) is read off the IR once every unit is built: calls, starts,
  and the `when` blocks a store wakes. It says which calls can come back to the function making
  them, and which run a call that waits in place (after which only what is saved survives).
- **Liveness** (`flow::live`) decides what a frame saves over a wait (what is live where the call
  goes on), which registers must outlive a call (a score of the function's own), and what goes on
  the stack (`<ns>:rt stack`) around a call that can come back or runs a waiting call in place.
- **Printing** (`flow::print`): a block is a function ending in `return`, so `return run function
  X` (a jump) ends the caller with X's result (verified on the 26.3 server); a block reached by one
  plain jump is written into the one before; the `then` side of an `if` without `else` runs with
  `execute if ... run function` and falls through (one command: `execute if ... run <it>`). A
  bool made right where it is used is fused into the `execute` using it (`execute if score #x
  matches 4.. run ...`; `!holds` turns its test round). A state read once, with nothing that could
  change it before it is used, is read from its own score. Registers get scores: a local
  `#<fn>.<name>`, a temporary `#t<n>`, or `#<fn>.#t<n>` when it must outlive a call.
- `if`, `while` and `for i in a..b` (bounds computed once) are blocks and branches; a `for` over
  elements known when compiled is unrolled. A loop without a `wait` runs within one tick (the
  game stops a runaway function after 65 536 commands).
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
- `fork f();`, `emit` and events start `f` without waiting for it: it runs at once, up to its
  first wait (docs/proposals/script-ir.md, "Rulings"), then the starter goes on.
- `parallel { a; b; }`: each statement is a branch on a frame of its own, with a copy of the
  function's variables (a branch can read them; changing one is a warning, the change would be
  lost; so is `return` in a branch); the function resumes when every branch has ended. When the
  function can't wait, the statements just run one after another.
- `emit x(v);`: see Events.
- `speaker: "line";` (dialogue) sends the line in chat to every player within 32 blocks of the
  speaker (`[speaker name]: line`; the speaker is a ref, an id, a local or function param, or a param of the
  component (`witness: ref Entity`); the name is the element's `name`, or that of the entity its component is
  around, else how the line calls it; a quoted
  speaker name speaks from the component's position), then waits for it to be read: half a
  second plus 4/5 of a tick per character (25 characters a second), at most eight seconds; a
  100-character line waits 4.5 s (`stmt::read_ticks`; before the first play-test it was one
  second plus a tick per character, at most ten).
- `choose { ... }`: see Choices.
- `let x = e;` gives `x` a register (`#<fn>.x`); a `let` of an element or of constant text is
  known at compile time instead. Every further local or loop variable called `x` in the function
  has one of its own (`#<fn>.x-2`, also after a param `x`), so an inner block's `x` never changes
  the outer one.
- Assignments: `=`, `+=`, `-=` to state or `let`s.

**Functions that come back to themselves** (recursion, or through a `when` or an `emit`) follow
their policy, `concurrent` when they have none (docs/proposals/script-ir.md, "Decisions"; `flow::policy`). `concurrent`: every call
has its own variables: whoever makes a call that can come back saves what it still needs on the
stack. A function that never waits and comes back to itself with another policy gets a wrapper:
`exclusive` ignores the inner call; `queued` puts its arguments in line and runs it when the running
call ends, before that one's caller goes on; `restarting` stops the running call there and then,
with the calls it waits for, once the new call has run: every function of the stopped call's
*chain* returns at once (a chain: a call and what it calls; a start begins a new one, so what was
only started goes on). One with a result can only be `concurrent` (an error).

## Frames

Calls run truly concurrently, like coroutines, unless their function's policy says otherwise
(LANGUAGE.md §10): each has its own locals and its own `player`. `src/script/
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
policy, summons the frame and runs its first piece there and then (`.frame` ends in `.resume`):
a start runs in place, up to its first wait (docs/proposals/script-ir.md, "Rulings"). The code
that started it saved what it still needs on the stack: the piece runs with the function's scores.
**Ready frames** (a caller whose callee ended, the next in a `queued` line, `parallel` branches;
tag `<ns>.new`, `wake` 0) run once the outermost piece is done, oldest first (lowest id; `sys/
frame/drain`, one at a time): the dispatcher drains after each frame, and so do the functions run
from outside any call (a click, `on start`, the public `<fn>`).

**The dispatcher** (`<ns>:sys/frames`, from the tick function while `#sys.frames` > 0) reads the
game time and resumes each frame whose `wake` has come, once per tick (one selector; a frame
re-checks `wake` before it runs, since an earlier one may have changed it, so it doesn't matter
whether `execute` tests the condition for every frame before running any).

**Policies**, per function, handler or `when` block of a component instance (whatever elements its
calls were given; a `when` in a `for` member is a block per element; frames tagged `<ns>.u.<function path>`):
- `concurrent fn`: nothing to do: every call gets a frame.
- `exclusive fn`: a call while one runs is ignored; a caller waiting for it goes on at once.
- `queued fn`: while one runs, a new frame waits in line (tag `<ns>.q`, no `wake`); when a call
  ends, the oldest in line (lowest id) is due.
- `restarting fn`: a new call first cancels the running one: its frame and every frame it waits
  for (callees, `parallel` branches, recursively). A caller waiting for the cancelled call goes
  on as if it had ended. A call cancelled while its own piece runs (it restarted itself) stops
  there and then: `.resume` gives each piece a chain of its own (`<ns>.chain` on the frame while
  it runs), and cancelling a running frame cuts that chain (`sys/frame/cut`; cuts nest, a stack
  of them in `<ns>:rt cuts`).
- `exclusive` and `queued` lock: a frame of one, and every frame it waits for, is tagged
  `<ns>.lock`, and a question asked there is shown again to whoever calls the locking function
  meanwhile (see Choices).
- The checker wants a policy on whatever can wait, and warns about one on what neither waits nor comes back to
  itself (`check::reentry`, the same graph as `flow::link`, per component); code that comes back without waiting
  needs none (it runs `concurrent`), but one with a result can only be `concurrent`.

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

## The first load

"On load" means **once the world is there** (user, 2026-12-05). Frames live in the spawn chunk, which the load
function force-loads, but on a world's very first load, and whenever the server starts, the load function runs
before any chunk is there: `execute if loaded` fails and `@e` doesn't find the saved frames, nor reliably the ones it
summons (minecraft-tech.md, "A world's very first load"). A `when` that holds on load and starts a call that waits would
then miss its policy (an `exclusive` one runs twice, a `restarting` one doesn't cancel), a callee ending on load wouldn't
wake its caller.

So what the load *starts* runs once the frames' chunk is loaded: the `when` blocks' remembered values and checks (so the
blocks that hold on load and the calls they start), the inventory poll's first run and the timers (whose jobs may start
calls) go into `<ns>:sys/boot` (`Compiler::boot`; `Compiler::first_load` in `frames.rs`). The load function sets `#sys.boot` and
calls `sys/boot/try`, which runs `sys/boot` at once if the spawn chunk is loaded (a `/reload`: no delay, the same as
before), else schedules itself for the next tick (a scheduled function runs between ticks, as `/reload` does, so the
calls it starts count their waits as if the world had been loaded just then). Until `sys/boot` has run, the runtime's
part of the tick function returns at once (no dispatcher, no `on start`, no joins). What the load *sets up* doesn't
wait: objectives, the initial state (scores need no chunk), the frames' chunk.

Measured on the 26.3 server: a new world runs `sys/boot` at game time 14 (14 ticks after the load), a saved world started
again at its second tick. It is `if loaded` that counts: on a server start a marker summoned on load is found at once, but
the saved frames only from the tick `if loaded` holds. A map without frames needs no chunk: `sys/boot`'s lines go at the
end of the load function. (Entities and blocks elsewhere wait for their own chunks: reactive entities, spawners and
`box` writes have their own sweeps.)

Tests: the safety net plays every program after a `/reload` and after a first load (`judge::Load`; in the simulator the
chunks come three ticks later, `Sim::first_load`); `tests/scripts/exclusive_on_first_load.rml` and
`restarting_on_first_load.rml` are the backlog's shrunk examples; `scripts/smoke-test.sh --map tests/maps/first_load.rml`
(below) checks both on the server.

## Reactive entities

An `{% if %}` whose condition reads runtime state (LANGUAGE.md §9) becomes a `Switch` with every
case (docs/EXPANSION.md); layout reserves room for its largest case and draws the initial one
(docs/LAYOUT.md, "Reactive footprints"). `crate::switches` places every other case in the same
room (`layout::switch_cases`: the cases the main layout measured, with building attachments,
turned and settled with the switch; the initial case is the layout's own children), and lists
the entities in each. `src/script/reactive.rs` makes them come and go:

- Each switch with entities has `#<switch path>.shown` (the case whose entities are in the
  world; the number of cases for "none") and `#<switch path>.want` in `<ns>.state`. The load
  function sets `shown` to the initial case if it has no value yet, then runs the update.
- `<switch path>.update` computes `want` (the first case whose condition holds). Every
  assignment to a score a condition reads calls it, as `when` checks are called; a condition
  reading inventories is checked after inventory changes (`sys/poll`, see "Watching
  inventories").
- If `want` differs from `shown` and every chunk the switch's entities stand in is loaded
  (`execute in minecraft:overworld if loaded ...`, one block per chunk), `<switch path>.apply`
  sets `shown`, removes every entity tagged `<ns>.case.<switch path with dots>` (moved 1000
  blocks down, below the world, then `kill`ed, so neither the death puff nor its loot shows; a
  boss bar of one of them is shown to nobody until its mob is back) and
  summons the entities and click boxes of the case now shown, each under `execute if score
  #<s>.shown ... matches <case>` for every switch around it (switches nest: an entity exists
  while each enclosing switch shows its case). Otherwise the switch is marked pending
  (`#<switch>.pending`) and `<ns>:sys/reactive/retry` runs the pending updates again every 20
  ticks (armed through `sys/reactive/retry.arm` at its own tick, see "Timers"), until the chunks
  load. Nothing runs per tick.
- Entities of the initial case are written into the world by realize with the same tags; summoned
  ones are built by the same function (`realize::make_entity`: name, `ai`, equipment, offers),
  without a UUID (the game gives a fresh one); an entity with re-applied values (its name, data,
  equipment) is then written in the look the state gives now ("Re-applied values at runtime").
- Blocks in cases change too (next section). A click box on a block in a case comes and goes
  with the case, as an entity's does.
- What a condition reads is watched through its sources ("Reactive sources"): state, inventories,
  an entity's `alive` and `health`, who is in a place, pure functions. Anything else is an error.

Cost: nothing per tick. A change costs the conditions, one `kill @e[tag=...]` (it scans every
loaded entity once) and one `summon` per entity of the new case. **Unverified**: an entity saved
in a chunk whose blocks are loaded but whose entities haven't been loaded yet (entity sections
load asynchronously) isn't seen by `kill`, so a change at that moment could leave the old entity
behind until the next change; the smoke test keeps every chunk loaded, so it can't show this.

## Reactive blocks

Blocks change with the state too (LANGUAGE.md §9): the blocks in the cases of a reactive
`{% if %}`, and the blocks of a **reactive build**, a `build` whose params or properties read
runtime true/false or enum state (`<lamp_column lit={burning}/>`, a build reading an inherited
property that depends on such state; "What a build may read" below). Each of these is a *unit*: an outermost switch with blocks in a case
(`Switches::blocks`), or a reactive build outside every switch (`Switches::builds`).

**At compile time** (`crate::realize`, `crate::swaps`). The build stage runs a reactive build
once per combination of its reads (at most 16 variants; `build::Variants`); the
switch's cases are placed in their reserved room (`Switches::list[i].placed`). Realize draws
each unit's initial variant in the world as usual, noting every position it writes and what was
there before; then draws every other variant in the same place (no entities, nothing
reported), notes its cells, and puts the initial world back. Positions something drawn later
covers are dropped. `swaps::diff` keeps the positions where some variant differs from the
initial world and numbers the distinct *results* (variants that look alike share one; a unit
whose variants all look alike changes nothing and is left out). For every (result, chunk
column) the datapack gets a structure template `<ns>:swap/<unit path>/<result>.c<x>_<z>`
listing every changed position of that chunk with the result's block, air included
(`version::structure`). Placing a result's templates gives that result's world from any other,
in any order. Realize puts a marker entity (`<ns>.swap.<unit>` and `<ns>.swap.<unit>.c<x>_<z>`)
at each piece's lowest corner.

**At runtime** (`script::reactive`). Each unit has `#<unit>.want` and `#<unit>.blocks` (the
variant its chunks should show; set to the initial one on first load). A switch's variant is
its case (the number of cases for "none"), a build's a mixed-radix number over its reads
(`build::Variants`: read 0 is the lowest digit; a true/false read's digit is 1 when true, an
enum's the index of its value; each digit is worth the product of the sizes before it; with
only true/false reads, bit `i` is read `i`). Its update adds each digit's worth for the
condition that holds (an enum: one `execute if` per value but the first).
The unit's `update` is a watcher of the scores it reads, like a switch's (for a switch it is the
same update that changes its entities). When `want` differs from `blocks`, `<unit>.place` sets
`blocks` and runs `<unit>.blocks`: every marker of the unit that is loaded runs `<unit>.chunk`,
which (unless the marker's own score already says it shows that variant; a marker seen for the
first time shows the initial one) places its piece's template for the variant with
`place template ... strict` and notes the variant on the marker. Markers are only found while
their chunk is loaded, so a chunk far away keeps its old blocks: the unit is pending
(`#<unit>.bpending`) and `sys/reactive/retry` runs `<unit>.blocks` again every 20 ticks until
every marker shows the variant. Nothing is forceloaded. A template reaching its chunk's last
column needs the next chunk loaded too (the game checks one past the far corner), so such a
piece also waits for `execute if loaded` on those chunks. Entities and blocks of one switch
change in the same update: blocks at once where loaded, entities once all their chunks are.

`strict` sets the blocks without block or shape updates [JAR, minecraft-tech.md §24]: water
next to a changed block never starts to flow, and the blocks keep exactly the states the
compiler drew, as in the initial world (fences and stairs are drawn connected by the compiler,
not by the game). Light is still updated.

A unit's blocks should keep the look they were placed with, so the compiler warns when a unit places
unwaxed copper (`swaps::weathering`): random ticks age it (`copper_bulb[lit=true]` becomes
`exposed_copper_bulb[lit=true]`, about once in 27 minutes, in forceloaded chunks too), and the
next change puts a fresh block beside aged ones. The waxed twin looks the same and never ages
(minecraft-tech.md §31). The gallery's `bulb` was unwaxed and its smoke check failed about once in
ten runs, whenever the bulb aged in the minute or two between its swap and the check;
`tests/maps/weathering_probe.rml` makes the ageing certain ("Testing").

**Waterlogging.** `place template` always applies waterlogging (the command can't turn it
off) [JAR, minecraft-tech.md §24]: a waterloggable block it places dry comes out
*waterlogged* if the block it replaced held water, or if a water source it didn't place stands
above or beside it. So draining the Great Hall left the cistern's steps waterlogged (they
were, flooded), and their water flowed out and flooded the hall again (play-test). The
compiler finds every such block (`Swap::dry`: per look, the dry waterloggable blocks where
some look, or the world around the unit, has water at or beside them;
`version::structure::may_waterlog`), and the piece's look function (`<unit>.<piece>.r<look>`)
sets each of them again after the template with `setblock ... strict`, which sets exactly the
state given (same block, so a block entity stays). One command per such block per change: the
hall's 18 steps.

**Budget.** The build report lists every unit (`reactive if|build <path>: variants, looks,
blocks, chunks, templates`), and the env lines `SWAP_<i>`, `SWAP_<i>_AT` (its first changed
position), `SWAP_<i>_STATES` (that block in each look; the smoke test's `{swap:...}`) and
`SWAP_<i>_LOOK_<r>` (every changed block in look r with its whole state, as `if block`
conditions in parts of 64 separated by ` | `; the smoke test's `{swaplook:<suffix>:<r>}`). A
swap of more than 10 000 blocks is a warning (a change that size in one tick is expected to be a
visible hitch, rpg-runtime.md §4, not measured), more than 100 000 an error (ten times that,
and megabytes of templates: that is terrain shape or a whole area, which isn't reactive).

**Nested** (`Switches::dims`). Blocks in a switch inside another, and reactive builds inside a
switch, change on their own: the outermost switch's unit has **dimensions**, every switch
between it and such blocks (in tree order) and every reactive build inside it. The unit's
variant is a mixed-radix number: its own case is the lowest digit (cases + 1 values), then each
dimension's value (a switch's case, cases + 1; a build's variant, its number of variants) times the product of
the sizes before it. Realize draws every combination (`Realize::draw_combination`: a nested
switch draws the chosen case's children in its reserved room, a nested build the chosen box);
combinations that look alike (a nested switch whose case isn't shown) share one result, so
templates are written only per distinct look. At runtime each dimension keeps its own `#want`
(a nested switch's update, which also moves its entities; a nested build's `<build>.update`,
watching its reads), and every update of the unit or a dimension calls `<outer>.bupdate`, which
adds the digits into `#<outer>.bwant` (one `execute if score ... matches k` line per value) and
places it if it differs from `#blocks`. When several variants share a look (any unit where
that happens, e.g. a nested switch whose case isn't shown), `<unit>.blocks` first maps
`#blocks` to its look in `#<unit>.look`, and markers and pieces go by the look, so a change
between variants that look alike sweeps the markers but places no template. The dimensions' `#want`s are set to their initial values
first on load, so the first `bupdate` sees the initial variant and places nothing. A container, sign or lock in the unit (re-applied, below) goes by the outer switch's own
`#want`, since `#blocks` then numbers combinations (`Compiler::case_score`). **Cap:** a
unit is drawn in at most 64 variants (the limit `unit_variants`, `--limit`); dimensions are taken in tree order
while the product fits, and the rest change only with the outer switch (a warning: "too many
combinations"). Tests: `reactive_tests::nested_ifs_and_builds_in_an_if_change_on_their_own`
(each of the three changing alone, the variant numbers, the templates placed),
`each_combination_of_nested_ifs_and_builds_gives_that_states_world` (from the all-false world,
placing another initial state's variant gives that world block for block),
`a_unit_past_the_variant_cap_keeps_what_fits_and_warns`.

**What a build may read** (user, 2026-12-01; `build.rs`, `expand::interp`). A build is drawn
when the map is compiled, once per state it can be in, so it may read only runtime values with
a few known values:
- **true/false and enum state**, read directly or combined (`lit={burning}`,
  `lit={a && !b}`, `look={mood}`, `dark={mood == Mood.grim}`, `gloom={if cleansed {0.0} else
  {1.0}}`, which reads `cleansed`): one variant per combination of the values of the states
  read (at most 16).
- **Anything else is an error where the build uses it**: an `int` or `real` state, a value
  computed from one, even a true/false one (`lit={level > 0.5}`: no derived conditions, since
  recursion and state make them unsound), a function without an initial value. The error names
  what it reads and says "use an enum for a few states, or update the blocks with `box.set` from
  a handler" (no int variants: user). A runtime number the build gets but never uses is fine.
  **Not for a value a `when <value> changes` block writing the box watches** (user,
  2026-12-01): if the component has a `when ... changes` block that writes its box (`box.set`,
  `box.fill` or `box.clear`, in the block or in a function it calls, through any depth:
  `Checked::when_writes_box`), each runtime read of that block's value is **kept** by the
  component (`Checked::box_kept_reads`), and the build reads a kept read at its initial value,
  draws that look, and the block keeps the blocks up to date ("`box` at runtime" below). The
  match is by source: the build's `0..height` reads the state the param `height` is bound to,
  and so does `when height changes`. A read no such block watches is still the error, even if
  a handler or function writes the box (it was enough before), and so is a `when` turning true
  (`when height > 3 { ... }`), a `static when`, and a `when` in a `for` member. A value with no
  initial value (a function call) is still the error. **A param passed through**: the component
  that builds watches its own param (`when height changes`), which is reactive when the
  argument it was given is (`<column height={toggles + 1}/>`; a wrapper passing its own param
  on, `<column height={h}/>`, works the same: expansion resolves `h` to what the wrapper was
  given). The wrapper needs no `when` of its own.
- **`chance(...)` and `a~b` with a runtime argument** are errors in a build (in markup they are
  a compile-time draw compared at runtime, "Reactive sources"; a build's blocks can't follow
  that).
- **The draw check.** Every variant starts from the bags the initial run started from, and
  each random operator draws from its own stream (docs/EXPANSION.md, "Randomness"), so the
  blocks that don't depend on the state come out the same in every look exactly when every
  operator takes the same draws (count, and for each whether independent or from which bag) in
  every variant. The build stage notes the draws of each run (`Bags::record`) and compares
  them per operator; the first operator that differs is an error: "draws differ between looks
  of this reactive build: `chance(0.5)` draws differently with state `lit` of m = true than in
  the initial state; move the reactive part into a handler", with how (counts, or a different
  bag when a range's bounds follow the state). This catches a `chance` under `if lit`, a
  `chance(p)` whose `p` is 0 or 1 in one look (it takes no draw then) and draws in another, and
  `a~b` with state-dependent bounds. A build that draws first and lets the state choose only
  the blocks (`let roll = chance(0.5); if roll { box.set(..., if lit {...} else {...}) }`)
  passes. Tests: `build::reactive_read_tests`.

**Attachments** run as the same build job (`build::build_job`), by layout against their
building's shell (`build::attachment_builder`): kept reads, variants and the draw check work as
above, and claims that differ between variants are an error (the shell plans its windows once).
An attachment whose look differs between states keeps its looks in the plan
(`plan::Attached::looks`; one that only carries the state, an inherited property it doesn't use,
has none) and is **a reactive unit of its own**, keyed by its path, like a reactive build
(`Switches::builds`, or a `Dim::Build` of the switch around its building, hidden cases
included). It has no laid-out node: realize draws its looks at the shell's node
(`realize::Realizer::shell`): the shell drawn again in each look, the other attachments in their
initial ones, and the unit's cells are where that differs from the initial shell: its own
blocks, its footings, and the joins (fences, panes, stairs) whose shape depends on it. A cell
is one unit's only: the first attachment (in drawing order) that changes it keeps it (two
touching reactive attachments: a known limitation, docs/STRUCTURES.md "Attachments"). Up to
16 looks per attachment (the limit `build_variants`; more reads keep their initial value, a warning).
Its `box.pave`s follow only its initial look. A kept read works as in any build: the attachment's `when ... changes` block writes its
box at runtime (below, "Attachments"). docs/proposals/attachments-vs-builds.md, steps 4-6.

**Not done.** Entities in reactive builds don't exist (builds place blocks); BACKLOG,
"Reactive blocks".
**Needs a client:** whether a chunk can be visible to a player before its markers are loaded
(entity sections load separately); then the chunk shows its old blocks for up to a second.

## `box` at runtime

(User, 2026-12-01; LANGUAGE.md decision log, "`box` at runtime".) A build component's
handlers, functions and `when` blocks use the **same `box`** as its `build` (the name of the
build's `Box` param; the checker resolves it in the component's runtime code as
`NameRef::BuildBox`): `box.set(x, y, z, block, facing:, waterlogged:)`, `box.fill(x0, y0, z0,
x1, y1, z1, block)` and `box.clear(x, y, z)` (air) write the element's blocks while the game
runs. The escape hatch for what reactive builds can't do: a number of blocks that follows a
runtime number (a bridge growing by `n`), a gate opened by a handler.

```
component bridge(length: int = 1) -> Prop {
    fn build(box: Box) { for i in 0..length { box.set(0, 0, i, "oak_planks"); } }
    pub fn extend(by: int) {
        let i = 0;
        while i < by { box.set(0, 0, length + i, "oak_planks"); i += 1; }
    }
}
```

- **The frame** (`world::Frame` from `build::Builds::frame`, the mapping realize draws the build with): a local
  position goes through the build's reserved extent, the corner layout placed it at and its
  turn (a turn and a shift, so any local position maps, inside the extent or not). Block states
  turn with it (`version::block_states::rotate`), as in the initial world; `facing` and
  `waterlogged` work as in `build` (`expand::interp::shaped`, `waterlogged`). Builds placed in
  a case of a reactive `{% if %}` use the case's placement (a write lands whether the case is
  shown or not: the blocks are the map's).
- **Runtime arguments.** Coordinates known when compiled are written into the command;
  coordinates computed at runtime (state, params, loop counters, arithmetic) are computed into
  scores (the frame's shift and sign per axis) and passed to a macro. The **block, `facing` and
  `waterlogged` must be known when the map is compiled** (an error otherwise: "choose between
  blocks with `if`"); the block is written into the command (block states with runtime values
  would need a macro per property and a check that the state exists). A `fill` known when
  compiled is checked against the game's limit (`max_block_modifications`, 32768 blocks;
  `version::commands::FILL_LIMIT`); one computed at runtime that goes over it fails in game.
- **Not at runtime** (an error): the other helpers (`wall`, `roof`, `door`, `window`, `sign`,
  `footing`, `pave`, `mark`): they read the palette, weather, follow the ground or feed
  layout, all compile-time work. No weathering at runtime: `box.fill` writes exactly the block.
  A box handed to a function (`f(box)`) isn't followed (a warning, the call left out).
- **Attachments** (a build taking the building's shell, docs/STRUCTURES.md "Attachments"):
  their own `box` is the building's frame (`script::tree::Tree::add_frames` notes it for every
  attachment of every placed shell, hidden cases of a reactive `{% if %}` included), and
  `box.at(shell.mark("door")).set(...)` (also `fill`, `clear`) writes through that mark: the
  build's `shell` param names the shell in runtime code too (`NameRef::BuildShell`), the mark is
  picked as the build picked it (seeded by the building and the attachment's path, from the
  marks it was built against, `plan::Attached::shell`), and its turn turns the blocks as in the
  build. The mark's name must be known when the map is compiled (an error otherwise, "at
  runtime, `box.at` takes `shell.mark(name)` with a name known..."); `box.at(none)`, or a mark
  the building doesn't have, writes nothing. Write the mark inline: `let b = box.at(...)` in
  runtime code isn't followed. A `box.at(...)` write counts as writing the box for `when ...
  changes` (a kept read).
- **The writes** (`script::boxes`, `script::flow::boxes`). Each write is a compound
  `{x, y, z, b}` (a fill also `x2, y2, z2`) in world coordinates, appended to the queue `q` in
  storage `<ns>:box` (known values directly with `append value`; computed ones through `w`,
  `execute store result storage ... w.x int 1`, then `append from`), and then
  `sys/box/drain` runs: it moves the queue to `d` and `sys/box/next` takes each write in order
  and runs `sys/box/set` or `sys/box/fill` (macros) with it. Each writes if its chunk is loaded
  (`execute if loaded`; a fill checks the chunks of its four corners) and otherwise puts the
  write back on the queue. A queue left non-empty arms the reactive retry
  (`sys/reactive/retry`, every 20 ticks), which drains it again; the load function re-arms it
  if the server stopped with writes waiting. **Order is kept**: writes to one block wait in the
  same chunk, so a later write never lands before an earlier one. `setblock` and `fill` run
  with block updates (not `strict`): neighbours react as to a player's change (fences
  disconnect from an opened gate, water flows into a gap).
- **Ownership**: `box` writes change map-owned blocks only, which reactivity may always change
  ("Where reactive `{% if %}` works").
- **Reactive builds and `box` writes** together: a reactive build's swap (its templates) and
  a handler's writes are independent; the last one to run stands where they overlap.

Cost: nothing per tick; a write costs its coordinate arithmetic and about ten commands (the
queue and the macro); a waiting write, one `if loaded` per second until its chunk loads.
A build that reads a runtime number keeps its blocks following it from a `when <value>
changes` block ("What a build may read"): the bridge's `when length changes` lays the planks
past what it has built.

Tests: `script::box_tests` (a bridge's `when length changes` extending it by a runtime number,
turned builds writing the cells and turned states realize drew, a write waiting for its chunk
and keeping its order, the build-read error suppressed only by a `when ... changes` on that
value writing the box, directly or through a function, the errors) and the reactive probe's
gate and column (`reactive_tests::reactive_probe_runs_like_the_smoke_test_expects`, and the
smoke test's `{pos:probe_gate}`, `{pos:probe_column}`).

## Where reactive `{% if %}` works

**Ownership** (user, 2026-12-01): reactivity applies to what the map still owns, never to what a
player has been given. The map's: blocks, signs, placed entities' names and settings, a mob's
worn gear (until it drops), items still in a container. A player's: anything in their
inventory, an item they dropped, a mob's drop once it lies on the ground; reactivity never
touches these (taking X out of a chest makes it the player's, and a later flip never removes
it). Only a deliberate script action (`take`) takes something from a player. New sinks follow
this rule.

**The rule** (user, 2026-11-30; LANGUAGE.md decision log, "reactivity"): `{% %}` and values are
evaluated when the map is compiled. If an `{% if %}` condition, or any value, depends on runtime
state (state, a `let`, `party`...; LANGUAGE.md §9), the place it writes to must be able to
change at runtime; if it can't, that is a compile error. A condition known when compiled works
everywhere. A plain runtime value in a place that can't update (`name="Lamp {count}"` on an
item given by a script) is an error too, not a frozen initial value.

**Sinks.** Every place a value is written declares a *sink* (`crate::check::places`), and both
the checker (a value reading state directly) and expansion (one reaching the place through a
param, `crate::expand::places`) ask it:

- **whole**: the whole thing is replaced: blocks (swapped, "Reactive blocks"), entities (removed
  and summoned, "Reactive entities"), a whole container, pickup or spawner.
- **re-apply**: a command rewrites the current value when what it reads changes, and when its
  target loads (`script::sinks`, below).
- **display**: text shown at runtime, decided when it is shown (Text).
- **decided**: decided at a moment at runtime: a drop at the death, a pickup's items at the
  click, a spawner's slot at each spawn.
- **fixed**: written once; a runtime value there is an error.

An item takes the sink of where it is: in an entity's equipment it is rewritten with the
equipment, in a container with the contents, in a drop or a pickup it is decided then; given by
a script, in a trade, or in an item component's own markup it is a stack made once. Walking the
markup, each element is in a *context* (`places::Ctx`: the world, an entity, its equipment, a
container, a drop, a pickup, a spawner, a trade, an item) that gives the sink of each child and
attribute. A user component's params aren't places (their values flow on and are judged where
they land), nor are inherited properties.

| Where | Sink |
|---|---|
| markup that becomes blocks (areas, rooms, buildings, props) | whole: replaced |
| a whole entity, container, pickup or spawner | whole: replaced |
| an entity's `name` | re-apply: rewritten when it changes and when loaded |
| an entity's `silent`, `baby`, `sitting`, `variant` | re-apply: rewritten when it changes and when loaded |
| an entity's `ai`, `invulnerable`, `max_health`, `scale`, `knockback_resistance`, `speed`, `effects` (each on its own) | re-apply: rewritten when it changes and when loaded |
| an entity's equipment (`head={<x/>}` or `slot=` items, and everything in them) | re-apply: rewritten when it changes and when loaded |
| a building's `sign` | re-apply: rewritten when it changes and when loaded |
| a container's contents (and everything in its items) | re-apply: rewritten when it changes and when loaded |
| an entity's `<drop>`s and their items | decided at the death |
| a `<pickup>`'s items | decided at the click |
| a `<spawner>`'s slots (which entity each makes) | decided at each spawn |
| text in runtime code (chat, titles, the action bar, dialogue) | display: decided when shown |
| an item given by a script, or an item component's own markup | fixed: **error** |
| a villager's `<trade>`s | fixed: **error** |
| an entity's other settings (`tick`, `bossbar`, `profession`, `dormant`...) | fixed: **error** |
| a container's `locked` | re-apply: rewritten when it changes and when loaded |
| a lever's `powered`; a door's, trapdoor's or fence gate's `open` | re-apply: rewritten when it changes and when loaded |
| a block's other settings (`loot`) | fixed: **error** |
| an area's `fog` and `dark` (any number: rounded to steps) | re-apply: rewritten when it changes and when loaded |
| a native element's settings (layout, `<spawner respawn>`, `<drop chance>`...) | fixed: **error** |

(The table is tested against `places::table()`; adding a place means declaring its sink there.)
`build` functions (`Box.sign(<text>...</text>)`) see runtime `bool`s through variants (reactive
builds, "Reactive blocks"); `{% %}` appear only in markup and `<text>`, so a default holding a
runtime value lands in one of the places above and is judged there; std is ordinary code.

**The error** is one wording for every fixed place: "`` `<emerald>`'s `name` `` can't change once
its stack is made; this value depends on runtime state: the state `lit`", with what to do
instead (an `{% if %}` around the whole entity or block, a param, one item per case given from a
script). An `{% if %}` among an entity's children is judged by what it holds: equipment (a `slot`
item, directly in the `{% if %}` or in a `<group slot="mainhand">`) is re-applied, a `<drop>` is
decided at the death, a `<trade>` is fixed. Equipment written as an attribute is the slot child
(user, 2026-12-01; docs/EXPANSION.md, "Element-typed params of native elements"):
`mainhand={if lit {<torch/>} else {<stick/>}}` is the `{% if lit %}` around two `slot="mainhand"`
items, re-applied alike. An item component filling a slot is equipment whatever its root is
(`<blade sharp={lit} slot="mainhand"/>`, `blade` rooted in an `{% if sharp %}`). (`slot=` inside an `{% if %}` or `{% pick %}` is
allowed when every branch yields at most one element for that slot; docs/CHECKER.md, "Content
model".)

**What a re-applied or decided value may be.** It follows the state by choosing between values
known when compiled: reactive `{% if %}`s, `if` choices, a runtime `bool` (`silent={!awake}`),
an enum shown as it is (`name="Guard ({mood})"`, below). Each such choice is a *decision* (`reactive::Decisions`); every combination of their outcomes is
one *look*, computed at compile time by running the same code as the initial world
(`realize::make_entity`, `items::stack`, the sign's lines) with the choices taken as given
(`Initial::forced`). At most 16 looks per place (an error beyond). A place that is re-applied
with a whole value may also **show a runtime whole number** (below, "Numbers"): an entity's
name, its equipment, a sign, a container's items (`name="Guard {hp}"`, `count={n}`). Anywhere
else a runtime number (`max_health={hp}`, a drop's `count={n}`), and anywhere a runtime real or
text read from state, is a "not yet" error (`places::no_numbers`, `places::not_yet`).

**Enums shown** (user, 2026-12-02). An enum value shown in a re-applied value (an entity's name,
a sign, an item's name in equipment or a container) is a decision of its own with one outcome per
variant, by the re-apply logic's own means (`reactive::Decision::shown`): its conditions are
`mood == Mood.calm`, `mood == Mood.wary`... (all but the last variant; none holding is the
last), and each look takes the read as that variant (`Initial::forced`), so the text of each
look is made at compile time like any other. Build looks and switches are separate mechanisms
and unchanged. The variants come from the checker (`Initial::set_enums`, in `compile`); the sink
check in expansion, which has none, accepts an enum shown. An enum counts toward the 16 looks
(its variant count).

### Re-applied values at runtime

`src/script/sinks.rs`. Each re-applied target has `#<key>.rwant` (the look its decisions give
now) and `#<key>.rshown` (the look applied) in `<ns>.state`, `<key>` being the element's path
(and `.<field>` for an entity's fields, below). Its `<key>.rupdate` computes the look from the
decisions' conditions (each decision's outcome times its radix) and the numbers it shows; it
is a watcher of every score they read, like a switch's update (called by assignments, or after
inventory changes for reads of inventories); when the look or a number differs from what was
applied, it notes them and runs `<key>.rapply`. The load function sets `rshown` to the initial
look if it has none, then runs the update.

- **Entities: each field on its own, last writer wins** (user, 2026-11-30). An entity's
  re-applied fields are its `name`, `silent`, `baby`, `sitting`, `variant`, `ai`,
  `invulnerable`, `max_health`, `scale`, `knockback_resistance`, `speed`, `effects` and each
  equipment slot. Each field's decisions are its own (an attribute's value; for a slot, the
  reactive `{% if %}`s holding an element for it and those elements' values); fields with the
  same decisions form one target (`<path>.<first field>`), so **a field is written only when
  its own inputs change**. As on the web (CSS and script both write `style`), the markup and
  scripts write the same entity and the later write stands: a script's `wake()` holds until the
  markup's `ai` condition actually flips, an unrelated change (the name) never touches the AI.
  Every field is written with its own command, never a whole list that would clobber what
  something else wrote: `data merge entity @s {Key:...}` for one key (`CustomName`, `Silent`,
  `NoAI`, `Invulnerable`, `Age`...), `attribute @s <attr> base set <v>` (or `base reset` in a
  look without it) for `max_health` (keeping the share of health left: 4 of 8 becomes 8 of 16,
  below), `scale` and `knockback_resistance`, the speed modifier by its own id
  (`modifier remove`, then `modifier add` unless 1.0), `effect clear @s <id>` then `effect give`
  for each effect whose settings differ between looks (effects that don't differ, and effects
  scripts gave, are left alone), `item replace entity @s <slot>` per slot. `rapply` runs
  `<key>.rone` as every loaded entity of the element whose own `<ns>.look.<field>` score isn't
  the target's generation (`#<key>.rgen`, counted up at each change); `rone` writes the look and
  notes the generation. An entity made later (a reactive `{% if %}` bringing it back, a
  spawner's mob, `spawn_near`) runs `<path>.rall` right after it is made: each target whose look
  isn't the initial one (or that shows numbers). A `dormant` mob made later keeps its own
  `ai`/`invulnerable` until `wake()`; `wake()` writes them as the markup gives them now, and the
  speed setup of a reactive `speed` writes the current look too.
  **A re-applied `max_health` keeps the share of health left** (user, 2026-12-01: 4 of 8
  becomes 8 of 16, not healed to full; `cmd::max_health_keeping_share`): as the entity, its
  `Health` (hundredths) and maximum (`attribute ... get 10`, with modifiers) go into scratch
  scores, the base is set (or reset), the new maximum is read the same way, and `Health` is
  stored as health * new / old (`store result entity @s Health float 0.01`; tenths keep the
  product within 32 bits). A living mob keeps at least a hundredth; a dying one isn't written.
  Its boss bar's maximum follows (`store result bossbar ... max run attribute ... get 100`).
  A mob made later at full health stays full. `set_max_health(n)` (a script) still heals to full.
- **Containers: element by element** (user, 2026-11-30; `sinks::container_plan`). Each item
  element in a reactive container whose presence or values change is a small state machine,
  `#<path>.e<i>` (0: absent, else the variant its stacks show): when it appears its stack is put
  in with `loot insert <pos> loot <ns>:sink/<element>/<variant>` (one loot table per variant,
  `version::loot`), which fills the first free slots (and partial stacks of the same item);
  when it goes, only its stacks still in the container are removed (`data remove block <pos>
  Items[{components:{"minecraft:custom_data":{rml:{src:"<element>"}}}}]`); when its values
  change while present, its stacks are rewritten in place (`data modify ... Items[{...}]
  .components set value`, and `.count`). Removals run before insertions, so a slot freed is
  the one filled. **Only those elements' stacks carry the source tag** (`custom_data`
  `rml.src`, also in the initial world): items whose presence and values never change,
  non-reactive containers, items scripts give, drops and pickups stay untagged and stack as
  usual (a tagged stack doesn't stack with an untagged one of the same item: the price, paid
  only where reactivity needs it). **What players do is left alone**: items they took stay
  taken (a removal finds nothing; an element present all along isn't put back), items they
  added or moved aren't touched (untagged, or no longer in the container). **A full
  container**: `loot insert` puts in what fits and drops the rest [JAR `LootCommand`;
  unverified on the server], so an element appearing in a full container is lost until it
  goes and comes back. A container in a reactive `{% if %}` is written only while that switch's
  blocks show its case (`#<switch>.blocks`); when the case comes back its template puts back
  the initial contents, so the switch's `place` resets the container's elements and `rshown`
  to the initial look (and its numbers) and runs its update.
- **Signs**: `data merge block <pos> {front_text:..., back_text:...}`, the lines wrapped at
  compile time per look. Realize reports where each building's sign went
  (`Realized::signs`); the block functions are written after realize.

**Numbers** (user, 2026-11-30). A runtime whole number shown as it is (`name="Guard {hp}"`, a
sign "Lamps lit: {n}", an item's `count={n}`) is a *number* of its place
(`Decisions::numbers`): in every look it is the macro argument `$(n<k>)`. Its update computes
each number into `#<key>.rn<k>` and applies when one differs from the applied `#<key>.rs<k>`
(unset on the first load, so the first load writes them once); `rapply` copies the applied
values into storage `<ns>:sinks` at `"<key>".n<k>` (`execute store result storage ...`) and
runs the writer as a macro function (`function ... with storage <ns>:sinks "<key>"`; its lines
using an argument start with `$`). A count is kept within 1..64, as a written one is
(`"<key>".c<k>`, `#<key>.rc<k>`); in a container it is stored into the stacks directly
(`execute store result block <pos> Items[{...}].count int 1`). Text interpolating a runtime
value evaluates for the initial world (the number as text).

**Unloaded targets catch up.** A target whose chunk isn't loaded can't be written: `rapply` ends
by checking the target's anchors (the chunk of each placed entity, spawner, container or sign;
`execute if loaded`) and, unless all are loaded, marks the target pending (`#<key>.rpending`)
and arms `sys/reactive/retry` (every 20 ticks while anything is pending, as for switches),
which runs `rapply` again. So an entity standing in an unloaded chunk is rewritten as soon as its
chunk loads (within a second). **Limit**: an entity with AI that wandered out of its anchor
chunk into one that isn't loaded is missed until the next change.

Cost: nothing per tick while nothing changes (no new tick or poll function; the retry runs only
while something is pending). A change costs, per target that reads the changed score, its
conditions and numbers, one selector over the loaded entities (an entity target) or one
`if loaded` and a few score checks per element (a container), and the commands of the one look
written; a pending target, one `if loaded` per anchor every second until they load. Splitting
an entity into field targets costs one more selector per target only when several of its
fields change at once (fields with the same inputs share one target). The first load writes
each target that shows numbers once.

### Decided at runtime

- **Drops** (decided at the death): the dying entity's `died` function computes the look of the
  decisions among its `<drop>`s (the reactive `{% if %}`s around and inside them) and runs that
  look's drops (each under `execute if score ... matches <look>`).
- **Pickups** (decided at the click): the click function gives the items of the look the state
  shows then. The item display shows the initial look's first item.
- **Spawner slots** (decided at each spawn): each slot of a spawner is the i-th entity of the
  look its reactive `{% if %}`s give (`<spawner>{% if alarm %}<zombie/>{% else %}<skeleton/>
  {% endif %}</spawner>` has one slot, a zombie or a skeleton); filling it (first time, respawn)
  computes the look and summons that look's entity. A slot is empty while none of its entities
  is alive (any look's).

Not done (BACKLOG.md, "Reactive sinks"): numbers in entity settings, drops and pickups, and
every other place that could be rewritten at runtime (trades, `tick`/`bossbar`/`profession`,
block settings, item components' own markup...).

**`{% for %}`** is unrolled when the map is compiled everywhere: in markup and in `<text>`, in
markup and in runtime code. A range or list reading runtime state is a checker error ("`{% for
%}` is unrolled when the map is compiled, but this reads the state `n`") where the read is
direct (before, in runtime code, it was a warning and the statement was left out), and an
expansion error in markup where it comes through a param (in runtime code that stays a
warning, the statement left out).

**`{% pick %}`** is always drawn when the map is compiled: its weights are literal numbers (the
grammar allows nothing else), markup picks draw from the expression's shuffle bag in expansion
(`markup::pick_node`, `eval::eval_text`), and a pick in `<text>` in runtime code draws once per
compiled function (`flow::expr`'s `text_nodes`), never at runtime (a runtime draw would flicker, as a
structure would).

## Reactive sources

(User, 2026-11-30, the counterpart of the sinks; LANGUAGE.md decision log, "reactive sources".)
A value that follows the state (a reactive `{% if %}`, a reactive build, a re-applied value, a
`when` value) is computed again when something it reads changes. Every readable thing declares
a **source kind** saying how its changes are observed, and the value watches the union of its
sources (`script::sources`: found in its lowered IR, `Compiler::observe`; each IR leaf that
checks the world says how it is seen, `flow::Seen`):

| Reads | Source | Noticed by |
|---|---|---|
| component state, quest progress (`#q.started`) | `Score` | every assignment calls the score's watchers |
| `party.has(x)`, `party.count(x)` (and `player.has/count`) | `Items` | `sys/poll` after an `inventory_changed` ("Watching inventories") |
| `x.alive` of an element's only entity | `Score` (`#<element>.dead`) | the health poll's death (`<element>.died`) and a reactive `{% if %}` bringing it back (`<element>.back`) call the watchers |
| `valve.powered`, `hatch.open` of a block | `Score` | the click on the block, scripts and the value it follows ("Blocks with a state of their own") |
| `x.health` of an element's only entity | `Health` | the health poll (`sys/ent/watch`, every 5 ticks) calls `<element>.health` when the health differs from the last poll's (or is seen the first time) |
| `party.inside(x).size()` (who is in a room, a floor, an area) | `Region` | the region poll (`sys/regions`, every 10 ticks): `<element>.enter`/`.leave` call the watchers, as the player |
| `player.room == hall`, `by.room == hall` (a player's current room; "Room ids") | `Region` (of `hall`) | the same: `hall`'s `enter`/`leave` |
| a call of a user function | its **dependency set** | the union of the sources of everything its body reads, through the functions it calls |

- **Entity fields covered**: `alive` and `health` of an element's only entity (an NPC, a boss).
  Watching one adds the element to the health poll (as `hurt`/`death` handlers do). Not
  covered: an entity that isn't loaded reads as health 0 (as in runtime code), so a value
  computed then (at load, or because something else it reads changed) may show the wrong case
  until the poll first sees the entity, which counts as a change and computes it again. Not
  covered: the fields of one of a spawner's many mobs (`.alive`/`.health` of a template: an
  error), and `x.room` of an entity element, which in runtime code is the room the element was
  placed in and in a reactive value would mean where it is now: an error ("only players' rooms
  are followed"). A player's room is followed: see "Room ids".
- **Rooms and regions**: `party.inside(x)` is the players inside `x`'s box (a `Party`:
  `.size()`, and `say`/`title`/`effect` to them in runtime code). Every element a reactive value
  or a script reads this way gets a box in the region poll, as elements with `enter`/`leave`
  handlers do (today only those had one); a player inside carries `<ns>.in.<element>`, so the
  count is `execute if entity @a[tag=...]`. Nobody is inside anything when the world starts (the
  initial world shows that). Non-player entities' rooms: an error until needed.
- **Functions** (`fn lamps() -> int { return toggles; }` in `{% if lamps() >= 3 %}`): the
  checker finds whether each function is **pure** (`check::sources`, `Checked::fn_reads`): no
  assignment to state (locals are fine), no `wait`, dialogue line, `choose`, `parallel`,
  cutscene, `fork` or `emit`, no built-in run as a statement (a command: `party.say`, `sound`...;
  a library's `error`/`warning` are compile-time and allowed), no `party.take`, no draw at random
  (`chance`, `a~b`, `a | b`), through every function it calls. A pure one is watched through its
  dependency set (`Compiler::fn_sources`: the reads of its IR, through what it calls) and
  **called as is** in the update (not inlined; what in the update must outlive the call is kept in
  `#sys.<update>.#t<n>`). An impure one is an error naming the statement: "this value calls
  `count()`, which isn't pure: it assigns the state `lit`: `lit += 1;`" (with a label there). A
  function run when the map is compiled (no state read, arguments known; docs/EXPANSION.md, Q7)
  isn't a runtime read at all.
- **Randomness with runtime arguments** (user, 2026-12-01: markup randomness is compile-time).
  `chance(level)` in markup or a `when` value is split when expanded: the draw `u` (hundredths,
  `Bags::unit`: the same independent stream `chance(p)` with a known `p` uses, so a constant
  `p` would give the same answer) is made then, once per element, and the runtime compares
  `level > u`. Nothing flickers, it is monotone in `level` (as it rises the same elements come
  and stay; as it falls they go in reverse order), and over many elements the share shown is
  `level`. `a~b` with a runtime bound is `a + (b-a+1)*u/100` for ints (each value about equally
  often), `a + (b-a)*u` for reals. A draw each time a value is computed (a `chance` lowered from
  a `for` member's `when` source) can't be watched: an error.
- **Anything unobservable** is an **error** with one wording: "this value depends on `<x>`,
  whose changes the runtime can't observe", noting what can be watched. `<x>` and its reason
  come from the field table ("Fields" below, `fields::Unseen`), never from the source text, so
  the checker and the script compiler say exactly the same (a test compares them); the span
  points at the read. Examples: `party.any(near: ...)` and `party.near(...)` (players moving),
  `party.size()` (players joining and leaving), `player.holds(...)` (switching the selected
  hotbar slot; noted: it fires no event), `party.random()`, `random_edge()`, `take(...)` (it
  changes the inventories), `.room` of an entity element, `.health` of one of an element's
  many entities. The checker reports reads written directly in the value (`check::sources`, after every table is
  filled: `{% if %}` conditions in markup that becomes blocks, entities, equipment or a
  container's contents; re-applied attributes and text; `when` values); the script compiler
  reports the same, in the same words, for a value that reaches its place through a param, and
  for anything it can't lower. (Before, all of these were a warning and the value kept its
  initial look.) A value decided at a moment (a drop at the death, a pickup at the click, a
  spawner slot) or read in runtime code isn't watched and may read anything.

**Initial values.** The initial world shows each reactive value as the state starts: a field
starts as the field table says (an element's entity is alive with the `max_health` it is written
with as its health, nobody is inside anything); a function call has no initial value (its case counts as
false), and the load function's update puts the right case in place at once. Elements scripts
give or spawn (`player.give(<x/>)`, `spawn_near(at, <x/>)`, built under `<instance>/give` and
`<instance>/spawn`) start the same way: their state has its declared initial value (so a spawned
`<husk name="Shade {hp}"/>` shows a whole number, as in the world). One `reactive::Initial`
(built once, by expansion) serves the sink check, the build and layout stages and the script
compiler, and its `#id`/`ref` index (`reactive::Index`) is the one `script::tree::Tree` resolves
names with.

**Cost.** Nothing new per tick: no new tick or poll function. A watched `health` adds one score
comparison per poll of that entity (and the element to the health poll if nothing watched it
yet); a watched region adds the element to the region poll (two player selectors every 10
ticks, as an `enter` handler does); a change calls the watchers it has. The lamplighter's
datapack is unchanged by this (only the region poll's comment line); the reactive probe's
yard adds one region (2 lines in `sys/regions`) and one watched entity (1 line in
`sys/ent/watch`).

## Fields

(2026-12-01; `check::fields`.) Sinks say how a place is written, sources how a read is
observed; a **field** of an element may be both (a block's `locked` is re-applied from markup
and written by scripts; an entity's `health` is read by `boss.health` and starts as the
`max_health` markup writes), so each field is declared **once**, in one table
(`fields::FIELDS`), keyed by the kind of thing it belongs to (`Owner`: an entity, a block, a
`<building>`, a place with a box, the party, a player) and its name, with three typed parts:

- **write** (`fields::Write`): an attribute (`Attr(sink)`), a child with `slot=` (`Slot(sink)`:
  equipment), the children (`Children(sink)`: a container's contents, an entity's drops), or
  `Runtime` (markup never writes it: `alive`, who is inside). The sink is one of
  `places::Sink` ("Where reactive `{% if %}` works").
- **observe** (`fields::Observe`): `By(kind)` (the kind of `sources::Source` that announces
  changes: `Score`, `Items`, `Health`, `Region`), `Not(reason)` (readable in runtime code, but
  a value that follows the state can't watch it: `fields::Unseen`, with the one wording), or
  `Unreadable` (there is no `x.name`). A readable field names the prelude declaration it is
  read through (`Entity.health`, `Party.any`).
- **start** (`fields::Start`): what the initial world shows: `Written` (the constant markup
  writes), a `Bool` or `Int`, or `Unknown` (counts as false).

Who takes which part:

| Part | Used by |
|---|---|
| write | `places::Ctx::attr` (an entity's, a block's, a building's attributes; anything not declared is written once), `Ctx::presence` (equipment, drops), `Ctx::content` (a container); so the checker and expansion (`expand::places`) both; the script compiler's re-applied entity fields, in table order (`sinks::entity_targets`), and the "follow the state" list in the fixed-entity error |
| observe | the checker (`check::sources`: a native read or member the table says can't be observed) and the script compiler (`flow::Seen::Not(Unseen)` in the IR's checks of the world; `Unsup::unseen` for a built-in it can't lower), both worded by `check::unobservable_read` |
| start | `reactive::Initial::lookup` (`x.alive`, `x.health`, `party.inside(x).size()`) |

| Owner | Field | Write | Observe | Start |
|---|---|---|---|---|
| entity | `name` | attribute, re-apply (name) | unreadable | |
| entity | `silent`, `baby`, `sitting`, `variant` | attribute, re-apply (data) | unreadable | |
| entity | `ai`, `invulnerable`, `scale`, `knockback_resistance`, `speed`, `effects` | attribute, re-apply (setting) | unreadable | |
| entity | `max_health` | attribute, re-apply (setting) | unreadable | |
| entity | `health` (now) | runtime | `Health` (entity poll) | the `max_health` written |
| entity | `head`, `chest`, `legs`, `feet`, `mainhand`, `offhand` | slot, re-apply (equipment) | unreadable | |
| entity | `dormant`, `burns_in_daylight`, `tick`, `profession`, `bossbar` | attribute, fixed | unreadable | |
| entity | `children` (drops; trades are fixed) | children, decided at the death | unreadable | |
| entity | `alive` | runtime | `Score` (`#<element>.dead`) | true |
| entity | `room` | runtime | not: where it is now | |
| block | `locked` | attribute, re-apply (lock) | unreadable | |
| block | `loot` | attribute, fixed | unreadable | |
| block | `powered`, `open` | attribute, re-apply (block state); scripts assign it | `Score` | as written (false) |
| block | `children` (contents) | children, re-apply (container) | unreadable | |
| building | `sign` | attribute, re-apply (sign) | unreadable | |
| place | `inside` (`party.inside(x)`) | runtime | `Region` | 0 inside |
| place | `random_edge` | runtime | not: a spot chosen each time | |
| party | `has`, `count` | runtime | `Items` | |
| party | `any`, `near`, `size`, `random`, `take` | runtime | not (each its reason) | |
| player | `has`, `count` | runtime | `Items` | |
| player | `holds`, `take` | runtime | not | |
| player | `room` | runtime | `Region` (of the room compared) | |

Tests (`fields::tests`): every field is declared once and read through at most one prelude
name; every param of the prelude's `entity` and `block` is declared and nothing else is; every
read is in the prelude; `places` gives each declared write its sink and the script compiler's
equipment slots are realize's; every observed field is named in the note every "can't observe"
error carries. `script::source_tests` checks the checker and the script compiler give the same
message and notes for each unobservable read.

Reads that aren't a field of anything (whether an entity known only at runtime is there,
whether a player is in any room, two players' rooms, a draw at random each time, a field of one
of an element's many entities) have an `Unseen` too, worded the same way.

**Writable but unobservable, and the reverse** (found when the two lists were joined): an
entity's `name`, data, other settings and equipment, a container's contents and a sign
follow the state but no value can read them (none is readable at all, so nothing is
inconsistent yet; a read would need a source kind first). Markup writes `max_health`, scripts
read `health` (the health now, which starts as the written maximum; user, 2026-12-01: no markup
attribute for the current health, scripts damage and heal). `alive`, `room`, who is inside, and
inventories are read but never written by markup (the runtime keeps them). A container's `locked`
is a field like a door's `open`: scripts read and assign it (`chest.locked = false;`), last writer wins.

**Toward one decision model** (audit item 3, not done): a decision is "one of N outcomes" of a
read. The table already says, per field, whether a read announces its changes and what it
starts as; adding the field's *type* (bool, enum with its values, int) to `Observe::By` would
let builds, sinks and switches ask one place how many outcomes a read has (a bool 2, an enum its
values, an int "not a decision: a number shown, or an error") and what the initial outcome is,
instead of each counting its own way.

## Room ids

(User, 2026-12-01.) Every `<room>` with a box has a number: 1 + its index among the map's rooms
in path order (`Tree::room_id`; deterministic, and the same for every build of the same
sources). A player's current room is their score in `<ns>.room` (unset: in no room), kept by the
region poll: entering a room sets it to the room's id, leaving clears it unless it already
holds another room's (so stepping from one room into the next in one poll keeps the new one,
whichever the poll checks first). So:

- `player.room` (`Player.room: Room?`) and `by.room` (an attacker that is a player; a `by` that
  isn't a player has no score, so it is in no room) are **a player's room as a value**, which
  can be compared: `player.room == hall` is `execute as @s[type=player] if score @s <ns>.room
  matches <id>`; `== none` is "in no room"; `by.room == player.room` compares the two scores
  (both in the same room, and in one). Other uses of a runtime room (its methods) are
  unsupported (a warning) until needed.
- **Cost**: only rooms a script compares with join the region poll and set the score (as an
  `enter` handler would add them); a comparison of two runtime rooms, or with `none`, needs
  every room's id, so it adds every room. A map comparing no rooms gets nothing (no objective).
- **Reactive**: a comparison with a room is watched through that room's region (`Source::
  Region`), like `party.inside(hall)`. In practice a reactive value has no player to ask about;
  `party.inside(hall).size() > 0` is the reactive way to say "someone is in the hall".
- Non-player entities' rooms (`boss.room` in a reactive value: where the boss is now) stay an
  error; in runtime code `boss.room` is the room the boss was placed in, as before.
- Tests: `source_tests::a_players_room_is_a_score_kept_by_the_region_poll` (the ids, the
  enter/leave commands and the objective; a player walking hall -> den -> outside in the
  interpreter).

## Entities

`src/script/entities.rs`. Every entity the map has, summons or spawns carries
`<ns>.e.<element path with dots>`, so scripts find an element's entities by tag.

**Naming an entity.** An element with one entity (an NPC, a boss: `boss`, `#bram`, `cat`) is
`@e[tag=<ns>.e.<path>,limit=1]`. An element with many (a spawner's mob, or one `spawn_near`
makes: a *template*) can only be named in its own handlers: the handler's entity param
(`fn puff(shade: Entity)`) holds which one, as the entity's id (`<ns>.eid`, counted up in
`#sys.eids` when the runtime makes it). Such a param is passed like a number (a function that
waits saves it on its frame), and `shade` means `@e[tag=...] if score @s <ns>.eid = <param>`.
Naming a template anywhere else is a warning. Every command on an entity runs `as` it, `at` it
(`execute as <entity> at @s run ...`), so effects play where it is *now*.

**Events.** Handlers of `tick` and `spawn` run *as the entity* (a handler that waits runs as
its frame, the marker holding the call: `frames.rs`, `<fn>.go`); `player` means nobody there: player-only commands do nothing, and
inventory checks find nothing, except `player.holds`, which looks at the hands of whoever runs
it (a mob's own, in a handler that doesn't wait; the script probe relies on that to check a
villager's main hand). Handlers of `hurt` and `death` run **as the attacker if it is a
player** (so `player` is them, and a handler that waits resumes as them), else as the entity.
Before them `sys/ent/attacker` (as the entity) notes its own id (`#sys.ent_eid`, what an
entity param of a spawner's mob gets) and its attacker's: `execute on attacker` (the last mob
or player that hurt it, which the game keeps for a while [SERVER §15.2]) runs
`sys/ent/attacker_id`, which gives the attacker an id (`<ns>.eid`, from `#sys.eids`) if it has
none and the tag `<ns>.known`, and copies it to `#sys.by` (0: nobody) and whether it is a
player to `#sys.by_player`. `by` is that id (an `Entity?` is a score: `by == none` is
`matches 0`; at runtime `@e[tag=<ns>.known] if score @s <ns>.eid = ...` names it), and `amount`
(`hurt`) is the health lost since the last poll, `#sys.hp_lost` in hundredths (a `real`).
- `hurt` and `death` are noticed by **the health poll** (`sys/ent/watch`, every 5 ticks, a
  `schedule` loop started on load): it reads each watched entity's `Health` (in hundredths, into
  `<ns>.hp` on the entity). Less than at the last poll is `hurt` (any cause: a hit, a fall,
  poison; healing isn't), none left is `death`, once (the entity gets `<ns>.dead`). A mob can be
  hurt at most once in 10 ticks (its invulnerability after a hit) and a dying one stays 20 ticks,
  so the poll misses neither; several hits between two polls are one `hurt`. The first time the
  poll sees an entity it only notes its health. Watched: entities with `hurt`/`death` handlers,
  a boss bar, whose `.alive` a script reads, or whose `.health` a reactive value reads (then
  a change of health calls what reads it: "Reactive sources"). Cost: one selector per watched
  element and, per entity found, one `data get` (it serialises the entity) and about six
  commands, every 5 ticks.
- `death` also hides the boss bar and drops the element's `<drop>`s (below), then runs the
  handlers. An element's only entity also sets `#<element>.dead` (what `.alive` reads).
  Entities a reactive `{% if %}` removes are marked dead first: removal isn't a death.
- `tick` runs every `tick={1s}` (per element; one `schedule` loop per period, `sys/ent/tick<n>`)
  as each of the element's entities. Without `tick=`, every second (a warning).
- `spawn` runs when the runtime makes the entity (a spawner, `spawn_near`), right after its
  id and setup; entities of the initial world, and those a reactive `{% if %}` brings back,
  don't fire it.
- `enter` / `leave` (rooms, floors, areas, anything with a box): every 10 ticks (`sys/regions`)
  each element's box (those with these handlers, and those read through `party.inside(x)`) is
  checked against players: `@a[x,y,z,dx,dy,dz,tag=!<ns>.in.<element>]`
  entering (tagged, `enter` runs as them), tagged players outside it leaving. In a building the
  box is at least the full story from where the element stands up to the next floor's slab
  (`Tree::region_box`): layout makes a floor or room only as tall as its furniture, so the lamp
  room's box was 3 blocks and a player on the top stairs, jumping or flying wasn't in it (the
  Warden's intermittent wake). A player's box only has to overlap it. Outside buildings (an
  area, a yard, anything not in a building) the box is the whole column over the element's
  footprint, from the world's bottom to its build limit (`version::OVERWORLD_MIN_Y`,
  `OVERWORLD_HEIGHT`; user, 2026-11-30): a player flying high above an area, or on a roof in
  it, is in it.
  **In a reactive `{% if %}`** an element that doesn't show behaves as if it weren't there
  (`Compiler::shown_cases`): nobody enters it, whoever is in it leaves at the next check after its case
  goes (`leave` runs, the tag and the room id are cleared), and whoever stands there when its
  case comes enters it. "Shows" is every switch around it being at its case: `#shown` for a switch with
  entities or click boxes, as for its spawners (so a case waiting for its chunks isn't there yet, and
  the one before it still is), else `#blocks` (or `#want`, see "Nested"), which changes at once. A switch
  with only places in it (an empty room) is followed for this alone. Places at one spot that
  take turns thus change over like a step from one to the other.
  Cost: two player selectors per element every 10 ticks, and one more per switch around it. A player can be
  up to half a second late, and one who dashes through a small room between two checks isn't
  seen.

**Fields and methods.** `x.health` is its health now, rounded down (0 if it isn't loaded).
`x.alive`: for an element's only entity, that it hasn't died (`#<element>.dead`, so it holds
while its chunk is unloaded; a reactive `{% if %}` bringing it back makes it alive again); for
one of many, that it is there and not dying. `x.room` is the room or floor the element was
placed in (compile time). `x.wake()` turns a `dormant` mob's AI on, makes it hurtable and shows
its boss bar. `x.effect(id, level:, duration:)` is `effect give` (seconds rounded up, `infinite`
without a duration). `x.show_name(t)` sets its name, shown above it (constant text only); on a mob written with
the `invisibility` effect it warns, since the client never shows an invisible mob's name
[CLIENT JAR `LivingEntityRenderer.shouldShowName`] (a `<text_display>` riding it does show). `x.set_max_health(n)` (runtime `n`, kept
to the attribute's 1..1024) stores `n` into the mob's `max_health` attribute base and then its
`Health` (`execute store result entity @s ...`: the game loads `attributes` before `Health`
[JAR `LivingEntity.readAdditionalSaveData`]), so it is healed to full, and sets its boss bar's
maximum and value; a mob only (`/data` can't change a player).
`x.teleport_to(e)`: an entity: to where it stands. Something with rooms (a room, a floor, a
building, a house component): to a free cell on the floor of its lowest rooms, nearest their
middle (free: no placed thing at feet or head height, not a stair step or the hole above one,
inside a round tower's walls); with none free, the cell just inside its front door (layout
keeps that free). A thing in a room (a prop): the free cell of its room nearest it. Anything
else (an area, a prop outside): the road beside it. To `room.random_edge()`, one of up to
eight spots a block in from the room's walls, chosen at runtime. An entity with a click box takes the box along.
`x.walk_to(e)` teleports too, with a warning (walking a path isn't built). `x.look_at(e)` turns
it. **An entity only the game knows** (an attacker, `by`, also a player; one of a spawner's mobs, in its own
handlers; `Compiler::found_at_runtime`) works as `e` in all three, and as the place of `spawn_near`: it is where it is
at that moment (`execute as <e> at @s as <x> run tp @s ~ ~ ~`, or `rotate @s facing ~ ~1 ~`), and nothing
happens if it isn't there any more. `sound(x, ...)`, `particles(x, ...)` and dialogue (`boss: "..."`) play where the entity is
(dialogue to players within 32 blocks of it); a speaker that isn't loaded is heard by nobody.
`party.near(x, r)` is the players within `r` blocks of `x` (an entity's position now, else the
element's middle): `.say`, `.title`, `.effect`, `.clear_effect` and `.size()` take it as their receiver.
`party.size()` is how many players are online (`execute if entity @a`, whose result is the
count). `party.inside(x)` is the players inside `x`'s box (a room, a floor, an area; the region
poll tags them `<ns>.in.<element>`, and checks `x`'s box from then on): `.size()`, and `.say`,
`.title`, `.effect`, `.clear_effect` as a receiver; a reactive value reading it follows players entering and
leaving ("Reactive sources"). `party.effect(...)`
gives every player an effect, and `party.clear_effect(id)` takes that one off (`effect clear <players> <id>`). `party.any(near: x, within: r, holding: item)` is whether such a
player (holding the item in either hand) is there.

**Only what is written** (user, 2026-11-29: no implicit effects from handlers). `ai={false}`
is `NoAI:1b` (it doesn't move), `invulnerable` is `Invulnerable:1b` (it can't be hurt); a
handler changes neither. **An entity with a `talk`/`use` handler that doesn't write both gets
a warning** (players could kill a quest NPC, or it could wander off), so an NPC is written
`<villager name="Mira" ai={false} invulnerable on:talk={talk}/>`. `sitting` only sits
(`Sitting:1b`; a sitting animal with AI may stand up, so Biscuit is also `ai={false}`). A
`dormant` mob is NoAI and unhurtable until `wake()`, which then gives it what is written (AI
unless `ai={false}`, hurtable unless `invulnerable`). The click box of an entity with AI follows
it (`sys/ent/follow`, every 10 ticks).

**Settings** (prelude `vanilla entity`, written into the entity's data; [JAR] save keys in
`version::chunk::mob_traits`): `max_health` (the attribute, and `Health` at that maximum), `scale`,
`knockback_resistance` (attributes), `effects` (`active_effects`; `hidden` hides particles and
icon; no duration is for ever), `sitting`, `baby`, `variant` (`variant`, e.g. a cat's), `speed`
(a multiplier of the mob's own speed: an attribute modifier `<ns>:speed` added by `/attribute`
when the entity first appears, `sys/ent/init` once a second for the initial world, at birth for
spawned ones, since writing a base would need each mob's default). `burns_in_daylight={false}`
needs a head item (anything worn on the head keeps an undead mob from burning [JAR
`Mob.burnUndead`]); without one it is a warning. Equipment never drops (`drop_chances` 0).

**Standing.** Realize draws entities after every block, and stands each on what is under it:
an entity whose feet cell is a bed, a bottom slab or a carpet stands on its top, and one whose
feet cell is empty above such a block stands on that block (`version::block_states::
stand_height`: beds 9/16, slabs 1/2, carpets 1/16 [JAR]). So Pip `at="bed"` (the bed's mark is
the cell above its foot) lies on the bed, not 7/16 above it; his click box moves with him.
Entities the runtime places stand the same way, as they appear: `sys/stand` (as the entity,
where it is; `version::commands::stand_lines`) checks the block its feet are in, then the one
under it (`execute align y if block ~ ~ ~ #minecraft:beds|#minecraft:slabs[type=bottom]|
#minecraft:wool_carpets`), and lifts or lowers it with a relative `tp`; heights count from the
bottom of the feet block, so running it twice changes nothing. It runs after a reactive
`{% if %}` summons its case's entities (tagged `<ns>.stand` while they wait, their click boxes
too), as a spawner's or `spawn_near`'s mob is born, after `teleport_to` (and on the click box),
and after a spawner's `leash` brings a mob back. Cost: up to eight commands per entity placed.
[SERVER: the entity probe's Keeper, a slab set under his feet, is lifted onto it.]

**Babies.** `baby` writes `Age:-24000` and `AgeLocked:1b` (and `IsBaby:1b`, which only zombies
and their kind read) [JAR `AgeableMob`]: on the 26.3 server Pip's saved data matches a villager
summoned with `{Age:-24000}` except for what we set on purpose (name, `NoAI`, `Invulnerable`,
`AgeLocked`, persistence). Nothing we write changes his size (no `scale`); the client draws
any baby villager with its own model and texture (`BabyVillagerModel`, `villager_baby.png`
[CLIENT JAR `VillagerRenderer`]), so his proportions are vanilla 26.3's. **Needs a client**: how
that looks next to the old (pre-26) baby.

**Drops.** `<drop share="each" chance={0.3}><glowcap/></drop>` children: when the entity dies,
each item with its chance (`random value 0..99`); the drop says `share` (no default: a checker
error); `share="one"` drops one item entity, `share="each"` one per player within 32 blocks, owned by them (`Owner` set to their UUID, so only they
can pick it up). A mob with drops has no vanilla loot (`DeathLootTable` names a table the
datapack doesn't have, which the game treats as empty [JAR]). Reactive `{% if %}`s around or in the drops are decided at the death ("Where reactive `{% if %}` works", "Decided at runtime").

**Boss bars.** `bossbar="red"` (a colour: pink, blue, red, green, yellow, purple, white; other
text is a warning and white): a `/bossbar` per element, `<ns>:<element path>`, made on load
(named after the entity; `max` its health in hundredths), hidden at first for a `dormant` mob.
The health poll sets its value and shows it to players within 48 blocks; `wake()` shows it,
`death` hides it.

**Text displays and riders.** `<text_display text=... billboard= background= see_through=
shown= scale=/>` is the game's text display (prelude `vanilla entity`; its params are an error on
any other entity). `version::chunk::text_display_data` writes `text` (styled text, as a name),
`billboard` (our default `center`, facing the viewer like a name tag; the game's is `fixed`),
`background` (only `false` is written: `0`, no plate; the game's own is ARGB `0x40000000`),
`see_through`, `shown={false}` as `view_range:0f` and `scale` as the `transformation`'s scale
(not the living entities' attribute) [CLIENT JAR 26.4 `Display`, `Display$TextDisplay`]. Hiding
by `view_range`: the client draws a display only while the squared distance is under
`(view_range * 64 * view scale)^2`, strictly (`Display.shouldRenderAtSqrDistance`), so 0 is never
[CLIENT JAR; UNVERIFIED by eye]; the text, size and plate stay as they are, so `shown` is one field
of its own and never fights `text` or `scale`. `text`, `billboard`, `background`, `see_through`
and `shown` are re-applied fields ("Fields"; `text` as a name is, numbers included), `scale` too.
Standing on its own, a display stands 1.5 blocks above the floor of its cell (`realize::TEXT_LIFT`:
the text goes up from there).
An **entity among an entity's children rides it** (`realize::riders`, `Passengers` in its data):
it moves with it, and the game puts it on top (for a mob, over its head). Only a text display can
ride yet (a checker error otherwise, and a build error for a component's use), and a rider has no
handlers yet (an error; a warning for a component's root). Riders carry `<ns>.rider`.
**A mob that dies leaves its riders standing** (the game drops them where it is removed, 20 ticks
after its death), and nothing in the runtime watches for that (user, 2026-12-10: too situational
for the engine): the map says so in the mob's `on:death` handler with `x.remove_riders()`
(`execute <x> on passengers if entity @s[tag=<ns>.rider] run kill @s`: `on passengers` reaches
the riders of a dying mob, which `@e` doesn't find; the watch marker, which has no rider tag,
stays). What the runtime removes itself goes with its riders: `version::commands::remove_tagged`
(a reactive `{% if %}`'s apply, a spawner's sweep, `spawn_near`'s mobs of a case gone) kills the
rider-tagged passengers of what it removes, after the `tp` that took them along. A rider's
re-applied fields are written on the riders of
an entity born from a spawner or `spawn_near` (`Compiler::reapply_riders`, `execute on passengers
if entity @s[tag=<rider>]`), after a reactive `{% if %}` summons its vehicle, and by the usual
`rupdate`/`rapply` (by its element tag, waiting for its vehicle's cell to load).
The lamplighter's shades: an invisible husk with `<text_display text={if seen { <text><aqua>
{true_name}</aqua></text> } else { <text><gray>"Murk Shade"</gray></text> }} background={false}/>`
riding it, `seen` set by its `on:tick` handler while a player near it holds the lens, and
`shade.remove_riders()` in its `on:death`. `seen` is per component instance: per spawner slot,
which has one mob at a time; all the mobs one `spawn_near` call site makes share it.
Their murk comes from the same `on:tick` handler, every 5 ticks: `squid_ink` (black; still at
speed 0, sinking a little in air, about a second) 16 a call, `large_smoke` (rises, lingers
longer) 6, and 3 `soul_fire_flame` at the chest. Density comes from the counts, not the
interval: one `particle` command costs the server the same with 20 as with 3, while each
`particles(shade, ...)` finds the mob again through its watch marker (`as @e[type=marker,tag=...]
if score @s eid = ... on vehicle`, two selector scans a line) though the handler already runs as
it: with every shade of the map alive, the timer test's peak is 267 commands a tick at 5 ticks
(196 at 15, the first round); its budget is 400 (user, 2026-12-10: a server manages far more). Naming the handler's own entity `@s` would make it cheap
(shelved, user). The handler also takes the hunger a husk's blow gives off the players within 8
blocks (`party.near(shade, 8).clear_effect("hunger")`: `effect clear`): the language has no event
for "this mob hit a player", and the shade's own tick runs only where shades are, wherever the map
puts them.

## Spawners

`src/script/spawners.rs`. A `<spawner>` is a zone layout gives a cell of floor, like a mob's
(`layout::SPAWNER_ZONE`, a `Zone` that draws nothing: a bigger zone didn't fit the lighthouse's
landings, and mobs spread out by themselves), where the datapack (not the vanilla spawner
block) makes its mobs. **Each entity element in it is one slot** (user, 2026-11-29): one mob,
made again in that slot when it dies, as the same element, so it keeps that element's own
compile-time picks (a name drawn from a bag, a trident in an `{% if chance(0.2) %}`). Several mobs are several
children, usually a `{% for %}`; a mixed group is just different children. There is no `count`
(a checker error on spawners and entities). A reactive `{% if %}` among its children is decided at each spawn: slot `i` is the `i`-th entity of the look the state gives then ("Decided at runtime"). Every 20 ticks `sys/spawners` checks each spawner
whose chunk is loaded (with `trigger="near"`, only while a player is within `radius`, default 8):
- `leash={16}`: its mobs further away than that are teleported back to its middle.
- The first time (`<spawner>.fill`), one mob for each slot appears on its cell. More than 16
  slots is a warning (a budget, not a limit).
- `respawn={40s}`: when fewer mobs than slots are alive (`#<spawner>.n`), each slot whose mob
  is gone (no live entity with the slot element's tag) runs `<spawner>.slot<i>`: the first time
  it notes `#<slot element>.next` (now + `respawn`), and once that time has come it makes the
  slot's mob again. Without `respawn` the dead stay dead.
- A mob is made by `<slot element>.summon` (where the command runs: `summon` with the
  element's data and `<ns>.fresh`), then `<slot element>.born` as it: its id, its setup, its
  `spawn` handlers. It carries `<ns>.mob`, `<ns>.sp.<spawner>`, `<ns>.e.<slot element>` and
  the tags of every reactive `{% if %}` around the spawner.
- **In a reactive `{% if %}`** (the murk shades' `{% if gloom > 0.5 %}`): the spawner runs only
  while its case shows (its line in `sys/spawners` is guarded by the switches' `#shown`); when
  the case goes, its mobs go with the switch's other entities, and the spawner starts afresh if
  it shows again. That removal only reaches the mobs that are loaded then, so while a switch
  hides the spawner `sys/spawners` also **sweeps** it (`<spawner>.sweep`, when any of its mobs
  is found): a mob that stood in a chunk whose entities weren't loaded (one that wandered or was
  chased off, or a neighbouring chunk still loading as players come back) is removed as soon as
  it loads. (The play-test bug: shades outliving their spawner; the switch's change waits only
  for the spawner's own chunk.)

Cost: one score test and one `if loaded` per spawner every second; for a loaded one, two
selectors over the loaded entities, a few score commands, and the summons; with `respawn`, one
selector per slot while some slot is empty. A hidden spawner: one selector per switch around it.

`spawn_near(x, <murk_shade/>)` makes an element's mobs at once where `x` is (an entity's
position now): expansion builds the element at compile time in the calling instance's scope
(`<instance>/spawn/<element>`, like `give`'s items), and one mob appears for each slot of each
spawner in it, or for each entity in it. A runtime number of them is a runtime loop (`for i in
0..shades { spawn_near(boss, <murk_shade/>); }`). A reactive `{% if %}` in the element is
decided there and then. Their handlers are the built element's (the spawned `murk_shade` puffs
and dissolves like the others). They belong to no spawner.

**Spawned mobs follow their `{% if %}`.** A reactive `{% if %}` in a spawned element (the
Foreman's and the Warden's shades, `{% if gloom > 0.5 %}` in `murk_shade`) is watched like a
switch (`Compiler::spawned_watch`, before anything assigning is compiled): its mobs carry
`<ns>.case.<switch path>.c<k>` for the case they were made under, and `<switch>.spawned` (a
watcher of what its conditions read, also run on load) works out the case that holds now
(`#<switch>.want`) and removes the mobs of every other case (`<switch>.gone<k>`: marked dead,
moved down and `kill`ed, as a switch's removal). Mobs standing in chunks that weren't loaded
then go once they load: `sys/spawned` (every 20 ticks) runs the same check, one score test and,
for a case that doesn't hold, one selector per case. A condition that can't be followed (a draw
at random) is decided at the call only, and its mobs stay.

## Timers

`src/script/timers.rs`. The runtime's periodic work is self-renewing `schedule` loops: the
region poll (`sys/regions`, 10 ticks), click boxes following roaming entities
(`sys/ent/follow`, 10), the health poll (`sys/ent/watch`, 5), `on:tick` loops
(`sys/ent/tick<n>`), entity setup (`sys/ent/init`, 20), spawners (`sys/spawners`, 20), spawned
mobs' sweep (`sys/spawned`, 20), and the retry of changes waiting for chunks
(`sys/reactive/retry`, 20, only while something waits). Started together they would all run on
the same ticks (user: one general timer causes lag spikes), so:

- **Buckets.** A job's list (one entry per region, spawner, watched element, ticking element...)
  is split into buckets of about 24 commands (an entry's cost counts the functions it calls,
  three levels deep), at most one per tick of its period, in order: `<timer>/0`, `<timer>/1`...
  (one bucket keeps the plain name). Each entry still runs once per period.
- **Offsets.** Each timer runs when the game time is its *phase* modulo its period. A job's
  buckets take successive phases from its *base*; bases are chosen job by job, the most
  frequent first, so that no two jobs' first buckets ever run on the same tick (when that is
  still possible), and among those the one that keeps the busiest tick of the cycle (the
  periods' least common multiple, at most 2400) least busy (`timers::place`).
- **Arming.** `sys/timer/delay` turns `#sys.tphase`/`#sys.tperiod` into the delay to the next
  tick of that phase (`time query gametime`, so phases don't depend on when the pack loaded)
  and `<timer>.at` (a macro: `$schedule function <timer> $(d)t replace`) schedules it. Load (once the world is there: "The first load")
  arms every timer (four commands each); the retry runs only on demand, armed by
  `sys/reactive/retry.arm` (what a waiting change calls, instead of a plain `schedule`). A
  running timer renews itself `period` ticks later, keeping its phase.
- **The retry** (`script::retry`). Every runtime write to the world that needs its chunk
  loaded (a reactive `{% if %}`'s entities, block units, re-applied values and signs, locks,
  doorways, runtime `box` writes) goes through one pattern, `retry::when_loaded`: if the
  chunks are loaded, write now; else set its pending score (`#<...>.pending`, `.bpending`,
  `.rpending`, `.lpending`, `#door<i>.pending`; for `box`, the queue) and arm the retry.
  Each gives the retry its line (`add_retry_lines`, by part); the timer is registered once,
  after everything is compiled, its lines in a fixed order (reactive, re-applied, locks,
  `box`, doors), whatever order those were compiled in.

Not periodic, so not staggered: next-tick follow-ups of a player's action (the inventory poll
`sys/poll`, bound items, item uses: `1t`) and the frame dispatcher (every tick while frames
wait).

Measured on the lamplighter in the interpreter (`timer_tests`; every spawner, mob and region
found, one player): the most commands on one tick of a 200-tick cycle went from 559 (535 on
every 20th tick: the 5-, 10- and 20-tick loops together) to 173 (97 in the steady state; the
rest is mobs' `on:tick` handlers acting), at 75.5 a tick on average (71.2 before: each bucket costs
two commands). `timer_tests` also checks that no two jobs start on the same tick and that no
other `schedule` repeats.

## Blocks with a state of their own

(User, 2026-12-03; LANGUAGE.md §9.) `src/script/moving.rs`, `src/version/moving.rs`. A lever, a
door, a trapdoor and a fence gate have a state players see and change. The table in the version
layer says, by block id, which state property it is (`powered`, `open`), what the language calls it
(`powered`, `open`), and whether a hand changes it (iron: no); buttons and bells are in it as blocks that
answer a hand and have nothing to read. A block with another such property is another row.

**The click is on the real block.** For a block that answers a hand there is no click box: the
player uses the block, the game does what it does (flip, sound, swing, the client's own prediction
included), and then fires the advancement trigger `default_block_use` [JAR
`ServerPlayerGameMode.useItemOn`: after `useWithoutItem` succeeded]. One hidden advancement per such
element names its place and its block (`cmd::advancement_on_block_use`) and runs `<element>.click`
as the player, which revokes the advancement, reads the block (below) and starts the handlers, like
a box's. The same click function serves a lever nothing handles but something reads. Nothing is
polled. An adventure-mode player may do all this: none of these blocks ask whether the player may
build [JAR]. A player sneaking with something in hand doesn't use blocks, in vanilla and here; the
server's `spawn-protection` must be 0 (`server.properties` in the world folder says so). An element
that isn't just the block (a `<group>` with a lever in it, a build that draws one) gets a box as
before, and the lever under it can't be reached: put the lever in the markup (the Lamplighter's
`valve_wheel`: its build marks a spot, and the `<lever at="handle"/>` stands there).

**The state is a score**, `#<block>.on` in `<ns>.state`, so everything that follows state follows it
(the source is `Score`), without a second mechanism. The real block can't be the only copy: a
command can't read a block in a chunk that isn't loaded, and a value must be told when to look. But
each change goes through one door:
- *a hand*: `<block>.on.hand` (from the click) reads the real block, `if block <at>
  lever[powered=true]`, and if the score differs sets it and calls its watchers. So whatever the
  score said, after a click it is right;
- *a script*: an assignment like any other; `<block>.on.write` is one of the score's watchers;
- *a value* (`open={x}`, a re-apply place): `<block>.open.follow` watches what `x` reads. When the
  value differs from the last one (`#<block>.open.want`) it sets the score, writes the block and
  calls the watchers. A change that leaves the value as it was touches nothing, so a player's hand
  stands until then (last writer wins, field by field, as for entities).

`.write` sets the block where its chunk is loaded, else marks `#<block>.on.pending` and arms the
retry. What to set is known only once realize drew the block (which way it faces, what it is fixed
to), so the last step, `.set`, is written after it (`set_functions`): `setblock ... strict` with the
block as drawn and the property changed, both halves of a door. It sticks, and wakes no neighbour
[JAR: doors, trapdoors and gates move by themselves only when a neighbour changes while their
`powered` differs from the signal]. A fence gate opens away from the player, so a hand may turn it
round; `.set` keeps the way it faces.

**In a reactive `{% if %}`** the click and `.write` first check that the case shows (two cases may
have a lever in the same place). When the case comes back, its template draws the block as built,
and the switch's `place` runs `.write` after it: a lever comes back as it was left, as a component's
`state` does.

**Only on the block itself** (user, 2026-12-10). `x.powered`, `x.open` and `x.locked` (below) need `x` to
name the vanilla block itself (its `ref` or `#id`). Through a component they are an error, even when the
component's root is that block: refs stay private, and a component exposes such a field with a state of its
own that the block follows (`component coffer(locked: bool) { <chest locked={is_locked}/> pub state is_locked:
bool = locked; }`, then `x.is_locked`). An element holding the block (a `<group>`, a room) is an error too. The
checker reports it where it knows the element or its component (`check::block_state`); through a `ref Prop` param
or `x.children` the script compiler does (`Compiler::block_field_score`), as an error with the same words
(`check::fields::through_component`, `not_a_block`).

**What isn't noticed**: a wind charge or an explosion flipping a lever, a villager with AI walking
through a wooden door, redstone. The next click on the block puts the score right.

**How they stand.** Levers, buttons and grindstones are fixed to something (`face`): realize puts
them on the wall behind them if a full block is there, else on the floor (`moving::attached`);
before, they hung in the air. A door element is two blocks high.

Tests: `moving_tests` (the interpreter has the blocks, and `Sim::use_block` is a player's hand: it
changes the block and fires the advancements by position and id, as read in the jar). [SERVER: the
gallery's `levers_and_doors`, `on_and_off` and `keys`: a block set as a hand would leave it and
`.click` run; the advancements load, and their condition holds at the block.] **Needs a client**: a
real click.

## Fog

(User, 2026-12-08; docs/proposals/fog.md; LANGUAGE.md decision log, "fog".) `src/fog.rs` (the plan),
`src/script/fog.rs` (the runtime), `src/version/biomes.rs` (the biomes). `<area fog={...} dark={...}>`: how thick
the area's fog is and how dark its sky, each a `real` from 0 (clear) to 1 (the heaviest). Plain params, not
inherited properties; a value may follow the state like any re-applied value (`fog={murk / 8.0}`), and any number
is followed (not only a choice between values known when compiled). A constant outside 0..1 is an error; a value
that follows the state is clamped.

**How the game draws it.** Fog is an environment attribute of the biome at the camera, averaged over the biomes
round it (so an edge blends over about 20 blocks, up and down too) [JAR; experiments/fog, G.5]. So each value is
rounded to one of **8 steps** above clear (`fog::step`: `round(clamp(v, 0, 1) * 8)`, halves up), and every
(base biome, fog step, dark step) the map can reach is a **biome** of the map's datapack,
`<ns>:fog/<base>/f<fog>_d<dark>`: a copy of the vanilla base biome's settings (grass, water, temperature, music,
`data/26.4/biome_settings.txt`) with its fog and sky set:

| step | fog start - end (blocks) | fog colour | dark: sky colour | sky and cloud fog end (blocks) |
|---|---|---|---|---|
| 0 | the base's | the base's | the base's | the base's |
| 1 | 16 - 96 | `#c4c9cf` | `#9aa3ad` | 192 |
| 2 | 12 - 79 | `#c2c7cc` | `#8a929c` | 158 |
| 3 | 9 - 65 | `#bfc4ca` | `#7a828a` | 129 |
| 4 | 7 - 53 | `#bdc2c7` | `#6a7179` | 106 |
| 5 | 5 - 43 | `#bbc0c5` | `#5a6067` | 87 |
| 6 | 4 - 36 | `#b9bec2` | `#4a4f56` | 71 |
| 7 | 3 - 29 | `#b6bbc0` | `#3a3f44` | 59 |
| 8 | 2 - 24 | `#b4b9bd` | `#2a2e33` | 48 |

The fog runs from the experiment's light fog (16-96) to its heavy one (2-24), which the user saw in the game, each
step a fifth or so nearer than the last; `dark` never changes the fog's distances. Eight steps: fewer would show as
jumps when the fog rolls in a step at a time, more would multiply the biomes. Only the pairs of steps an area can show get one
(`fog::pairs`): a value that chooses between values known when compiled (`if cleansed { 0.0 } else { 0.75 }`) can show
only those (`fog` and `dark` reading the same state, together), one that computes with a runtime number
(`murk / 8.0`) any step, so fog and dark that both do need 80 per base biome. **Unverified in a client**: the dark column (chosen; the experiment matched the
sky to the fog instead) and how steps 2 to 7 look.

**Which blocks.** An area paints the 4x4 biome columns its box overlaps, from 8 blocks under its lowest ground to
32 over the highest place anything stands (per chunk, `fog::BELOW`, `fog::ABOVE`). The areas inside it are fogged
with it unless one sets its own `fog` or `dark` (the innermost wins). The base biome is whatever the ground painted
there, so an area on the border of two biomes gets both families.

**Built.** The initial steps are painted into the chunks rmlc writes (`fog::paint`, after realize). A map with no
`fog` or `dark` (or only at step 0) gets nothing: no biome, no tag, the world as before. One that has them defines
biomes, which is **registry content**: singleplayer shows the experimental-settings warning every time the world is
opened (a server shows none; experiments/fog, "The experimental-settings warning"), and `rmlc build` says so once:
"note: this map defines biomes (for fog), so singleplayer shows an experimental-settings warning when opening it".
No resource pack.

**At runtime** (only for a value that follows the state):
- `<area>.fog.follow` watches what the values read (as any re-applied value). It computes each (hundredths), rounds
  it to its step with one `matches` range per step (`fog::step_range`), and when a step changed notes both
  (`#<area>.fog.f`, `.d`, and in storage `<ns>:fog` for the macros), counts up the area's generation (`.gen`) and
  schedules `<area>.fog.step` for the next tick.
- `<area>.fog.step` repaints **2 chunks a tick** (`script::fog::CHUNKS_PER_TICK`: one `fillbiome` costs about 6 ms a
  chunk; the experiment's wipe at 2 a tick kept the worst tick near 31 ms): each piece (the area's part of one chunk)
  whose generation (`.p<i>`) isn't the area's, in order (west to east), whose chunk is loaded. Out of budget, it runs
  again the next tick; pieces left whose chunks aren't loaded set `.pending` and the retry runs it every second until
  they are ("Timers"). Nothing is forceloaded. **A later change wins**: it counts the generation up again, so a piece
  painted with older steps is painted again.
- A piece paints each of its boxes once per base biome found there: `fillbiome <box> <biome> replace
  #<ns>:fog/<base>` (the tag holds the base and its fog biomes, so each cell keeps its family); the base itself
  when both steps are 0, else a macro with the steps. Each box is at most 32768 blocks, the default
  `max_block_modifications` (a chunk's column is cut into slabs of up to 128 blocks), so the game rule stays as it is.
- On load, `<area>.fog.init` sets what has no value yet (the initial steps, every piece at generation 0) and starts a
  step, so a repaint the server stopped in goes on; then `follow` runs once.

Cost: nothing while nothing changes. A change costs the value and its 9 `matches`, then for about `pieces / 2`
ticks two lines per piece and two chunks' `fillbiome`s.

Tests: `fog::tests` (steps and their ranges, boxes within the limit), `version::biomes::tests` (the base's settings
kept, fog and sky set, `dark` never touching the fog's distances, every vanilla biome readable), `fog_tests` (no
biomes without fog, a fixed fog painted when built with its one biome and the note, the error, the repaint two
chunks a tick, a later change winning, an unloaded chunk painted once loaded, an inner area's own fog). [SERVER]
`tests/maps/fog_probe.rml` (the biome at a point changes after the state does, `execute if biome`), and the
gallery's `fog_bank`. **Needs a client**: the look.

## Locked containers

`src/script/locks.rs`. `<chest locked>` (any container) is written with a lock no item matches:
`lock:{predicates:{"minecraft:custom_data":"{rml_lock:1b}"}}` (minecraft-tech.md §15.6: an item
predicate tested against the main hand; nothing carries that key). `locked` is a
field of the container, as `open` is of a door (user, 2026-12-07): `x.locked` reads it and
`x.locked = false;` assigns it, where `x` is the container itself; never an element that holds one, even
exactly one (user, 2026-12-08), nor a component, even one whose root is the container (user, 2026-12-10; see
"Blocks with a state of their own", "Only on the block itself"). The checker reports it where it knows the
element; through a `ref Prop` param or `x.children` the script compiler does, as an error. Its state is the score
`#<container>.lock` (1: locked), which starts as the world was built on the first load. An
assignment stores it and calls its watchers, among them `<container>.lock`, which writes it
(`data modify block ... lock set value ...` or `data remove block ... lock`) once the container's
chunk is loaded, else marks it pending (`#<container>.lpending`) and arms the retry, which writes
it when the chunk loads. A reactive `locked={...}` (a re-apply place) has `<container>.locked`,
watching what it reads: when the value changes (`#<container>.lock.want` remembers the last one)
it assigns the score the same way. Whichever ran last wins. Oswin's chest in Emberwick opens once
Mira says so (`#oswins_chest.locked = false;`). `loot` is still not implemented (it needs a design: loot the map
defines, or a vanilla table).

## Locked doors

(User, 2026-12-01; `script::doors`.) `x.lock_doors()` and `x.unlock_doors()` on a room, a floor
or a building (or a component whose root is one) lock and unlock **its doorways**: the doors of
the building's plan (every level, every wing) that open into exactly one of its rooms. So a
room locks all its doors; a floor its doors out of the floor (not those between two of its own
rooms); a building its outside doors. Stairs aren't doorways: a floor reached only by stairs
(the lighthouse's lamp room) has none, and locking it is a warning that the call does nothing.

- **The look.** The door block at a doorway (the style's door, its facing, hinge and halves) is
  decided by realize, after the scripts compile, so the script records each doorway it locks
  (`DoorSink`: the lower half's position, the room it opens into and which wall) and, after
  realize, `door_functions` (called from `compile.rs`, like the signs) reads the built block.
  Locked, a doorway is an **iron door in the same place** (facing, half, hinge; closed,
  unpowered), which no hand opens (minecraft-tech.md 15.7); unlocked, **the door as built**,
  exactly (so a door a player left open is closed again either way). Both halves are written
  with `setblock ... strict` (no neighbour or shape updates), so neither half breaks the other
  while they differ; without `strict`, replacing the lower half of a wooden door with an iron one
  would pop the wooden upper half (it no longer stands on its own door).
- **A doorway with no door** (the block there isn't a `*_door`) is a **compile error** naming the
  room, the wall and the position: a door is never added where the author didn't ask for one.
  (Today every shell door is the style's wooden door, so this guards future styles and builds.)
- **Runtime.** Each doorway has `#door<i>.lock` (1: locked) and `sys/doors/<i>`, which writes its
  look once its chunk is loaded, else marks it pending and arms the reactive retry (as locked
  containers do); `lock_doors()` sets the scores of its doorways and calls their functions. A
  doorway shared by two places (a room and its floor) is one doorway: the last call wins. Nothing
  runs per tick.
- **The Lamplighter** no longer locks anything: the lamp room is entered by stairs (no doors), and
  in multiplayer a locked Foreman's office or lamp room would shut out players still on their way.
- Tests: `door_tests` (a house: the hall's two doorways, the ground floor's and the house's one,
  the iron door and the restore written from the built blocks, the wait for an unloaded chunk,
  the warning for a floor with no doorways, the error for a doorway without a door).
  [SERVER: the entity probe's porch: `shut` makes both halves iron doors, `open` puts the built
  door back (`{door}`, `{doorstate}` in the smoke test). Needs a client: that a player can't open
  the locked door and can open the restored one.]

## Trades

`<trade>` children of an entity (a `cost`, an optional `cost2` and a `result` item, each as an
attribute, `cost={<emerald/>}`, or as a child, `<emerald slot="cost"/>`: the same thing) become its offers (`Offers.Recipes` in entity NBT; minecraft-tech.md §19). An item
component costs its identity: the paid stack must carry its `custom_data` tag and nothing else is
checked; a vanilla cost takes any stack of that item. A cost is compared exactly, the whole
`custom_data`, which for an item with item events also says which instance the stack came from
("Which instance a stack came from"). So a usable item's cost is recognised by the cooldown group
every stack of the type has (`use_cooldown:{cooldown_group:"rml:<name>"}`) instead, and any stack
of the type pays, as with `take`; a bound item's cost is marked bound like its stacks.
**Needs a client**: paying with one. Results are the stacks `crate::items` makes
(name, lore and identity tag), as in chests. Every offer has `maxUses` 2147483647, so it never runs
out and never needs a restock; it gives no trade experience (the villager never levels up and gains
no vanilla trades) and its price never changes (`priceMultiplier` 0). A trading villager also gets
`VillagerData` (its `profession` if it is a 26.4 profession, else `none` with a warning; its type
from the `biome` property when that names a villager type, else `plains`) and `Xp:1`: a villager
with AI and a job keeps it (`ResetProfession` only resets a novice with 0 xp), and changing jobs
would throw the offers away [JAR]. A villager without AI never restocks or changes jobs at all
(its brain doesn't run).

## Numbers

Runtime arithmetic computes exactly what the compile-time evaluator does (the contract in
docs/EXPANSION.md, "Numbers"): 32-bit wrapping `+ - *`, floor `/` and `%`, division by zero
leaving the left operand, `int` widened to `real` (×100), `real * real` by the split contract,
`real / real` by quotient and remainder. Every operation computes into a temporary holding
its left operand first. `real * int` and `real / int` multiply or divide the hundredths
directly. `%` on reals is undefined (as in the evaluator). `a~b` with constant bounds is
`random value` (`3~3` is 3: the game has no draw among one value); `chance(p)` draws 0..99. `&&`
and `||` compute their right side only when it is needed. An `int` next to a `real` is widened
first (×100, wrapping, as the evaluator does); a known `int` that widens without wrapping
multiplies or divides the hundredths directly. `real * real` and `real / real` run shared
helpers (`sys/math/rmul`, `sys/math/rdiv`); the division takes two long-division digits, so it is
exact for any divisor.

`src/script/flow/tests.rs` compiles `r = x op y` for every operator and int/real mix and runs the
commands in the test interpreter with the server's scoreboard semantics against the evaluator, on
edge values and many random ones.

## Random choices

`a~b`, `chance(p)` and `a | b` in code that runs in the game draw **every time that code runs**
(compile-time draws are everywhere the compiler evaluates: markup, defaults, `build`, element
values; LANGUAGE.md §3, "Which one applies where"). `a~b` with constant bounds is one
`random value`. A `|` of numbers (ints, reals, bools, enums; ints widen next to a real) is one
`random value 0..(n-1)`, and only the alternative drawn is computed. A `|` of text
(`boss: "Rise." | "You have {hits} lives.";`) is one `random value 0..(n-1)` and one command per alternative
under `execute if score ... matches k` (`text::Piece::Pick`, nesting with the other text cases;
the 16-variant budget counts the alternatives' cases added up). A choice of anything else
(elements, durations, items) is a warning.

## Text

Strings with `{...}` become chat components. A string literal is plain text (a `<` in it is a
`<`). **Styled text** is the `<text>` element (LANGUAGE.md §3, "Text"; `crate::syntax::rich`):
`<text><gold>"[{title}] "</gold><green>"Done: "</green>{s.text}</text>`. Its style elements
nest; at compile time it is a [`Rich`] tree (`Value::Rich`; a runtime value inside makes it a
residual with `Residual::Styled` spans), and at runtime its pieces (`script::text::Piece::
Styled`) give every part inside the style (a score inside `<b>...</b>` is bold; an inner style
adds to the outer one). Text interpolated from a value keeps its style (`"[x] {s.text}"` shows a
styled step text styled). A colour alone is a `{"text":...,"color":...}` part; other styles add
`bold`/`italic`/`underlined`/`strikethrough`, `hover_event` (`show_text`, a component) and
`click_event` (`open_url`, `copy_to_clipboard`, `suggest_command`, `run_command`) [JAR
`Style$Serializer`, `ClickEvent$OpenUrl` (`url`), `$CopyToClipboard` (`value`),
`$SuggestCommand`/`$RunCommand` (`command`), `HoverEvent$ShowText` (`value`)]. Where it goes:

| Where | As | Verified |
|---|---|---|
| chat (`party.say`, `player.tell`, dialogue lines), titles, the action bar, `choose` labels (chat link and dialog button) | JSON text components in the command | [SERVER] every form loads (runtime probe `styled`, `ask` with `CHOICES=dialog`) |
| item `name` (`item_name`, the item's own name: not italic), `<lore>` lines, written book `<page>`s | NBT text components (`chunk::rich_text`: a string tag when plain, else `{text:"",extra:[{text,color,bold:1b,...}]}`), in chunk NBT and item arguments | [SERVER] the probe's badge and book are stored as written (`if data block {chest} ...`) |
| entity `name` (`CustomName`), `Entity.show_name`, boss bar names | NBT / JSON text components | [SERVER] the probe's styled villager's `CustomName` |
| signs (`building sign`, `Box.sign`) | `front_text.messages`, NBT text components; wrapped on the plain text, styles put back per character (`rich::restyle`) | the same codec as item names; [SERVER] the reactive probe's sign, rewritten by `data merge block` |

A book's `title` and `author` are plain strings in the game (`WrittenBookContent`), as are
commands, placements and every other native `text` param: a `<text>` written there is a checker
error, and styled text reaching one through a param shows as its plain text. An `int` is a
score component. A `bool`, an enum or a `real` needs formatting the chat can't do, so the
command is emitted once per case under an `execute if score` condition: `true`/`false`, the
variant names, and for a real its sign case, then the whole part and two decimal digits as
score components (`-1.05`, `0.40`, as the compiler prints reals). At most 16 cases per text
(more is a warning).

**`{% %}` inside `<text>`** are decided when compiled, before the text is built: in markup
(expansion, `eval_text`) and in runtime code (`flow::expr`'s `text_nodes`) alike, a `{% for %}` is
unrolled (its range or list must be known), a `{% pick %}` takes the branch its shuffle bag
draws (in runtime code once per compiled function, i.e. per instance; the build's bags are
passed on to the script compiler), and an `{% if %}` with a known condition keeps its branch.
An `{% if %}` reading runtime state becomes a case split like a `bool` (each branch under its
condition). That is in runtime code; in text written into the world once it is an
error ("Where reactive `{% if %}` works").

**Runtime hover and click values.** A hover text is a whole text component
(`hover_event: {action: "show_text", value: <component>}`), so a score in it is a score
component the game fills in when the line is sent [JAR `ComponentUtils.resolveStyle` resolves a
`HoverEvent$ShowText`'s value along with the line, for `tellraw`, `title` and the rest]
(`script::text::Piece::Hover`, `TextPart::Hovered`); words in it (`bool`s, enums) split the
command like anywhere else. A click's command or URL is a plain string, so a runtime `bool` or
enum in it splits the command (one per value, `Piece::Click`), and a runtime number is a checker
error (CHECKER.md, "Styled text"). Text written into the world (item names, lore, books, entity
names, signs) follows its place's sink ("Where reactive `{% if %}` works"): where the place is
re-applied or decided (an entity's name, a sign, the items of a container, equipment, a drop or
a pickup) a runtime choice (an `{% if %}`, an `if`) picks between texts known when compiled; a
runtime number there is a "not yet" error, and anything runtime in a fixed place (an item
given by a script) is an error, no longer a frozen initial value. [SERVER: the runtime probe's
`live_text` loads.] **Needs a client**: that the hover shows the score's current value.

## Items

**Identity.** Every stack of an item component (`component oswins_lantern() -> Item {
<lantern .../> }`) carries its component name in `minecraft:custom_data`:
`{rml:{item:"oswins_lantern"}}`, wherever the compiler makes one: chest contents, entity
equipment (`<oswins_lantern slot="mainhand"/>` in an entity), quest rewards (`crate::items`
builds the stack once for all of them; when one item component wraps another, the outer name
wins). Players can't edit `custom_data` in adventure mode, and a renamed item keeps it, so the
tag is the item's identity. Vanilla items carry no tag.

**Items as the game sees them** (user, 2026-12-07): a check, a count or a take goes by what the
item is in the game. `honey_bottle` means every honey bottle, item components' stacks made of one
included (a lamp oil is a honey bottle to the game: crafting, brewing and vanilla trades take it
too). An item component means its own stacks and those of every item component built on it
(`component best_honey() { <honey_jar .../> }` counts as a `honey_jar`): the item component, and
the components whose root element is it or one built on it (`Checked::item_family`, from the
definitions). `honey_bottle.vanilla` is the strict match: a honey bottle without any item
component's tag. `.vanilla` is a member of `ItemType` (`native let ItemType.vanilla: ItemType`);
before it a vanilla item's bare name is read as an `ItemType`, as where one is expected. It is an
error on an item component's name ("`lamp_oil` is an item component, which has no `.vanilla`"),
also when a param of type `ItemType` turns out to be one; given (`give(honey_bottle.vanilla)`),
it is a plain honey bottle.

**An item keeps its base item's behaviour unless it switches it off** (user, after the first
play-test, where "Lamp Oil" on a honey bottle could be drunk): a custom sword still cuts, custom
food is still eaten. On the item element (in an item component, its root item):
`consumable={false}` means it can't be eaten or drunk (`<honey_bottle name="Lamp Oil"
consumable={false}>`): the stack removes the base's `consumable`, `food` and `use_remainder`;
`equippable={false}` means it can't be worn: `equippable` and `glider`. Only components the
base item has by default are removed; which item has which comes from the data generator
(`data/26.4/item_uses.txt`, written by `scripts/gen-registries.sh` from its per-item component
reports, which also lists the uses no attribute switches off yet: `death_protection`,
`jukebox_playable`, `instrument`, `blocks_attacks`, `kinetic_weapon`, `piercing_weapon`). In
NBT a removed component is `"!minecraft:consumable":{}`, in an item argument
`[!minecraft:consumable]`. Checked against the 26.3 jar: `Item.use` starts with the
`consumable` component, so without it a honey bottle does nothing. There is no `placeable`:
in adventure mode a block item can only be placed on blocks its `can_place_on` lists, and ours
list none, so the lantern or glow berries are never placed. Behaviour built into an item's code
rather than a component (throwing an ender pearl, shooting a bow, emptying a bucket) can't be
switched off this way. Two attributes, one per behaviour a map wants to stop, read more
naturally than one general `usable`, and say what is switched off.

**Looks**: `rarity` (if not `common`) is `minecraft:rarity`, `glint` is
`minecraft:enchantment_glint_override`, `stack={8}` is `minecraft:max_stack_size` (1..99).

**Written books** (`<written_book title=".." author="..">` with `<page>` children) get
`minecraft:written_book_content`: `{title, author, pages:[...]}`, each page a text component
(plain text). A page longer than 200 characters is split into several at spaces (a page shows
about 14 lines of 19 characters); titles are cut to 32 characters, the most the game accepts.
Without `author` the book has an empty author. Written plain, the game saves titles and pages
as `{raw:"..."}` (its "filterable" form), which is what `/data` shows.

**Checks** (each is one command; the predicate syntax is in minecraft-tech.md §18):

| Source | Means | Command |
|---|---|---|
| `player.holds(x)` | in **either hand** (main or off hand) | `execute if items entity @s weapon.* <pred>` |
| `player.count(x)` | anywhere in the player's inventory: 36 slots, armour, off hand, the 2x2 crafting grid and the cursor | `execute store result ... run clear @s <pred> 0` |
| `player.has(x)` | `player.count(x) >= 1` | |
| `party.count(x)` | the total over every online player | `clear @a <pred> 0` |
| `party.has(x)` | any player has one | `party.count(x) >= 1` |

`<pred>` (`version::commands::item_predicate`) is `*[minecraft:custom_data~{rml:{item:"x"}}]` for
an item component (`~` is a partial match, so other data on the stack doesn't matter), with one
test per component built on it joined by `|` (alternatives:
`*[minecraft:custom_data~{rml:{item:"best_honey"}}|minecraft:custom_data~{rml:{item:"honey_jar"}}]`);
`minecraft:honey_bottle` for a vanilla item (any honey bottle); and
`minecraft:honey_bottle[!minecraft:custom_data~{rml:{}}]` for `honey_bottle.vanilla`.
[SERVER: the gallery's "What counts as what" counts a chest's stacks with all three.] `clear ... 0` only
counts; with no player (a function running as the server, or nobody online) it fails and the
stored count is 0, so `player.has(x)` is false there.

**Takes** are all or nothing and return whether they took: `player.take(x, n)` counts first and
runs `clear @s <pred> n` only if the player has `n`. `party.take(x, n)` counts the party's
total; if it is at least `n`, the player who caused the event gives first, then every player in
turn (`execute as @a`), each giving what they can of what is still owed. A helper function
(`<ns>:rml.take/<c|i|v>.<item>.<p>`, one per item and size: `c` an item component and those
built on it, `i` a vanilla item, `v` a plain one) does one player's part; `clear` takes
a literal count, so it removes the amount in powers of two (`p`, `p/2`, ... 1). `n` defaults to 1
and must be known at compile time. Takes can be statements (`party.take(glowcap, 5);`) or
conditions (`if party.take(glowcap, 5) { ... }`), also on the right of `&&`/`||` or in an `if`
expression: only the side that is needed runs, so nothing is taken that isn't needed.

**Watching inventories.** What reads inventories (`done={party.has(oswins_lantern)}`,
`party.count(glowcap) >= 5`, in a `when` value or a reactive `{% if %}`) can't be watched
through assignments. It is checked by `<ns>:sys/poll`, which runs each such check (a `when`
check under its guard, see "`when` blocks") and the bound-item drop check. A hidden
advancement `<ns>:sys/inventory` (trigger `minecraft:inventory_changed`, no conditions: any
change to a slot of a player's own inventory: picking up, dropping, moving items in a
container, crafting, `give`, `clear`) runs, as that player, `advancement revoke` and `schedule
function <ns>:sys/poll 1t replace`, so the checks run once on the next tick as the server
however many changes there were, and nothing runs while no inventory changes. It also runs
once after loading and after a player joins (`sys/join/*`). It replaced a timer
(`quests.poll`, every 20 ticks): changes are noticed a tick later instead of up to a second,
and an idle map costs nothing. **Not covered**: a player leaving (their items no longer count
for `party.has`) is noticed at the next inventory change or join; a `when` (which reacts to
turning true) can't miss anything by it. **Needs a client** (the smoke server has no player):
that the trigger fires for each kind of change, including a death's drops and `give`/`clear`
from commands [JAR `InventoryChangeTrigger` is fired by `ServerPlayer`'s container listener on
every changed slot of the player's inventory, which covers all of them as far as the code
shows]; how often it fires in real play.

**Rewards** (std's `<reward share="...">`, see Quests): `share="each"` to every online player,
`share="one"` to the player who completed the quest, or one random online player when nobody
did. A full inventory drops the rest at the player's feet.

**Using items** (`script::held`). An item component whose root item has an `on:use={f}`
binding (`component quest_journal() { <book ... on:use={open}/> fn open() {...} }`) is used
by right-clicking it: its stacks (wherever the compiler makes them) are instantly consumable
(`consumable` with `consume_seconds 0`, no animation, sound or particles), with a
`use_cooldown` of a second in their own group (`rml:<name>`: a held right-click can't flood
chat), `enchantable` removed, and `use_remainder`: a *spent* copy (`spent:1b` in its
`custom_data`, no `consumable`). Consuming it fires the hidden `consume_item` advancement
`<ns>:item/<name>` (matching the item's identity), whose reward, as the player, revokes it,
starts the `use` handlers and schedules `<ns>:sys/items/restore` for the next tick, which swaps
a spent copy in either hand of every player for a full one (`item replace`). Nothing runs per
tick. When an item component wraps another (`component gift() { <lantern/> }`), its stacks are
gifts, and a use runs the lantern's handlers, then any bound where it is wrapped
(`<lantern on:use={f}/>` as `gift`'s root).

**Which instance a stack came from** (user, 2026-11-30 and 2026-12-03; `crate::items`).
Handlers of item events run per component instance, with its params and state, so a stack must
say which instance it came from: `inst:"<id>"` in its `custom_data`. The item events are in one
list, `items::ITEM_EVENTS`, which holds only `use` so far; what only a right-click needs (the
`consumable`, the advancement, the spent copy) goes by `use` itself. One function decides
(`items::instance_id`):
- **No id** for an item without a handler of an item event, even if it has state (nothing a
  player does with a stack can reach the state), and for one whose handlers are all `static`
  (std's journal: one advancement for the type).
- Otherwise the id is a hash (16 hex digits) of what the handlers can tell apart: the instance's
  params (`count` aside) and the inherited properties its component reads
  (`FileTables::prop_reads`, kept per instance in `Instance::read_props`: a charm whose handler
  reads `bless` is two items in two areas setting `bless` differently; a property it never names
  doesn't matter), and the same of the item components it wraps. A param following the state
  counts as its expression, not its value now: `<twin lit={a}/>` and `<twin lit={b}/>` are two
  items even while `a` and `b` agree, and each stays one item when they change. If the item's
  markup draws at random or holds elements given to it (`{children}`), its look counts too.
- **An item with state is an item of its own**: if its component declares `state` that isn't
  `static`, the path of the instance is hashed too. So does one with such a component inside it
  (wrapped, or in its lore). It is enough that the state is declared: a handler that only
  reads it, reads it through a `let`, or changes it through another function needs its own
  instance's just as much, and which members a handler reaches would be a rule nobody could
  predict.
- **So is an item that emits** (user, 2026-12-03): if its component has an `emit` anywhere (in the handler, in a
  function it may call, in any other member: the same reasoning; `Instance::emits`), or such a component is inside
  it. An event goes out where the instance was written, so of two `<horn on:blown={open_gate}/>` in
  two rooms each opens its own gate, and they don't stack.

So two `<charm n={1}/>` stack together and run the same handlers; two `<lantern/>`s with a
`charge` don't stack, and each counts down its own. **An instance is an element as placed**: one
in a chest (with `count={3}`, all three), in each turn of a `{% for %}`, a trade's result, a mob's
drop (every time that mob drops it), or a script's `give` call: one call in one component instance
is one instance (`<instance>/give/<name>`), however often it runs and whoever gets it, and two
calls are two. Each id has its own advancement (`item/<name>`, then `item/<name>-2`... in path
order of each id's first instance) matching it, which runs that instance's handlers and puts
back its stack. `has`, `count`, `holds`, `take` and a trade's cost go by the type and take any.

**Limits.** A use puts back the first stack of its id: an item with only
`static` handlers whose look depends on its params, or one whose look follows the state, is put
back with the first (initial) look (BACKLOG).

**State is per instance, not per stack**: an item component's `state` is one score
per component instance (one per map for `static state`), shared by the party and by every
stack of that instance: a "charged lantern" with `state charge: int = 3` and `fn burn() {
charge -= 1; }` counts down one `charge` however many players hold one of its stacks (and
every other `<lantern/>` has its own). Stacks can't hold a score,
and rewriting a stack's data on each use (`item modify`) is per slot, so per-stack counters
aren't offered. A base item with its own use (food, a bow) keeps none of it:
the item's `consumable` is ours. [JAR `Item.use` starts from `consumable`; `UseRemainder`,
`UseCooldown`; minecraft-tech.md §22.] **Needs a client**: that a right-click consumes it
instantly and fires the advancement, that the swap back doesn't flicker, the cooldown overlay.

**Bound items** (`bound={true}` on an item element; `script::held`): they can't be dropped
(Q puts them back) and are kept on death. Their stacks carry `bound:1b` in `custom_data`.
- **Dropped (Q)**: after an inventory change, `sys/poll` runs `sys/bound/drops`: every item
  entity holding a bound stack, not yet kept, with a `Thrower`, is kept for its thrower
  (`execute on origin`): their id (`<ns>.pid`, the frames' player id) goes on the item entity,
  which gets the tag `<ns>.kept`, `PickupDelay:32767s` and `Age:-32768s` (never despawns), and
  the thrower's `<ns>.bound` is set.
- **Died**: `<ns>.bound` is a `deathCount` objective, so a death sets it too.
- **Back to the player**: the tick function runs `sys/bound/wait` as (and at) every player
  whose `<ns>.bound` is set: bound stacks lying within 8 blocks with no thrower (a death's
  drops) are kept for them; then every item entity kept for them is moved to them (`tp`),
  with `PickupDelay:0s` and `Owner` their UUID (only they can pick it up), so the game puts it
  back in their inventory: at once after a drop, after respawning for a death (while they are
  dead it waits at their side). When none is left, `<ns>.bound` is reset. Cost per tick: one
  selector over players with the score (nobody, while nobody waits).
- **Put into a container** (user, 2026-11-30): moving an item out of a player's inventory in a
  container screen changes their inventory [JAR `ServerPlayer`'s container listener fires
  `inventory_changed` for every changed slot of the player's own inventory], so `sys/inventory`
  tags the player `<ns>.inv`, and the poll runs `sys/bound/boxes` as (and at) each tagged
  player: their ender chest (`enderchest.*`), then every container block of the built world
  within 10 blocks of them (the game closes a container screen beyond reach + 4 [JAR
  `Container.stillValidBlockEntity`]) holding a bound stack: each such slot's stack moves into
  a new item entity (`item replace entity ... contents from block ~ ~ ~ container.<n>`, a
  macro per slot), kept for that player (as a thrown one), and the wait brings it back to
  them. While they carry a bound item on the cursor (`player.cursor`, dragged in the screen:
  the container's slot changes after their inventory did), they are looked at again each tick.
  The containers are found after realize (`script::held::bound_containers`, every block entity
  whose block holds items: chests, barrels, hoppers, dispensers, droppers, furnaces, brewing
  stands, shulker boxes, decorated pots, chiseled bookshelves). Cost: nothing while no
  inventory changes; per change, one distance check per container for each changed player.
  **Limits**: containers that appear only through a reactive change aren't watched, nor
  entity containers (a chest minecart, a donkey's pack, an allay), item frames or armour
  stands, nor bundles (a bound item in a bundle is in the player's inventory; a dropped bundle
  isn't bound). With two players next to a container, the item goes back to the first one
  whose inventory changed.
- A thrower who isn't online can't be found: their item stays kept where it lies.
- [SERVER] the claim (`data merge` on an item entity: kept, `PickupDelay`, `Age`) and every
  function load (runtime probe); a thrown item whose thrower isn't online isn't claimed; a
  bound stack in a chest is moved out into an item entity kept for the player
  (`sys/bound/box` run at the chest from the console: the macro, `item replace ... from
  block`, the claim). **Needs a client**: a real Q-drop and a death (the smoke server has no
  player), a real container screen (the `inventory_changed` trigger, the cursor case, the
  ender chest).

**Giving.** `player.give(x)`, `player.give(x, n)`, `party.give(x)`, `party.give(x, n)`: `x` is an
item type (`emerald`, `lamp_oil`) or an item element (`<journal_page n={3}/>`). Expansion builds
the item of each `give` call when it expands the component instance whose function it is
(`Instance::script_items`, in the instance's scope: its params and properties; an item component
named by its type is built with its defaults), and `crate::items` makes its stack, tagged as
everywhere. A param of the element that depends on runtime state, or on a local, is a build error
("an item given by a script is built at compile time, but its `n` depends on runtime state").
`n` copies are given (`give(<lamp_oil count={2}/>, 3)` gives 6); `n` must be known at compile time.
`player.give` is `give @s[type=minecraft:player] ...` (nothing when the server runs it), and
`party.give` is `give @a ...`. `has`, `count`, `holds` and `take` take only an item type: an
element there is a checker error explaining that they match by identity.

Not done yet: `party.any(..., holding:)`, `party.near(...)` as a receiver. Drops use
`crate::items`, so they get the tag. Pickups: see below.

## Pickups

`<pickup>` is an item lying in the world (`<pickup><glowcap count={2}/></pickup>`;
`look="glow_lichen"` shows that block's item instead of the first item). Layout places it as a
one-block entity; realize draws an `item_display` there showing the item as it looks on the
ground (`item_display:"ground"`, turning to face the viewer like a dropped item,
`billboard:"vertical"`, a quarter block up), and the script compiler puts a click box over it
(an 0.8-block `interaction`, the same advancement mechanism as `use`; both carry the click
tag). Right-clicking it runs `<pickup>.click` as the player:

1. once only: `#<pickup>.taken` in `<ns>.state` (a second click, or a second player, gets nothing);
2. the item display and the click box are removed (`kill @e[tag=<click tag>]`; display and
   interaction entities leave no puff or drops);
3. its items are given by the pickup's `share`: `"each"` (the default) to every online player,
   `"one"` to the player who picked it up (one random player when the server runs it);
4. the player sees "Picked up: <names>" on the action bar;
5. `use` handlers bound to the pickup run, then the `pickup` event: `on:pickup` bindings on the
   pickup and on the elements around it in its component's markup, that component's `on
   pickup` members, and on outward with `bubble pickup;` (like an `emit`).

Its items are decided at the click: a reactive `{% if %}` among them gives the items of the look
the state gives then (the display shows the initial look's first item). A pickup in a reactive
`{% if %}` comes and goes with its case (as an entity), and isn't
summoned again once taken.

Why not a dropped `item` entity (no despawn, no pickup delay)? Picking one up is the game's
own code: it fires nothing a datapack can hook per item, gives the stack to whoever touches it
first (so `share="each"` couldn't work), and the item can be knocked about by explosions or
water, burn, or merge with others. A display with a click box stays where layout put it.
**Needs a client**: that the click box takes the right-click (as for `use`), how the item
looks.

## Built-ins

Supported: `party.say(text)` (chat to everyone), `player.tell(text)` (chat to that player),
`player.actionbar(text)`, `party.title(title, subtitle:)`, `sound(at, id, volume:, pitch:)` and `particles(at, id, count:, spread:, ring:, disc:, wave:, offset:)` at an
element's position (constant volume, pitch, count, spread and shape; particles that need options are a
warning; shapes below), `party.checkpoint(at)`, `command("...")` (a constant raw command), `chance(p)`,
reading another component's `pub state` and `pub let` (`#q.started`, `#q.two.active`: the state's
score, or the `let`'s value lowered in that instance), `x is ref T` (known when compiled: the element's component or kind), the item
checks, takes and gifts (`player.holds/has/count/take/give`, `party.has/count/take/give`, also of
an item element placed in a record: `for item in items.children { party.give(item); }`; see Items),
`choose` (see Choices).

**Particles** (`script::particles`). `particles(at, id, count: n, spread: s)` is one vanilla
burst: `n` particles in a box `s` blocks each way. `ring: r` draws a horizontal ring of radius
`r` round the spot (at its middle's height, an entity's one block up), `disc: r` a filled disc;
`count` is the shape's total, shared among its points (at least one each), and `spread` the
jitter of each point (a disc's points also spread over the gap between them). The particle
command has no ring shape, so a shape is one command per point, about 1.5 blocks apart: at
most 64 on a ring; a disc's rings are spaced so it keeps to about 128 points. `wave: t` grows
the ring or disc from nothing to full size over `t`, a step every 2 ticks (at most 20 steps):
the first step is drawn at once, each later one is its own function scheduled with
`schedule ... append` (so the call doesn't wait, and two waves at once both play). `count` is
the full-size shape's; smaller steps get fewer (a ring's count grows with its radius, a disc's
with its area), so the density stays. Errors: both `ring:` and `disc:`; `wave:` without
either; a radius not in `0 < r <= 48`; a wave round an entity known only at runtime (its later
steps run as the server). The wayshrine's `kindle()` (`examples/lamplighter/lib/lamplight.rml`)
is `particles(lamp, "end_rod", count: 700, spread: 2.0, ring: 24, wave: 16t)`. [SERVER: the
lamplighter's smoke run schedules `kindle`, so every step's commands load and run; how it
looks needs a client.]

**Offsets and angles.** `offset: vec(x, y, z)` moves a particle spot by that many blocks (x
east, y up, z south; a `Vec` must be known when the map is compiled: a `vec(...)` of known
numbers, a `let` of one, or a param). `sin(degrees)` and `cos(degrees)` are compile-time
built-ins (in markup, `build` and runtime code alike); in runtime code the angle must be known
when the map is compiled (`sin` of a state is unsupported, a warning). Degrees, not turns:
reals are hundredths, so a hundredth of a turn (3.6 degrees) would be too coarse; the result is
in hundredths too (`cos(60.0)` is 0.5, `24.0 * cos(22.5)` is 22.08), from the layout's fixed
polynomial (`layout::frame::sin_cos`), so it is the same on every machine. Tests:
`expand::tests::sines_and_cosines_in_degrees`,
`script::tests::particle_offsets_and_sines_are_folded_when_compiled`.

**`party.random()`** is a `Player`: one online player, chosen where it is used. A call on it
runs as that player: one command as `execute as @r run ...`; several (text with runtime cases)
under a tag, so they reach the same player. Kept in a `let` and used more than once (the name
occurs again in the rest of the function), it is chosen once: `tag @a remove T`, `tag @r add
T`, then `execute as @a[tag=T,limit=1] run ...` for each use (the tag stays until the next
choice). Only `Player.*` actions take one; passing it as a `Player` param is unsupported (that
param is the player the call runs as).

`party.checkpoint(at)` sets every online player's spawn point to the road spot nearest the
element (elements are often solid; the road always has room to stand) and records it in
`#checkpoint`; players who join later are placed there. A checkpoint is reused when two
elements share the spot.

Entities: their fields and methods, `party.near`, `party.any`, `party.effect`, `spawn_near`
(see Entities, Spawners). `wait if c { 8s } else { 15s };` chooses among durations known at
compile time. `choose` is supported (see Choices).

Not supported yet (a warning; the statement is left out): `cutscene`,
`party.fade_out/in`, `lock_doors`/`unlock_doors` on a player's room (a runtime room), `swing`,
passing text to a function (so std's `quest.hint(...)` is left out), runtime `|` choices, lists,
text state. A left-out statement is a comment
in the generated function too. Note that leaving out an `if` whose condition is unsupported
leaves out its branches as well.

## `when` blocks

`src/script/when.rs`. `when value { ... }` (LANGUAGE.md §9) runs its block each time `value`
turns true. Expansion evaluates `value` per component instance, like a reactive attribute
(`Instance::whens`: a param reads what the use gave it, usually a residual reading state); the
compiler lowers it and watches it like a reactive `{% if %}`: every assignment to a score it
reads calls `<instance>/when.check`, and one reading inventories is checked after inventory
changes (`sys/poll`, see Items, "Watching inventories") instead, under a guard: the leading
conjuncts of the value that read only scores (`execute if score #<step>.active ... matches 1
run .../when-2.e1.check`), so a quest step watching inventories costs one condition per
inventory change while it isn't active. The check
computes the value; if it holds it runs
`.rise`, else it sets `#<instance>.when` to 0. `.rise` returns if `#<instance>.when` is already
1, else sets it and starts the block (`<instance>/when`, a unit like a handler with no params;
one that waits gets a frame). On load (once the world is there: "The first load") the remembered
values are set only if unset, then every check runs once, so a value that holds at the start runs
its block once, and `/reload` doesn't run it again. A check called from an assignment runs inline, as whoever assigned; `player` is
optional in the block regardless. Cost: nothing per tick; per assignment to what it reads, the
check (one condition) and a call; per inventory change, the checks reading inventories.

**`when value changes { ... }`** (user, 2026-12-01; LANGUAGE.md decision log) runs its block
each time the value changes at all, not only when it turns true. The value is anything kept in
a score (an `int`, a `real` in hundredths, a `bool` as 0/1, an enum as its variant index; the
checker rejects others), watched the same way. Its check computes the value and compares it
with the remembered one (`#<instance>.when` holds the value itself): equal, it returns; else it
remembers the new value and starts the block (no `.rise`). So an assignment that leaves the
value as it was, or one to something it doesn't read, runs nothing, and one change runs the
block once however many times the value reads what changed. **On load** the remembered value
is set, only if unset, to the value's **initial** value (the residual evaluated against the
initial state, `reactive::Initial`), then the check runs: the block runs on the first load
only if the value already differs from what the initial world shows (a world whose state was
changed before the pack first loaded). A value with no initial value (a function call, an
entity's `max_health` written as a non-constant (its `health`), a `when` in a `for` member, which expansion
doesn't evaluate) starts from what it is at the first load, so it doesn't run then. `/reload`
keeps the remembered value. `static when ... changes` is one check for the type, like `static
when`. `player` is optional in the block.

```
component column(height: int = 1) -> Prop {
    state shown: int = height;
    fn build(box: Box) { for y in 0..height { box.set(0, y, 0, "gold_block"); } }
    when height changes {
        while shown < height { box.set(0, shown, 0, "gold_block"); shown += 1; }
        while shown > height { shown -= 1; box.clear(0, shown, 0); }
    }
}
```

The value is watched through its sources like any reactive value ("Reactive sources"): `when
!boss.alive { ... }` runs when the boss dies (the health poll), `when boss.health < 10` when its
health drops below 10, `when party.inside(hall).size() > 0` when someone enters the hall,
`when lamps() >= 3` through what `lamps` reads. A value the runtime can't observe is an error
(it was a warning, and the block never ran).

**In a `for` member** (`for s in parts.children { when s is ref step && s.ready { advance(); } }`): one
block per element of the list (an element's `children`, or `T.all`), known when the map is
compiled. The value is lowered from the source with the loop variable bound to the element (not
from expansion, which doesn't know the elements), and the block is a unit specialised to that
element (`UnitKey::elems`), like a function taking an element. An element for which the value is
never true (`s is ref step` for a reward) gets no block.

## Records at runtime

A record (`<record>`, LANGUAGE.md §5) is a component instance like any other: its state,
functions and events compile as usual, and layout gives it no space (its script's `here` is its
nearest placed ancestor). `for x in T.all { ... }` in runtime code is **unrolled**: the records
of type `T` in source order (tree order for one written once and placed several times) each get
a block `<fn>.body<n>` with `x` bound to that record, chained into the rest (`.next<n>`), so
`return` and waits inside work as in any block. So is a `for` over **`x.children`** (`for s in
parts.children`): the elements placed directly in `x`, in order, without text and what sits under
a reactive `{% if %}` (`Instance::placed_children`); `x` is anything known when compiled: a ref,
an `#id`, a loop variable. A component reaches what it placed from its own `children` this way,
through a ref on the element it puts them in (`<record ref="parts">{children}</record>`). A `for`
over the param itself is an error: it is markup to place (LANGUAGE.md §4). A `&&`/`||` whose left
side is known (`s is ref step` for one element) doesn't lower its right side, and an `if` known
false doesn't compile its branch, so `if s is ref step { s.begin(); }` compiles only for the
steps. Any other `for` over a list is still unsupported (a warning).

## Quests

Quests are **std code**: `std/quests.rml` (docs/proposals/quests-in-std.md, revision 3, and the
follow-ups of 2026-11-30) defines `<quest>`, `<step>`, `<reward>` (records) and
`quest_journal`, on general features only: `pub state` / `pub let`, `#id.ref`, `for` members
with `when` blocks, `x is T`, styled text, `player.tell`, `party.random()`, the `join` event and
a usable, bound item. A map imports it (`import "std/quests.rml";`); one that wants other quests
writes its own on the same features. **The compiler knows nothing about quests.**

**What std's quest does** (read `std/quests.rml`; it is short):
- A quest has `pub state started` (from `active`, or `start()`) and `completed`, and `pub let
  running`; a step has `pub state active` and `completed` (latched: a step stays completed
  when its `done` later turns false). They are ordinary state: `#<quest path>.started`,
  `#<step path>.completed` in `<ns>.state` (a step's path is `<quest>/parts/<ref>`).
- **Steps are sequential**: only the first step not completed is active. `when started` (it
  also fires on the first load, for an `active` quest) makes the first one active; one `when`
  per step (`for s in parts.children { when s is ref step && s.ready { advance(); } }`, `ready` being
  `active && done`) completes the active step when its `done` holds, so a condition that held
  early completes its step as soon as it becomes active. `advance()` completes the active step
  ("Done:", then the next is active, "Next:", or the quest completes); `complete()` completes
  the quest ("Quest complete:", its rewards, `emit done`), leaving the steps that weren't done
  as they are. `abandon()` gives a running quest up ("Quest given up:", `emit abandoned`): none of it counts as done and it can be
  started again; what the map changed along the way is the map's to put back (`on:abandoned`). `start()` says "New quest: ... (right-click your Quest Journal)" and the first
  step's "Next:", and emits `started`.
- **Watching**: each step's `when` is checked on every assignment to what its `done` reads
  (nothing per tick), and a step reading inventories after inventory changes (Items,
  "Watching inventories"), guarded by its `active` score.
- **Rewards** (`<reward share="each">`, `grant()` when the quest completes): `share="each"` to
  every online player; `share="one"` to the player who completed it, or, with nobody (a step
  reading inventories completed it), to one random party member (`party.random()`). Items
  shared differently go in two rewards.
- **The journal** (`quest_journal`): `quest`'s `static on join(first: bool)` gives one to
  every player on their first join (once, however many quests); it is a book (`name="Quest
  Journal"`, a lore line, `stack={1}`, `glint`, `bound`, `on:use={open}` with a `static fn
  open`, so one detector for the type), so it can't be dropped, is kept on death, comes back
  out of a container it was put into, and right-clicking it prints the log to that player: "== Quests ==", "No quests yet."
  if none started, then every quest started so far (`main` ones first, then in source order):
  a finished one as `<title> (complete)`, a running one in gold; its steps done as `[x]` and
  the active one as `[ ]` (later steps aren't shown: they appear one by one, as "Next:" says).
  A map without quests has no journal.
- Chat lines are styled text (`<text><gold>"[{title}] "</gold><green>"Done: "</green>{s.text}</text>`),
  which compiles to the same coloured components the native quest wrote.

Changes from the native journal (2026-11-30): it goes to the first free slot (`give`) instead
of the last hotbar slot; there is no `/trigger quests` any more. (Its name is an `item_name`
again, not italic, like every item's `name`; a journal put into a chest comes back, since
the language follow-ups of the same day.)

## Choices

`choose { "Option" => stmt, "Other" if cond => { ... }, }` (LANGUAGE.md §10, §11; `src/script/
flow/choose.rs`; the decision "A question inside a function that locks", docs/proposals/
script-ir.md) shows its options to the player the call runs as, and the call waits (on its frame,
so the function can wait) until somebody who was shown them picks one; then that option's body
runs, **as whoever answered**, and the function goes on after the `choose` (as them).

- **Clickable chat** (the default since the second play-test; the user doesn't like the
  dialog): a gray "Choose:" and one `[Option]` line per option, each with a `click_event`
  running the trigger.
- **A dialog screen** (`rmlc build --choices dialog`): `dialog show @s {type:"minecraft:multi_action",...}` with
  the definition inline, so the datapack has no `dialog` registry entry and no experimental
  warning (research rpg-runtime.md §2). One button per option; the title is the speaker of the
  last dialogue line before the `choose` in that function, the body that line (when it is
  plain text). `pause:false`, so singleplayer doesn't pause. A footer button "Later" (also what
  Escape does: a multi-action dialog's cancel action is its exit action [JAR
  `ButtonListDialog.onCancel`]) closes the screen and puts the options in that player's chat
  instead, where they stay clickable: a closed screen never strands the conversation.
- **Conditions**: an option whose `if` doesn't hold *for that player* isn't shown to them (the
  conditions are computed as each player it is shown to). A dialog is emitted per combination of
  the conditional options (at most 4, else the options go to chat). An answer counts only if its
  option's condition still holds for who answered when it arrives (otherwise they are asked
  again). With no option shown, nothing is chosen.
- **Who was shown it** is a record: a marker at the frames' spot (tag `<ns>.asked`) with the
  question's frame id and the player's id (`sys/q/ask`). Showing a question to a player drops their
  records of other questions *outside a lock* (`<ns>.free`): a newer question takes the open
  one's place (`concurrent`, `restarting`); inside a lock it doesn't.
- **In a function that locks** (`exclusive`, `queued`, or a call such a one waits for: frames
  tagged `<ns>.lock`), the open question is what the lock waits for: calling the locking
  function meanwhile shows it again, to the caller (`<fn>.again`, from the frame runtime's
  `sys/q/again`, which follows the frames the locking call waits for), the same player at most
  once a second (`crate::reference::AGAIN` ticks, by the record's time).
- **Answers** come back through `/trigger <ns>.choice set <n*100+i>`: `n` numbers the `choose`
  statements of the map, `i` the option (1-based; 0 is "Later"), so a click on an old line of
  another `choose` is ignored. Any player may run `/trigger` once it is enabled for them
  (`scoreboard players enable`), with no operator rights and no confirmation screen (research
  §2). Every tick the waiting call looks at each player with an answer who was shown the
  question (in player order: two answers between the same two ticks can't be told apart by a
  datapack); the first whose option holds for them counts. The frame then runs as them (its
  `pid`), and the answer is said to everyone like a spoken line of theirs (`tellraw @a` with a
  `selector` part: "Bo: Yes"), without a reading pause.
- **When there is nothing to wait for**: if the call has no player (it was started by the
  server, `on start`, or its player had left), or nobody who was shown the question is in the
  game any more, `choose` picks nothing and the call goes on after it. There is **no timeout**:
  somebody who is online can always still answer (from the screen, or from chat after "Later").
  An author who wants a fallback writes an option for it ("Not yet.").
- Option texts must be plain text (no `{...}`; a warning, and the `choose` is left out).

A conversation with a question is one `exclusive fn` (Mira in `examples/lamplighter`, the
gallery's "A conversation" and Nan): whoever talks to the NPC while it waits for an answer is
shown the question too, so a player who walked off doesn't keep it from the others.

Cost: while it waits, a few selectors over the records per tick, plus its conditions per player
with an answer. **Needs a client**: that the screen shows and its buttons run `/trigger` without a
confirmation screen, that Escape runs "Later", that chat links work, how the spoken answer looks.
The smoke test only shows that every `dialog show` and chat line parses when the functions load
(an inline dialog is decoded then [JAR `ResourceOrIdArgument`]) and that a `choose` run from the
console goes on without a choice. The kept programs `tests/scripts/question_*.rml` play the rest
in the simulator.

## Debug build

`rmlc build --debug` (and `scripts/play.sh --debug`) adds a debug book for play-testing
(`src/script/debug.rs`); without it nothing below is compiled and the datapack is
byte-identical (`script::tests::a_debug_build_adds_a_book_whose_lines_teleport_and_start_functions`
checks that no function or line mentions it). The book is given (`<ns>:sys/debug/book`) when
the map first places a player (`player/place`); `/trigger <ns>.debug set 1` gives it again.
Every line of it is generated from the map, in this order:

| Section | Lines | What a click does |
|---|---|---|
| Areas | the map's areas along the route (`emberwick`, `road`, `mirefen`...; the component that made each, `road` for a plain stretch) | teleports to the road spot nearest the area's middle |
| Places | every element with an `#id` that takes a place (not a quest) | teleports to where a player can stand at it: a free floor cell of its room, the entity's own spot, the road beside a prop (as `teleport_to` picks) |
| Events | every `pub fn` without parameters of a component placed with an `#id` (`fen_shrine.kindle()`, `underdelve.drain()`, `warden.wake()`, `lens.complete()`) | starts it as the player who clicked, as an event would (a function that waits gets its frame) |
| State | `show state` | one chat line per component instance with runtime state: `#id`, or `ref (component)`, or the component (numbered when shown again), then each value as a score (a `bool` 0/1, a `real` in hundredths, an enum its index) |

So an author puts something in the book by giving it an `#id` (the lamplighter's shrines, the
hall, the lamp room, the warden), and makes an event forceable with a `pub fn` on it (the
Underdelve's `drain()`, split out of its `on turned`).

**How a click runs.** Each line is a `run_command` click (`/trigger <ns>.debug set N`, `N` from 2):
a trigger needs no operator rights and no confirmation screen, like `choose`'s chat links. The
load function adds the trigger objective; the tick function runs `<ns>:sys/debug/run` as
every player whose trigger is set and enables it again for everyone (`scoreboard players
enable @a`, every tick: a debug build only). `run` copies the number, resets the trigger and
runs line `N`'s function `<ns>:sys/debug/e<N>`, which is top-level (it runs the calls of
waiting functions it started before it ends, see Frames). The book is a `written_book` item
(`version::chunk`'s `written_book_content`, pages of styled text with click events), ten lines
to a page, a page per section.

**Tests.** The unit test above runs a teleport, a function and a waiting function through the
trigger in the interpreter. On the server (`scripts/smoke-test.sh --debug`; `{debug:LABEL}` is
a line's function, `{debugat:LABEL}` where its teleport goes):

  ```sh
  scripts/smoke-test.sh --map examples/lamplighter/map.rml --debug \
      --run 'summon minecraft:marker ~ ~ ~ {Tags:["dbg_a"]}' \
      --run 'summon minecraft:marker ~ ~ ~ {Tags:["dbg_b"]}' \
      --run 'execute as @e[tag=dbg_a] run function {debug:fen_shrine}' \
      --run 'execute as @e[tag=dbg_b] run function {debug:lamp_room}' \
      --run 'function {debug:fen_shrine.kindle()}' \
      --run 'function {debug:underdelve.drain()}' \
      --run 'function {debug:warden.wake()}' \
      --run 'function {debug:show state}' \
      --expect 'positioned {debugat:fen_shrine} if entity @e[tag=dbg_a,distance=..0.1]' \
      --expect 'positioned {debugat:lamp_room} if entity @e[tag=dbg_b,distance=..0.1]' \
      --expect '{swaplook:fen_shrine/plaza/group/i=0/brazier:1}' \
      --expect '{swaplook:fen_shrine/plaza/group/i=3/brazier:1}' \
      --expect '{swaplook:fen_shrine/plaza/group/lamp:1}' \
      --expect '{swaplook:i#3=0/murk_tangle:1}' \
      --expect 'if score #last_lamplighter/map/quest.lamps_lit last_lamplighter.state matches 2' \
      --expect '{swaplook:great_hall/group/hall_floor:1}' \
      --expect 'unless data entity @e[type=minecraft:skeleton,name="The Murk Warden",limit=1] {NoAI:1b}'
  # Every debug function loads; the markers land where the book's teleports go; lighting the
  # Mirefen's shrine from the book lights its braziers (cold campfires to signal fires) and
  # lamp, lifts the fen's gloom (the tangles past the shrine flower) and counts the lamp;
  # draining the hall and waking the warden work from the book.
  ```

**Needs a client:** that the book's lines are clickable and run the trigger without a
confirmation screen (as `choose`'s chat links), and that a teleport into a tower room lands
on its floor.

## Testing

### The safety net

Three judges of compiled functions that know nothing of how they were compiled
(docs/proposals/script-ir.md, section 6): what a program *means* (the reference interpreter), what its
commands do *as we understand them* (the simulator), and what they *do* (the real server).

| What | Where | Run |
|---|---|---|
| The reference interpreter, over the checked syntax tree | `src/reference/` | `cargo test reference::` |
| Random programs, meaning against compiled code in the simulator, with poison | `src/script/net/` | `cargo test net:: -- --nocapture` |
| Kept programs, with what has to come out | `tests/scripts/*.rml` | the same |
| The simulator against the server: 300 programs and the command facts | `scripts/net-server.sh` | by hand, a few minutes |

**The switch.** `script::net::REWRITTEN` is `true` since the compiler was rebuilt on its IR (2026-12-05): every
program here has to pass, generated, kept and by hand. (While it was `false`, failures were printed and didn't fail
the suite, and a kept program with a `// todo:` line had to fail; none has one any more.)

**The reference interpreter** (`crate::reference::Machine`) runs the functions of an expanded map from the syntax tree, with the
checker's tables and the evaluator's own operators, and nothing of the script compiler. `load`, `join`, `call`, `tick`,
`answer` and `leave` drive it; states, a trace of chat lines and world effects come out. It covers the whole statement
language but `cutscene`, locals and states of every runtime type, optionals, `when`, events, waits, policies and questions; it
stops with "unsupported" at anything else (`static` members, inventories, entities, the `box`, `x is ref T`). It is
meant to become the interpreter of `rmlc test`. Its module comments are the exact description of the order of things:

- Left to right, each thing read when it is reached; arguments as they are written. `x += f()` is `x = x + f()`. Only the side that is needed
  of `&&`, `||`, `??`, `if`, `wait if`.
- An assignment checks every `when` that reads the state (on whichever side of an `if`), in tree order, then in
  the order they are written, each with its block before the next. The new value is remembered before the block runs.
- A started call (`fork`, `emit`, a `when`, a call statement, a handler) runs at once, up to its first wait, whether or
  not it can wait; then the starter goes on (the ruling "starts run in place").
- Of the calls that can go on at once, the one started first goes first. Calls due in one tick are resumed one after
  another, and what one of them starts runs before the next. *Which* of two calls due in the same tick comes first isn't promised.
- Policies also hold for functions that never wait but come back to themselves (`src/reference/calls.rs` has the
  table; `choose.rs` has questions).

**Readings, and the rulings on them** (main session, 2026-12-05; docs/proposals/script-ir.md, "Rulings"):
- `restarting` stops the running call *there and then*, with the calls it waits for, whether it waits or not (a function that
  never waits: once the new call has run). `queued`: the waiting call runs as soon as the running one ends, before that one's caller goes on.
- Starts run in place, waiting functions included (above).
- Several `when`s that read a state: in tree order, then as written; a `when` reads every state its value names, on both sides of an `if`.
- After a `choose`, `player` is who answered *in the call the `choose` is in*; the function that waited for it keeps its own `player`.
- The answer to a question is shown like a spoken line but doesn't wait to be read. A newer question outside a lock takes the place of an
  open one for that player; inside a lock it doesn't.
- Calls due in the same tick run in no promised order; calls ready at once run oldest first.
- A call made from the console between two ticks counts its waits from the next tick (as the game does: section 29 of
  minecraft-tech.md).
- Two answers given between the same two ticks can't be told apart by a datapack (the trigger scores say no order): the compiled
  question takes the first player in player order whose answer holds. The kept programs answer one per tick.

**The contract with compiled code.** The net finds its way by names the compiler promises ("Naming"): functions
`<instance>/<fn>`, `<instance>/on.<event>`, `<instance>/when-2`, `<instance>/when-2.check`; a state in
`#<instance>.<state> <ns>.state`; `<ns>:load` and `<ns>:tick`; chat as `tellraw`, a question's options as clickable
lines `[Option]` with a `/trigger` command. And by who may rely on which score:

- **Poison** (`src/script/net/poison.rs`). A score in `<ns>.var` belongs to the function it is named after
  (`#<instance>/<fn>.<anything>`; a `when`'s `.check` is a function of its own), `#sys.<anything>` to the runtime, any other
  is a temporary of nobody. *At a call, and when it returns, the temporaries are garbage, and all of the callee's own
  scores.* So a function that comes back to itself finds its scores
  overwritten: **whoever makes the call saves what it still needs.** Two things get through: the params going in
  (`#<fn>.<param>`, `#<fn>.<param>.<anything>`), the result coming back (`#<fn>.ret`, `#<fn>.ret.<anything>`), until the next call.
- A call is running the function's own id. Its pieces (`<fn>.<anything>`) are the same call, however they are reached.
- `<fn>.resume` runs one piece of a call that waits, as its frame. When it begins and ends, all of `<ns>.var` but
  `#sys.` is garbage: only what is on the frame survives a wait. The same when a command chain ends.
- Scores in other objectives, entities' scores, tags and command storage are never touched.

A garbage score isn't overwritten; reading it gives a wrong value. So copying one about (saving a local nobody will need) is fine.
To change the contract, change `poison.rs` and this list together.

**How the judge plays the compiled side** (`judge.rs`). A call from a program's `// run:` line is a call from outside (a
click): the frames it made ready run when it is done (`sys/frame/drain`), as the reference's `call` does; the function
itself doesn't drain, since other calls call it too. Each map is loaded twice: with its chunks there, as `/reload` does, and as on a world's very
first load, where the chunks come a few ticks later and the case is played from the tick what the load starts has run
("The first load"). Skipped: calls due in the same tick (no order promised), and programs too long for the reference.

**Generated programs** (`generate.rs`). A program is one component rooted in a `<record>`, with states, two to seven
functions, up to two `when`s, perhaps a second component inside it that has events, and a short script of who
calls `go` when (Alex, Bo, the server) and who leaves. 200 are in one map, compiled once. Each is played on
the reference and in the simulator, with all rolls low, then all high, and after every tick every state has
to be equal; at the end also the chat, line by line. `mark(k)` makes the state `t` `t * 31 + k` and gives `k` back, so the
order of everything is in one number. Every program ends (what can come back to itself takes `fuel`). A program whose outcome
depends on which of two calls due in one tick comes first is played but not judged.
`RML_NET_COUNT` (200) and `RML_NET_SEED` (1) choose how many and which; `RML_NET_SHRINK=n` makes the first `n`
failures small and prints them (a failing run after the switch does that anyway). `RML_NET_AVOID='wait;&&'` leaves
out the programs whose source has one of these texts, to see what is wrong besides something known.

**Kept programs.** What the shrinker prints goes into `tests/scripts/<name>.rml`, the component renamed `<name>`,
with what has to come out, and stays. Random programs are never kept. The comment lines (`run`, `ticks`, `expect`,
`says`, `todo`) are explained in `src/script/net/kept.rs`. The same form holds the hand-written ones: the bugs of the
proposal's section 1.2, the policies of functions that come back to themselves, and questions. Four tests that need an entity, a
dialog or an inventory are in `src/script/net/by_hand.rs`.

**The server run** (`scripts/net-server.sh`). One datapack holds 300 generated programs (what compiles whole and
draws nothing at random; there are no players) and the **command facts** (`src/script/net/facts.rs`): one tiny function for each
thing the simulator assumes about a single command. The programs run twice, first one after the other, then all overlapping. Every score is
then read from the console and compared with the simulator's; all differences are listed. Run it after
changing `sim.rs`, the generator or the Minecraft version, and when the compiler uses a command in a new way
(add a fact for it). It uses the smoke test's lock, RAM rule and port. What needs a player (inventories, clicks, `player` after a wait) it can't judge.

### The rest

- `src/script/flow/tests.rs`: arithmetic exactness against the evaluator, through whole compiled maps (see Numbers).
- `src/script/tests.rs`: small maps through the whole pipeline, run in the interpreter
  (`src/script/sim.rs`): state, `if` chains and `return`, loops, `wait` resuming as the player,
  runtime `|` choices (text and numbers, every alternative reachable, one draw each), build
  helpers returning blocks left out,
  calls waiting for waiting functions, `fork`, `emit`/`bubble`, dialogue, text with reals and
  bools, quests, checkpoints, `start`, item checks, takes, steps watching inventories and rewards (with a
  modelled inventory), warnings, determinism, and the tiny map's `light()`. Frames:
  overlapping calls keeping their own locals and params, each policy (a caller of an ignored
  `exclusive` call going on, a `restarting` call cancelling what it waits for, and one
  restarting itself), `wait until` on each frame, a player leaving mid-wait, `parallel`,
  recursion of a waiting function, and every frame removed at the end. The interpreter models
  markers (summon, tags, kill) and runs `<ns>:sys/frames` each tick.
  The interpreter asserts the "explicit `return`" invariant.
- `src/script/reactive_tests.rs`: reactive entities (a quest start swapping a wolf for a cat and
  its click box, state toggling an entity back and forth, nested switches, every case placed in
  the reserved room), reactive blocks (a toggle placing the right templates, a chunk that isn't
  loaded changing when its marker appears, the tiny map's lit-variant templates applied to the
  unlit world giving the lit world block for block, and the lamplighter's lamps, tangles, hall
  and beacon, with the flooded hall's water still; the hall drained and flooded again in the sim,
  its commands applied to the world by a model of `place template` read from the template NBT,
  waterlogging included: every block as drawn, steps dry), trades (offers NBT, no click box over a trader, its `talk`),
  `give` (types, elements, counts, the runtime-param error), the `share="one"` error, the
  checker error for an element in `take`, the reactive probe and Biscuit in the lamplighter map
  (he appears when Pip asks, and once found lands on a free cell inside Pip's house; Bram and
  Nell, the Last Wick's keeper, trade; Nell sells the food). Reactive attachments: a building's
  `<lamp_hook lit={burning}/>` swapping only its cells and the join beside them (the lit look's
  templates applied to the unlit world give the lit world, and back), its update placing each
  look's templates on a flip, the same inside a reactive `{% if %}` (a dimension of its unit),
  two touching ones never sharing a cell; the probe's chimney.
  The interpreter models summoned entities (type, tags, data) and `kill @e[tag=...]`.
- `src/script/static_tests.rs`: `static` members (a static handler running once per join with
  three instances while each instance's own handler runs once each, a static function and
  state shared by all, reached from outside through an instance, `/reload` keeping static
  state, nothing compiled for an unused component, one journal with three quests) and
  per-instance item use (two charms with different params each running their own handler,
  equal params sharing an id, a static handler one per type, the restore per instance; a
  property the handler reads splitting the id, one it never reads not). `src/script/instance_tests.rs`:
  which instance a stack came from (equal items with state apart, each use changing its own; equal items
  that emit apart, each event arriving where its item was written;
  one `give` call one instance; no id without an item event handler or with only `static` ones;
  state of a component inside the item; a wrapped item component; a param following the state; a
  random look; an item given by a given item; a usable or bound item as a trade's cost). More
  `static`: members reached
  through the type name (`counter.sum()`, `counter.total`), a `static when` compiled once.
  `src/script/text_tests.rs`: `{% for %}`/`{% if %}`/`{% pick %}` inside `<text>` in runtime
  code and in markup (an item name and lore), a runtime `{% if %}` as cases, a hover text with
  a score, clicks split by a `bool` and an enum, a runtime hover reaching chat through a text
  param. The `{% if %}` audit ("Where reactive `{% if %}` works"):
  `check::tests::a_reactive_if_inside_something_written_once_is_an_error` (every error case
  read directly, and the places where it works) and
  `expand::tests::a_runtime_choice_reaching_something_written_once_through_a_param_is_an_error`.
  `src/script/runtime_tests.rs` also has bound items put into containers (the checks
  per container block of the built world, the ender chest, the cursor, the macro).
- `src/script/when_tests.rs`: `when` blocks (each time the value turns true, not again while
  it holds, again after it was false; a value holding on the first load; `/reload`; a reactive
  param; the inventory poll; a block that waits; the error for a value the runtime can't
  observe; `when ... changes` on each change and only then, on load only when the value
  differs from its initial one, on true/false, enum and real values, `static`, its errors). `src/script/source_tests.rs`: reactive sources ("Reactive sources"): an `{% if
  boss.alive %}` swapping when the boss dies, one on `boss.health` following the poll both ways,
  one on who is in a room (the yard's `enter`/`leave`, its box added to the region poll without
  handlers), a pure function in a condition (called, not inlined; watched through a function it
  calls), `chance(level)` over 48 elements rising and falling (only appearing as it rises, the
  same ones going as it falls, the share within 0.2 of the level), `when` on `alive` and
  `health`, the build errors for what reaches a place through a param, and `party.inside` in
  runtime code. `check::source_tests`: every source kind accepted in an `{% if %}`, a re-applied
  attribute and a `when`; the "can't observe" errors (directly, in a `when`, through a pure
  function); the purity check naming the statement (assignment, wait, command, draw, `emit`,
  through a called function, in a `when`); compile-time functions and values decided at a
  moment not watched. `expand::tests::chance_and_ranges_with_runtime_arguments_draw_once_and_compare_at_runtime`:
  the draws (reference values) and the runtime range. `src/script/record_tests.rs`: records anywhere (an area, an entity, another record)
  and `T.all` in source order, its checker and compile-time errors, and the reactive probe's
  `when` blocks and records. `src/script/tests.rs` also has a `Player` param.
- `src/script/runtime_tests.rs`: sequential steps (a later step's condition holding early,
  `advance()`, `complete()`, `.active`), Pip's Biscuit quest (talking to Pip twice doesn't
  finish it before the cat is found), the chat lines and the log through the journal (and no
  sidebar), the quest journal (given on the first join, bound, used: the log and the spent
  copy swapped back, none on a rejoin, the bound-item wait; none without quests), `choose`
  (chat by default; styled labels as links and dialog buttons; the
  dialog only for the chooser, waiting, conditions when shown and when answered, the chooser
  leaving, a newer `choose` taking the chooser over, "Later" putting the options in chat, no
  player), pickups (item display, click box, `share`, the `pickup` event, once only), written
  book pages, and the runtime probe. The interpreter models triggers (`scoreboard players
  enable`, a player's `/trigger`, `Sim::answer` clicking an option), hotbar slots and `item
  replace`, a usable item's spent copy, and the `inventory_changed` trigger (`Sim::give`,
  `clear` and `give` run `<ns>:sys/inventory` for the player).
- `src/script/entity_tests.rs`: entities: `hurt`/`death` through the health poll (first sight,
  healing, death once, `.alive`), a dormant boss's wake, bar and effects, `tick`, spawners
  (one mob per slot, each slot keeping its own compile-time pick, a mixed group, ids,
  the param naming one mob, a slot respawning its own element, drops, removal with a reactive
  `{% if %}`, and a mob that wasn't loaded at the change swept once it loads), `spawn_near` in a
  runtime loop, a floor's `enter` box covering its story, a baby at a bed standing on it (9/16)
  with its click box, `ai`/`invulnerable` only as written and the NPC warning,
  `hurt`/`death` naming the attacker (`by`, `amount`, `player` as an attacking player, nobody
  for a mob or no attacker), optional values at runtime (`by?.effect`, `mark(by?)`, `by.health
  ?? -1`, `if by.alive`, an optional `let`, an early `return`, with and without an attacker),
  `teleport_to` with the click box and to a building (a free floor
  cell inside it, checked against the built world), `party.any(near:, within:, holding:)`
  revealing a shade's name, the invisible-name warning, `party.size()` and
  `set_max_health`, a `pub fn` called through a ref to a component with a placeholder root, the
  entity probe, and the lamplighter finale (both bosses scaled for four players; the lamp room
  wakes the warden, tuned for one; its phases, its summons, its fall leading to Oswin's echo,
  "Light the beacon." lighting it and the beacon ending's titles). The interpreter models entity health and `data
  merge`, and who attacked an entity (`Sim::attackers`, for `execute on attacker`).
- `reactive_tests::a_hidden_place_has_nobody_in_it`, `a_hidden_room_is_nobodys_room`,
  `a_hidden_boss_has_no_bar`: places in reactive `{% if %}`s (two taking turns at one spot, one with only
  blocks in a nested `{% if %}`, a case waiting for its chunk).
- `src/script/timer_tests.rs` and `timers::tests`: timers ("Timers"): splitting into buckets,
  placement (no two jobs starting on one tick, the peak), and the lamplighter's timers (every
  job armed, no two jobs' first buckets on one tick, no other repeating `schedule`, the most
  commands on one tick of a 200-tick cycle under 400, the budget (user, 2026-12-10); `--nocapture` prints it).
  `entity_tests`: an outdoor area's `enter` for a player 200 blocks above it (the interpreter
  checks selector boxes for players given a position) and not for one beside it;
  `spawn_near` mobs going with their `{% if %}` (one in an unloaded chunk swept once it loads);
  runtime-placed entities standing (`sys/stand` after a reactive summon, a teleport, a birth).
  `sink_tests::locked_containers_open_by_assignment_and_follow_the_state`: the lock in the chest's
  NBT, `x.locked` read and assigned (waiting for an unloaded chunk), a reactive `locked` (one
  following another chest's), and an assignment that a value written again unchanged doesn't undo.
- `src/script/box_tests.rs`: `box` at runtime ("`box` at runtime"): a bridge extended by a
  runtime number of blocks at its own marks, four turned kiosks writing exactly the cells and
  turned states realize drew, writes waiting for an unloaded chunk and landing in order once it
  loads, the build-read error suppressed only by a `when ... changes` on that value writing
  the box, an attachment in two buildings turned two ways writing through `box.at(shell.mark(...))`
  exactly the cells and states its build drew (a missing mark and `none` writing nothing) and
  its `when n changes` keeping a post as tall as `n`, and the
  errors (a block chosen at runtime, another helper, a `fill` over the game's limit, a mark
  name chosen at runtime). The
  interpreter models storage compounds and lists, and the blocks `setblock`/`fill` write
  (`Sim::blocks`).
- `tests/golden/tiny_datapack.txt`: the tiny map's functions and advancement
  (`UPDATE_GOLDEN=1 cargo test --test build_examples` rewrites it). The tiny map never waits,
  so it has no frame runtime; the probe below covers that on the server.
- **The gallery on the real server**: the quickest check that the runtime features work in the
  game. Each area of `examples/gallery/` has its steps and expectations beside it, as comments:
  `// Smoke: run CMD` (a console command) and `// Smoke: expect COND` (an `execute` condition).
  `--steps` takes them all from the map's folder (runs first, then expectations, file by file in
  name order), as if written with `--run` and `--expect`, placeholders like `{pos:item_chest}`
  included:

  ```sh
  scripts/smoke-test.sh --map examples/gallery/map.rml --steps
  # The same areas with choices as dialog screens and with the debug book:
  CHOICES=dialog scripts/smoke-test.sh --map examples/gallery/map.rml --debug --steps
  ```

  The expectations are independent: one that never passes is noted (`FAILED`, after
  `EXPECT_TIMEOUT` seconds) and the others are still checked. With nobody online, handlers that
  ask about `player` run as a villager (`execute as @e[...] run function ...`); what needs a
  client (clicks, inventories, chat links) is listed below for the probes. A new runtime feature
  adds its area to the gallery with its `// Smoke:` lines (docs/COVERAGE.md, "A new exhibit").
- On the real server (`scripts/smoke-test.sh`; `--use` runs the first `use`/`talk` handler
  from the console, `--call` a function, `--expect` waits for a condition):

  ```sh
  scripts/smoke-test.sh --map examples/tiny/map.rml --use \
      --expect 'if score #tiny_hollow.lamp_lit tiny_hollow.state matches 1' \
      --expect 'if score #tiny_hollow/map/first_light/parts/lamp.completed tiny_hollow.state matches 1' \
      --expect 'if score #tiny_hollow/map/first_light.completed tiny_hollow.state matches 1' \
      --expect 'if block {swap:lamp_post} {swap:lamp_post:1}' \
      --expect 'if block {swap:garden/area/if} {swap:garden/area/if:1}' \
      --expect 'if score #tiny_hollow/map/garden/area/if.bpending tiny_hollow.state matches 0'
  # (Lighting the lamp swaps its soul lantern for a lantern and takes the gloomy garden's
  # cobweb away: reactive blocks, placed as structure templates.)
  scripts/smoke-test.sh --map tests/maps/script_probe.rml --use --call script_probe:script_probe/go \
      --call script_probe:script_probe/check_party \
      --run 'execute as @e[type=minecraft:villager,tag=script_probe,limit=1] run function script_probe:script_probe/check_hands' \
      --run 'execute store result score #gems script_probe.var if items block {chest} container.* *[minecraft:custom_data~{rml:{item:"probe_gem"}}]' \
      --run 'execute store result score #plain script_probe.var if items block {chest} container.* minecraft:emerald[!minecraft:custom_data~{rml:{}}]' \
      --run 'item replace block {chest} container.20 with minecraft:emerald[minecraft:item_name="Probe Gem",minecraft:lore=["For the smoke test."],minecraft:custom_data={rml:{item:"probe_gem"}}] 1' \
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
      --expect 'if score #script_probe/map/probe/parts/sum.completed script_probe.state matches 1' \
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
  # Every generated function loads; Pip's talk starts her quest and Biscuit appears (sitting,
  # still, unhurtable, as written); found (scheduled after Pip's lines), he teleports into Pip's
  # house (`{box:pips_house}` from the build report); Bram and Nell (the Last Wick's keeper,
  # behind its counter) trade; the shades'
  # spawners have spawned, each shade under its "Murk Shade" label; the Foreman's `wake()` sets his maximum health from the party's size
  # (set low first, so the check sees it change) and heals him; the finale from the console: the
  # lamp room's `enter` wakes the warden (its bar's maximum is its health), a hit sends it to
  # phase 2, and its death is noticed.
  scripts/smoke-test.sh --map examples/lamplighter/map.rml \
      --call last_lamplighter:last_lamplighter/map/emberwick/area/hill/village/area/pips_house/building/floor/room/pip/talk \
      --run 'schedule function last_lamplighter:last_lamplighter/map/emberwick/area/group/thicket/group/lost_cat/found 400t' \
      --run 'attribute @e[type=minecraft:vindicator,name="The Foreman",limit=1] minecraft:max_health base set 10' \
      --call last_lamplighter:last_lamplighter/map/underdelve/area/great_hall/group/area-3/foreman_office/office/building.enter \
      --run 'execute store result score #barmax last_lamplighter.var run bossbar get last_lamplighter:last_lamplighter/map/gulls_tooth/shore/area/sea_stack/lighthouse/tower/building/lamp_room/room/warden/boss max' \
      --call last_lamplighter:last_lamplighter/map/gulls_tooth/shore/area/sea_stack/lighthouse/tower/building/lamp_room.enter \
      --run 'damage @e[type=minecraft:skeleton,name="The Murk Warden",limit=1] 100' \
      --run 'kill @e[type=minecraft:skeleton,name="The Murk Warden"]' \
      --expect 'if entity @e[type=minecraft:cat,name="Biscuit"]' \
      --expect 'if data entity @e[type=minecraft:cat,name="Biscuit",limit=1] {NoAI:1b,Sitting:1b,Invulnerable:1b}' \
      --expect 'if entity @e[type=minecraft:cat,name="Biscuit",{box:pips_house}]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Pip",limit=1] {NoAI:1b,Invulnerable:1b}' \
      --expect 'if score #barmax last_lamplighter.var matches 12000' \
      --expect 'if entity @e[type=minecraft:husk,name="Murk Shade"]' \
      --expect 'if entity @e[type=minecraft:text_display,tag=last_lamplighter.rider,nbt={text:{extra:[{text:"Murk Shade",color:"gray"}]}}]' \
      --expect 'if data entity @e[type=minecraft:vindicator,name="The Foreman",limit=1] {Health:40.0f}' \
      --expect 'unless data entity @e[type=minecraft:vindicator,name="The Foreman",limit=1] {NoAI:1b}' \
      --expect 'if data entity @e[type=minecraft:vindicator,name="The Foreman",limit=1] attributes[{id:"minecraft:max_health",base:40.0d}]' \
      --expect 'if score #last_lamplighter/map/gulls_tooth/shore/area/sea_stack/lighthouse/tower/building/lamp_room/room/warden.phase last_lamplighter.state matches 2' \
      --expect 'if score #last_lamplighter/map/gulls_tooth/shore/area/sea_stack/lighthouse/tower/building/lamp_room/room/warden.max_hp last_lamplighter.state matches 120' \
      --expect 'if score #last_lamplighter/map/gulls_tooth/shore/area/sea_stack/lighthouse/tower/building/lamp_room/room/warden/boss.dead last_lamplighter.state matches 1' \
      --expect 'if data entity @e[type=minecraft:villager,name="Bram",limit=1] Offers.Recipes[{buy:{id:"minecraft:emerald",count:2},sell:{id:"minecraft:iron_sword"}}]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Bram",limit=1] Offers.Recipes[{buy:{id:"minecraft:emerald",count:1},sell:{id:"minecraft:shield"}}]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Nell",limit=1] Offers.Recipes[{buy:{id:"minecraft:emerald",count:1},sell:{id:"minecraft:bread",count:3}}]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Nell",limit=1] Offers.Recipes[{sell:{id:"minecraft:cooked_cod"}}]' \
      --expect 'if score #last_lamplighter/map/emberwick/area/hill/village/area/pips_house/building/floor/room/pip/pip/biscuit.started last_lamplighter.state matches 1' \
      --expect 'if function last_lamplighter:sys/poll' \
      --run 'schedule function last_lamplighter:last_lamplighter/map/mirefen/marsh/area/fen_shrine/kindle 100t' \
      --call last_lamplighter:last_lamplighter/map/underdelve/on.turned \
      --call last_lamplighter:last_lamplighter/map/underdelve/on.turned \
      --call last_lamplighter:last_lamplighter/map/underdelve/on.turned \
      --call last_lamplighter:last_lamplighter/map/gulls_tooth/shore/area/sea_stack/lighthouse/light_beacon \
      --expect 'if block {swap:fen_shrine/plaza/group/lamp} {swap:fen_shrine/plaza/group/lamp:1}' \
      --expect '{swaplook:fen_shrine/plaza/group/i=0/brazier:1}' \
      --expect '{swaplook:village_square/group/wayshrine/plaza/group/i=0/brazier:1}' \
      --expect 'if block {swap:i#2=0/murk_tangle} {swap:i#2=0/murk_tangle:1}' \
      --expect '{swaplook:mirefen/marsh/area/road=/rotten_boardwalk/boardwalk/road/late=/road_lamp:1}' \
      --expect 'if block {swap:great_hall/group/hall_floor} minecraft:air' \
      --expect 'if block {swap:beacon/beacon_lamp} {swap:beacon/beacon_lamp:1}' \
      --expect 'if block {swap:village_square/group/wayshrine/plaza/group/lamp} {swap:village_square/group/wayshrine/plaza/group/lamp:1}' \
      --expect 'if score #last_lamplighter/map/mirefen/marsh/area/mire_chapel/chapel/building/floor/nave/room/murk_shade/if/case1/spawner.n last_lamplighter.state matches 3' \
      --expect 'if score #last_lamplighter/map/mirefen/marsh/area/mire_chapel/chapel/building/floor/nave/room/murk_shade/if.shown last_lamplighter.state matches 1' \
      --expect 'unless entity @e[tag=last_lamplighter.sp.last_lamplighter.map.mirefen.marsh.area.mire_chapel.chapel.building.floor.nave.room.murk_shade.if.case1.spawner]' \
      --expect 'unless entity @e[type=minecraft:husk,name="Murk Shade",{box:mire_chapel}]' \
      --expect 'unless entity @e[type=minecraft:text_display,tag=last_lamplighter.rider,{box:mire_chapel}]' \
      --expect 'at @e[type=minecraft:villager,name="Pip",limit=1] if block ~ ~ ~ #minecraft:beds' \
      --run 'execute store success score #locked0 last_lamplighter.var if data block {pos:oswins_chest} lock' \
      --run 'scoreboard players set #last_lamplighter/map/emberwick/area/hill/village/area/chandlery/building/floor/workshop/room/oswins_chest.lock last_lamplighter.state 0' \
      --call last_lamplighter:last_lamplighter/map/emberwick/area/hill/village/area/chandlery/building/floor/workshop/room/oswins_chest.lock \
      --run 'execute store success score #unlocked last_lamplighter.var unless data block {pos:oswins_chest} lock' \
      --run 'scoreboard players set #last_lamplighter/map/emberwick/area/hill/village/area/chandlery/building/floor/workshop/room/oswins_chest.lock last_lamplighter.state 1' \
      --call last_lamplighter:last_lamplighter/map/emberwick/area/hill/village/area/chandlery/building/floor/workshop/room/oswins_chest.lock \
      --expect 'if score #locked0 last_lamplighter.var matches 1' \
      --expect 'if score #unlocked last_lamplighter.var matches 1' \
      --expect 'if data block {pos:oswins_chest} lock.predicates' \
      --expect '{swaplook:great_hall/group/hall_floor:1}'
  # Reactive blocks: lighting the Mirefen's shrine lights its lamp and braziers (cold campfires
  # to signal fires) and (through its `lit`, which lifts the gloom) turns the fen's cobwebs to
  # flowers and lights the lamps along its road; three valves drain the Great
  # Hall; the beacon burns. The village's shrine, lit from the start, stays lit (lamp and braziers). The Mirefen's
  # shrine is lit 100 ticks in, once the chapel's three shades have spawned (`.n` is 3): lifting
  # the gloom removes them all, and none is left in the chapel, nor any of their labels. Pip lies on his bed (his feet
  # are in the bed block, 9/16 up). Last (100+ ticks after the drain): every block of the hall
  # shows the drained look, whole states included: the steps not waterlogged, no water left.
  # Oswin's chest is built locked; its lock's writer with the score at 0 (what Mira's "We're going
  # after him" runs: `#oswins_chest.locked = false;`) removes the lock, and with 1 puts it back.
  # Fog (tests/maps/fog_probe.rml): a fixed fog painted when built, and one that follows the state
  # repainted with `fillbiome` when it changes, and back (`execute if biome`; "Fog").
  scripts/smoke-test.sh --map tests/maps/fog_probe.rml \
      --call fog_probe:fog_probe/thicken \
      --run 'schedule function fog_probe:fog_probe/lift 300t' \
      --expect 'if biome {fog:still:4:0}' \
      --expect 'if score #fog_probe/map/lane.fog.f fog_probe.state matches 6' \
      --expect 'if biome {fog:lane:6:3}' \
      --expect 'if score #fog_probe/map/lane.fog.f fog_probe.state matches 0' \
      --expect 'if biome {fog:lane:0:0}' \
      --expect 'if score #fog_probe/map/lane.fog.pending fog_probe.state matches 0'
  # Reactive entities, nested switch state, trades, give, `when` blocks and records
  # (tests/maps/reactive_probe.rml).
  scripts/smoke-test.sh --map tests/maps/reactive_probe.rml \
      --call reactive_probe:reactive_probe/begin \
      --call reactive_probe:reactive_probe/toggle --call reactive_probe:reactive_probe/toggle \
      --call reactive_probe:reactive_probe/toggle --call reactive_probe:reactive_probe/gifts \
      --run 'item replace block {chest} container.2 with minecraft:air' \
      --run 'item replace block {chest} container.5 with minecraft:dirt 3' \
      --call reactive_probe:reactive_probe/rouse \
      --run 'data merge entity @e[type=minecraft:zombie,name="Sleeper",limit=1] {Health:5.0f}' \
      --call reactive_probe:reactive_probe/raise \
      --run 'kill @e[type=minecraft:pillager,name="Dropper"]' \
      --call reactive_probe:reactive_probe/luck \
      --run 'kill @e[type=minecraft:husk,name="Target"]' \
      --expect 'if entity @e[type=minecraft:cat,name="Probe Cat",tag=reactive_probe.case.reactive_probe.map.area.if]' \
      --expect 'unless entity @e[type=minecraft:wolf]' \
      --expect 'if entity @e[type=minecraft:fox,name="Probe Fox"]' \
      --expect 'if block {swap:area/if#2} minecraft:glowstone' \
      --expect 'if entity @e[type=minecraft:interaction,tag=reactive_probe.case.reactive_probe.map.area.if]' \
      --expect 'if score #reactive_probe/map/area/if.shown reactive_probe.state matches 0' \
      --expect 'if score #reactive_probe/map/area/if#2.shown reactive_probe.state matches 0' \
      --expect 'if score #reactive_probe.gave reactive_probe.state matches 1' \
      --expect 'if entity @e[type=minecraft:villager,name="Trader",tag=reactive_probe.use.reactive_probe.map.area.villager]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Trader",limit=1] Offers.Recipes[{buy:{id:"minecraft:emerald",count:2},maxUses:2147483647,rewardExp:0b,xp:0}]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Trader",limit=1] Offers.Recipes[{sell:{id:"minecraft:honey_bottle",components:{"minecraft:custom_data":{rml:{item:"probe_oil"}}}}}]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Trader",limit=1] Offers.Recipes[{buy:{count:3,components:{"minecraft:custom_data":{rml:{item:"probe_oil"}}}},buyB:{id:"minecraft:stick"},sell:{id:"minecraft:emerald"}}]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Trader",limit=1] VillagerData{profession:"minecraft:toolsmith"}' \
      --expect 'if data entity @e[type=minecraft:villager,name="Trader",limit=1] {Xp:1}' \
      --expect 'if score #reactive_probe.begun reactive_probe.state matches 1' \
      --expect 'if score #reactive_probe.flipped reactive_probe.state matches 1' \
      --expect 'if score #reactive_probe/map/area/probe_note.seen reactive_probe.state matches 1' \
      --expect 'if score #reactive_probe/map/area/villager/probe_note.seen reactive_probe.state matches 1' \
      --expect 'if data entity @e[type=minecraft:vindicator,name="Alert Guard",limit=1] {Silent:1b,equipment:{mainhand:{id:"minecraft:iron_axe"}}}' \
      --expect 'unless entity @e[type=minecraft:vindicator,name="Guard"]' \
      --expect 'if entity @e[type=minecraft:villager,name="Mira"]' \
      --expect 'if entity @e[type=minecraft:villager,name="Tally 7"]' \
      --expect 'if entity @e[type=minecraft:villager,name="Mood: angry"]' \
      --expect 'unless entity @e[type=minecraft:villager,name="Mood: calm"]' \
      --expect 'if data block {sign} front_text{messages:["Closed 7"]}' \
      --expect 'if data block {chest} Items[{id:"minecraft:iron_ingot",count:2,Slot:0b}]' \
      --expect 'unless items block {chest} container.* minecraft:bread' \
      --expect 'if data block {chest} Items[{id:"minecraft:emerald",count:7}]' \
      --expect 'unless items block {chest} container.* minecraft:apple' \
      --expect 'if data block {chest} Items[{id:"minecraft:dirt",count:3,Slot:5b}]' \
      --expect 'unless data block {chest} Items[{id:"minecraft:dirt",components:{"minecraft:custom_data":{}}}]' \
      --expect 'unless data entity @e[type=minecraft:zombie,name="Sleeper",limit=1] {NoAI:1b}' \
      --expect 'if data entity @e[type=minecraft:zombie,name="Sleeper",limit=1] {Health:10.0f}' \
      --expect 'if data entity @e[type=minecraft:zombie,name="Sleeper",limit=1] attributes[{id:"minecraft:max_health",base:40.0d}]' \
      --expect 'if data entity @e[type=minecraft:zombie,name="Sleeper",limit=1] attributes[{id:"minecraft:scale",base:1.5d}]' \
      --expect 'if data entity @e[type=minecraft:zombie,name="Sleeper",limit=1] active_effects[{id:"minecraft:glowing"}]' \
      --expect 'if data entity @e[type=minecraft:zombie,name="Sleeper",limit=1] active_effects[{id:"minecraft:speed"}]' \
      --expect 'if data entity @e[type=minecraft:zombie,name="Sleeper",limit=1] {equipment:{offhand:{id:"minecraft:arrow",count:7}}}' \
      --expect 'if data entity @e[type=minecraft:zombie,name="Sleeper",limit=1] {equipment:{head:{id:"minecraft:iron_helmet"},mainhand:{id:"minecraft:iron_sword"}}}' \
      --expect 'if function reactive_probe:reactive_probe/map/area-2/sleeper.max_health.rone' \
      --expect 'if score #reactive_probe.drops reactive_probe.state matches 1' \
      --expect 'if entity @e[type=minecraft:item,nbt={Item:{id:"minecraft:emerald"}}]' \
      --expect 'unless entity @e[type=minecraft:item,nbt={Item:{id:"minecraft:bread"}}]' \
      --expect 'if entity @e[type=minecraft:sheep,name="Mourner"]' \
      --expect 'if block {swap:yard/if} minecraft:air' \
      --expect 'if score #reactive_probe.mourned reactive_probe.state matches 1' \
      --expect 'if entity @e[type=minecraft:rabbit,name="Lonely"]' \
      --expect 'if function reactive_probe:reactive_probe/map/yard.enter' \
      --expect 'if entity @e[type=minecraft:goat,name="Lamp Goat"]' \
      --expect 'if entity @e[type=minecraft:chicken,name="Lucky 0"]' \
      --expect 'if entity @e[type=minecraft:chicken,name="Lucky 5"]' \
      --expect 'if score #reactive_probe/map/yard/if#4.blocks reactive_probe.state matches 0' \
      --expect '{swaplook:yard/if#4:0}' \
      --call reactive_probe:reactive_probe/open_gate \
      --expect 'if block {pos:probe_gate} minecraft:air' \
      --expect 'positioned {pos:probe_column} if block ~ ~3 ~ minecraft:gold_block' \
      --expect 'positioned {pos:probe_column} unless block ~ ~4 ~ minecraft:gold_block' \
      --expect 'if score #reactive_probe/map/area/probe_column.shown reactive_probe.state matches 4' \
      --expect 'unless data storage reactive_probe:box q[0]' \
      --expect 'if block {swap:probe_chimney} {swap:probe_chimney:1}' \
      --expect 'positioned {swap:probe_chimney} if block ~ ~1 ~ minecraft:gold_block'
  # (`when` blocks: one on the quest starting, one on the third toggle, which runs a `for` over
  # the map's two records. Then the second area: a player stand-in takes the chest's apple and
  # puts dirt in; `rouse` wakes the sleeper and gives it speed; raising the alarm re-applies the
  # guard's name, `silent` and main hand (a `slot=` child in an `{% if %}`), reveals Mira's
  # name, shows the tally (a number) in a name and the mood (an enum) in another, the sign and the chest's emerald count, and the
  # arrows in the sleeper's off hand, its helmet (the attribute `head={if alarm {...}}`) and its
  # blade (an item component rooted in an `{% if %}`); the chest's bread goes and the iron goes into its slot,
  # the apple stays taken and the dirt stays; the sleeper's maximum health (a quarter of its
  # health left stays a quarter: 5 of 20 becomes 10 of 40), size and glowing follow the
  # alarm while its AI (woken) and the script's speed stay. The dropper, killed after, drops
  # what the alarm chooses at its death. Reactive sources (the yard): killing the target husk
swaps its glowstone for a sheep and runs `when !target.alive` (the health poll); nobody is in
the yard, so the lonely rabbit shows (`party.inside`; a player walking in needs a client, the
smoke server has none, so this checks the region functions load and the initial state); three
toggles make the pure `lamps()` 3, bringing the goat; `luck` raises `level` to 1, bringing all
six chickens of `chance(level)`. The nested `{% if alarm %}<sea_lantern/>{% if lit %}<shroomlight/>{% endif %}{% endif %}`
shows both blocks at the end (variant 0, look 0: "Reactive blocks", "Nested"). `open_gate` opens the gate with
`box.set` from its handler ("`box` at runtime"): its post becomes air and nothing waits. The
column (`height={toggles + 1}`, a build reading a number) is drawn one block tall; its `when
height changes` block lays a gold block on each toggle, so after three it is four tall. The
building's chimney (`<probe_chimney lit={lit}/>`, a reactive attachment: its own unit) shows its
lit campfire after three toggles, and its `when lit changes` block has put a gold block over it
through `box.at(shell.mark("ridge"))`. The smoke server keeps every chunk loaded;
  # `script::sink_tests` runs each sink in the interpreter with its target's chunk unloaded,
  # then loaded, and checks the retry writes it.)
  # Sequential steps, advance(), the quest journal, choose, pickups, books, undrinkable oil,
  # styled text in chat, items, books and names, and bound items (tests/maps/runtime_probe.rml).
  # A bound item with no thrower is kept when claimed; one whose thrower isn't online isn't
  # claimed. Run it with CHOICES=dialog too, so the dialog commands load.
  scripts/smoke-test.sh --map tests/maps/runtime_probe.rml \
      --call runtime_probe:runtime_probe/ask --call runtime_probe:runtime_probe/second \
      --call runtime_probe:runtime_probe/chore \
      --call runtime_probe:runtime_probe/map/area/group/pickup.click \
      --call runtime_probe:item/quest_journal \
      --run 'execute positioned {chest} run summon minecraft:item ~ ~1 ~ {Item:{id:"minecraft:emerald",count:1,components:{"minecraft:custom_data":{rml:{item:"probe_badge",bound:1b}}}},Tags:["probe_bound"],PickupDelay:40s}' \
      --run 'execute positioned {chest} run summon minecraft:item ~ ~1 ~ {Item:{id:"minecraft:emerald",count:1,components:{"minecraft:custom_data":{rml:{item:"probe_badge",bound:1b}}}},Tags:["probe_thrown"],Thrower:[I;1,2,3,4],PickupDelay:40s}' \
      --run 'execute positioned {chest} run summon minecraft:item ~ ~1 ~ {Item:{id:"minecraft:book",count:1},Tags:["probe_book"],PickupDelay:32767s}' \
      --run 'scoreboard players set #sys.bound_pid runtime_probe.var 7' \
      --run 'execute as @e[type=minecraft:item,tag=probe_bound] run function runtime_probe:sys/bound/claim' \
      --run 'scoreboard players set #sys.bound_pid runtime_probe.var 9' \
      --run 'execute positioned {chest} run function runtime_probe:sys/bound/box' \
      --call runtime_probe:item/probe_charm-2 --call runtime_probe:item/probe_wick-2 \
      --call runtime_probe:sys/poll \
      --expect 'if score #runtime_probe.asked runtime_probe.state matches 1' \
      --expect 'if score #runtime_probe.chose runtime_probe.state matches 0' \
      --expect 'if score #runtime_probe/map/errand/parts/one.completed runtime_probe.state matches 0' \
      --expect 'if score #runtime_probe/map/errand/parts/two.completed runtime_probe.state matches 0' \
      --expect 'if score #runtime_probe/map/chores/parts/a.completed runtime_probe.state matches 1' \
      --expect 'if score #runtime_probe/map/chores/parts/b.completed runtime_probe.state matches 0' \
      --expect 'if function runtime_probe:sys/poll' \
      --expect 'if function runtime_probe:runtime_probe/styled' \
      --expect 'if entity @e[type=minecraft:item,tag=probe_bound,tag=runtime_probe.kept,scores={runtime_probe.pid=7}]' \
      --expect 'if data entity @e[type=minecraft:item,tag=probe_bound,limit=1] {PickupDelay:32767s,Age:-32768s}' \
      --expect 'if entity @e[type=minecraft:item,tag=probe_thrown,tag=!runtime_probe.kept]' \
      --expect 'if entity @e[type=minecraft:item,tag=probe_book]' \
      --expect 'if score #runtime_probe.got runtime_probe.state matches 1' \
      --expect 'if score #runtime_probe/map/area/group/pickup.taken runtime_probe.state matches 1' \
      --expect 'unless entity @e[type=minecraft:item_display,tag=runtime_probe.use.runtime_probe.map.area.group.pickup]' \
      --expect 'unless entity @e[type=minecraft:interaction,tag=runtime_probe.use.runtime_probe.map.area.group.pickup]' \
      --expect 'if entity @e[type=minecraft:item_display,tag=runtime_probe.use.runtime_probe.map.area.pickup]' \
      --expect 'if data entity @e[type=minecraft:item_display,limit=1,tag=runtime_probe.use.runtime_probe.map.area.pickup] item.components."!minecraft:food"' \
      --expect 'if data block {chest} Items[{id:"minecraft:written_book",components:{"minecraft:written_book_content":{author:"Probe",pages:[{raw:"The first page."}]}}}]' \
      --expect 'if data block {chest} Items[{id:"minecraft:honey_bottle",components:{"!minecraft:consumable":{},"minecraft:max_stack_size":8}}]' \
      --expect 'if entity @e[type=minecraft:item,tag=runtime_probe.kept,scores={runtime_probe.pid=9},nbt={Item:{components:{"minecraft:custom_data":{rml:{item:"probe_badge",bound:1b}},"minecraft:item_name":{extra:[{color:"gold",text:"Probe "}]}}}}]' \
      --expect 'unless items block {chest} container.* *[minecraft:custom_data~{rml:{bound:1b}}]' \
      --expect 'if data block {chest} Items[{components:{"minecraft:item_name":"Probe Charm"}}]' \
      --expect 'if score #static/probe_charm.rubs runtime_probe.state matches 2' \
      --expect 'if score #runtime_probe/map/area/chest/probe_wick.left runtime_probe.state matches 5' \
      --expect 'if score #runtime_probe/map/area/chest/probe_wick#2.left runtime_probe.state matches 4' \
      --expect 'if data entity @e[type=minecraft:villager,name="Buyer",limit=1] Offers.Recipes[0].buy.components."minecraft:use_cooldown"{cooldown_group:"rml:probe_wick"}' \
      --expect 'if function runtime_probe:runtime_probe/live_text' \
      --expect 'if data block {chest} Items[{id:"minecraft:written_book",components:{"minecraft:written_book_content":{author:"Probe",pages:[{raw:{extra:[{text:"A gold ",color:"gold"}]}}]}}}]' \
      --expect 'if data entity @e[type=minecraft:villager,limit=1,nbt={CustomName:{extra:[{text:"Styled ",color:"gold"}]}}] CustomName' \
      --expect 'if score #sys.frames runtime_probe.var matches 0'
  ```

  Every map's smoke test also checks that natural mob spawning is off (`gamerule spawn_mobs`
  is 0; the map's level.dat sets it). The runtime probe verifies on the server [SERVER] that
  the journal's functions (its item argument with every component, `item replace`, the
  `consume_item` and `inventory_changed` advancements), the `join` and bound-item functions
  (`on origin`, `if data entity`, `data merge`/`data modify` on item entities, the
  `deathCount` and `leave_game` objectives), every styled chat line, label and link (and, with
  `CHOICES=dialog`, every inline `dialog show`), the pickup advancement and the removed
  components load; that styled item names, lore, book pages and an entity name are stored as
  written; that a claimed bound item is kept (its `pid`, tag, `PickupDelay`, `Age`) and a
  thrown one whose thrower isn't online isn't; that a bound badge in the chest is moved out
  into an item entity kept for player id 9 (with its `item_name` as written); that the second
  charm's own detector runs its handler (`#static/probe_charm.rubs` is 2) and the charms'
  names are `item_name`s; that the second of two equal `<probe_wick/>`s counts down its own
  `left`, and that a trade costing a wick keeps its cooldown group as the cost; that runtime hover texts, click cases and `{% %}` in `<text>` load
  (`live_text`); that steps
  are sequential and `advance()` completes the active one; that a `choose` run from the
  console goes on without a choice; that a pickup's click removes its display and box, sets
  `taken` and fires `on:pickup`; that a written book's content and a removed `consumable` are
  stored as written. **Needs a client**: using the journal (see Items, "Using items"), a bound
  item dropped with Q or kept through a death, `inventory_changed` firing, the dialog screen and
  its buttons, chat links, reading the book, right-clicking a pickup, and that the oil really
  can't be drunk. The lamplighter run verifies `execute on attacker` and the attacker functions
  load; that a real player's hit makes `player` the attacker needs a client.

  ```sh
  # Late placement (tests/maps/place_probe.rml): what `build`s placed on the finished ground works
  # like anything else. The last lamp of the row lights, and the light runs back along the row
  # through the neighbours each was given; the keeper, placed while the yard is open, answers
  # and goes when it closes.
  scripts/smoke-test.sh --map tests/maps/place_probe.rml --use \
      --call place_probe:place_probe/map/area/hill/yard/late-/while_open/if/case1/group/keeper/greet \
      --call place_probe:place_probe/map/area/hill/row/late-/lamppost-6/light \
      --run 'execute store result score #keepers place_probe.var if entity @e[type=minecraft:villager,name="Keeper"]' \
      --call place_probe:place_probe/map/area/hill/yard/toggle \
      --expect 'if score #keepers place_probe.var matches 1' \
      --expect 'if score #place_probe/map/area/hill/yard/late=/while_open/if/case1/group/keeper.met place_probe.state matches 1' \
      --expect 'if block {swap:row/late=/lamppost#6/lamp_head} {swap:row/late=/lamppost#6/lamp_head:1}' \
      --expect 'if block {swap:row/late=/lamppost#2/lamp_head} {swap:row/late=/lamppost#2/lamp_head:1}' \
      --expect 'unless entity @e[type=minecraft:villager,name="Keeper"]'
  # Entities: events, methods, boss bars, spawners, spawn_near, drops (tests/maps/entity_probe.rml).
  scripts/smoke-test.sh --map tests/maps/entity_probe.rml --use \
      --call entity_probe:entity_probe/begin --call entity_probe:entity_probe/map/yard.enter \
      --run 'execute store result score #shades entity_probe.var if entity @e[type=minecraft:husk,name="Shade"]' \
      --call entity_probe:entity_probe/dawn \
      --run 'execute as @e[type=minecraft:villager,name="Keeper",limit=1] at @s run setblock ~ ~ ~ minecraft:oak_slab' \
      --run 'execute as @e[type=minecraft:villager,name="Keeper",limit=1] at @s run function entity_probe:sys/stand' \
      --run 'execute store result score #barmax entity_probe.var run bossbar get entity_probe:entity_probe/map/yard/dummy max' \
      --run 'damage @e[type=minecraft:zombie,name="Dummy",limit=1] 15' \
      --run 'kill @e[type=minecraft:zombie,name="Dummy"]' \
      --run 'kill @e[type=minecraft:husk,name="Born"]' \
      --call entity_probe:entity_probe/shut \
      --run 'execute store success score #iron entity_probe.var if block {door} minecraft:iron_door[half=lower,open=false]' \
      --run 'execute store success score #iron_top entity_probe.var positioned {door} if block ~ ~1 ~ minecraft:iron_door[half=upper,open=false]' \
      --call entity_probe:entity_probe/open \
      --expect 'if score #entity_probe.hellos entity_probe.state matches 1' \
      --expect 'if score #entity_probe.in_porch entity_probe.state matches 0' \
      --expect 'if score #iron entity_probe.var matches 1' \
      --expect 'if score #iron_top entity_probe.var matches 1' \
      --expect 'if block {door} {doorstate}' \
      --expect 'positioned {door} if block ~ ~1 ~ #minecraft:wooden_doors[half=upper]' \
      --expect 'if score #entity_probe.entries entity_probe.state matches 1' \
      --expect 'if score #entity_probe/spawn/probe_pack.seen entity_probe.state matches 2' \
      --expect 'if entity @e[type=minecraft:husk,name="Pack"]' \
      --expect 'if score #barmax entity_probe.var matches 4000' \
      --expect 'if score #entity_probe.hurts entity_probe.state matches 1..' \
      --expect 'if score #entity_probe.low entity_probe.state matches 1' \
      --expect 'if score #entity_probe.deaths entity_probe.state matches 1' \
      --expect 'if score #entity_probe.by_hp entity_probe.state matches -1' \
      --expect 'if score #entity_probe.attributed entity_probe.state matches 0' \
      --expect 'if score #entity_probe.up entity_probe.state matches 0' \
      --expect 'if score #entity_probe.losses entity_probe.state matches 2' \
      --expect 'if score #entity_probe.births entity_probe.state matches 3..' \
      --expect 'if score #entity_probe.purrs entity_probe.state matches 1..' \
      --expect 'if entity @e[type=minecraft:item,nbt={Item:{components:{"minecraft:custom_data":{rml:{item:"probe_gem"}}}}}]' \
      --expect 'unless entity @e[type=minecraft:zombie,name="Dummy"]' \
      --expect 'if data entity @e[type=minecraft:skeleton,name="Statue",limit=1] {Health:30.0f,NoAI:1b,Invulnerable:1b}' \
      --expect 'if data entity @e[type=minecraft:skeleton,name="Statue",limit=1] attributes[{id:"minecraft:scale",base:1.5d}]' \
      --expect 'if data entity @e[type=minecraft:skeleton,name="Statue",limit=1] active_effects[{id:"minecraft:glowing",show_particles:0b}]' \
      --expect 'if data entity @e[type=minecraft:villager,name="Keeper",limit=1] {NoAI:1b,Invulnerable:1b}' \
      --expect 'if data entity @e[type=minecraft:cat,name="Sitter",limit=1] {Sitting:1b,NoAI:1b,variant:"minecraft:calico"}' \
      --expect 'if data entity @e[type=minecraft:husk,name="Born",limit=1] attributes[{id:"minecraft:movement_speed",modifiers:[{id:"entity_probe:speed"}]}]' \
      --expect 'if data entity @e[type=minecraft:husk,name="Born",limit=1] {Health:10.0f,DeathLootTable:"entity_probe:no_loot"}' \
      --expect 'if score #shades entity_probe.var matches 1' \
      --expect 'unless entity @e[type=minecraft:husk,name="Shade"]' \
      --expect 'at @e[type=minecraft:villager,name="Keeper",limit=1] positioned ~ ~-0.25 ~ if block ~ ~ ~ minecraft:oak_slab' \
      --expect 'unless entity @e[type=minecraft:marker,tag=entity_probe.frame]'
  # The first load ("The first load"): an `exclusive when` started twice on load runs once, a
  # `restarting` one started twice cancels the first call; a `/reload` runs neither again.
  scripts/smoke-test.sh --map tests/maps/first_load.rml \
      --expect 'if score #first_load.q first_load.state matches 1' \
      --expect 'if score #first_load.n first_load.state matches 12' \
      --run reload \
      --expect 'if score #first_load.q first_load.state matches 1 if score #first_load.n first_load.state matches 12' \
      --expect 'if score #sys.frames first_load.var matches 0'
  # Copper that ages (tests/maps/weathering_probe.rml): with random ticks sped up, a plain copper
  # bulb oxidizes all the way while the waxed one and the reactive (waxed) bulb keep their look.
  scripts/smoke-test.sh --map tests/maps/weathering_probe.rml \
      --run 'gamerule random_tick_speed 4096' --call weathering_probe:weathering_probe/light \
      --expect 'if block {pos:plain} minecraft:oxidized_copper_bulb[lit=true]' \
      --expect 'if block {pos:waxed} minecraft:waxed_copper_bulb[lit=true]' \
      --expect 'if block {swap:lamp} {swap:lamp:1}'
  ```

  `begin` also `spawn_near`s a shade under `{% if dark %}`, and `dawn` makes it go (the
  spawned switch's watcher). A slab put under Keeper's feet, `sys/stand` lifts him onto it (half
  a block: a quarter below his feet is still the slab). The entity probe (no player can join the smoke server, so the console stands in): `--use` is
  Keeper's talk; `begin` wakes the dormant dummy (its boss bar, an effect) and `spawn_near`s a
  pack of two whose `spawn` handlers run; the yard's `enter` function is run by hand (the box
  check itself needs a player); `damage` and `kill` hurt and kill the dummy (its `hurt` sees the
  health under 30, its `death` drops the gem and `.alive` turns false); killing the spawner's
  mobs (named "Born" by their `spawn` handler) runs their `death` and the spawner respawns them;
  the cat purrs every second. The rest checks the entity data as written. The interpreter test
  `entity_probe_runs_like_the_smoke_test_expects` runs the same steps.

  The reactive probe swaps a wolf for a cat (and the cat's click box) when a quest starts and
  makes a fox come and go with a state toggled three times; on the server this verifies [SERVER]
  `summon` with our entity data, `execute in ... if loaded`, the tagged `kill`, and that the
  trader's `Offers`, `VillagerData` and `Xp` load as written (the interpreter test
  `reactive_probe_runs_like_the_smoke_test_expects` checks the same). **Still unverified without
  a client**: that right-clicking the trader opens the trade screen *and* fires the advancement
  (so `talk` runs alongside), that trading takes the right items (an item component cost by its
  tag), that a summoned entity's click box takes clicks, that the moved-then-killed entities
  leave no visible puff or drops, and `give` on a real player.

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
   caller of an ignored `exclusive` call goes on at once. A started call (`fork`, `emit`) runs
   at once, up to its first wait (ruled 2026-12-05). A player who left: the rest
   runs with `player` meaning nobody (as the frame, like the server before). A `parallel` branch
   gets a copy of the function's locals and can't change them; `return` in a branch is a
   warning. Should a cancelled call's caller be cancelled too?
2. **`emit` doesn't wait** for its handlers, and `on:x` bindings don't stop bubbling. The
   design doesn't say either way; these were the narrowest readings.
3. **Items** (see Items): `holds` means either hand; `has`/`count` count the whole inventory
   including armour, crafting grid and cursor; takes are all or nothing and return a bool (the
   prelude's `take` now returns `bool`); a `share="one"` reward of a quest that completed with
   no player goes to a random player. `give(<x count={2}/>, 3)` gives 6 (three copies of the element). Narrowest
   readings.
4. **Dialogue pacing**: 32-block radius, half a second plus 25 characters a second, at most
   8 s (faster since the first play-test). Easy to tune; should a line wait for the *player*
   (click to continue) instead?
5. **`start` timing**: on the first tick with a player online, as the server. A cutscene in
   `on start` will want it per joining player, or after a short delay.
6. **`choose` without an answer** (see Choices): everyone who was shown it leaving or taken over by
   a newer question outside a lock, or no
   player at all, means nothing is chosen and the call goes on after the `choose`; there is no timeout, and closing the screen moves the options to chat rather than
   ending the conversation. Should a `choose` with no answer end the whole call instead?
7. **`quest.complete()`** leaves steps that weren't done as they are (no "Done" lines for
   them, their `on:completed` doesn't run, nor the quest's `on:progress`). Narrowest reading.
8. **Entity events: narrowest readings** (see Entities). `hurt` is any loss of health the
   5-tick poll sees (several hits between polls are one, and `amount` is their total); `by` is
   `execute on attacker`, the last mob or player that hurt it (the game keeps that for a while,
   so a fall soon after a hit still names the hitter); `spawn` fires only for entities the
   runtime makes (spawners, `spawn_near`), not the initial world's. `by` is an optional value
   (see Optional values): `by?.effect(...)`, `by.health ?? 0`, `if by != none { ... }`.
9. **Drops**: `share="each"` drops one item per player within 32 blocks, each only its player
   can pick up; `share="one"` a single item. Mobs with `<drop>`s lose their vanilla loot.
10. **`spawn_near`'s mobs** belong to no spawner: only a reactive `{% if %}` in the spawned
   element removes them (when the case they were made under stops holding). `x.alive` for an
   element's only entity means "hasn't died", not "is loaded".
