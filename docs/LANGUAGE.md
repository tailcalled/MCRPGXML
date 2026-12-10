# The language (design draft, revision 3)

Status: **draft, deliberately provisional.** The example adventure in `examples/lamplighter/`
(`map.rml` is the root) is the real spec for now. The semantics will change as we implement: when
something turns out unnatural to compile or generate, we change the language rather than force
the implementation (user, 2026-11-28). The compiler type-checks from the start, because types
drive resolution: vanilla element names resolve by the slot's expected type, string literals become
enums or registry ids by expected type, and handlers bind by signature. What stays lenient is
unfinished features: e.g. a standard component the examples use but nobody has defined yet is a
warning with a placeholder, not a hard error, until the standard library exists.

Revision 3 (2026-11-28) follows the user's second review, plus a few follow-ups (namespaced
properties, `contents` layout, no `<branch>`/`when`, tests); see §14 for the decision log.
File extension: `.rml`.

## 1. Goals

- **Compositional.** A map is a tree of components. A component is a function from typed params
  (including child elements and text) to markup. At the bottom are a few native primitives and
  compile-time `build` functions. Built-in components are written the same way as user ones.
- **Markup is for world content**: places, things, entities, items, and also quests (the quest
  log is part of the world). Definitions and behaviour are script: components, params, state,
  functions, styles, properties, tests.
- **No coordinates, few references.** Position comes from where an element sits in the tree.
  References are local (`ref`) by default; global ones are explicit (`#id`).
- **The generator fills in the details**: seeded procedural code does the blocks.
- **One expression language** in markup and script alike (`3~5`, `"oak" | "birch"`).
- **Deterministic**: sources + seed => identical world. Compile-time random expressions draw from
  map-wide shuffle bags (one per expression, in traversal order; two-outcome draws are
  independent but keyed the same way); layout's choices are keyed by
  tree path.

### Kept from HTML/CSS/Vue/Jinja, and dropped

| Kept | Dropped / changed |
|---|---|
| Nested tags, checked like content models | DTDs, CDATA, entities, free text between tags |
| XML namespaces, but only for Minecraft registries in tag names (`<item:armor_stand/>`) | URI-based namespace declarations; colons anywhere else |
| Inherited properties (like CSS `color`) | Selectors, specificity, cascade order |
| Classes, as `style={...}` bundles applied explicitly | Rules that match elements from elsewhere |
| CSS `display`, as a `layout` attribute on containers | Absolute positioning |
| Variables, `calc()`, functions, `if` | ...as bolt-ons: there is one typed expression language |
| Custom elements with named slots (`slot="head"`) | Shadow DOM |
| JSX-style attributes: `"text"` or `{expr}` | Unquoted attribute values |
| Vue: markup first, then script; `on:event={handler}` bindings | Other `v-` directives |
| Jinja `{% for %}` / `{% if %}` in markup | Template inheritance, filters, macros (components cover those) |

## 2. Files and lexical rules

A file is a sequence of declarations (§5). Markup appears as the body of a component and as
element values inside expressions (`spawn_near(boss, <murk_shade/>)`).

- Comments are C-style everywhere, including between markup elements: `// line` and `/* block */`.
- Statements and declarations end with `;`. Blocks are `{ ... }`.
- **Imports are per file and static.** `import "../lib/lamplight.rml";` makes that file's
  declarations visible *in this file only*. Imports aren't re-exported, so every area file
  imports the library itself. Paths are relative to the importing file.
  `import "x.rml" as lamp;` makes the names reachable only as `lamp.wayshrine` (§7).
- Identifiers are `snake_case`, and declared types are `PascalCase`.
- **Keywords are fixed (reserved), not contextual**, but script and markup have separate sets:
  - **Script keywords** can never be used as identifiers in script (variables, params, functions,
    state, refs used from script): `import as component fn pub static state let if else for in while
    return wait until fork parallel cutscene emit on bubble when changes test style extends enum
    inherit property choose true false none exclusive queued restarting concurrent`. (`native` too,
    if the prelude uses it.) No exceptions (user, 2026-12-07): a lever's state is `powered`.
  - **Markup names** (tags and attributes) are not affected by script keywords: `<area style={...}>`,
    `<test_dummy for="x">` are fine. Markup's own reserved words are the template keywords inside
    `{% %}` (`for in if elif else endif endfor pick or endpick`, and `weight` in a pick) and the attribute names the compiler gives a fixed
    meaning to (`ref id slot style` and the `on:` prefix), which no component may declare as params.
  - A ref or param that script must name can't be a script keyword; the error says so and suggests a rename.
- Strings are `"..."`, and **verbatim**: a string is exactly what is between its quotes (no
  whitespace collapsing). A string can't contain a line break; long text is written as
  adjacent strings, which join with nothing in between:
  `<journal_page n={1}> "The fog came in. " "Forty years I've tended that beacon." </journal_page>`.
  `{expr}` inside a string interpolates; `\n` (a line break), `\{`, `\"`, `\\` escape.
  `r"..."` is a raw string (no escapes or interpolation; it may span lines).

## 3. Types

Everything is typed: params, state, function signatures, events. Local `let` bindings may leave
the type out when it is obvious from the value (as in Rust).

| Type | Values |
|---|---|
| `int`, `bool`, `text` | `3`, `true`, `"hi"`. Ints are 32-bit (Minecraft scoreboards). |
| `real` | `0.5`, `1.25`. **Fixed-point with two decimals**, stored as `int * 100`, with the same results at compile time and at runtime. Range about ±21 million. Division and multiplication round down, as Minecraft's scoreboard division does. |
| `duration` | `10t` (ticks), `2s`, `5m`, `1h`, and combinations from largest to smallest unit: `1m30s`, `1h15m`, `2s10t`. Only the last part may have decimals (`1m2.5s`). Stored as ticks. `(8~15) * 1s` |
| `Size` | `7x7`, `31x23` (width x depth) |
| Minecraft ids: `Block`, `ItemType`, `EntityType`, `Sound`, `Particle` | String literals checked against the 26.3 registries: `"soul_lantern"`, `"lantern[hanging=true]"`. An `ItemType` is written as a bare name instead, the same for vanilla items and item components: `p.count(emerald)`, `player.holds(oswins_lantern)`. |
| enums | `enum Ending { beacon, bell }`; written `Ending.bell`, or as a string literal `"bell"` where the type is known |
| `[T]`, `T?`, `A \| B` | Lists, optionals (`none`), unions |
| Element kinds | `Map`, `Region` (`Area`, `Landform`), `Building`, `Floor`, `Room`, `Prop`, `Entity`, `Item`, `Record`, ... |
| Record types | a component rooted in `<record>` is a type named after it (§5): `children: [step \| reward]`, `x is ref step` |
| `ref T` | an element **in the world**, where `T` (a kind or record type) is **markup to place** (§4 "Markup and elements in the world"): `fn light(l: ref Prop)`, `[ref step]`, `on hit(by: ref Entity)` |

**Optional values** (`T?`): a value that may be none (`by` in a `hurt` handler, a param
declared `key: ItemType? = none`, `player` where nobody caused the event). Reading through
one gives an optional without ceremony: `by.health` is an `int?`. An *action* on one is
explicit: `by?.effect("slowness")` runs only if `by` is there, and a plain `by.effect(...)` is
an error suggesting `?.`. A `?` after a call argument makes the whole call conditional:
`heal(by?, 4)` runs only if `by` is there (a call that returns a value then gives an
optional). `x ?? d` is `x`, or `d` when it is none: `by.health ?? 0`. After a check the value
counts as present: `if by != none { by.wake(); }`, `if by == none { return; }`, and `if
by.alive == true { ... }` (a `bool?` is no condition: `== true` says that none counts as false). A component's own param or
`state` can change under the code, so a check on one holds until the next side effect (a wait, an
assignment, an `emit`, a call that isn't pure): `let m = n;` and check `m` to keep it longer. Passing an optional
where it isn't accepted is an error listing the three ways: `x?`, `x ?? d`, or check it first.

**Styled text** (user, 2026-11-30; it replaced tags inside strings): a `<text>` element is a
`text` value, written wherever text goes: `party.say(<text><gold>"[{title}] "</gold><green>"Done:
"</green>{step}</text>)`, a dialogue line `npc: <text>...</text>;`, an attribute
(`name={<text><b>"Pip"</b></text>}`), a text child (`<step><text>...</text></step>`), a `choose`
label. Inside it: quoted strings (which may interpolate), `{...}` values, style elements,
which nest and are checked like other elements, and `{% if %}`/`{% for %}`/`{% pick %}`
blocks around any of these, decided when the map is compiled, before the text is built
(`<text>{% for i in 0..stars %}"*"{% endfor %}{% pick %}"Hi"{% or %}"Hello"{% endpick %}</text>`;
an `{% if %}` whose condition reads runtime state shows the branch that holds when the text is
shown, like a reactive attribute, in text that is shown at runtime: chat, titles, dialogue,
`choose` labels; in text written into the world once, an item's name or lore, a book page, an
entity's name, a sign, it is an error; `{% for %}` and `{% pick %}` are always compile time;
docs/SCRIPT.md, "Where reactive `{% if %}` works"):

| Element | Effect |
|---|---|
| `<gold>`, `<red>`, `<gray>`... | a colour: Minecraft's sixteen named colours (`black dark_blue dark_green dark_aqua dark_red dark_purple gold gray dark_gray blue green aqua red light_purple yellow white`) |
| `<b>` `<i>` `<u>` `<s>` | bold, italic, underlined, struck through |
| `<hover text={...}>` | shows the text (plain or styled, with runtime values like any chat text) when the pointer is over it |
| `<click url="...">` | a click opens the web page (the game asks first) |
| `<click copy="...">` | a click copies the text |
| `<click suggest="...">` | a click puts the command in the chat box |
| `<click run="...">` | a click runs the command as the player (only `/trigger` works for players who aren't operators) |

**Styled and plain text are one type, `text`** (Minecraft has one text-component type), and a
plain string literal is plain: a `<` in it is a `<`. Text interpolated from a value keeps its
style. Styled text shows wherever text is shown to players: chat, dialogue, titles, the action
bar, boss bars, item names and lore, entity names, signs, book pages, `choose` labels. Where
Minecraft needs a bare string (a command, a book's title or author, a placement, an id...), a
`<text>` written there is a checker error; styled text reaching such a place through a param
shows as its plain text. A click's value is such a bare string: a runtime `bool` or enum in it
is fine (one chat command per value), a runtime number is a checker error (too many values).

**Item names** (user, 2026-11-30): `name` on an item is the item's own name (Minecraft's
`item_name`, as vanilla items have), not italic. A name a player gives in an anvil
(`custom_name`, italic) is the game's business; maps never need it.

**`x is ref T`** tests what an element in the world is: its record type or component (`s is ref
step`, `x is ref lamppost`), or its kind (`x is ref Room`; a kind includes its subkinds).
**`x is T`** asks the same of markup to place (`{% if x is lamppost %}`). It looks only at the
element's tag as written, when the map is compiled, so it draws nothing; it can't be used in
code that runs in the game. `T` must be something `x` may be (a test that is always true is a
warning). Like `x != none`, both narrow: after `if s is ref step` (and on the right of `&&`)
`s` is a `ref step`, so `s.ready` is allowed; a test never widens (`x` stays a `lamp` after `x
is Prop`). In runtime code over elements known when the map is compiled (`for s in
steps.children`), it is decided then.

**String literals adapt to the expected type**: where an enum, block, entity type, sound or
particle is expected, a string literal is checked as one. Items are the exception: where an
`ItemType` is expected, a vanilla item is its bare name (`party.has(emerald)`), like an item
component, and a string there is an error.

**`int` widens to `real` implicitly**, and exactly (the fixed-point value is the int × 100): in
arguments, assignments and mixed arithmetic (`0.3 + 1` is a `real`). A `real` never becomes an
`int` implicitly. These two (string literals, int to real) are the only implicit conversions.

**Element kinds are the content model.** `<floor>` has `children: [Room]`. A component's kind is
the kind of its outermost element, so `component workshop() { <room>...</room> }` is a `Room` and
fits anywhere a room does. A component without markup (only `build`) states its kind: `-> Prop`.
A kind may have one parent kind and fits wherever its parent does: `Area` and `Landform` are
both `Region`s, which is what the map and areas hold (`<hill><area/></hill>` in a map, a
`<lake>` beside the road); a landform is a `Landform` whatever it holds, so it never goes in a
room. A `<group>`'s type is the union of its children's (`<group><barrel/><zombie/></group>` is
`Prop | Entity`), so a component rooted in one goes where all of it may; an empty group holds
nothing and fits anywhere.
A component may also state it when its root is a vanilla name that is both a block and an item:
`component oswins_lantern() -> Item { <lantern .../> }` (the same as writing `<item:lantern>`).

**Randomness is part of the expression language**, in markup and script alike:
- `a~b` is a random value in the range (inclusive): `height={3~5}`, `0..4~6`. It binds tighter
  than arithmetic, so `(8~15) * 1s` needs its parentheses and `0..4~6` doesn't.
- `x | y | z` picks one alternative: `species={"oak" | "birch"}`. It binds loosest of all.
- At compile time each random expression with three or more outcomes has one **shuffle bag**
  for the whole map, shared by every loop iteration, component instance and area that evaluates
  it, so its draws don't clump (`"a" | "b" | "c"` uses each once per shuffled round). Anything
  with two outcomes (`chance(p)`, `"oak" | "birch"`, a two-branch `{% pick %}`, `0~1`) is an
  independent seeded draw instead, since a bag of two would strictly alternate. `chance(p)` is
  true with probability `p`.
- **Which one applies where**: an expression is drawn *at compile time* wherever the compiler
  evaluates it: markup (attributes, `{% for %}` bounds, `{% if %}`/`{% pick %}`), param and state
  defaults, `build` and the functions it calls, and element values in code (`<x name={"a" |
  "b"}/>` in `spawn_near`), so each placed element keeps its pick for good. In code that runs in
  the game (handlers, `fn`s called at runtime) `a~b`, `chance(p)` and `a | b` compile to
  `/random` and **draw again every time that code runs**: `boss: "Rise." | "Come closer.";` says
  a random line each time. A runtime `|` chooses numbers or text (docs/SCRIPT.md, "Random
  choices").

## 4. Markup

```
<chest id="oswins_chest" at="corner" locked>
    <oswins_lantern/>
    <journal_page n={1}>"The fog came in off the sea tonight..."</journal_page>
</chest>
```

- Attribute values are `"string"` or `{expression}`. A bare attribute (`locked`) means `{true}`.
- **Children** are elements, `{% %}` blocks, `{expression}`s, and **quoted strings** (the only text
  in markup, so prose never mixes with comments or tags). Children go to the component's `children`
  param, or to the param named by `slot="..."`. A component declares what it accepts:
  `children: [Room]` for elements, `children: text` for text (`<notice>"Curfew at dusk."</notice>`).
  In the component's markup, `{children}` (or `{head}`) places them. This is the HTML
  custom-element slot model, with types.
  An attribute and a slot child are two ways to write the same thing (user, 2026-12-01):
  `<zombie head={<iron_helmet/>}/>` is `<zombie><iron_helmet slot="head"/></zombie>`, and
  `head={if lit {<a/>} else {<b/>}}` is an `{% if lit %}` around slot children. Giving a
  one-element slot both ways is an error.
- **Vanilla things are elements.** Item, block and entity ids work as tags (`<bread count={3}/>`,
  `<hay_block/>`, `<witch/>`), resolved by what the slot expects: in an item slot `<chest/>` is the
  item, in a room it is the block. If a name is still ambiguous, write the registry namespace:
  `<item:armor_stand/>`, `<entity:armor_stand/>`, `<block:chest/>`.
- **Items are components.** `component lamp_oil() { <honey_bottle name="Lamp Oil">...</honey_bottle> }`
  is a custom item, usable as `<lamp_oil/>` and as an `ItemType`. (In Minecraft a custom item is a
  vanilla item with extra data, so this maps directly. The compiler tags each one with its
  component name for `has`/`holds` checks.)
- **There is no NPC/mob distinction.** An "NPC" is an entity with a `name`, `ai={false}
  invulnerable` and an `on:talk` handler; a "mob" is one in a `<spawner>`. A handler changes
  nothing about the entity: `ai` and `invulnerable` are only what is written (an entity with a
  `talk`/`use` handler that doesn't write both gets a warning).
- **Event bindings**: `on:use={try_light}` calls a function of this component's script when that
  element fires `use`. The function may take the element as its first parameter
  (`fn try_light(lamp: ref Prop)`); for entities in a spawner, that's the particular entity. After
  the element it may take the event's values, from the first, as many as it needs: a custom
  event's (`emit rung(3, "loud")`), or a built-in event's: `hurt(by: ref Entity?, amount: real)`
  (who attacked, player or not, `none` if nobody; the health lost) and `death(by: ref
  Entity?)` (`fn hit(boss: ref Entity, by: ref Entity?, amount: real)`, `fn fell(by: ref Entity?)`). Other built-in
  events send no values.
- `<group>` adds nothing to the world. It sets inherited properties for its children
  (`<group gloom={0.7}>`). By default its layout is `contents`: its children join the parent's
  layout as if the group weren't there. With another layout (`<group layout="scatter">`) it
  arranges them itself.
- Templating is Jinja-style: `{% for i in 2..=floors %} ... {% endfor %}`,
  `{% for b: Block in ["stone", "tuff"] %}` (a type makes a list of strings a list of blocks),
  `{% if c %} ... {% elif d %} ... {% else %} ... {% endif %}`, and
  `{% pick %} <storeroom/> {% or weight 3 %} <bedroom/> <chest/> {% or %} <study/> {% endpick %}`,
  which keeps one branch (any number of children each), chosen at compile time, seeded by tree
  path like every random pick. `weight N` (a positive whole number, default 1) makes a branch N
  times as likely as a weight-1 one. The pick leaves nothing in the tree but the chosen branch.
  `for` runs at compile time. An `if` whose condition reads runtime state is **reactive** (§9):
  `{% if #biscuit.started %}<cat .../>{% endif %}` makes the cat appear when the quest starts.
  That replaces a separate `when` attribute.
- **Markup and elements in the world** (user, 2026-12-02; docs/proposals/blueprints-and-refs.md).
  An element type is **markup to place** (a blueprint): an element value, `children`, a slot's
  param. `ref T` is an **element in the world** (an instance).
  - *Markup* (`T`) can be placed (`{x}`), passed on (a param, a compile-time function, `give`)
    and looped over in templating; it has no members, params or state (only `x is T`). *An
    element in the world* (`ref T`) is read (its `pub` members), called, tested (`x is ref T`)
    and passed to functions; it can't be placed.
  - Refs are **inferred** where they come from: a `ref="x"` name, `#id`, `T.all`,
    `x.children`, `here`. `ref T` is written only in declarations: params, lists, event params
    (`on hit(by: ref Entity)`). Neither side's params can be read from outside: expose a
    `pub let`.
  - `ref` goes with one name: `ref step | ref reward`. A type may hold both (`Item | ref Item`;
    user, 2026-12-03): test which it is (`x is ref Item`) before placing or reading it, or pass
    it on to something that takes both (`party.give(x)`).
  - **`x.children`** is the elements placed directly in `x`, in order (without text and what is
    under a reactive `{% if %}`). A component reaches the elements placed from its own
    `children` through a `ref` on the element it puts them in, often its root:
    ```
    component quest(children: [step | reward]) {
        <record ref="parts">{children}</record>
        fn stop_all() { for s in parts.children { if s is ref step { s.stop(); } } }
    }
    ```
    `for s in children` in code that runs in the game, or in a `build`, is an error saying this.
    A `build` also reads the `pub let`s of what is placed in it, where they don't follow the state; markup
    one of them holds can be looped over and placed (`for t in a.things { place(t, ...); }`).
    (Through the component itself, `#q.children` is its root element.)
- **Looping over children**: `{% for x in children %}` runs once per element the children hold,
  with their own `{% if %}`/`{% for %}`/`{% pick %}` decided where they were written
  (`<a/>{% for i in 0..3 %}<b n={i}/>{% endfor %}` is four elements; a pick is drawn then, and
  again if `{children}` also places them). `x` is that element, still markup: `{x}` places it,
  perhaps wrapped in something, and `x is lamppost` tests it. Children under a reactive
  `{% if %}` can be placed but not looped over. A `build` loops over the elements placed in its
  markup like runtime code does (`for c in items.children`, `c is ref lamppost`).
- `ref="name"` names an element for this component's script. `id="name"` names it for other components, in this file and files that import it (§7). `#id.name` is the element with `ref="name"` the author wrote inside `#id`'s markup (`#biscuit.find`, §7).
  An element given as a value in markup (`post={<lamppost id="x"/>}`) is the same thing as a
  slot child (`<lamppost slot="post" id="x"/>`) and may have an `id`, but not a `ref` (a `ref` is
  a name in the writer's markup); an element made by code (`spawn_near(boss, <x/>)`) has neither.

## 5. Declarations

| Declaration | Example |
|---|---|
| `component name(params) { <markup/> members... }` | the building block |
| `inherit property name: T = default;` | a new inherited property (§6) |
| `inherit property palette.lamp: Block = "lantern";` | a property in a namespace (§6) |
| `style name extends other { prop: value, ... }` | a property bundle (also how palettes are made) |
| `enum Name { a, b }` | an enum type |
| `test "name" { <markup/> statements }` | a test: a small test world, then a script that plays it (§13) |

Component members, after the markup:

| Member | Meaning |
|---|---|
| `state x: T = v;` | per-instance runtime state, shared by the whole party |
| `pub state x: T = v;` | state that other components may read (`#biscuit.started`), never assign |
| `static on event { }`, `static fn`, `static state`, `static let`, `static when value { }` (`pub static ...`) | a member of the component **type**, not of each instance: one copy per map, compiled only if the component is used at least once; a `static on join` runs once per join however many instances there are, a `static when` once when its value turns true. It can't read an instance's params, state, refs or other non-static members (a checker error naming what it read); it may use other static members, `T.all` and anything global. Non-static members use static ones freely; from outside a `pub static` member is reached through the type name (`quest_journal.open()`, `note.count`) or through any instance (`#c.total`). A non-static member through the type name is an error ("`x` belongs to each `note`; reach it through an instance"). There is no `static for`: a `for x in list { when ... }` member's list is usually a ref's `children`, which belongs to an instance |
| `pub let x: T = value;` | a read-only value computed from params and state each time it is read: `pub let running: bool = started && !completed;`, read from outside without parens (`#q.running`); without `pub`, for the component's own use |
| `fn f(args) -> T { }` | a private function (handlers are just functions) |
| `pub fn f(args) { }` | callable from outside: `lighthouse.light_beacon()` |
| `on event { }` | handles an event arriving at this component's markup from inside (§9) |
| `when value { }` | runs each time `value` (usually reading runtime state) turns true (§9) |
| `for x in list { when ... { } }` | one set of `when` blocks per element of a list known when the map is compiled (`parts.children`, `T.all`): `for s in parts.children { when s is ref step && s.ready { advance(); } }` |
| `bubble event;` | lets an event from inside pass out of this component (§9) |
| `fn build(box: Box) { }` | compile-time block generation (§10), and placing things late (`place`, §8) |
| `fn build(box: Box, ground: Ground) { }` | the same, run once the ground is there, in the room layout gave the component (§8, "Placing from a build") |

Params with defaults are optional. Defaults may be random (`height: int = 3~5`): one pick per placed instance.

**Records** (docs/proposals/quests-in-std.md revisions 2 and 3). `<record>` is a native element for
data the map keeps rather than a thing in the world: it is accepted **anywhere** an element is
(in an area, an entity, another record) and takes no space. A component whose root is a
`<record>` defines a **record type** named after itself, the way an item component defines an
item type, and carries its params, state, functions and `#id`s like any component:

```
component note(n: int, children: [Element] = []) {
    <record>{children}</record>
    state read: bool = false;
    pub fn mark() { read = true; }
}
fn read_all() { for x in note.all { x.mark(); } }
```

`note.all` lists every `note` record in the map, in source order (one written once but placed
several times, in a `{% for %}`, in tree order). It is known once the whole map is expanded, so
it is used in runtime code (a `for` over it is unrolled at compile time); in compile-time code
(markup, defaults) it is an error. A record type's only member is `all`. A record type is
also a **type**: a component says which records it holds (`component quest(...,
children: [step | reward] = [])`), and a child of another kind or record type is an error at
its tag (elsewhere a record still goes anywhere). Runtime code loops over the placed records
through a ref (`<record ref="parts">{children}</record>`, then `for s in parts.children { if s
is ref step { s.begin(); } }`, unrolled when compiled; §4) and calls the
records' `pub fn`s: a record doesn't know its parent (no `.parent`, revision 3); the parent
drives it. The standard library's quests are records (`std/quests.rml`).

**Errors from library code.** `error(message, at: value, notes: [...])` and `warning(...)`,
called in compile-time code (markup `{...}` and `{% %}`, defaults, compile-time functions),
report a diagnostic **where the user wrote `value`**: for a param of the component calling it,
where its value was written, followed back through params passed on by name (a library's
`<lamp height={h}/>` leads to the user's `<tall_lamp h={7}/>`); anything else (a local, a
computed value, a param left at its default) reports at the use of the component. The notes go
under it, then one naming the check ("reported by `lamp` (lamps.rml:12)").

```
component lamp(height: int = 3) {
    <group>
        {% if height > 5 %}{error("a lamp is at most 5 high", at: height)}{% endif %}
        <lantern/>
    </group>
}
```

**Forwarding attributes** (user decision 2026-11-29). A component may end its params with
`..rest` and spread it onto elements of its markup (any number of them):

```
component workshop(weight: int = 1, children: [Prop | Entity] = [], ..rest) {
    <room weight={weight} {..rest}>
        <cauldron at="wall"/>
        {children}
    </room>
}
<workshop door="yard" style={abandoned}/>   // `door` goes to the <room>; `style` applies here
```

- `rest` is opaque: it can only be spread (`{..rest}` among an element's attributes), never
  read, passed or changed. It may be spread any number of times, inside `{% for %}` too; each
  target gets a copy of every forwarded value. Forwarding is opt-in, so a component is
  encapsulated unless it says otherwise.
- Its type is the params **every** target accepts (with the same type), minus the component's
  own (a target may be a native element, a vanilla element or another component, whose own
  `..rest` chains through).
  It never carries `children` (children go to the component's `children`), `style`, the
  fixed and placement attributes (`ref id slot layout side at weight...`) or inherited
  properties: those already apply where the component is placed. Slot children aren't
  forwarded either: only attributes.
- At a use, an attribute that is neither a param, a placement nor an inherited property must
  be a forwarded param; a misspelt one is an error suggesting the target's params. A forwarded
  param is required at the use if any target requires it (has no default).
- An attribute the component writes on one of its targets itself can't also be forwarded:
  giving it at the use is an error (the component decided it). So is one that only some
  targets take.
- `explain` shows a forwarded value on the target: `door = "yard"  // forwarded from <workshop>
  at emberwick.rml:89`.

## 6. Properties

An attribute on an element is one of three things:

- **A param** of that component, local to it (like a function argument).
- **An inherited property**, declared once (`inherit property gloom: real = 0.0;`; the standard
  library declares `wear`, `moss`, `light`, `clutter`, `biome`, `time`, `road` and `road.*`, `palette.*`...). Setting it
  on any element sets it for the whole subtree, *including inside the components used there*
  (dynamic scope), until something closer sets it again. This is the mixin mechanism: the lamp
  doesn't know it's in a ruin, but it reads `wear` and loses its cap.
- **A placement property** (`side`, `at`, `facing`, `weight`): read by the layout around the
  element, so it may be written on any element, including component uses. One that nothing reads
  where the element stands is an error when the map is built (`side` in a room, `weight` on something in
  a square). And the attributes the compiler reads: `layout`, `ref`, `id`, `slot`, `style`, `on:*`.

`length` isn't one of these: it is a param of `<area>`, the length of road it takes. A component
that wraps an area passes it on (`component moor(..rest) { <area {..rest}>...</area> }`), or it is an error there.

Plus, on a use of a component that forwards (`..rest`, §5), a param of the element it forwards
to.

`style=` is accepted on **every** element (native, vanilla, component, `<group>`) and is never
a param (no component may declare one): it is dynamic scoping, not data.

A property may hold an element (`road={<road border="bricks"/>}`), and a style may set it.

`style={ruined}` / `style={[ruined, coastal]}` applies a bundle where it is written; attributes on
the element win, and later styles win over earlier ones. `extends` copies another style first.

**Reading a property is lexical per component** (user decision 2026-11-29): inside a component's
markup (attributes, `{% %}` conditions and loops, style entries applied there, state initial
values, `build` and compile-time functions), a property name means the component's *own* value,
as it is where the component was placed. Elements inside the component, and their styles, don't
change what it reads; they only change what flows down to their children. Param defaults see
the instance's properties, including ones set on the use (`<lamp wear={0.9}/>`).

**Properties can be namespaced**, and any library can add to a namespace: the standard library
declares the block roles `palette.wall`, `palette.roof`, `palette.post`..., and the lamplighter
library adds `inherit property palette.lamp: Block = "lantern";`. A property may have the name of a
namespace (`road` is the road's design, `road.width` its width): the whole dotted name is read first. Attributes use the dotted name
(`<house palette.roof="mud_brick_stairs">`). A palette is therefore not a separate concept: it's a
style that sets `palette.*` roles (`style fen_stilts extends hollowmere { palette.wall: ... }`).
Components ask for roles (`palette.wall`), never block ids, so swapping the style reskins
everything below it. (`.` separates property namespaces; `:` separates import namespaces.)

## 7. Names

- **Declarations** (components, styles, properties, enums) are visible in their own file
  and in files that import it. Two imports declaring the same name is fine until you use the name;
  then the error asks you to import one of them with `as`. Qualified names look like XML
  qualified with a dot, in markup and expressions alike: `import "lib/lamplight.rml" as lamp;` →
  `<lamp.wayshrine/>`, `style={lamp.hollowmere}`.
- **A colon only ever means a Minecraft registry**, and only in tag names: `<item:armor_stand/>`,
  `<block:chest/>`, `<entity:armor_stand/>` disambiguate vanilla ids. There are no colons in
  expressions (so `volume: 6.0` is always a named argument). `on:` in event-binding attributes is
  the one other use, and it isn't a namespace.
- **Dots are resolved by the checker**, like everything else that depends on what a name is:
  `lamp.hollowmere` (an import alias), `palette.wall` (a property namespace), `shrine.lamp` (a
  member), `Ending.bell` (an enum value). The first segment decides. A name that could mean two of
  these (an import alias called `palette`) is an error asking you to rename the alias.
- **`ref` names are lexical**: visible only to the script of the component whose markup they're in.
- **`#id` names are unique in the whole program and follow imports**: `id="pips_house"` is
  visible as `#pips_house` in the file that declares it and in files that import that file
  directly (like declarations; imports aren't re-exported). Using one from a file you don't
  import is an error that names the file to import. Because nothing refers upward, imports never
  need to form cycles: something many files talk about lives in a shared file they all import
  (the main quest is `<main_quest>` in `lib/quests.rml`). A component that sets an `id` inside
  itself can be placed only once. Quests that other components talk about get ids (`#biscuit`);
  steps are reached through them (`#biscuit.find.active`).
- **`#id.name` follows the markup the author wrote** (revision 3): after the component's public
  members (`pub fn`, `pub state`, `pub let`), it is the element with `ref="name"` written inside
  `<quest id="biscuit"> ... </quest>` by its author (at any depth), named in the author's scope.
  What a component builds in its own markup stays hidden. (The ref is also the author's own:
  `find.active` works in the component that wrote it.)
- **An id names something only in a world that places it.** Every `#id` the map (or anything
  placed in it) uses must be placed in the map. A test world may place a component that uses an
  id the test doesn't place: that is a warning (place the declaring component too, as
  `tests/emberwick.rml` does with `<main_quest/>`); a test's own script using one is an error.

## 8. Layout

Two passes, like CSS: children report a footprint (measure, bottom-up), then parents place them
(arrange, top-down). Everything is seeded by tree path.

Every container has a **`layout`** attribute, with a default that suits the element:

| Layout | Places children... | Default for | Also allowed on |
|---|---|---|---|
| `route` | in order along a winding path, each `side="left\|right\|center\|across"` | `<map>`, `<area>` | `<group>` |
| `village` | around the first child (the square), biggest first, in rings when there are many, with a short street from it to the gate and a lane to every door | | `<area>` (std's village is one) |
| `building` | the building generator: its floors on top of each other (cellars below), stairs, wings, the shell | `<building>`, `<wing>` | |
| `floor` | the floor's footprint divided into its rooms by `weight`, with inner walls and doors | `<floor>`, `<roof>` | |
| `room` | at semantic spots: `at="wall\|corner\|center\|edge\|floor\|behind\|door"` | `<room>` | `<group>` (with `size`: a fixed space); a build whose markup is `<group layout="room">` (a paved place: a square, a plaza) |
| `stack` | on top of each other, centred | | `<group>` |
| `contents` | not at all: the children join the parent's layout | `<group>` | |
| `grid`, `scatter` | on a (jittered) grid, or randomly with spacing | | `<group>` |
| `overlay` | each child gets the whole footprint, avoiding what the earlier ones placed | | `<group>`: a build's markup group (`<fenced layout="overlay">` passes it on) |

Elements not in the "Default for" column (props, landforms, `<spawner>`...) pack their children
in rows; that isn't a layout you can name. `layout` is an ordinary enum param (user,
2026-12-07): `<group>` takes a `Layout` (`contents route room stack grid scatter overlay`),
`<area>` an `AreaLayout` (`route village`); a component may take one and pass it on (std's
`<fenced>` gives its markup group `layout={layout}`). `building` and `floor` name what those
elements do themselves; nothing else can choose them, and an element without a `layout` param
taking one is an error. A test reads this table against the compiler's defaults and params.

Different arrangements in one space are nested groups: in `dead_orchard`, a `<fenced>` overlays
a `<group layout="grid">` of trees and a `<group layout="scatter">` of hay bales.

- **The map's route** never crosses itself, and everything off it is filled with the inherited
  `edge` terrain (`forest` or `cliffs`, never mixed in one place). That keeps the map linear without invisible walls.
  Roads between areas are implied: each area paves its half of the road between it and its
  neighbour with its own `palette.path`, switching at the middle. The inherited `road.width` (1, 3,
  5 or 7 blocks, 3 by default) says how wide the road is: an area's own road, and, where it is set
  on them or round them, the side paths, access roads and villages' streets in it, which
  otherwise have widths of their own. A village's lanes to its doors are about half as wide as its street, or `road.lanes`. Where two areas differ, the road between them widens a block
  at a time.
- **Road styles** (docs/LAYOUT.md, "Road styles"). What a road looks like is set with inherited
  properties (`road.border="stone_bricks"`, `road.mix`, `road.winding`) and so is one thing repeated
  along it (`road.thing={<lamppost/>} road.every={14} road.side="alternate"`). Behind them is the
  inherited `road`, which holds the road's design, an element: `<simple_road/>` unless something else is
  set. std's `<road>` takes any number of `<along every={14}><bench/></along>`; a component of its own
  roots in `<road_bed>`, and its `fn build(box: Box, roads: Roads)` draws all the roads of one area in
  the road's own terms (no coordinates): columns beside the paving, distances along the road.
  `road={<boardwalk/>}` is a road that crosses water on a deck, with the water (a marsh, a lake) running on
  under it (docs/LAYOUT.md, "Decks").
- **`<turn>`** changes the route's heading for everything after it, between the areas of a map
  or between the things along an area's road: `<turn dir="left"/>` (a quarter turn),
  `<turn dir="right" angle={30}/>` (or `<turn angle={30}/>`: a signed angle, negative left) (any angle: the road runs diagonally, buildings beside it
  keep to the block grid), or `<turn align="nearest"/>` (`left`, `right`: turn until the road
  lines up with the block grid; already on it, nothing). The road curves round naturally. A
  route that runs into itself (or comes back within 10 blocks of itself) is an error naming
  both elements and the turn to change, with a top-down picture (docs/LAYOUT.md, "Turns").
- **`<spawn/>`** is where the players start, facing its front: at most one per map; without
  one, they start at the beginning of the road facing along it.
- **An `<area>` inside a site is a side path off it**: a corridor or path joins it to its parent,
  on its `side`. That's how dungeons get side rooms and how optional areas exist without breaking
  the linear route. (No separate `<branch>` element.)
- Things that don't fit are an error saying how much is missing, never a silent overlap.
- Non-spatial elements (`<quest>`) take no space and are skipped by layout.
- **Generated props measure themselves**: the compiler runs `build` first, in the component's own
  box, and uses the blocks it placed as the footprint. `box.mark("lamp", x, y, z)` names spots
  that layout and script can use (where `here` points, where clicks land). A generated thing that
  should fill whatever space it is given declares `stretch` and reads `box.size`.
- **Placing from a build** (docs/LAYOUT.md, "Late placement"). A `build` can also place
  *elements*, with state, handlers and entities of their own:
  ```
  component lamp_row(every: int = 4) -> Prop {
      <group layout="room" size={21x3}/>
      fn build(box: Box, ground: Ground) {
          let last: ref Prop? = none;
          for i in 0..=box.size.w / every {
              last = place(<lamppost before={last}/>, vec(i * every - box.size.w / 2, 0, 0));
          }
      }
  }
  ```
  `place(what, at, facing: "north", size: none, blocked: "drop")` asks for `what` (an element
  written there, or a param or property holding one) to be placed **late**: after layout and the
  terrain, on the finished ground as it is. Nothing is moved or levelled for it, and nothing
  laid out sees it.
  - `at` is a spot in the build's own box, in whole blocks: `vec(x, y, z)`. At height 0 it
    stands on the ground there, or on a deck, or at the water's level on supports down to the bed
    (inside a building: on its floor; over a block the build itself put right under it: on that).
    Any other height is that height of the box: a candle on the post the build just made.
  - `facing` is a direction in the box (`north`: the same way as the placer).
  - In a road's build `at` is one of the road's spots and `facing` is seen along the road.
  - `size` is a building's size; for anything else, room kept free round it.
  - `blocked` says what happens when something is already there (or it is beyond the map's
    edge, or bigger than `size`): `drop` leaves it out, `override` places it anyway, `error` stops.
  - It gives the placed element (`ref`), for the same `build`: keep it in a `let`, hand it to a
    later one. One that was left out is `none` there, so a param that takes it is optional
    (`before: ref Prop? = none`).
  - An attribute that reads state follows it, as in markup: `place(<lamp lit={lit}/>, ...)`. But
    every state must place the same things at the same spots (an error names the state that
    doesn't): things are placed once.
  - Not areas, landforms, `<turn>`s or a `<group layout="route">`: the land is finished by then. A
    **building** stands at the middle height of the ground under it, like any other, but the
    ground round it isn't cut away: point its door downhill (a warning says when it is buried).
  - What is placed may place more, up to 12 times in a row. An `#id` may be placed once, and code
    that runs before it is there (markup's `{% if #lamp.lit %}`, another `build`) can't read it;
    runtime code can. `T.all` lists late ones last.

  With `ground: Ground` the `build` itself runs late too (a *positioned* build). Its markup is
  laid out as if it had none, and `box` is the room that takes: `box.size`, (0, 0, 0) its middle,
  at the level things stand at there. `ground.height(x, z)` is the level things stand at in
  another column, seen from (0, 0, 0). It may draw blocks anywhere in that room, at any height, and
  place things round it. A markup rooted in a plain `<group>` has no room of its own, so it can't
  have such a build.
- **Everything is written facing forward, and layout turns it** (user, 2026-11-29). *Forward*
  means the front is the **-z side** (north, before turning): a `build` puts its door at small z,
  a stair that should face the visitor says `facing=north`, a chest with no state already faces
  forward. Layout turns each thing in quarter turns so its front faces the road (things beside it,
  from either side; `side="center"`/`"across"` face whoever arrives along the road), or, inside
  other containers, the way its parent faces. Block states (`facing`, `axis`, `rotation` of signs
  and banners, fence and wall sides, rail shapes...), marks, entity heads and footprints all turn
  with it. `facing="..."` overrides the choice: `road` (the default), `away`, a compass
  direction (`north`, `east`, `south`, `west`) in the parent's frame (for an area's children
  that is the world, however its road turns), or a **spot** to look at
  (`facing="center"`, `facing="road_exit"`, a mark: the thing turns, once placed, to face it).
- **`at` names a spot** (user, 2026-11-29). Spots are of two kinds. A **mark**: `at="hearth"`
  stands the element on the `box.mark("hearth", ...)` of a `build` in its parent (the parent's
  own build, for a component with both markup and `fn build`, or a build among its children),
  after turning, facing the way that build faces. A **built-in spot** the parent's layout offers
  itself: an area has `center`, `edge`, `corner`, `road_entry` and `road_exit` (where its road
  comes in and goes out: things there stand across the road unless they say `side`); the
  `room` layout has `wall`, `floor`, `door`, `behind`...; a `<hill>` or `<mountain>` has
  `slope` (on its flank rather than its top); any container has a `center` to face. The built-in names are reserved: `box.mark` can't use them. An unknown spot is an
  error listing what the parent offers; inside a placeholder, which offers nothing until it is
  defined, it's a warning (docs/LAYOUT.md, "Named spots").
- **Reactive things reserve their largest variant** (user, 2026-11-29): a reactive `{% if %}`
  takes the largest footprint of its cases, and a `build` whose params or properties read
  runtime state takes the union of its footprints in every state, so swapping variants later
  never overlaps a neighbour.
- **No spatial constraints between distant elements** (user, 2026-11-27).
- **Terrain comes from landforms** (docs/TERRAIN.md; design in docs/proposals/terrain.md). A
  landform is a container whose children stand on its top, and its shape blends beyond its
  footprint: `<hill rise={8}><village/></hill>`, `<sea_stack><lighthouse/></sea_stack>`,
  `<marsh><area>...</area></marsh>` (native: `hill`, `mountain`, `sea_stack`, `lake`, `marsh`,
  `shore`, `ridge`, `river`; std/landforms.rml composes them). The road's height follows the landforms beside
  it (at most 1 block of climb per 3 of road). Areas set the ambience: `biome`, `roughness`, and
  `edge` (`forest` or `cliffs`: what walls in the route beyond the playable strip).

## 9. State, events, reactivity

- **State**: component `state` is per instance (each wayshrine has its own `burning`). The map is
  a component like any other, and there is one, so its state is effectively global. For an entity
  inside a `<spawner>`, handlers run per spawned entity. All state is shared by the whole party.
- **Spawners**: each entity inside a `<spawner>` is one mob, its *slot*: made again in that slot
  when it dies (with `respawn`), as the same element, with that element's own compile-time picks.
  Several mobs are written out or made with `{% for %}`; a mixed group is just different
  children. There is no `count` (on spawners or entities: no implicit loops); a runtime number of
  `spawn_near`s is a runtime loop.
- **Events**: elements fire `talk`, `use`, `enter`, `leave`, `spawn`, `hurt`, `death`, `tick`
  (period set by `tick={1s}`), and a `<pickup>` fires `pickup` when taken (it bubbles like an
  `emit`); std's quests emit `started`, `progress` (a step of theirs was completed), `done` and `abandoned`,
  its steps `completed`. `start` is broadcast to
  every component with an `on start` (once per world); **`join`** to every component with an
  `on join(first: bool)`, as a player who joins the map: `first` on their first join, false each
  time they come back. Custom events: `emit name(value);`.
- **Items in hand**: an item component whose root item has `on:use={f}` is used by
  right-clicking it in hand, which runs `f` (a function of the item component) as that player
  (`component quest_journal() { <book name="Quest Journal" on:use={open}/> static fn open() {...} }`).
  `f` runs in the instance the item came from, with its params and state; a
  `static` `f` runs once for the type. Instances of an item without `state`, with the same
  params and the same values of the inherited properties it reads, are the same item and stack
  together; **each instance of an item that declares `state` (not `static`) is an item of its
  own** and stacks only with itself (user, 2026-12-03). An item given by a script is one instance
  per `give` call, however often it runs. `has`, `count` and `take` go by the type. **An item's `state` is per component instance, shared by
  the party, not per stack**: a "charged lantern" (`component lantern() { <lantern ...
  on:use={burn}/> state charge: int = 3; fn burn() { charge -= 1; } }`) has one `charge` for
  every stack that came from the same `<lantern/>` (two players each holding one, or a stack of
  several, all count down the one score), and every stack of another `<lantern/>` has its own. A stack can't carry its own number: per-stack state would
  need item data rewritten on every use, which the game can't do in place. Give a player
  their own counter with player-keyed state when that is needed. `bound={true}` on an item:
  it can't be dropped (Q puts it back), is kept on death (given back on respawn), and put into a
  container (a chest, a barrel, the player's ender chest...) it comes back to the player who
  put it there.
- **An explicit `emit` always leaves its component**: it arrives at the element where the component
  was placed, in the parent component's markup (`<wayshrine on:lit={cleanse}/>`), and bubbles up
  through that markup.
- **Events arriving from inside stop at the component boundary** unless it says `bubble name;`.
  The wayshrine's `lit` reaches the Mirefen; `bubble lit;` passes it on to the map.
- **Built-in events go the same way** (user, 2026-12-08): a lever's `use` goes up through the markup of
  the component it is written in, past each `on:use` there, to that component's `on use` members, and
  out only with `bubble use;`. A member is a handler on the component's root: it hears the root's own
  events (`on talk` in an NPC component rooted in a villager) and those of every element of its markup,
  except a click on a place (an area, a building, a floor, a room), noticed only where bound on it.
  The root's own event is also the event of the component's placement (`<npc on:talk={f}/>`). A handler
  may take the element the event comes from first: `on use(lever: ref Prop) { if lever == red { ... } }`.
  Nothing catches an event; the component boundary stops it.
- **Slotted children belong to their author**: events from elements passed in as children bubble
  through the component that wrote them, not the one hosting the slot.
- **Blocks with a state of their own**: a lever has `powered`; a door, a trapdoor and a fence gate have `open`.
  Written as an attribute it is how the block starts (`<lever powered/>`, `<oak_door open/>`) or a value it
  follows (`<iron_trapdoor open={valve.powered}/>`). Read on a `ref` or `#id` it is how the block stands
  now, whoever moved it, wherever state is read (`{% if valve.powered %}`, `when gate.open { }`, scripts),
  and a script may assign it (`valve.powered = false;`). No copy of it is kept in a `state`:

  ```
  component sluice() {
      <area>
          <lever ref="valve"/>
          <iron_trapdoor open={valve.powered}/>
          {% if valve.powered %}<block:water/>{% endif %}
      </area>
      fn reset() { valve.powered = false; }
  }
  ```
  - **The last one to change it wins**: the player's hand, a script, or the value it follows when that
    value changes. A player can open a wooden door that follows a value; iron ones open to no hand.
  - **`on:use` on a block that answers a hand** (a lever, a button, a bell, a door that opens by hand)
    runs after the block did what it does: the lever has flipped, and `valve.powered` says so; the button is
    pressed for a moment; the bell swings and sounds. It is the block itself that is used, so a bell is
    struck only on a side it swings to, and not from above. The same goes for `on:use` on a component that is
    nothing but such a block. Anything else is used through a box over it, as before.
  - Only the block itself has its state (`powered`, `open`, `locked`; user, 2026-12-10): through a component it is
    an error, even when the component's root is that block. A component exposes it with a state the block follows
    (`component coffer(locked: bool) { <chest locked={is_locked}/> pub state is_locked: bool = locked; }`).
  - There is no redstone: a lever moves what follows it, by name. (Vanilla still powers the blocks right
    beside a lever somebody flips: keep iron doors and lamps a block away, or let them follow it too.)
- **Reactive attributes**: if an attribute expression reads runtime state
  (`gloom={if cleansed { 0.0 } else { 1.0 }}`, `lit={burning}`, `flooded={!drained}`,
  `locked={!#the_road_dark.lantern.completed}`, a step's `done={...}`), or an `{% if %}` condition
  does (`{% if gloom > 0.5 %}<spawner>...{% endif %}`), the compiler builds the subtree
  once per possible value and swaps blocks or entities when the state changes. Limits:
  - only state with a few values (bools, enums, small int ranges) can drive it;
  - terrain *shape* is never reactive; decor, light, water, blocks inside sites, entities and spawners can be;
  - the compiler reports each swap's size (a warning over 10 000 blocks, an error over 100 000).
  Blocks swap through one "diff" structure template per chunk per distinct look, placed when
  the state changes, or when the chunk loads if it wasn't loaded (docs/SCRIPT.md, "Reactive
  blocks"). Blocks of an `{% if %}` inside another change only with the outer one, for now.
  - inside something made once, an item (its lore, pages), an entity (its equipment, drops,
    trades), a container's contents, a pickup's items or a spawner's mobs, a runtime `{% if %}`
    is an error: put it around the whole thing instead (docs/SCRIPT.md, "Where reactive `{% if
    %}` works", lists every place).
- **`when` blocks**: `when value { ... }` in a component runs its block each time `value` turns
  true. The value is usually a reactive param or reads state (`when open { ... }` with
  `<gate open={pulled >= 3}/>`; `when party.has(key) { ... }`), watched like a reactive
  attribute: on each assignment to what it reads, or after an inventory changes for inventories. A value
  that holds on the first load counts as turning true then; `/reload` doesn't run a block again.
  `player` is optional inside (a timer may be what noticed). A block that waits says what happens
  when its value turns true again meanwhile, like a function (`queued when lit { ... }`, §10).
- **`when value changes { ... }`** runs its block each time `value` changes at all (a number,
  true/false or an enum), watched the same way. It doesn't run on load unless the value already
  differs from its initial value then. `on event(...)` stays for events from elements: `when` is
  for watching values. A build component keeps its blocks following a runtime number this way:
  `when height changes { box.set(...); }` (docs/SCRIPT.md, "What a build may read").
- **Reactive sources**: a value that follows the state (a reactive `{% if %}` or attribute, a
  `when` value) is computed again when what it reads changes, so it may read only what
  announces its changes: state, inventories (`party.has`, `party.count`), an entity's `alive`
  and `health`, who is in a place (`party.inside(room).size()`), and **pure** functions of
  those (no assignment to state, wait, command or draw at random; called as they are).
  `chance(level)` and `a~b` with runtime bounds draw once when the map is compiled (each element
  keeps its draw) and compare at runtime, so they never flicker and rise monotonely with the
  level. Anything else (`party.any(near: ...)`, `player.holds(x)`, an entity's `room`) is an
  error: "this value depends on `<x>`, whose changes the runtime can't observe"
  (docs/SCRIPT.md, "Reactive sources").

## 10. The script language

Imperative and event-driven, C-family syntax, explicit semicolons. One language, two ways to run:

- **Compile time:** `build(box: Box)`, attribute expressions, param defaults and `{% %}` blocks.
- **Runtime:** handlers and the functions they call compile to mcfunction. `int`, `real` and `bool`
  state becomes scoreboards, entities become tags and selectors, and text becomes JSON text components.
  `wait 2s;`, `wait until cond;` and loops with waits compile to scheduled state machines. A
  build component's handlers may write its blocks with the same `box` (`box.set`, `box.fill`,
  `box.clear`; docs/SCRIPT.md, "`box` at runtime"); to keep them following a number its build
  reads, from a `when <value> changes` block.
- A function using neither compile-time-only features (the other `box` helpers, lists) nor runtime-only ones
  (`player`, `wait`, entities) works in both, with the same results (`real` is fixed-point in both).

Statements: `let x = e;`, assignment (`=`, `+=`, `-=`), `if / else if / else`, `for x in a..b`
(`..=` inclusive) or over a list (`for b: Block in ["stone", "tuff"]`, the type as after `let`), `while`, `return`, `wait`, `emit`, `fork f();` (start without waiting),
`parallel { a; b; }` (run together, continue when all finish), calls with positional then named
arguments. `if` is also an expression: `if c { a } else { b }`.

**Code that waits says what overlapping calls do.** A function, handler or `when` block that can
wait (`wait`, `wait until`, a dialogue line, `choose`, or a call of a function that waits) may be
started again while it runs: two players talk to the same NPC. So it has one of four words before
it, its *policy*, per component instance:

| | A call while another one runs |
|---|---|
| `exclusive fn` | is ignored; a caller waiting for it goes on. Most conversations: two players can't run one twice |
| `queued fn` | waits for the running one to end, then runs; calls keep their order. Announcements |
| `restarting fn` | cancels the running one, with whatever it waits for, and starts over. An offer made again, a timer |
| `concurrent fn` | runs at once, beside it, with its own locals and its own `player`. Something per player, events that must all count, and helpers |

```
exclusive fn talk() { mira: "Keep that flame close."; }
exclusive on ending(choice: Ending) { wait 3s; ... }
```

- A missing policy is an error that names the statement that waits. Code that comes back to itself
  while it runs without waiting (recursion, a `when` it wakes, an `emit` whose handler calls it)
  needs none: it follows its word if it has one, else it is `concurrent` (so a one-shot
  `when c && !done { done = true; ... }` needs no word). Code that does neither can't overlap; a word
  written there is a warning. What was started with `fork` or `emit`
  isn't waited for: `fork kindle();` as the last line leaves a function without a wait.
- **`on start`** runs once per world, so it needs none either.
- **Helpers** have one of their own, also when a single `exclusive` function is all that calls them:
  whether a word is needed never depends on who else calls it. `concurrent` says "my caller decides".
- **A function that waits for a call of itself** is `concurrent` (or `restarting`, when nothing
  comes after the call); `exclusive` would ignore the inner call, `queued` would wait for ever: an error.
- **`parallel { f(1); f(2); }`** makes two calls of `f` at once, so `f` is `concurrent`. A
  `parallel` itself belongs to its function and needs no word. Each statement in one is a branch with a
  copy of the function's locals: it can read them but not change them.
- **A conversation with a question is one `exclusive fn`** (decided 2026-12-04): while it waits
  for the answer, whoever calls it is shown the open question too (the same player again after a
  second at the earliest), and anyone who was shown it may answer: the first answer counts, it is
  said aloud like a spoken line of theirs, and from then on `player` is who answered. A walked-off
  player doesn't keep the NPC from the others. (`concurrent` and `restarting` don't lock: a second
  caller gets a question of their own, or takes the open one's place.)
- **A function that comes back to itself while it runs** (recursion, or through a `when` or an
  `emit`) follows its word too: `concurrent`, each call has its own variables; `exclusive`, the
  inner call is ignored; `queued`, it runs once the running one ends; `restarting`, the running one
  stops there and then and the new one runs in its place; with no word, `concurrent`. One with a
  result can only be `concurrent` (an error that shows the chain).

Shared `state` is shared, as in any concurrent program. (Runtime details: docs/SCRIPT.md, "Frames".)

Operators: `+ - * / %`, `== != < <= > >=`, `! && ||`, `~`, `|`, and for optionals `x?.m()`, `f(x?)`, `x ?? d` (§3; precedence in docs/GRAMMAR.md).

**Dialogue is ordinary code:**
- `speaker: "line";` shows a line from that speaker, then waits until it's read. The speaker is a
  ref (`mira`), a global id (`#bram`), or a quoted name with no body (`"Oswin's Echo"`).
- `choose { "Option" => stmt, "Other" if cond => { ... }, }` offers options to the player who
  started the conversation and waits for the choice.
- In multiplayer, lines go to everyone near the speaker. **Lines in chat; choices as clickable
  chat lines for the chooser only** (see §11). A compiler flag (`--choices dialog`) shows them
  as a dialog screen instead.

Context values: `here` (this component's position or main mark), `player` (the player who
caused the current event: who clicked, entered or picked up; for `hurt`/`death` the attacker
if it is a player, else nobody; nobody for `tick`, `spawn`, `start`), `party` (everyone),
`party.random()` (one online player, chosen when used; a `let` of it chooses once).
Where it may be nobody, `player` is a `Player?` (§3): in those handlers, and after a wait (the
player may have left), so an action is written `player?.give(x)` or after `if player != none`.
Inside a `pub fn` and a custom event's handler the caller is unknown, so `player` is optional
there too; a function that needs a player takes one as a param (`pub fn give_lantern(p:
Player)`, called `give_lantern(player)` or `give_lantern(player?)`), so the requirement is checked
at each call. A `Player` param is the player the call runs as: the argument must be `player`.
Escape hatch: `command("raw mcfunction");`, runtime only.

## 11. Multiplayer

The party shares one world state; inventories, positions and health are per player. Code says whom it means:

- `player.has(x)`, `player.holds(x)`, `player.take(x, n)`: the player who caused the event.
- `party.has(x)`: any player has it. `party.count(x)`: the combined total. `party.take(x, n)`:
  taken from across inventories. `party.say`, `party.title`, `party.checkpoint`...
- `holds` means either hand; `has` and `count` mean anywhere in the inventory. A `take` is all
  or nothing and says whether it took (`if party.take(glowcap, 5) { ... }`): if the party has
  fewer than `n`, nothing is taken. (Runtime details: docs/SCRIPT.md, "Items".)
- Rewards and drops say who gets their items, always (no default), on the container:
  `<reward share="each">`, `<drop share="one">` (`<pickup share=...>` too, `each` by default).
  `share="each"`: everyone gets a copy; `share="one"`: only the player who finished the quest
  (for a drop, a single item; for a pickup, the one who picked it up). A `share="one"` reward
  on a quest that completed with no player (a step watching inventories) goes to one random
  party member (revision 3).
- `player.tell(text)`: a chat line for that player only (`party.say` is for everyone).
- `player.give(x)`, `party.give(x, n)`: `x` is an item type (`lamp_oil`) or an item element built
  when the map is compiled (`<journal_page n={3}/>`).
- `party.size()`: how many players are online (`party.near(x, r).size()`: how many are near
  `x`). Fights scale with it when they start: `boss.set_max_health(50 + 70 * party.size())`
  sets a mob's maximum health and heals it to full (and its boss bar), so one to four players
  each get a fair fight.

**Dialog screens in multiplayer** (`--choices dialog`): a dialog screen is per player, so it doesn't block anyone else.
With `pause: false` the game keeps running, which matters because singleplayer would otherwise
pause. The catch is that a player in a screen can't move or fight, and nearby mobs can still hit
them. Hence screens only for the chooser, and only for the moment of choosing; every line of the
conversation goes to chat, where it doesn't trap anyone. (From the research; to be tested in-game.)

## 12. Cinematics (aspirational)

Simple cutscenes are ordinary script: `cutscene { ... }` locks the players, runs its body, and
restores them afterwards. Inside it: `camera.fly(from: #a, to: #b, over: 6s)`,
`camera.look_at(x)`, `npc.walk_to(#place)`, `npc.look_at(x)`, `npc.swing()`, dialogue lines, `parallel { }`.
Places are always elements (`#village_square`), never coordinates.

Research (`docs/research/rpg-runtime.md` §1): a spectator camera following a smoothly moved display
entity, NPCs moved by teleport (they glide; leg animation is untested), `/swing`, turning to face
things, and fades all look doable. Steering real mob AI and letterboxing don't. The API will shrink
to what in-game tests confirm.

## 13. Compiler and tooling (planned)

Pipeline: parse files → resolve imports and names → expand components (params, inherited
properties, seeded picks, `{% %}`) → run `build`s and measure → layout → realize blocks (including
reactive variants) → compile runtime script → write the world folder and datapack.

LLM-facing commands:
- `check`: parse and check, reporting all errors at once.
- `render`: a top-down map PNG plus a 3D view per site, so a model can see what it made.
- `explain <path>`: the expanded tree under an element, and for each property where its value came
  from (param, style, which ancestor, which random pick). Like devtools' "computed styles".

### Tests

Tests are part of the language, so an LLM can check its own map before anyone plays it.
- **By convention they live in a `tests/` folder** next to the map (`examples/lamplighter/tests/`),
  and `rmlc test <map dir>` runs them all. Test files import what they test.
- A test is a top-level declaration shaped like a component: **markup first, which builds a small
  test world**, then a script body that plays it. The world can be one component
  (`<wayshrine ref="shrine"/>`), a hand-built scene (an `<area>` with shades and a shrine), one
  area of the real map (`<emberwick/>`), or the whole map (`<last_lamplighter/>`, a walkthrough).
  A root that isn't a `<map>` is placed on a small flat default area.
- Tests may reach refs and state inside the components they place (`shrine.lamp`,
  `shrine.burning`), which ordinary code can't. That's what makes small-world tests useful.
- Tests run in the compiler's **simulator**: the same interpreter that runs compile-time script,
  plus a model of players, inventories, entities, quests and time. Movement isn't simulated:
  `p.talk(#mira)` fires the event as if the player had walked over. That keeps tests fast and
  free of Minecraft. Several `sim.join()`s test multiplayer (shared quests, separate inventories).
  API sketch: `sim.join()`, `sim.run(2s)`, `sim.skip_cutscene()`, `sim.emitted(x, event)`,
  `sim.exists(x)`, `sim.entities(name: ...)`, `p.give/use/talk/answer/take_all/has/count`,
  `p.saw_actionbar(text)`, `assert(c)`.
- Static checks double as tests: `rmlc check` should fail on a quest step nothing can complete,
  or a `#id` nobody declares.
- In-game tests on the real server come later, for things the simulator can't know (does the
  camera move smoothly, does a swap finish in time). If they need registry content such as
  test instances, they go in a separate optional datapack, so the real map never shows the
  "Experimental Settings" warning.

A 26.3 server for in-game tests is in `server/` (git-ignored; copied from MCFantasyLife 2026-11-28, EULA accepted by the user).

## 14. Decision log

2026-11-27 (user): deterministic compiler, no LLM at runtime; a linear adventure in adventure mode
(designed around linearity, not forced); no spatial constraints between distant elements;
components all the way down, built-ins mostly generated by scripts; event-driven imperative
scripts compiling to mcfunction or running statically; multiplayer with shared quest state.

2026-11-28, first review (user):
- Markup only for world content; definitions and behaviour are script.
- Typed consistently. Explicit semicolons. C-style comments everywhere. No unquoted attribute values.
- Equipment and trades as slotted item elements (`<gray_stained_glass slot="head"/>`).
- No `floors=` count; no NPC/mob split; component kinds inferred from the outermost element.
- Explicit speakers, so dialogues can have several NPCs. No `max_players`. `import` is script.
- No journey/stage/road. Jinja-style templating. No `purpose=`: room kinds are components.
- Names: lexical `ref`, global `#id`. Multiplayer items: explicit `player.` vs `party.`.

2026-11-28, second review (user):
- Items are components, not `item {}` blocks.
- Text children are allowed: quoted strings, typed by the `children` param (`journal_page`, `<notice>`).
- One expression syntax in markup and script: `3~5` and `a | b`, no `rand()`/`pick()`.
- `emit` always leaves the component; events from inside need `bubble name;` to pass through.
- `on:event={fn}` bindings are back (handlers are plain functions).
- `layout` is an attribute on any container; `<area>` stays generic. `<group>` replaces `<template>`, since it can also lay things out.
- Quests are markup (world content). Reward sharing is per container (`share=`, 2026-11-30).
- Generated props must give layout information: they are measured from their blocks and can `mark` spots.
- Imports are per file and static; `import ... as lamp` qualifies names with a dot (`lamp.x`).
- `real` is two-decimal fixed-point, with the same semantics at compile time and runtime.
- `choose` goes to the player who started the conversation. Keep `.rml`.
- Don't make parsing and checks rigid yet: semantics will follow what is natural to implement.
  Clarified: the compiler does type-check (types drive resolution); leniency is for unfinished features.

2026-11-29 (user):
- Colons only for registry namespaces in tag names (`<item:armor_stand/>`); import aliases and
  everything in expressions use dots (`lamp.hollowmere`, `<lamp.wayshrine/>`).
- The compiler writes a recommended `server.properties` (e.g. `gamemode=adventure`) for multiplayer hosts.
- Villager trades and job sites wait until NPCs are implemented properly.
- Keywords are fixed, not contextual, with separate sets for script and markup.
- Durations also take `m` and `h`, and combinations like `1m30s`.

2026-11-29, evening (user; applied to the checker and the example):
- **`#id`s follow imports**: an id is visible in the file that declares it and in files that import
  that file. No upward references, so no import cycles. Things many files talk about live in a
  shared file: e.g. the main quest becomes a component in `lib/quests.rml` holding
  `<quest id="the_road_dark">` and the state its steps watch (`lamps_lit`). The map places it once
  and forwards events to it. Areas import `lib/quests.rml`. (Applied: the map places
  `<main_quest ref="quest"/>` and calls `quest.lamp_lit()`, since the id names the `<quest>`
  element and the functions belong to the component; test worlds place `<main_quest/>` too.)
- Vanilla items are bare names wherever an item type is expected (`p.count(emerald)`), like custom
  item components (`p.has(oswins_lantern)`).
- A component root that's both a block and an item: the registry prefix (`<item:lantern>`) stays
  allowed, and a declared `-> Item` return type may also decide it. No guessing from attributes
  (too unpredictable).
- Content rules stay strict: a `<floor>` holds only rooms, and an item on the ground needs a `<pickup>`.
- `int` widens to `real` implicitly (exact).
- Open: structured terrain like `relief="sea_stack"` or `biome="stony_shore"` may deserve its own
  element(s) rather than an `<area>` attribute (and that would settle `water={0.45}` vs `water="sea"`).

2026-11-29, later (user):
- Bare names are for **kinds that components can extend**: items (item components, recognised by
  their tag) and probably entity types (entity components like `murk_shade`). Kinds with a fixed
  vanilla registry (blocks, sounds, particles, biomes, effects) stay string literals. A component
  name doubling as a type is like a class name in OOP, which is both a constructor and a type.
  Entity types: accepted too (see below).
- Event names as values are bare names, consistently: `sim.emitted(shrine, lit)`. (Not yet applied.)
- Terrain: needs a "big think" about what RPGs need versus what generators are realistic; see
  `docs/proposals/terrain.md`. `<sea_stack><lighthouse/></sea_stack>` reads right; a general
  `<terrain>` element seems inflexible.
- Tests: tier 1 now: the simulator gets coarse positions from layout (players are points,
  `walk_to` teleports, `near`/`within` and `enter` are geometric; no physics, no pathfinding).
  Tier 2 (real-server tests that drive the compiled datapack from the console) is parked for later.
- Bare-name principle accepted, so entity types too: entity components like `murk_shade` and
  vanilla entity types are bare names where an entity type is expected.

2026-11-28, follow-ups (user):
- `layout="contents"` flattens an element's children into the parent's layout; `<group>`'s default.
- No separate palettes: properties have namespaces (`palette.wall`) that any library can add to,
  and a palette is a style setting `palette.*`.
- No `<branch>`: an `<area>` inside a site is a side path. No `when`: reactive `{% if %}`.
- Unit and walkthrough tests in the language, run in a simulator. Tests go in a `tests/` folder
  by convention, and each builds its own small test world in markup rather than being bound to
  one component.
- Ready to build. Dependencies `flate2` and `clap` approved.

Still open:
1. **Failure and death**: draft: respawn at the last checkpoint; an encounter resets when everyone
   in it is dead or gone; bosses heal on reset.
2. **The primitive set**: the example uses many standard components (`<grove>`, `<hall>`,
   `<stilt_hut>`...). Deliberately unspecified; many will end up in the adventure's own library.
3. **Fog**: colour, sky, particles and music can follow the gloom by switching vanilla biomes at
   runtime (`/fillbiome`, e.g. `pale_garden`). Fog distance can't, without registry content.
4. **Scale**: about 600 to 800 blocks of route for 60 to 90 minutes of play.
5. **The in-game test list** at the end of `docs/research/rpg-runtime.md` (camera smoothness first).

2026-11-29, expansion questions (user; details in `docs/EXPANSION.md`; all applied):
- Inside a component's markup, a property name means the component's own value where it was
  placed (lexical per component), not the value at the inner element.
- Random picks are keyed by `ref`/`id` when present, and `{% for %}` iterations are their own path level.
  (Paths still work this way; random expressions now draw from shuffle bags instead, below.)
- `<pick>` becomes a template block: `{% pick %} ... {% or weight 3 %} ... {% endpick %}`, each
  branch any number of children; it leaves no node in the expanded tree. (Replaced an earlier
  `pick:weight={n}` attribute idea the same day.)
- Strings are verbatim: no whitespace collapsing, no raw line breaks (use adjacent strings, which
  join with no separator, or `\n`).
- Pure user functions called from markup run at compile time.
- Runtime arithmetic matches compile time exactly (including `real * real`).
- `slot=` inside `{% if %}`/`{% for %}` is rejected; wrap them in `<group slot="...">`.
- Reactive cost is the number of distinct *result* values; non-state inputs must be watched cheaply.

2026-11-29, layout questions (user; details in `docs/LAYOUT.md`; the first three are applied,
see §8):
- `at="hearth"` names a `box.mark` of the parent (named spots). The user is unsure whether the
  `at` system pays off; keep it only if it works out cleanly.
- Layout rotates `build` boxes and components automatically to face the road (they're written
  facing "forward").
- Reactive subtrees: layout reserves room for the largest variant.
- `<pick>` becomes Jinja-style: `{% pick %} ... {% or weight 3 %} ... {% endpick %}`; each branch
  holds any number of children; `pick:weight` is dropped.

2026-11-29, forwarding attributes (user; applied 2026-11-29, see §5 and CHECKER.md "Forwarding"):
- A component may end its params with `..rest` and spread it onto **one** element of its markup:
  `<room weight={weight} {..rest}>`. It is opaque: it can only be spread, never inspected or
  changed. Forwarding is opt-in, so encapsulation is the default.
- `rest`'s type is the target element's own params, minus the ones the component declares. It
  never carries `style` or the other attributes the compiler handles itself (`ref id slot layout
  side at...`), nor inherited properties: those already apply where the component is placed.
- `style=` is accepted on **every** element, and is never a param (it's dynamic scoping, not data).

2026-11-29, forwarding follow-up (user; applied 2026-11-29, see §5 and CHECKER.md "Forwarding"):
- `{..rest}` may be spread any number of times, including inside `{% for %}`. Its type is the
  params that **every** spread target accepts (minus the component's own); each target gets a copy
  of each value. A forwarded param with no default is required at the use if any target requires it.

2026-11-29, named spots (user; applied 2026-11-29, see §8 and `docs/LAYOUT.md` "Named spots"):
- `at=` and `facing=` can name spots of two kinds: `box.mark`s, and spots a layout or native
  element offers itself (`at="road_exit"` on a village, a door to face). `facing` accepts a spot
  (face toward it) as well as a direction.
- The anchor names (`center`, `edge`, `corner`...) are reserved: naming a mark after one is an error.
  So are the `facing` directions (`road`, `away`, `north`, `east`, `south`, `west`), which
  `facing` reads before spots (applied with the shuffle bags).

2026-11-29, shuffle bags (user; **applied**: `src/expand/bags.rs`, docs/EXPANSION.md "Randomness"):
- Compile-time random draws avoid clumping, in the manner of a shuffle bag: each random
  *expression* (its place in the source) has one bag for the **whole map**, shared by every
  evaluation of it (loop iterations, every instance of a component, every area). `x | y | z` draws
  without replacement until the bag is empty, then refills (reshuffled). Small integer ranges
  (`2~4`) bag their values. Large or `real` ranges use stratified draws (equal bands, one value
  per band, in shuffled order). `chance(p)` spreads its hits evenly too, e.g. by error diffusion
  with a random phase.
- Draws happen in expansion's traversal order, which is deterministic. Trade-off accepted: an edit
  can reshuffle later draws of the *same* expression anywhere in the map (mostly decoration; key
  plot elements are usually unique). Hand-written copies of an expression are separate bags; use
  a loop or a component to share one.
- Runtime randomness (`/random` in scripts) stays independent.

2026-11-29, runtime semantics (user; see `docs/SCRIPT.md`):
- **Concurrency (applied, with the policies, `parallel` and recursion of functions that wait;
  see §10 and docs/SCRIPT.md "Frames"):** calls run truly concurrently, like coroutines. No
  ignoring, queueing or restarting, which could lock players out if a critical function must run twice in
  quick succession. Implementation plan: a function that can `wait` keeps each call's locals,
  its starting player and its wake time on a marker entity of its own (in an always-loaded chunk);
  one tick dispatcher resumes due markers `as` them, and the marker is removed when the call ends.
  Functions that never wait are unchanged. Shared `state` is shared, as in any concurrent program.
  **Policies (user follow-up):** concurrent is the default; a one-word prefix picks another, per
  component instance: `exclusive fn` (a call while one runs is ignored), `queued fn` (calls run one
  after another, in order), `restarting fn` (a new call cancels the running one and starts over).
  They also go on handlers (`exclusive on lit { }`). The checker warns when the function never
  waits (the prefix would change nothing). Precedent: redux-saga's takeEvery/takeLeading/
  takeLatest and queued channels. A per-player variant can come later if a real case needs it.
  (No longer a default: see 2026-12-04.)
- `emit` doesn't wait for its handlers, and `on:x` bindings don't stop bubbling (as implemented).
  A way to stop further event processing (`stop()`) may come later, mostly useful for events
  with default behaviour, which we rarely have.
- Item checks are the next gap to close (in progress). The dialogue defaults stand: 32-block
  radius, 1 s plus 1 tick per character capped at 10 s, steps complete in any order, quest log
  as chat messages for now.

2026-11-29, facing spots (user; **applied**: docs/LAYOUT.md, "Named spots"):
- Things that face a spot may turn a quarter, whatever their shape. Layout does it in two passes:
  lay out with unrotated footprints and decide each spot-facing element's turn from that; then lay
  out again with the rotated footprints, keeping the decided turns. Only containers with
  spot-facing children take the second pass. This replaces "non-square things only turn half round".

2026-11-29, items and binary randomness (user; **applied**: docs/SCRIPT.md, "Items"):
- A `share="one"` reward on a quest that can complete without a player (by itself, e.g. a polled
  `done` step) is a compile error: there is no "one who did it". Use `share="each"`, or complete the
  quest from a handler (talking to the NPC). (Applied: the build reports it at the reward when a
  step of the quest reads inventories; see docs/SCRIPT.md for the rule.)
- `give` accepts an item type or an item element, with an optional count: `give(lamp_oil, 2)`,
  `give(<journal_page n={3}/>)`. Item elements are built at compile time; params that depend on
  runtime state are an error for now. `take` accepts **only an item type** (it matches by identity,
  so a markup form would wrongly suggest params matter), with an optional count:
  `take(glowcap)` (1), `take(glowcap, 5)`. The same goes for `has`/`count`/`holds`. (Applied:
  `party.give`/`player.give`; `give(<x count={2}/>, 3)` gives three of the element, 6 items; an
  element argument to `has`/`count`/`holds`/`take` is a checker error saying they match by
  identity.)
- **Binary randomness is truly random, not bagged** (applied; `docs/EXPANSION.md`,
  "Randomness"): `chance(p)`, `a | b`, a two-branch `{% pick %}` and two-value ranges are
  independent seeded draws (a bag of two strictly alternates). Bags apply to three or more
  outcomes.

2026-11-29, standard library (user):
- The standard library is written in RML as far as possible; native only where it must be
  (layouts, terrain features, a few low-level `build` helpers like wall runs and roof shapes).
  It ships with the compiler and is imported explicitly, per file: `import "std/buildings.rml";`
  (`std/` is a reserved prefix resolved to the compiler's bundled folder).
- Priority after the current batch: terrain and structures (the core hard part).

2026-11-29, first full play-test of terrain + structures (user; **not yet applied** unless noted):
- Terrain (**applied**, terrain v2, docs/TERRAIN.md; heights stay absolute for now): edge barriers must look like part of the mountains, not walls; keep players in with
  invisible barrier blocks where needed rather than sheer faces. `edge` also takes `"sea"`, and can
  differ per area (a marsh wants `forest`, not cliffs). Sites must not demand absolute flatness,
  and the map should leave more room so slopes up to mountains stay gentle (Emberwick cut away
  a huge part of its hill). The route should wind naturally, not run straight. Slabs on sloped
  roads only where the step is (not half the road). The road never digs into terrain.
  Heights may be absolute or relative. The sea stack is reached by a bridge from a headland (not
  a road climbing onto it), and should look less geometric (rule of cool: a lighthouse on a stack
  is fine). The outer rim and partial locality are fine.
- Quests: steps are **sequential by default**; `advance()` completes the active step. The quest
  log must be visible (players should see their quests and current steps). **Applied**
  (docs/SCRIPT.md, "Quests"): only the first unfinished step is active and only its `done` is
  watched; `complete()` finishes the quest; the log is a sidebar of running quests and their
  active steps, chat lines on start/step/completion, and `/trigger quests` listing every quest.
- Runtime: dialogue a little faster; natural mob spawning off; custom items keep their base item's
  use **unless they opt out** (user correction: `<honey_bottle name="Lamp Oil" consumable={false}>`;
  "Lamp Oil" was drinkable); written books readable; `<pickup>` implemented; NPCs that
  shouldn't wander don't (Biscuit), and entity methods (`teleport_to`...) work; the finale works
  (needs `choose`, entity events, entity methods). **Applied** (docs/SCRIPT.md): dialogue
  (0.5 s + 25 characters a second, at most 8 s); `spawn_mobs` off; items keep their base
  item's behaviour unless switched off (user correction: opt-out, not opt-in): new item
  attributes `consumable={false}` (can't be eaten or drunk: `<honey_bottle name="Lamp Oil"
  consumable={false}>`) and `equippable={false}` (can't be worn); no `placeable`, since block
  items can't be placed in adventure mode anyway; written books get their title, author and
  pages (long pages split); `<pickup>` (an item display with a click box; taking it gives by
  `share` and fires `pickup`, a new built-in element event); `choose` (a dialog for the
  chooser, `--choices chat` for clickable chat; nothing is chosen if the chooser leaves). Not
  yet: NPCs that shouldn't wander, entity events and methods (another task).
- Structures (**applied**, structures v2, docs/STRUCTURES.md and docs/proposals/structures.md
  revision 2: looks as `<building walls= windows=>`, `<roof>` as the top story with an attic,
  `<floor below>` cellars, `<wing>`s, `<stilts>`, attachments at the shell's marks, named slots in
  the templates, group placement defaults, `stairs()`/`slab()`/`wall_of()`/`dyed()`, `Color` and
  `PlazaShape` enums, the landform natives under their plain names; stairs straight in and out
  with landings at the turns, walked by a test; every placeholder of the lamplighter defined;
  sign text wrapped to the sign's width; the counter solid towards the customers, its keeper
  behind it, the candles apart): finish the remaining placeholders (`thicket`...); fix stairs (no turning steps that
  need a jump, never an entry facing a wall); notice text wraps instead of overflowing; the
  chandler's counter must read the right way round (candles merged into it). `plaza` shape and
  colours as enums. A function gives stair/slab variants of palette blocks (`stairs(palette.wall)`)
  instead of a `form:` parameter. Lamplighter-specific parts (`valve_wheel`, `pipe_run`,
  `ruined_chapel`) move out of std into the example. `walls=` stays an attribute (a wrapper risks
  rigid rectangles). No "streets first". `<counter>` handles `at="behind"` for its children itself
  if layout allows. Open design: compositional exteriors (`<building>` has too many exterior
  specifics built in; `foundation=stilts` should be composable; the chapel doesn't read as one),
  `<house>` children as extra contents of its rooms (default slot = living room, named slots for
  the others), and whether `std/landforms.rml` earns its keep. See `docs/proposals/structures.md`.
- Process: the user doesn't run `rmlc render`; renders meant for the user go in `out/`.

2026-11-29, terrain v2 review (user; **applied**, terrain v3, docs/TERRAIN.md):
- Mountains: v1's were better (except its barrier walls). v2's edges are too sharp; the land must
  transition naturally from plains and hills into mountains. Go back to v1's mountain character,
  keep v2's barrier logic (invisible barriers only where reachable).
- Forest edges: the blocking treeline reads as a hedge. Use real trees whose leaves come down to
  one block above the ground, close enough that there's no gap to pass in adventure mode (the user
  has built such treelines by hand); barrier blocks only as a fallback.
- The marsh still has cliff walls around its water: it wants trees and soft banks.
- Emberwick's levelling hasn't noticeably improved; find out why. Its hill can't read as a hill
  while it's surrounded by mountains: accepted, not a goal.
- The sea stack got *more* geometric. Its bridge looks awkward: fences don't connect, the pillars
  are too tall (support it differently, e.g. arches).
- Rivers: still pools are fine, but water must really run under bridges (no fake bridge); no stone
  cliff banks; keep banks low enough to walk back out; where it comes downhill it must flow (falling
  water), not be blocked off (MCFantasyLife solved this: stable falling water). Blend with the far
  terrain where possible.

2026-11-29, second runtime play-test (user; **applied**, docs/SCRIPT.md):
- `choose` offers its options as **clickable chat lines** by default (the user doesn't like the
  dialog); `rmlc build --choices dialog` keeps the dialog screen.
- **No quest sidebar** (it was too wide, and vanilla can't change its font or place). The quest
  UI is the chat lines on start/step/completion and a **quest journal item** every player keeps
  (a book in the last hotbar slot, given on joining and again within a second whenever a player
  has none: after death, a drop, left in a chest). Right-clicking it shows that player every
  quest started so far with its steps done and the active one. `/trigger quests` still works.
  The journal is item components only (an instant `consumable`, a `consume_item` advancement),
  no registry content.
- **`player` is the player who caused the event**: for `hurt`/`death` the attacker when it is a
  player, otherwise nobody. Built-in events send values like custom events, and a handler takes
  the element, then as many of them as it needs, from the first: `hurt(by: Entity?, amount:
  real)`, `death(by: Entity?)`; `talk`/`use`/`enter`/`leave`/`pickup` send only the element.
  The checker validates the params against what the event sends. (Decided here: a handler may
  take a prefix of a *custom* event's values too, so both kinds work the same way.)
- **No implicit effects from handlers**: `ai` and `invulnerable` (a new entity attribute) are
  only what is written. An entity with a `talk`/`use` handler that doesn't write both gets a
  warning (players could kill a quest NPC, or it could wander off). `sitting` only sits;
  `dormant` is still without AI and unhurtable until `wake()`.
- **`share` has no default**: every `<reward>` and `<drop>` item must say `share="each"` or
  `share="one"` (a checker error otherwise).

2026-11-29, optional values (user; **applied**, §3, docs/CHECKER.md "Optional values",
docs/SCRIPT.md "Optional values", docs/GRAMMAR.md):
- An action on a value that may be absent is explicit: `by?.effect("slowness")` runs only if `by`
  exists; a plain `by.effect(...)` on an optional is an error suggesting `?.`.
- A read gives an optional without ceremony: `by.health` is `real?`.
- A `?` after an argument makes the whole call conditional: `heal(by?, 4)` runs only if `by` is
  present (a value-returning call then gives an optional). `x ?? default` gives a fallback.
- Flow narrowing: after `if x != none` (and similar checks) `x` counts as present in that branch,
  until it is assigned. In a loop whose body assigns it, that check must be in the loop (or its
  `while` condition): the next pass starts with what the last one left (2026-12-03).
- The error for passing an optional where it isn't accepted lists the three ways: `x?`, `x ?? d`,
  or check it first.
- Quests move to std after optional values (docs/proposals/quests-in-std.md revision 2: records,
  `when` blocks, compile-time `error(msg, at: value)`), with every quest test unchanged.

2026-11-29, third play-test (user; **applied**, docs/SCRIPT.md):
- `x.teleport_to(building)` lands on a free floor cell inside it (its ground floor, nearest
  the middle, not under furniture or on stairs; else just inside its front door), not on the
  road outside. Biscuit goes home to Pip's house.
- The bosses were too hard alone: **`party.size()`** and **`x.set_max_health(n)`** (new
  built-ins) let a fight scale with the party when it starts. The Foreman is slower and
  weaker; the Murk Warden is a skeleton (no wither effect), with less health and fewer, slower
  summons for one player.
- A component whose root isn't defined yet (`<beacon_lamp>`) still has its `pub fn`s:
  `beacon.light()` is called through its ref (it was dropped silently, so "Light the beacon."
  did nothing but the ending).
- The game hides the name of an invisible mob, so the fen-glass couldn't show a shade's true
  name: the shades aren't invisible any more, and `show_name` on an invisible mob warns.

2026-11-29, spawners (user; **applied**, §9 "Spawners", docs/SCRIPT.md "Spawners"):
- A `<spawner>`'s children are its slots: one mob per child, re-summoned in its slot, keeping the
  child's compile-time random picks. `count` goes away; several mobs are a `{% for %}` inside it.
  (Entities lost their `count` too: it was only an implicit loop in `spawn_near`.)

2026-11-29, optional values follow-up (user):
- `player` stays optional after a wait (as implemented): a player leaving mid-dialogue and missing
  an item is a map bug the author must face (give before the dialogue, `party.give`, or
  `player?.give` with a fallback).
- No cross-component "player may be none" analysis. Inside a `pub fn` or a custom-event handler
  (caller unknown) the implicit `player` is optional; a function that needs a player takes one as a
  parameter (`pub fn give_lantern(p: Player)`, called `give_lantern(player)` or `(player?)`), so the
  requirement is local and checked at each call site. (**Applied**, §10, docs/CHECKER.md
  "Optional values": the probes' `pub fn`s that act on `player` were adjusted.)
- `!` on a `bool?` stays an error (`!(by.alive ?? false)`).

2026-11-29, custom layout (user): per-child custom layout functions (Houdini-style `fn layout(kids)`)
are **shelved**. They aren't naturally a component feature, and we add them only if the planned
ambitious test map shows a real need. The smaller proposal, builds that adapt to the size of their
laid-out markup and place it where they want, stays in the backlog (Layout).

2026-11-29, quests in std, the general features (**applied**; docs/proposals/quests-in-std.md
revision 2): `<record>` and record types (`T.all`, §5), `when` blocks (§9), compile-time
`error(msg, at: value)` / `warning(...)` reporting where the user wrote the value (§5).
**The port of the quest system itself is not done**: keeping every quest test unchanged needs
language decisions first (docs/proposals/quests-in-std.md, "Blockers found while implementing").

2026-11-29, quests in std, revision 3 (user; **applied**, docs/proposals/quests-in-std.md):
`<quest>`, `<step>` and `<reward>` are std code (`std/quests.rml`), imported like any library,
on general features: `pub state` / `pub let` read from outside without parens (§5); `#id.name`
reaching the author's `ref` inside `#id`'s markup, never a component's own elements (§7); text
markup (§3); `player.tell(text)` and `party.random()` (§10, §11); record types as types
(`children: [step | reward]`, §5); plus, found necessary while porting (implementer's choices,
reported for review): `x is T` with narrowing (§3), `for x in list { when ... }` members (§5),
and the broadcast `journal` event (§9) behind which the journal item and `/trigger quests` stay
native. A step's latched progress flag is `completed` (its `done={...}` stays the condition), and
so is the quest's (`#q.completed`, for one name); a quest's "running" is `#q.running` (its param
`active` means "running from the start"). Steps use `ref` instead of `key`. The `share="one"`
lint is dropped: with no completing player the reward goes to a random party member.

2026-11-30, trigger regions (user): an outdoor region (an area, or an element outside a building)
covers the whole column over its footprint; one inside a building covers its full story.
(**Not yet applied**; BACKLOG.md, Runtime.)

2026-11-30, quest port follow-ups (user; **applied**):
- **Styled text is markup** (§3): `<text>...</text>` holds strings, `{expr}` and style
  elements (colours, `b`/`i`/`u`/`s`, `<hover text={...}>`, `<click run|url|copy|suggest=...>`),
  type-checked like other elements; tags inside strings are gone, so string literals are plain
  again. One type `text` for both. It works in chat, dialogue, titles, the action bar, boss
  bars, item names and lore, entity names, signs, book pages and `choose` labels; a native
  param that needs a bare string rejects a `<text>`. (Implementer's choices, for review:
  `{% %}` blocks aren't allowed inside `<text>`; `<click>` takes exactly one of its four
  attributes; a hover text and a click command must be known when the map is compiled.)
- **`share` moves to the container**: `<reward share="each">`, `<drop share="one">`; it is
  std's `reward` param and `drop`'s attribute (and `pickup`'s, `each` by default), no longer an
  item's; the native rule is gone. `share` on an item is an error saying where it goes. Items
  shared differently go in two rewards.
- **`#id.name`**: a component's public members take priority over refs the author wrote inside
  its markup, silently; a ref and a function of the same name inside one component stay an
  error. (No step the port had renamed needed it: the renames, `go`→`walk`,
  `first`/`second`→`one`/`two`, avoided functions of the *enclosing* component, which is that
  error.)
- **The journal moves to std; the compiler knows nothing about quests.** General features:
  `on join(first: bool)` (one event; `first` on the first join, false on each return), item
  components used by right-click (`on:use` on the root item, one handler per type), and
  `bound={true}` items (can't be dropped, kept on death). std's `quest_journal` is a usable,
  bound book the first quest gives each player on their first join; `/trigger quests`, the
  `journal` event and the compiler's journal item are gone.
- **Inventory watching** (main session): what reads inventories is checked the tick after a
  player's inventory changes (an `inventory_changed` advancement), on load and on join,
  instead of by a timer every second (`<ns>:sys/poll`, renamed from `quests.poll`).

2026-11-30, route layout batch 1 (user; **applied**, docs/LAYOUT.md "Turns", "The spawn"):
`<turn dir="left|right" angle={...}/>` (any angle; buildings keep to the block grid) and
`<turn align="left|nearest|right"/>` (to the block grid; nothing when already on it; with
`dir`/`angle` a checker error), between areas and between the things along an area's road, with
natural curves and a self-intersection check after layout (an error naming both elements, the
size, the turn to change, and a top-down picture). A native `<spawn/>` is the players' start and
facing, at most one (checker error), else the start of the road. An area's two sides are as wide
as their own things. `layout=` on a native element is an error unless its layout code implements
it (`<map>`: `route`). A component rooted in a `<group>` is as transparent as the group (for
layout; for types it is the union of what the group holds).
Implementer's choices, for review: an underground area doesn't turn yet; `length` on an area
with turns is its whole road's (the last stretch makes it up); `<spawn/>` without `side` is
placed like a loose prop.
2026-11-30, language follow-ups (user; **applied**):
- **`static` members** (§5): `static on event`, `static fn`, `static state`, `static let`
  (and `pub static`): of the component type, one copy per map, compiled only if the component
  is used, run once (a `static on join` once per join). They can't read an instance's params,
  state or refs (a checker error naming what was read); they may read static members and
  `T.all`; others call them freely. std's journal-giving `on join` (the `for q in quest.all {
  if q == here ...; return; }` hack, the only use of it) is now `static on join(first: bool) {
  if first { player.give(quest_journal); } }`, and the journal's `open` is a `static fn`.
  (Implementer's choices: no `static when`/`for`/`bubble`; a static member can't `emit`; from
  outside, `pub static` members are reached through an instance, not through the type name.)
- **Item `on:use` handlers are per instance** (§9): each distinct instance (by its
  compile-time params, `count` aside) of a usable item component has its own id in its stacks'
  `custom_data` and its own detector, running its own handler; a `static` handler stays one
  per type (no id).
- **`<text>`** (§3): `{% if %}`/`{% for %}`/`{% pick %}` inside, decided when compiled; hover
  texts take runtime values (a full text component, scores filled in by the game); a click's
  runtime `bool`/enum is split into one command per value, a runtime number in a click is a
  checker error. (Implementer's choice: in runtime code a `{% pick %}` inside `<text>` is drawn
  once per compiled function, i.e. per component instance, from the pick's shuffle bag; a
  runtime `{% if %}` condition is allowed and shows the branch that holds when shown.)
- **Bound items in containers** (§9): put into a container they come back to the player who
  put them there (docs/SCRIPT.md, "Bound items", with its limits).
- **Item names** use `item_name` (§3): not italic, like a vanilla item's name; no choice is
  offered (renaming in an anvil isn't something a map needs).

2026-11-30, static follow-ups (user; **applied**):
- `pub static` members are reachable through the type name too (`quest_journal.open()`), not
  only through an instance.
- `static when` exists. `for x in list { when ... }` stays a member form (it only generates
  members, at compile time); there is no `static for` (its main use iterates `children`, which
  needs an instance).
- `{% %}` isn't "compile time by definition" any more: an `{% if %}` reading runtime state is
  reactive (blocks, entities, and inside `<text>`, where it shows the branch that holds when
  the text is displayed). `{% pick %}` is always drawn at compile time (by analogy with
  structures: a runtime draw would flicker). An audit lists every place `{% if %}` can appear
  and whether a runtime condition works there (error where it can't).
- A usable item instance's id includes the inherited properties it reads, not only its params.
- Item components' `state` stays per component instance and shared by the party (not per
  stack): counterintuitive but consistent; say so plainly in the docs.
  (Applied: `T.m` through the type name, `static when`, `static for` an error, item ids with the
  properties read, the per-instance `state` note in §9; the `{% if %}` audit is SCRIPT.md,
  "Where reactive `{% if %}` works". Implementer's choices: a record type with no static
  members keeps its old "has no member" error; reaching a static member of a component the map
  never places is a build warning, the statement left out, since its static members aren't
  compiled.)


2026-11-30, layout names (user; **applied**, §8, docs/LAYOUT.md, docs/STRUCTURES.md):
- `anchor` is now **`room`** (like CSS's `display: table`, named after the structure it
  produces): `<room>`'s default, paved places' (a build whose markup is `<group layout="room">`),
  and valid on a `<group>` (with `size`: a fixed space, as `wrecked_cart`'s cargo).
- The building generator's layout is **`building`** (`<building>`, `<wing>`; was labelled
  `stack`); a floor's division into rooms is **`floor`** (`<floor>`, `<roof>`; was `split`,
  which is gone). Both are valid only on their own elements (a checker error naming them).
- **`stack`** stays the generic "on top of each other, centred" layout for groups.
- The old names are not special-cased: nothing outside this repo used them, so they are
  ordinary unknown or disallowed layout values.
- The §8 table's "Default for" column was wrong in places (`<group layout="route">`,
  `overlay` on `<fenced>`/`<patch>`); it now has an "Also allowed on" column, and a test
  (`check::layout_table_tests`) reads it and LAYOUT.md's table against
  `layout::spots::default_layout` and the checker's allowed layouts.

2026-11-30, reactivity (user): **one rule** for `{% %}` and runtime values. `{% %}` is evaluated when
the map is compiled; if an `{% if %}` condition (or any value) depends on runtime state, the
place it writes to must be able to change at runtime: then it is reactive, otherwise it is a
compile error (as `{% for %}` over runtime state already is). A static condition works
everywhere. A plain runtime value in a place that can't update (`name="Lamp {count}"` on an
item) is an error too, not a frozen initial value. Implementation: every place a value is
written declares a **sink** (whole-structure: blocks, entities; re-apply: a command rewriting
the current value on change and when the target loads; display-time: text shown at runtime;
fixed: item stacks in inventories, given books), and the checker asks the sink. Drops,
pickup items and spawner slots are decided at runtime (at the death, the click, the spawn).
(**Applied** 2026-11-30: `check::places` declares the sinks, `script::sinks` re-applies and
decides at runtime; SCRIPT.md "Where reactive `{% if %}` works". What is left is in BACKLOG.md,
"Reactive sinks".)

2026-12-01, randomness per event (user): markup stays purely compile-time (only reads of runtime
state are deferred; randomness never is). Item `chance` is removed (it equals `{% if chance(p) %}`);
per-spawn variety is written in runtime code (`on:spawn`). `<drop chance>` is the one documented
exception (rolled at each death).


2026-11-30, reactive sources (user; **applied** 2026-12-01, §9, docs/SCRIPT.md "Reactive
sources", docs/CHECKER.md): the counterpart of the sinks. Every readable thing declares a
source kind saying how its changes are observed, and a reactive value watches the union of its
sources: state (assignment hooks), inventories (`inventory_changed`), entity fields (`alive`
and `health` of an element's only entity, through the entity poll), rooms and regions (the
region poll's enter and leave; every element a reactive value reads gets a box), functions (a
dependency set, transitively, plus a purity check: an impure one is an error naming the
statement; a pure one is called as is), randomness with runtime arguments (`chance(level)`, `a~b`:
a compile-time draw per element and a runtime comparison). Anything unobservable is an error
with one wording, never a frozen look with a warning. Implementer's choices: "is a player in X"
is written `party.inside(x).size() > 0` (`Party.inside(place) -> Party`, also a receiver for
`say`/`title`/`effect`; new in the prelude, a question for the user); a non-player entity's
`room` in a reactive value is an error ("only players' rooms are followed"); `player.holds(x)`
can't be watched (switching the hotbar slot fires nothing); a function run when the map is
compiled isn't a runtime read.

2026-11-30, reactive sinks follow-ups (user; **applied**, SCRIPT.md "Re-applied values at
runtime", CHECKER.md "Content model"):
- **Numbers in re-applied values**: a runtime whole number in an entity's name, its equipment,
  a sign or a container's items (`name="Guard {hp}"`, `count={n}`) is written by a macro
  function and re-applied when a score it reads changes. Elsewhere (entity settings, drops,
  pickups) it stays an error.
- **`slot=` inside `{% if %}` and `{% pick %}`** when every branch yields at most one element
  for that slot; `{% for %}` keeps the error suggesting `<group slot=...>`.
- **Containers update per element**: an element that comes and goes is inserted (`loot insert`,
  first free slots) and removed (only its own stacks still there); its values change in place.
  What players take, add or move is left alone. Only those elements' stacks carry a source tag.
- **Entity settings re-apply per field, last writer wins**: `ai`, `invulnerable`, `max_health`,
  `scale`, `knockback_resistance`, `speed`, `effects` move from fixed to re-applied; each field
  is written with its own command when its own inputs change, so a script's `wake()` holds
  until the markup's condition flips.
- **Item `chance` removed** (user, 2026-12-01): markup randomness is compile-time, so
  `<trident chance={0.2}/>` is `{% if chance(0.2) %}<trident/>{% endif %}` (the param was never
  implemented). `<drop chance>` (rolled at each death) stays.

2026-12-01, what a reactive build may read (user; **applied**, docs/SCRIPT.md "Reactive blocks",
"What a build may read"; docs/LAYOUT.md "Reactive builds"):
- A `build` is drawn once per combination of the runtime **true/false and enum** state it reads
  (enums: one variant per value, under the same cap of 16).
- **A build that uses any other runtime value is an error**: an `int`, a `real`, anything not a
  bool or enum, with the hint "use an enum for a few states, or update the blocks with
  `box.set` from a handler". No int variants. The error is suppressed for a component whose
  runtime code writes its box (applied 2026-12-01, below).
- **No derived conditions**: a bool computed from runtime numbers (`lit={level > 0.5}`) makes
  no variants (recursion and state make it unsound), so it is the error above.
- **`chance(...)` and `a~b` with a runtime argument in a build are errors.**
- **The draw check**: in a reactive build that uses randomness, every variant must take the
  same draws as the initial look, per call site (count and order); otherwise an error at the
  first diverging call: "draws differ between looks; move the reactive part into a handler".

2026-12-01, `box` at runtime (user; **applied**, docs/SCRIPT.md "`box` at runtime",
docs/STRUCTURES.md "The `Box` building helpers"):
- A build component's runtime code (handlers, functions, `when` blocks) uses **the same `box`**
  as its `build`, no separate `self`: `box.set(x, y, z, block)`, `box.fill(...)` and
  `box.clear(x, y, z)` compile to `setblock`/`fill` in the element's own frame (its placed
  corner and turn, block states turned with it): the escape hatch for unbounded runtime inputs.
- Coordinates may be computed at runtime (macros); the block, `facing` and `waterlogged` must be
  known when the map is compiled (choose between blocks with `if`). The other `Box` helpers
  stay compile-time only (an error at runtime).
- A component whose runtime code writes its box this way gets no "`build` reads ..." error for
  runtime numbers: its `build` draws them at their initial value and the handler does the rest.
  (Tightened below: only for the values a `when ... changes` block writing the box watches.)
- `box.set` changes map-owned blocks (the ownership rule allows it); a write whose chunk isn't
  loaded waits and is retried, in order, like the other pending writes.
- A reactive value on something that can't follow the state (a block's settings, a native
  element's) hints at `box.set` from a handler.
2026-12-01, the field model (user asked for it; **applied**, docs/SCRIPT.md "Fields"): each
field of a native element (an entity's `health`, `alive`, `name`, equipment slots; a block's
`locked` and contents; a building's `sign`; who is inside a place) and each built-in read
(`party.any`, `player.holds`...) is declared once (`check::fields`): how markup writes it (its
sink), how its changes are observed (its source kind, or why not), and what it starts as. The
sinks, the sources and the initial world all read that table; "can't observe" errors are worded
from it, identically in the checker and the script compiler. No change to what is allowed.

2026-12-02, **enums in re-applied values** (user): an enum shown in an entity's name, a sign or
another re-applied value follows the state, one look per variant (docs/SCRIPT.md, "Enums
shown"); before, a "not yet" error.

2026-12-01, **`health` → `max_health`** (user; found by the field model): markup writes the
maximum (`max_health={40}`, matching `set_max_health`), scripts read the health now
(`boss.health`), which starts at the written maximum. No markup attribute for the current
health (scripts damage and heal). A re-applied `max_health` keeps the share of health left
(4 of 8 becomes 8 of 16) instead of healing to full.

2026-12-01, `when value changes` and the stricter `box` rule (user; **applied**, docs/SCRIPT.md
"`when` blocks", "What a build may read"; docs/GRAMMAR.md):
- **`when <value> changes { ... }`** (a member, like `when <value> { ... }`): runs each time the
  watched value changes, through the same sources (state, inventories, entity fields, regions,
  pure functions, `chance(level)` splits). `static when ... changes` works like `static when`;
  `player` is optional inside; an unobservable value is the usual error. The value must be kept
  in a score: a number, true/false or an enum. `changes` is a keyword.
- **On load** (decided here): the remembered value starts at the value's initial one (what the
  initial world shows), so the block runs on the first load only if the value already differs
  from it; a value with no initial value (a function call, a `when` in a `for` member) starts
  from what it is at the first load. `/reload` keeps the remembered value.
- `on event(...)` stays for events from elements: `when` is for watching values (`on
  change(level)` would make the parentheses a subject rather than a payload).
- **Stricter suppression**: a `build` that reads a runtime value it can't vary on is an error
  **unless the component has a `when <that value> changes` block that writes its box**
  (`box.set`/`fill`/`clear`, directly or through functions it calls). "That value" is matched by
  source: each runtime read of the build (a param bound to the state `span` reads `span`) must be
  read by such a block's value. A handler or function writing the box no longer suppresses it.
  A param passed through is watched by name in the component that builds: `when length changes`
  on its own param, which is reactive when its argument is.

2026-12-02, **markup and elements in the world** (user; **applied**, §4,
docs/proposals/blueprints-and-refs.md): element types are blueprints (markup to place), `ref T`
is an instance. Refs are inferred (`ref` names, `#id`, `T.all`, `x.children`) and written only in
declarations. `x is T` is a static test of markup by its tag, `x is ref T` tests an instance. Gone:
reading a component's `children` as the elements they were placed as (runtime and `build`; use a
`ref` and `.children`), and compile-time reads of markup (`x.tag`, `x.param`).
- Decided here: `give` also takes an item in the world (`ref Item`: a copy of its stack), which
  is how std's `<reward>` gives its items (`for item in items.children { party.give(item); }`);
  `x is T` on markup in code that runs in the game is an error.
- 2026-12-03 (user): the first version's rule that a type can't mix the two (`Item | ref Item`,
  `[Prop | ref Prop]`) is **dropped**, for params, lists and record fields alike. A slip like `ref
  Prop | Entity` is caught where the value is used, with "did you mean `ref Prop | ref Entity`?".

2026-12-03, **which instance an item came from** (user; **applied**, §9 "Items in hand",
docs/SCRIPT.md "Which instance a stack came from"): each instance of an item component that declares
`state` (not `static`) is an item of its own, so separate instances have separate state and don't
stack. Before, equal instances were one item and a use changed the first one's state. An item
without state stays one item for equal params and properties, and nothing is tagged that doesn't
need it. The identity isn't tied to `use`: any later item event (a likely one is `drop`) uses it.
An item whose component `emit`s is one of its own too: the event must arrive where that item was written.

2026-12-03, **how long a check on a reactive value holds** (user; **applied**, §3, docs/CHECKER.md "Until a
side effect"): `if n != none` or `x is ref T` on a component's param holds until anything with a side
effect: a wait, an assignment, an `emit`, or a call that isn't pure. The same for `state`, which never
narrowed. Locals and function params are copies and keep their checks; so does compile-time code.

2026-12-03, **late placement, stage 3** (docs/proposals/late-placement.md; **applied**, §8 "Placing
from a build"): `place(...)`, positioned builds (`fn build(box: Box, ground: Ground)`) and the late
phase.

2026-12-04, **road styles** (docs/proposals/road-styles.md, "Steps 2 and 3 as built"; **applied**, §8).
Implementer's choices: a `<verge>` in a `<road_bed>` is how what stands beside a road gets its room; `road.width` at
the `<road_bed>` is the paving; a style or a property's default may hold an element value; a `build`
reads the `pub let`s of the elements placed in it; `road.thing` is one `Prop`.

2026-12-04, **code that waits says what overlapping calls do** (user; **applied**, §10, docs/CHECKER.md): running
side by side is no longer a silent default but a fourth policy, `concurrent`, beside `exclusive`, `queued` and
`restarting`. Code that can wait needs one; before, two players could start one conversation twice.
- Decided here: `when` blocks take them too (they can turn true again while they wait), so there is one rule for all
  code that waits; `on start` runs once, so it needs none; helpers always need one, whoever calls them; an `exclusive`
  or `queued` function that waits for a call of itself is an error.
- In std and the examples conversations are `exclusive`; a question (`choose`) is a `restarting` function of its own, as an
  `exclusive` one would keep the NPC busy until that player answers.

2026-12-04, **blocks with a state of their own** (user; **applied**, §9, docs/SCRIPT.md "Blocks with a state of their
own"): a lever's `powered`, the `open` of doors, trapdoors and fence gates: written as how it starts or as a value to follow,
read where state is read, assigned by scripts. `on:use` on a block that answers a hand is the click on the block itself,
which still does what it does. No redstone.
- Decided here: the member is an assignment (`valve.powered = false;`), not a method, as it is state; last writer wins; a lever in
  a reactive `{% if %}` comes back as it was left; a bell is struck on the
  sides it swings to only, as in vanilla; levers and buttons are fixed to the wall behind them, else to the floor; a
  door written as an element is two blocks high.

2026-12-04, **a type on a loop variable** (user; **applied**, §4, §10): `{% for b: Block in ["stone", "tuff"] %}` and
`for b: Block in [...]`: the list is checked as a `[Block]`, as after `let` or for a param.

2026-12-04, **what quests tell** (user; **applied**, std/quests.rml): `on:done` on a `<quest>` runs once, when the quest is
completed. It ran for every step too, as a step emitted `done` itself and is written inside the quest. A step emits `completed`
now, and the quest `progress` each time one of its steps is.

2026-12-04, **no placement attribute is ignored silently** (user, for `length`; **applied**, §6, docs/LAYOUT.md "Placement
attributes nothing reads"): `length` is a param of `<area>`, so a component that wraps an area passes it on with `..rest`,
and it is an error on anything that takes none.
- Decided here: the same for the others, at build time: a `side`, `at`, `facing` or `weight` that no layout reads where the
  element stands is an error. `along` is dropped: nothing ever read it (the Lamplighter's one use is `at="wall"`).

2026-12-07, **std and layout, batch B of the reference review** (user; **applied**, docs/reference.md, docs/SCRIPT.md):
- `islet` is removed from std: an islet is `<hill rise={2}>`.
- `layout="cluster"` is `layout="village"` (`AreaLayout { route, village }`).
- A container's lock is a field, as a door's `open` is: `chest.locked = false;` assigns it, `chest.locked` reads it;
  `lock()`/`unlock()` are gone. Only a container itself has it, not an element that holds one, even exactly one
  (user, 2026-12-08; an error elsewhere).
- Items as the game sees them: `has(honey_bottle)` (and `count`, `holds`, `take`) counts every honey bottle, item
  components made of one included; an item component counts the ones built on it; `honey_bottle.vanilla` is the strict
  match (an error on an item component).

2026-12-08, **fog** (user; **applied**, docs/proposals/fog.md, docs/SCRIPT.md "Fog", docs/reference.md): `<area>` takes
`fog: real = 0.0` and `dark: real = 0.0`, 0 (clear) to 1 (the heaviest), plain params; a value may follow the state. Drawn
as biomes of the map's datapack (registry content: singleplayer warns about experimental settings, `rmlc build` notes it); a
map without fog has none. No resource pack.
- Decided here: 8 steps each; `dark` sets the sky and its fog, never the fog's distances; the areas inside a foggy area share
  its fog unless they set their own; a constant outside 0..1 is an error, a value that follows the state is clamped.

2026-12-08, **one dispatcher for built-in and custom events** (user; **applied** 2026-12-10,
docs/proposals/one-event-dispatcher.md, docs/reference.md §11.2/§11.7, docs/SCRIPT.md "Events"): built-in events bubble
like custom ones, to the component's `on` members and out only with `bubble`; a member is a handler on the component's
root; a handler may take the firing element first; nothing catches an event; custom events may use built-in names;
bindings take a function.
- Decided while applying it: an element's own event is also the event of each component it is the root of, so a binding on
  the placement (`<npc on:talk={f}/>`) still hears it and it goes on from there without `bubble`; an element sends a
  built-in event when something listens (a binding on it, or a member it reaches), and the bindings around it then hear
  it; a member doesn't make a place (area, building, floor, room) send a right-click, which needs a click box over the
  whole place: only a binding on the place does; an item's `use` leaves the item only with `bubble use;` (it is used in a
  hand, not where it was placed); a member of a custom event may take the element first too.

2026-12-10, **block fields only on the block itself** (user; **applied**): `locked`, `open` and `powered` in code work
only on a `ref` or `#id` naming the vanilla block itself. Through a component they are an error, even when its root is
that block (explicit opt-in, as with `bubble` and `..rest`, with no new syntax; refs stay private): a component exposes
one with a state of its own the block follows.
