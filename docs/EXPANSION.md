# Expansion (components, properties, templating)

`src/expand/` runs after the checker (`rmlc explain <file> [path] [--seed N]`). It turns the
checked program plus a seed into an **instance tree**: every component use instantiated, every
`{% for %}`, compile-time `{% if %}` and `{% pick %}` expanded, every attribute and property
computed, and every value labelled with where it came from. It is a pure function of the
sources and the seed. `docs/LANGUAGE.md` is the design; where this file and the design disagree,
the design wins and the question is listed at the end.

## What it produces

`expand_map(&checked, seed)` starts at the map: the one component in the root file whose kind is
`Map`. `expand_test(&checked, name, seed)` starts at a test's world markup. Both return an
`Expansion`: the root `Instance`, expansion diagnostics, and the placeholder components left in
the tree (by name, with their paths).

Each `Instance` has:

- **`path`**: one segment per level: the element's `id` or `ref` if it has one (`id` first),
  else its name; `name#n` for the n-th sibling with that segment:
  `last_lamplighter/map/mirefen/area/wayshrine`, `.../plaza/lamp` for `<lamp_column ref="lamp">`.
  Each `{% for %}` iteration is a level of its own, named by the loop variable and the value
  (range loops: `i=2` in `2..=floors`) or the index (list loops); a second loop over the same
  variable among the same siblings is `i#2=0`. A `{% pick %}` is a level `pick`. Neither leaves a
  node: their elements are children of the enclosing element, with the longer path. Component
  instances are levels of their own (the component node, then its root element), so paths show
  which component made what. `explain` accepts a path or its last segments.
- **`kind`**: `Component` (a user component; its expansion is its child; `build: true` if it
  has `fn build`, which the build stage will run; `positioned` if its build takes the ground and
  runs in the late phase), `Native` (`map`, `area`, `room`, `group`,
  `quest`...), `Vanilla` (a block, item or entity id), `Placeholder` (not defined yet:
  attributes kept as written, children expanded in place), `Text`, `Switch`/`Case` (a reactive
  `{% if %}`), `Test`.
- **`attrs`**: params (for components: every param in declaration order, given or defaulted),
  placements, `layout`, `style`, and the properties set on this element (written or from a
  style), each with a `Value`, a `Provenance`, the random `Pick`s that made it, and its span.
  Native and vanilla nodes list only what was written; their defaults are in the prelude.
- **`props`**: every property in effect here (inherited, set here, or the declared default),
  with the node that set it. `PropValue::provenance_at(path)` gives "written here", "style x",
  "inherited from <path> (...)" or "property default".
- **`owner`**: the component instance whose markup wrote the node. Children passed into a
  component keep their author as owner (their `ref`s, handlers and events belong there), while
  their path and properties come from where they are placed (LANGUAGE.md §9).
- `ref_name`, `id`, `slot` (for children of native/vanilla parents: `<gray_stained_glass
  slot="head"/>`, or `head={<gray_stained_glass/>}`), `handlers` (`on:use = try_light`, with the owner whose function it is),
  `states` (each `state`'s initial value, evaluated per instance: `burning = lit`), `note`
  (e.g. "from `{% pick %}` at gulls_tooth.rml:85: branch 1 of 3, weight 2 of 4" on each node of
  a chosen branch), and the source `span`.

## How it works

- **Components.** Params are bound from attributes, then slot children (`slot="sign"` goes to
  the `sign` param), then the remaining children (the `children` param), then defaults in
  declaration order. A default is evaluated inside the new instance: it sees earlier params and
  the properties in effect at the instance (including ones set on the use element). Markup
  params are *thunks*: the author's elements with the author's environment, expanded where the
  component writes `{children}` / `{sign}`. A `children: text` param is evaluated eagerly to
  text. Item components accept `count` without declaring it (CHECKER.md item 7).
- **Element values (kept blueprints).** A thunk borrows the parsed source and its author's
  environment, so the instance tree can't hold one. When an element value becomes a plain
  `Value` (an attribute, a property, a build's local, a list item, a function's argument or
  result), its thunks go into an arena in the expander and the value is
  `Value::Markup(Blueprint { n, id })`: the element count and the arena index. The expander is
  kept for the whole compile (`Expansion::builder`, then the build stage, attachments and the
  script's bags), so the handle stays good; `Instance`, `Initial` and `Layout` have no
  lifetime. Placing a value that holds markup (`{x}` for a property, `{f(x)}`, `{[x, <b/>]}`)
  expands it there, at the placement site's path and with its inherited properties, in the
  author's scope, like `{children}`. A list of element values is one list of markup, in order.
  The handle is not part of the value: `Debug` and `Display` show only the count (item ids
  hash `{:?}`, `explain` shows `<n elements>`), and two blueprints are equal when their counts
  are (as before they were kept). Code that needs the markup asks the expander. A handle from
  another expander finds nothing (tests that start a fresh `Builder`); there is one per compile.
- **Blueprints and instances at compile time** (`elements.rs`; LANGUAGE.md §4 "Markup and
  elements in the world").
  - **Looping over markup** (`{% for x in children %}`, `for x in xs` in a function called from
    markup, any element list or value): the templating in it (`{% if %}`, `{% for %}`,
    `{% pick %}`, `{value}`s holding markup) is decided **in its writer's scope, without
    expanding any element**, and each element it yields is one blueprint, captured with the
    loop variables it saw: `<a/>{% for i in 0..3 %}<b n={i}/>{% endfor %}` is four. A draw in
    that templating is taken then, once, through the map's bags; placing the same markup with
    `{children}` decides it again (its own draws), so a `{% pick %}` among the children can come
    out differently in the loop and in `{children}`. Text pieces are skipped (an element list
    can't hold text: the checker rejects it). An `{% if %}` reading runtime state can't be
    decided then: an error at its condition ("elements under a reactive `{% if %}` can be
    placed but not looped over"). The loop variable is a one-element blueprint: `{x}` places
    it, it can be passed on, and tested. At most 100 000 elements per markup value.
  - **`x is T` on a blueprint** is static: the type the checker gave the one element it is, as
    written. Nothing is expanded and nothing drawn. Markup that isn't exactly one element (a
    whole `children`, a `{value}`) is an error saying to loop over it.
  - **A build's elements**: a `build` reaches the elements placed in its component's own markup
    through its refs and ids (`<group ref="items">{children}</group>`, then `for c in
    items.children`): `BuildTree` indexes the instance the build runs for, and each element is
    a `Value::Element(ElemView)` (its path and what it is). `c is ref T` tests it, `c.children`
    goes further down, and `c.x` is its `pub let` where that follows no state (worked out from its params
    and properties in the tree; else, and for its state, an error: "known only in the game"); its
    params can't be read (the checker). A markup param in a build is markup like anywhere else
    (it can be counted, `children.len()`, not looped over); markup such a `pub let` gives may be looped
    over, one blueprint each, to be placed.
  - `x is ref T` on an element known only at runtime (`#id`, a ref) in compile-time code is an
    error saying when it is known; in a function, the call runs in the game instead. `T.all`,
    and `x.children` outside a build, stay runtime-only.
- **Late placement** (`late.rs`; docs/LAYOUT.md, "Late placement"). `place(...)` in a `build`
  keeps its element as a blueprint and gives `Value::Ref(Target::Placed(path))`, the element that
  will be at that path; `reactive::Index` finds it once it is there. The templating around the
  element is decided at the call (it must leave exactly one); the element is expanded in the late
  phase, with its own draws. An element literal in a `build` captures the build's `let`s, but the
  component's params and properties as the tree has them: the running build sees `lit` as the look
  being drawn has it, the element keeps the runtime value. A reference to an element that was left
  out reads as `none` (and leaves a list), which is an error for a component's param that isn't
  optional. `place` is a statement, or the value of a `let` or an assignment.
- **Roads** (`roads.rs`; docs/LAYOUT.md, "Road styles"). An `<area>`, a landform and a `<group layout="route">` have
  the inherited `road`, an element value, expanded at `<path>/road=/...` with the element's properties,
  after its children. The instance is `Instance::road`, beside the children. A style or a property's
  default may hold an element value (`road: <road border="stone"/>`): it belongs to no component, so it
  has no `ref`, `id` or handlers of its own, and the properties it reads are those where it is placed.
- **Element-typed params of native elements** (user, 2026-12-01: an attribute and a slot child
  are syntax sugar for each other). An entity's `head`, `mainhand`... and a trade's `cost`,
  `cost2`, `result` given as an attribute (`head={<iron_helmet/>}`, or `head={hat}` with a param,
  or through a `..rest`) are placed as that slot's children, **before the element's other
  children**, with `slot` set; they are not in `attrs`, so every later stage sees one form. A
  runtime choice between elements (`mainhand={if lit {<torch/>} else {<stick/>}}`, nested,
  with `none` for "nothing") becomes the `Switch` an `{% if %}` around the slot children
  gives, and the same in a `{value}` child (`{if lit {<torch/>} else {<stick/>}}`). The value is
  evaluated with the other attributes (its draws are taken then), the elements are expanded when
  they are placed. An element computed at runtime in any other way (a function reading state) is
  an error. Which params: `Comp::holds_element`. It isn't done in the parser, where a property or
  a component's param holding an element can't be told apart. Params of user components stay
  values until their markup places them.
- **Forwarding** (`..rest`). Attributes the checker marked `Forwarded` are evaluated at the
  use, in the author's environment, once per use (so their random
  picks belong to the use), and carried in the new instance's `Frame::rest`. The element
  with `{..rest}` in the component's markup gets them as params, with
  `Provenance::Forwarded { from: "<component>", at: "file:line" }` (`explain` prints
  "forwarded from <workshop> at emberwick.rml:89"). When the target is a component with a
  `..rest` of its own, the values that aren't its declared params travel on in its frame,
  keeping the provenance of the use where they were written. The component node itself
  doesn't list them.
- **Expressions** (`eval.rs`): arithmetic, comparisons, `&&`/`||` (short-circuit), `!`, `-`,
  `if`-expressions, string interpolation, lists, element values, ranges, names (locals, params,
  state, refs, `#id`s, properties, enum variants, styles, item components), member access
  (`palette.wall`, `Ending.bell`, `#biscuit.find`, `.started`), calls. Names, calls and
  conversions are read from the checker's tables, never re-resolved. A string literal is an enum
  value, registry id or event name exactly where the checker adapted it.
- **Numbers.** `int` is 32-bit; `real` is two-decimal fixed point (`Fixed`, hundredths in an
  `i32`). Compile-time arithmetic is defined to be exactly what the runtime scoreboards compute
  (user decision; Q9), so a value never depends on when it was computed:
  - `+ - *` wrap at 32 bits. `/` is floor division (`-7 / 2 == -4`, `7 / -2 == -4`) and `%` a
    floor modulo with the sign of the divisor (`-7 % 2 == 1`, `7 % -2 == -1`), which is what
    scoreboard `/=` and `%=` do (`Math.floorDiv`/`Math.floorMod`, verified against the 26.3
    server jar: docs/research/minecraft-tech.md, "Scoreboard arithmetic").
  - Division or modulo by zero: a scoreboard `/=`/`%=` by zero *fails* and leaves the score
    unchanged. Known at compile time it is an error (the source is wrong); computed for a
    runtime state value (`Residual::eval`) it gives the left operand, which is what the
    compiled command leaves behind. The script compiler must compute into a temporary holding
    the left operand, so `x / 0 == x` and `x % 0 == x` at runtime too.
  - Int widens to real (×100, exact) where the checker recorded `IntToReal`, and in mixed
    arithmetic and comparisons. Durations are ticks (`n * d`, `d / n`, `d ~ d`).
  - `real * real` is the exact product floored to hundredths, wrapped to 32 bits (computed in
    128 bits, since an int widened to real times a real can exceed 64). The runtime
    must get the same in 32-bit scoreboards, where multiplying two hundredths values directly
    overflows above about 463 × 463. **The contract for the script compiler**: split both
    operands with floor division and modulo by 100 (`x = 100·xw + xf`, `0 ≤ xf < 100`, likewise
    `y`), then `floor(x·y / 100) = x·yw + xw·yf + floor(xf·yf / 100)`. `xw·yf` (at most
    21 474 837 × 99) and `xf·yf` (at most 9 801) fit in 32 bits; `x·yw` may wrap, and wrapping it
    wraps the sum the same way, so the result is exact modulo 2³². In scoreboard operations:
    `t = x; t *= yw`, `u = xw; u *= yf`, `v = xf; v *= yf; v /= 100`, `r = t + u + v` (`xw`, `xf`,
    `yw`, `yf` from `/= 100` and `%= 100` with a constant-100 score). `value::real_mul_32`
    implements exactly these 32-bit steps and is tested against the exact product on edge
    values and 20 000 random pairs.
    The script compiler emits these commands (`src/script/ir.rs`); its tests run them in an
    interpreter with the server's semantics against the evaluator, for every operator.
  - `real / real` is `floor(100·x / y)`. At runtime: `q = x / y`, `r = x % y` (floor, so `r` has
    the sign of `y` and `|r| < |y|`), then `100·q + floor(100·r / y)`; `100·r` fits in 32 bits
    while `|y| ≤ 21 474 836` hundredths (214 748.36). Beyond that the script compiler needs two
    `×10` steps; not needed by anything yet.
- **Randomness.** `a~b` (ints, reals in 0.01 steps, durations in ticks), `x | y` (only the
  picked alternative is evaluated), `chance(p)` and `{% pick %}` draw from **shuffle bags**, one
  per expression for the whole map, except that two-outcome draws are independent. See
  "Randomness" below.
- **Properties.** An element's properties are: the inherited ones, then each style in
  `style={[a, b]}` order (a style's `extends` chain first, base before derived), then the
  properties written on the element. So attributes win over styles, later styles over earlier
  ones, and a derived style over its base (LANGUAGE.md §6). They flow down the *placed* tree,
  through components (dynamic scope). **What an expression reads is lexical per component**
  (Q1): a property name in a component's markup (attributes, style entries applied there,
  `{% %}` conditions and loops, `{expr}` and text children), its state initial values, its
  `build` and its compile-time functions means the component's own value where it was placed:
  the properties at the component node (inherited plus those set on the use). Inner elements
  and their styles don't change it. Each `Frame` carries these properties; children passed
  into a component are evaluated in their author's frame, so they read the author's. Param
  defaults are evaluated in the new instance's frame, so they see its properties (Q2). In
  `component c() { <outer p="1"><inner style={sets_p_to_2} x={p}/></outer> }` placed as
  `<c p="0"/>`, `x` is 0, while `<inner>`'s children inherit `p = 2` (tested).
  Namespaced properties (`palette.wall`) are ordinary properties. Undefined properties (`relief`,
  `light` in a style) are inherited by name on known elements; on a placeholder component an
  unknown attribute stays one of its attributes (it may turn out to be a param).
- **Templating.** `{% for %}` runs over a range, a list, or the elements of markup (one
  blueprint each: "Blueprints and instances at compile time" above; at most 10 000 iterations). `{% if %}`
  with compile-time conditions picks its branch inline. `{% pick %}` chooses one branch by
  weight (a ticket below the total weight, from its bag) and expands only that one; the pick
  leaves no node, and every node of the chosen branch gets the note "from `{% pick %}` at
  file:line: branch i of n" (plus ", weight w of total" when weights differ). Adjacent text
  children of an element join into one text node with nothing in between, as do the pieces of a
  `children: text` param. Strings are verbatim (no whitespace collapsing).
- **Reactivity.** A value is *runtime* when it reads component state, a field of a named
  element (`#lens.started`, `#q.s.done`, a ref's `.health`), a runtime built-in (`party`,
  `player`, `here`), or calls anything but the compile-time functions (`chance`, `effect`,
  `List.len`, `sin`, `cos`, `vec`) and the component's own compile-time functions. A user function called from
  markup (without a receiver: the component's own) runs at compile time, in the interpreter
  `build` uses (`interp.rs`), when it and every function it calls read and write no state, use
  no runtime built-ins or runtime-only statements, call no other native functions, make no
  element values and take no `Box`, and its arguments are known (Q7). If it meets a runtime
  value anyway (a reactive property, a param bound to state) the call stays runtime. Calls on
  another element (`shrine.is_lit()`) stay runtime. The result is a `Value::Runtime(Residual)`:
  the expression with everything known folded (random picks included), and the runtime reads as
  leaves; `Residual::reads()` lists them and `Residual::eval(lookup)` computes the value for one
  combination of state values (for the reactive stage). Runtime-ness flows through properties:
  `<area gloom={if cleansed {0.0} else {1.0}}>` makes `{% if gloom > 0.5 %}` inside every murk
  shade there reactive, shown as `gloom > 0.50`, reading `cleansed` of the Mirefen. An
  `{% if %}` whose condition is runtime becomes a `Switch` node with one `Case` per remaining
  branch (each fully expanded; known-false branches dropped, a known-true one becomes the
  `else`). `{% for %}`, `style` and `layout` must be compile-time; a runtime one is an error.
- **Guards** (CLAUDE.md, no unbounded loops): 10 000 iterations per `{% for %}`, 64 nested
  component instances, 500 000 nodes, 32 `extends` links; each is an error naming the limit.
- **Seams.** `build` components keep a `Component { build: true }` node with their bound params
  and the properties in effect: the build stage runs `fn build(box)` there. Layout reads
  placements and `layout` from `attrs`. The reactive stage enumerates the state each `Switch`
  and runtime value reads. Runtime scripts (handlers, `on`, `emit`) aren't touched: handler
  bindings and state initial values are recorded for the script compiler. One exception: the
  item of each `party.give(...)`/`player.give(...)` call in an instance's functions (an item
  element, or an item component named by its type) is expanded in the instance's scope and kept
  in `Instance::script_items` (not a child: nothing places it), so the script compiler can make
  its stack (docs/SCRIPT.md, "Items").

The checker gained two table entries for this (`FileTables::names`): a style entry's `NodeId`
maps to the property it sets, and a style declaration's to the style it `extends`.

**`when` values.** Each `when value { }` member's value is evaluated per instance, in the
instance's scope like a state initialiser, and kept in `Instance::whens` (in member order) for
the script compiler, which watches it (docs/SCRIPT.md, "`when` blocks").

**Records.** `<record>` is a native node; layout skips it (and everything inside it). `T.all` (every record
of a type) is only known once the whole tree is expanded, so in compile-time code it is an
error ("`note.all` is only known at runtime"); runtime code iterates it (SCRIPT.md, "Records at
runtime"). `x is ref T` is decided by the script compiler, which unrolls loops over known elements.

**`let` members.** A `let` member read in compile-time code (markup, defaults, state
initialisers) is its value, evaluated there, in the component's scope; read through another
element (`#q.running`, `#q.started` for a `pub state`) it is a runtime member
(`Residual::Member` of a `Target`), like a quest flag was. `#id.name` (the author's `ref`
inside `#id`) is `Target::Inner`.

### Errors from library code

`error(message, at: value, notes: [...])` and `warning(...)` (prelude natives) run where
compile-time code runs: markup `{...}` and `{% %}` conditions, defaults, compile-time functions
(they count as compile-time natives, so a function calling them still runs at compile time;
only errors, not warnings, make such a call give up its value). The message must be known at
compile time. The diagnostic goes **where the user wrote `value`**:
- `value` is a param of the component whose code calls it: the param's **source**. Each
  `Frame` carries `srcs`, where the user wrote each param: for an attribute written at the
  use, its value's span, unless that value is just a param of the author's component passed on
  by name (`<lamp height={h}/>` in `tall_lamp`), whose source is followed instead; forwarded
  values keep the span at the use that wrote them; a defaulted or children param has none.
- Otherwise (a local, a function's own param, a computed value, a param without a source):
  the instance's use, `Frame::at` (the element that placed the component).
The notes follow, then "reported by `<component>` (file:line of the call)" when the span isn't
the call itself. The same diagnostic (severity, message, span) is reported once, so a
template expanded several times, or a reactive case built twice, doesn't repeat it.

## Randomness

User decision (LANGUAGE.md decision log, "shuffle bags"): compile-time draws shouldn't clump.
Ten independent `"oak" | "birch"` coin flips come out all oak about once in 500 maps; a shuffle
bag can't do that. Implemented in `src/expand/bags.rs`.

User decision (decision log, "binary randomness is truly random"): anything with only **two**
outcomes is an independent seeded draw instead, because a bag of two strictly alternates
(`a b b a a b ...` never has three in a row) and looks mechanical. Bags are for three or more
outcomes.

**One bag per expression, for the whole map.** Every compile-time random expression (`x | y`,
`a~b`, `chance(p)`, `{% pick %}`) has one bag, shared by every evaluation of it: each loop
iteration, every instance of a component, every area, every `build` run. Hand-written copies of
an expression are separate bags; to share one, use a loop or a component.

| expression | draw |
|---|---|
| `x \| y \| z` (three or more) | without replacement: every alternative once per round, then the bag refills, reshuffled |
| `a~b`, ints or durations, 3 to 32 values (`SMALL_RANGE`) | the values, bagged like alternatives |
| `a~b`, more than 32 values, or a `real` range of more than two values | stratified: the range is cut into `min(values, 16)` equal bands (`BANDS`); the bands are bagged, and each draw is uniform inside the band it drew |
| `{% pick %}`, three or more branches | a ticket in `0..total weight`, drawn like an integer range (bagged up to 32 tickets, banded above) |
| `chance(p)` | independent: hits with probability `p`; `p <= 0` never, `p >= 1` always (neither takes a draw) |
| `x \| y` (exactly two) | independent: each with probability 1/2 |
| `a~b` with exactly two values (`0~1`, `0.00~0.01`) | independent: each with probability 1/2 |
| `{% pick %}`, exactly two branches | independent weighted: a ticket uniform in `0..total weight` |

**Independent draws** are still deterministic and local. The n-th independent draw of an
expression (n counts from 0, over all its evaluations in traversal order, like a bag's draws)
uses the stream `Rng::new(<identity key>).fork("draw#n")`, where the identity key is the
expression's own (`Rng::new(seed).fork("bag").fork(<identity>)`, see below). So a draw depends
only on the map seed, the expression's place in the source and how many times that expression
was drawn before it: editing unrelated elements changes nothing, exactly as for bags. A range
with varying bounds shares one counter across its bounds. Ten `"oak" | "birch"` flips can now
all come out oak (about once in 500 maps); the user prefers that to visible alternation.

A range whose bounds differ between evaluations (`1~n`) keeps one bag per pair of bounds. The
thresholds are a judgment call: 32 values is where a bag's rounds get long enough that the
"no repeats" guarantee stops being visible, and 16 bands keeps big ranges (`1~1000`, `0.0~1.0`)
evenly spread over the first 16 draws without making a round longer than a typical map
evaluates one expression.

**Identity and seeds.** An expression is identified by its **place in the source**, not by its
byte offset: the file (relative to the root file's folder, with `/`), the top-level declaration
(`component garden`, `style stony`, `property gloom`, `test "..."`), the structural path inside
it (`markup`, then one segment per element: its `id`, else its `ref`, else its tag, `#n` for the
n-th of that segment among its siblings; `for <var>`, `if`/`<branch>`, `pick`/`<branch>`,
`{}`, `text` levels), the root expression (`@attr`, `param:x`, `state:x`, a style key, `iter`,
`cond`, or a `fn`/`on` body), and finally the operator and its byte offset inside that root
(`|~@0`). So editing an unrelated element, even one earlier in the same file, keeps every
bag's seed; inside a function body, offsets count from the body's start, so editing an earlier
statement of the same function reseeds the later ones. A bag's stream is
`Rng::new(seed).fork("bag").fork(<identity>)`, then `|n` or `~lo:hi:real` per bag (and
`draw#n` per independent draw).

**Traversal order** (the order of draws; deterministic):
1. Property defaults, in declaration order (files in load order).
2. The map component, then depth-first in source order. At an element: its attributes in the
   order written (a forwarded `..rest` value was drawn once, at the use), then each applied
   style's entries (the `extends` base first), then its children in order. At a component
   use: the use's attributes and styles as above, then a `children: text` param, then the
   missing params' defaults in declaration order, then its state initial values, then its
   markup. Slot and `children` markup is drawn where the component places it, each time it is
   placed.
3. `{% for %}`: the iteration expression, then the iterations in order. `{% if %}`: conditions
   in order until one is true (later ones aren't evaluated); only the chosen branch is
   expanded, or, for a runtime condition, every remaining branch in order. `{% pick %}`: one
   draw, then only the chosen branch. `x | y`: the draw, then only the chosen alternative.
   `&&`, `||` and an `if` expression with a known condition evaluate only the side they need.
4. Compile-time function calls draw when they are called, in their statement order.
5. After expansion, the **build stage** continues the same bags, with the same expander, kept
   in `Expansion::builder`; then layout's attachments continue them (a dry run or a discarded
   building attempt puts them back), then the late phase (each placer in tree order: its
   positioned build, then each element it placed: its expansion, its builds, its attachments), then
   `{% pick %}`s in runtime text. Builds run
   in pre-order of the instance tree (every case of a runtime `{% if %}` included), each in
   statement order. A reactive build's variants (docs/LAYOUT.md, "Reactive footprints") are
   measured from the bags as they were before its initial run and then restored, so they
   replay its draws and move nothing else.

Consequences (all tested in `src/expand/tests.rs`, `src/expand/bags.rs`, `src/build.rs`):
- the same sources and seed give the same tree; another seed gives other picks;
- per bag, no value repeats before every value has come up once (alternatives, small ranges,
  pick tickets), and every band is hit once per round; two-outcome draws (`chance`, `x | y`,
  two-value ranges, two-branch picks) land within wide statistical bounds of their
  probability and do produce runs longer than two;
- editing an unrelated element (another expression, an element added elsewhere, a declaration
  added above that moves every byte offset) leaves every draw unchanged;
- editing an element that evaluates the same expression changes only that expression's later
  draws: a rock given an explicit `size` no longer draws the default, so the later rocks' sizes
  move up by one, and their `kind`s (another bag) stay; adding a loop iteration keeps the
  earlier iterations' draws;
- reordering elements reorders the draws: the n-th placed instance gets the n-th draw.

The trade-off (accepted by the user): an edit can reshuffle later draws of the *same*
expression anywhere in the map. Layout's own choices (scatter spots, grid jitter, the route)
are not expressions: they stay keyed by tree path (`docs/LAYOUT.md`). Runtime randomness
(`/random` from residual `~`, `|`, `chance`) is unchanged.

## `rmlc explain`

```
<wayshrine>  // last_lamplighter/map/mirefen/area/wayshrine · mirefen.rml:39 · component
  lit = false  // default
  gloom = if cleansed { 0.00 } else { 1.00 }  // inherited from last_lamplighter/map/mirefen/area (written) · reactive: reads state `cleansed` of last_lamplighter/map/mirefen
  ...
  on:lit = cleanse  // fn of last_lamplighter/map/mirefen
  state burning = false  // initial value
  <plaza>  // .../wayshrine/plaza · lamplight.rml:145 · placeholder: not defined yet, children expanded in place
    surface = "mud_bricks"  // written, undefined
    <lamp_column ref="lamp">  // .../plaza/lamp · lamplight.rml:147 · component; `fn build` runs in the build stage
      height = 5  // written
      lit = burning  // written · reactive: reads state `burning` of last_lamplighter/map/mirefen/area/wayshrine
```

One attribute per line, provenance in the trailing comment (with random picks: ``default ·
`3~5` picked 4``). The root of the printed subtree also lists the properties it inherits, like
devtools' computed styles; below it only what each node sets is shown. Reactive `{% if %}`s print
as `{% if gloom > 0.50 %} ... {% else %} ... {% endif %}` with what they read.

**Big maps.** LLM tools paste the output straight into their context, so it stays small by
default: `DEFAULT_DEPTH` (4) levels below each printed root, and at most `MAX_CHILDREN` (25)
children per node. What is cut becomes one line naming its size and the command that shows it:

```
<village>  // last_lamplighter/map/emberwick/area/village · emberwick.rml:21 · placeholder: ...
  walls = "palisade"  // written, undefined
  … 80 more nodes: rmlc explain examples/lamplighter/map.rml last_lamplighter/map/emberwick/area/village
```

(one or two leaf children past the limit are printed instead, as they take no more room).
Options: `--depth N` / `--depth all` (no limits at all); `--find <name>` lists the paths of the
nodes whose name, tag, component, `ref` or `id` is `name`, one per line with what each is (at
most 100); `--summary` counts the nodes in total, per kind, per component and per placeholder
(most first, at most 30 rows each). `--find` and `--summary` work on the subtree at the path,
if one is given.

**Files instead of context.** `--out FILE` writes the whole tree with no limits (the same text
as `--depth all`, unless `--depth` is given) to FILE and prints only its line and node counts and
how to search it. An agent then Greps the file for a tag or path segment and Reads around the
hit; every element line ends in its full path, so a hit says where it is and the path works as
`rmlc explain <file> <path>`. `--outline` prints the structure only, one line per node:

```
<main_quest ref="quest">  // last_lamplighter/map/quest · map.rml:29 · component
  <quest id="the_road_dark">  // last_lamplighter/map/quest/the_road_dark · quests.rml:17 · native
    <step>  // last_lamplighter/map/quest/the_road_dark/step · quests.rml:18 · native
      "Ask Mira the chandler about Oswin."  // last_lamplighter/map/quest/the_road_dark/step/text · quests.rml:18 · text
```

(text nodes show their first 40 characters). It obeys the same limits as the default view,
and with `--out` writes the full outline. The way in on a big map: `--out` (or `--outline
--out`) to a scratch file, then Grep and Read; `--summary`, `--find <component>` and
`rmlc explain <file> <path>` for quick looks.

## Open questions from expansion

**Answered by the user on 2026-11-29**; the decisions are under each question, marked "Decided".
All are implemented (2026-11-29); notes on how are marked "Implemented".

Each lists the options and what is implemented now (the narrowest reading).

1. **What an attribute expression sees.** `<area style={ruined} broken={wear * 0.5}>`: does
   `wear` mean the value inherited into the area, or the one its own style sets? Options:
   (a) inherited only; (b) after the element's styles, before its own attributes; (c) after
   everything (circular for `wear={wear + 0.1}`). **Implemented: (a)**, which also makes
   `wear={wear + 0.1}` mean "a bit more than outside".
   **Decided: (d), a new option.** Inside a component's markup, a property name means the
   *component's own* value, as it is where the component was placed: neither inner elements nor
   their styles affect it. In `component c() { <outer p="1"><inner style={sets_p_to_2} x={p}/></outer> }`
   placed as `<c p="0"/>`, `x` is 0. Properties are read lexically per component, like params.
   **Implemented:** each `Frame` carries the instance's properties; see "Properties" above.

2. **Param defaults and use-site properties.** `component lamp(cap: bool = wear < 0.5)` placed
   as `<lamp wear={0.9}/>`: the default sees 0.9 (the instance's properties, including those set
   on the use), because defaults are evaluated inside the instance. The alternative is the
   properties around the use only.
   **Decided: as implemented** (defaults see the instance's properties, including use-site ones).

3. **Paths and inserted siblings.** A path segment is `name#n` by occurrence, so inserting a
   `<cottage>` before others rerolls the later cottages (not anything else). Options: (a) keep;
   (b) use `ref`/`id` as the segment when present (stable under reordering, and more readable);
   (c) key `{% for %}` iterations as their own level (`for#1[3]/cottage`). **Implemented: (a).**
   **Decided: (b) and (c).** `ref`/`id` name the path segment when present, and `{% for %}`
   iterations are their own level.
   **Implemented:** `id` (else `ref`) is the segment; iterations are `i=2` levels (see `path`
   above). They share the sibling counter with names, so a ref equal to a sibling's tag name
   becomes `name#2` rather than giving two nodes one path. (Random draws no longer follow paths:
   they come from shuffle bags in traversal order, see "Randomness"; paths still name nodes and
   key layout's choices.)

4. **`<pick>` weights and candidates.** `<pick>` chooses uniformly among its *expanded*
   children (so a `{% for %}` inside a pick yields several candidates). Should it honour
   `weight=` (a placement property for the `floor` layout today)? Should the `<pick>` node stay in
   the tree (it does, with one child) or vanish like `contents`?
   **Decided (revised the same day):** `<pick>` becomes a Jinja-style template block, and
   there is no `pick:weight` attribute (nor any `prefix:` attribute besides `on:`):
   ```
   {% pick %}
       <storeroom/>
   {% or weight 3 %}
       <bedroom/>
       <chest/>
   {% or %}
       <study/>
   {% endpick %}
   ```
   Each branch holds any number of children; any opener may say `weight N` (a positive int,
   default 1). One branch is chosen, from the pick's shuffle bag. `<pick>` as an element is a parse
   error suggesting this form. `explain` notes on the chosen branch's nodes that they came from
   a `{% pick %}`, and where. `pick`, `or` and `endpick` join the markup template keywords.
   **Implemented** as decided; see "Templating" above.

5. **Undefined attributes: property or param?** On a known element an undefined attribute
   (`relief`, `edge`, `trees` on `<area>`; `light`, `cobwebs` in styles) is treated as an
   inherited property by name; on an undefined component (`<tower shape="round">`) it stays an
   attribute. When the standard library defines these, each becomes one or the other.
   **Decided: fine as is**: the checker already warns (placeholder) or errors (near-miss typo).

6. **Joining text children.** `children: text` with several quoted strings (`<notice>"a" "b"
   </notice>`) is joined with no separator, then whitespace-collapsed. Join with a space instead?
   Whitespace collapsing applies to every non-raw string literal (attributes included), but not
   to interpolated values; raw strings are kept as written. LANGUAGE.md §2 says "in `text`
   values" only.
   **Decided:** join with no separator, and **no whitespace collapsing at all**. A string is
   exactly what's between the quotes, and can't contain a raw line break (error: use adjacent
   strings or `\n`). Long text is written as adjacent strings.
   **Implemented:** the lexer reports the line break (and gained `\n`); adjacent text children
   join into one text node; the examples' journal pages are adjacent strings now.

7. **User functions in markup.** `lit={shrine.is_lit()}` is treated as runtime (no statement
   interpreter at compile time yet), even when the function is pure. With the interpreter, a
   function using neither runtime-only features nor state could run at compile time (§10).
   **Decided:** run at compile time when feasible (the function uses no state and no runtime-only features).
   **Implemented** for the component's own functions (no receiver); see "Reactivity" above.
   `build` can call them too.

8. **Random draws with runtime bounds.** `height={1~max}` with `max` a state, or `chance(p)` with
   runtime `p`, is kept as a residual (it would compile to `/random`). In an attribute that
   makes a reactive value that changes randomly; it should probably be an error. Not reported
   yet.
   **Decided:** no effect tracking for randomness. A random draw with runtime bounds is just a
   runtime value. (Runtime dependence *is* tracked, so layout never depends on runtime values.)

9. **Overflow and rounding.** Ints and reals wrap like scoreboards instead of erroring at
   compile time; `real * real` is exact in 64 bits before flooring, but a runtime scoreboard
   implementation multiplying two hundredths values in 32 bits overflows above about 463 × 463:
   the script compiler must match (or the language should say products are limited). That
   scoreboard `/=` floors and `%=` is a floor modulo for negative values is from memory of the
   server code, **unverified**; it belongs in a research note. An empty random range (`5~3`) is an
   error, then drawn as `3~5`.
   **Decided:** runtime and compile time must match exactly. `real * real` at runtime splits an
   operand into whole and hundredths parts so the result is exact within 32 bits. Verify
   scoreboard division and modulo rounding against the jar.
   **Implemented:** verified (floorDiv / floorMod; division by zero fails and leaves the score);
   the evaluator follows it, and the runtime contract is under "Numbers" above.

10. **Slots inside templates.** `<comp>{% if x %}<oak_sign slot="sign"/>{% endif %}</comp>`: the
    checker accepts it, but only direct children are routed to slot params, so expansion reports
    an error. Options: route slotted elements from inside `{% for %}`/`{% if %}` (a list param
    collects one per iteration); or make the checker reject it.
    **Decided: the checker rejects it.** Wrap the template in `<group slot="sign">...</group>`.
    **Implemented** for `{% if %}`, `{% for %}` and `{% pick %}` among the children of any
    non-transparent element; a `<group slot="x">` takes the slot's type and its contents are
    checked against it.

11. **Reactive reads that aren't few-valued state.** Quest steps' `done={party.has(x)}` and
    `party.count(glowcap) >= 5` are runtime values (`Read::Call`), watched rather than built
    per value. In a reactive `{% if %}` or attribute they exceed §9's "state with a few values";
    nothing checks that yet (the reactive stage should).
    **Decided:** what counts is the number of distinct values of the *result* (an `if` condition
    is a bool: two variants), not of the inputs. Inputs that aren't state (`party.count(...)`) have
    to be watched (polled), and that cost must be kept low.

12. **A reactive component root.** `murk_shade`'s root is `{% if gloom > 0.5 %}`: the instance
    becomes a component node whose only child is a `Switch` (with no `else`), i.e. an `Entity`
    that is sometimes nothing. Fine for spawners; for something layout must reserve space for,
    the layout stage has to measure the largest case.
    **Decided: fine.** `<spawner>` is our own zone run by datapack logic, not the vanilla spawner
    block, and takes no blocks. For reactive things that do take space, layout reserves the
    largest variant.

13. **The test world.** LANGUAGE.md §13 says a test root that isn't a `<map>` is placed on a
    small flat default area. Expansion makes a `Test` root node with the markup root as its
    child and leaves the default area to layout.
    **Decided: as implemented.**

