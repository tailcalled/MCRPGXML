# RML reference

RML is a markup and script language that compiles to a Minecraft Java adventure map (a world folder with a datapack).
This file states the language: each rule once, settled and implemented only. The library (the prelude, built in, and
`std/`) is listed by `rmlc api`: signatures, doc comments, enums, properties, events and layout words. Read both.
`docs/conventions.md` says how to write a map well.

Code blocks marked `rml` are complete files that `rmlc check` accepts (a test runs them).

## 1. Files and projects

- A **map project** is a folder of `.rml` files. `rmlc build <root>.rml --out <dir> [--seed N]` compiles the root file
  and everything it imports. The same sources and seed give a byte-identical world.
- The **root file** holds exactly one component whose root element is `<map>`: that is the map. More than one is an
  error (`rmlc check` says so).
- A file is a list of **declarations**: `import`, `component`, `enum`, `style`, `inherit property`, `test`. Markup
  appears only inside a component (or test) and as values in expressions.
- **Imports**: `import "path.rml";` at the top of a file, relative to that file. A file sees its own declarations, then
  those of the files it imports, then the prelude. Imports are **not passed on**: a file imports everything it names
  itself. `import "x.rml" as lib;` makes `x`'s names reachable only as `lib.name` (`<lib.lamp/>`). Two plain imports
  declaring one name are an error only where the name is used; an alias whose name is also a property namespace
  (`palette`) is an error.
- `std/` is the standard library: `import "std/quests.rml";`. `std/roads.rml` is part of every map, but a file that
  writes `<road>`, `<along>` or `<boardwalk>` still imports it.
- `#id`s (section 5) are visible in the declaring file and in files that import it directly.
- **Comments**: `// to the end of the line` and `/* block */` (not nested), anywhere between tokens, in markup too.
- `rmlc check` reports names, types and tags; `rmlc build` prints the same, then layout and runtime problems.

## 2. Lexical rules

- **Names**: `[A-Za-z_][A-Za-z0-9_]*`. Components, params, state, functions and refs are `snake_case`; enums and types
  `PascalCase` (a convention, not enforced).
- **Script keywords** can't be names anywhere in script (declarations, params, members after `.`, named arguments,
  events, speakers): `import as component fn pub static state let if else for in is while return wait until fork
  parallel cutscene emit on bubble when changes test style extends enum inherit property choose true false none native
  exclusive queued restarting concurrent`. Markup tag and attribute names may be any word.
- **Template words** (`for in if elif else endif endfor pick or endpick weight`) are special only inside `{% %}`.
- **Numbers**: `3`, `-1`; reals `0.25` (two decimals are kept; more are floored). `1..5` is a range, not a real.
- **Durations**: `10t` (ticks, 20 a second), `2s`, `5m`, `1h`, combined largest first, each unit once, decimals only in
  the last part: `1m30s`, `2s10t`, `1.5s`. A duration must be a whole number of ticks.
- **Sizes**: `7x5` (width x depth, no spaces).
- **Strings**: `"..."`, verbatim, on one line. Escapes `\n \{ \} \" \\`. `{expr}` inside interpolates. Adjacent string
  literals join with nothing between them (`"one, " "two"`). `r"..."` is raw: no escapes or interpolation, may span
  lines.
- `#name` is an id reference (section 5).

## 3. Markup

```rml
component porch() {
    <group>
        <barrel/>
        <chest locked>                       // a bare attribute is `true`
            <bread count={3}/>               // an expression in `{}`; text quoted, as in `facing`
        </chest>
        <oak_sign facing="road"/>
    </group>
}
```

- An **element** is `<tag attr="text" attr={expr}>children</tag>` or `<tag .../>`. The closing tag repeats the full name.
  An attribute written twice is an error.
- A tag is a component (yours, std's), a native element of the prelude (`<area>`, `<room>`...), or a **vanilla id**
  (`<chest/>`, `<bread/>`, `<zombie/>`): the expected kind decides which registry. Where a block and an item share a
  name, `-> Item` or `-> Prop` on the component decides, or a prefix: `<item:lantern/>`, `<block:lantern/>`,
  `<entity:armor_stand/>`. Your own declarations come first: a component named `bell` hides the vanilla bell.
- **Children** are elements, quoted strings, `{expr}` (an element value, a list of them, or text) and templates.
  Unquoted words in markup are an error.
- Children fill the component's `children` param; a child with `slot="name"` fills the param `name` instead
  (`<iron_sword slot="mainhand"/>`, `<nell slot="keeper"/>`). A param of element type may also be given as an attribute
  (`cost={<emerald count={2}/>}`); giving it both ways is an error.
- **Fixed attributes** on every element: `ref`, `id`, `slot`, `style`, `on:event`. No param may use these names.
- **Templates** (decided when the map is compiled, except a reactive `{% if %}`, section 9):
  - `{% for i in 0..n %} ... {% endfor %}`; `..=` includes the end; `{% for x in list %}` over a list (`x: T` gives its type).
  - `{% if c %} ... {% elif d %} ... {% else %} ... {% endif %}`.
  - `{% pick %} a {% or %} b {% or weight 2 %} c {% endpick %}`: one branch, by weight (1 to 1 000 000; default 1).
  - A component's markup root is one element or an `{% if %}`; a `{% for %}` or `{% pick %}` can't be the root.
- **`<group>`** places nothing itself: it sets properties for its children, and its children join the parent's layout
  unless it has a `layout=`. Its kind is the union of its children's kinds; an empty group fits anywhere.
- **Element values**: an element is also an expression (`spawn_near(here, <zombie/>)`, `road.thing={<lamppost/>}`),
  placed with `{x}` where markup is expected.

## 4. Types

| Type | Values |
|---|---|
| `int` | 32-bit whole numbers; `+ - *` wrap, `/` floors (`-7 / 2` is `-4`), `%` takes the divisor's sign |
| `real` | fixed point, hundredths (`0.25`); `int` widens to `real` exactly; int/real comparisons are exact |
| `bool` | `true`, `false` |
| `text` | strings, styled text (`<text>`, section 11.11) |
| `duration` | game time: `10t`, `2s`, `1m30s` |
| `Size` | `7x5`; `.w`, `.d` |
| `Block` `ItemType` `EntityType` `Sound` `Particle` `EffectType` `Biome` | Minecraft ids |
| `Style` | a `style`'s name |
| enums | declared (`enum Mood { calm, grim }`) or the prelude's; `Mood.calm` |
| element kinds | `Element`, `Map`, `Region` (`Area`, `Landform`), `Building`, `Floor`, `Room`, `Prop`, `Entity`, `Item`, `Drop`, `Trade`, `Lore`, `Page`, `Record`, `Turn`, `Road` |
| `Party`, `Player`, `Effect`, `Vec` | script values (`rmlc api`) |

- **Composites**: `[T]` a list (`[1, 2]`, `.len()`); `T?` may be `none`; `A | B` either. `T??` is `T?`.
- **Kinds** form a tree with one parent each: a kind fits wherever its parent fits (`Area` and `Landform` are `Region`s);
  every kind fits `Element`. A component's kind is its root's (a `<group>`'s: the union of its children's) or the one
  after `->`. A component name is also a type (`children: [step]`, `ref lighthouse`).
- **Blueprint and instance**: an element type `T` is **markup to place** (a param, a slot, `children`, an element
  value); `ref T` is **an element in the world** (from `ref=`, `#id`, `here`, `T.all`, `x.children`, a handler's element,
  an event's `by`). Only instances have members (`lamp.lit`, `boss.health`); only blueprints are placed (`{x}`). Writing
  one where the other is expected is an error. A type may hold both (`Item | ref Item`); test which before use.
- **`x is T`** tests markup, **`x is ref T`** an element in the world, against a component, a record type or a kind. It
  narrows `x` where it holds (`if`, `while`, the right of `&&`, `{% if %}`). In code that runs in the game only `is ref T`
  works. The left side of `is` is a single name or member chain.
- **Implicit conversions**, the only ones: `int` to `real`; a string literal to an enum value (`side="left"`) or a
  Minecraft id (`"oak_planks"`, `"lantern[hanging=true]"`, `"bread"` where an `ItemType` is expected). A `bool?` is not
  a `bool`: write `x == true` (false when none). **Item types** are also bare names in scripts: `player.has(bread)`; an
  item component only so: `party.give(lamp_oil)`.
- **Optional values** (`T?`):
  - Reads through an optional are optional: `by.health` is `int?` when `by` may be none.
  - Actions need `?.`: `by?.effect("slowness")`, `player?.give(bread)`; `f(x?)` calls `f` only if `x` is there.
  - `x ?? d` gives `d` when `x` is none (`d` computed only then).
  - A check narrows: `if x != none { ... }`, `if x == none { return; }` and after. Locals, params, own `state` and
    `player` narrow. A check of a param or `state` holds only until the next side effect (a wait, an assignment to
    state, `emit`, `fork`, a call that isn't pure); keep the value in a `let` to use it after one.
  - The error for a missing check lists these three ways.

## 5. Components

```rml
// A lamp: `lit` starts it lit; `height` is drawn per lamp when the map is compiled.
component lamp(height: int = 3~5, lit: bool = false) -> Prop {
    fn build(box: Box) {
        for y in 0..height { box.set(0, y, 0, "oak_fence"); }
        box.set(0, height, 0, if lit { "lantern" } else { "soul_lantern" });
    }
}
```

- `component name(params) -> Kind { markup-root? members* }`. The markup root, if any, comes first. `-> Kind` is needed
  when nothing else fixes the kind (a component that only builds: `-> Prop`), or to say block or item.
- **Params**: `name: Type` (required) or `name: Type = default`. A default may read earlier params and the inherited
  properties where the component is used; a random default draws once per instance. `children: T` receives the children
  (`children: [Prop | Entity] = []`, or `children: text` for quoted text). A param that is never read is a warning.
- **Forwarding**: a last param `..rest` collects the attributes of a use that belong to the elements it is spread on,
  `<room {..rest}>`. It may be spread on several elements; it carries attributes only (not slot children), and never an
  attribute the component sets on that element itself.
- **Members** (in any order after the markup):

| Member | Meaning |
|---|---|
| `state x: T = v;` | runtime state, one value per instance (section 9) |
| `let x: T = e;` | a value computed when read (reactive if it reads state) |
| `fn f(p: T) -> R { }` | a function |
| `on event(params) { }` | a handler of an event arriving at this component (section 11) |
| `when c { }`, `when v changes { }` | runs when `c` turns true / `v` changes (section 11.4) |
| `for x in list { when ... }` | one `when` per element of `list` (`x.children`, `T.all`) |
| `bubble event;` | passes `event` on out of this component |
| `fn build(box: Box) { }` | draws the component's blocks when the map is compiled (section 8.9) |

- `pub` before `state`, `let` or `fn` makes it readable/callable from outside (through a ref or `#id`). Outside code
  reads `pub state` but never assigns it. Params, state, `let`s, refs and functions share one namespace.
- `static` (after `pub`) makes a member belong to the component type: one state, one handler for all instances. A
  static member may use only other static members and `T.all`; it can't `emit`. Reach it through any instance or the
  type name (`quest_journal.open()`). `static for` doesn't exist.
- A policy word (`exclusive`, `queued`, `restarting`, `concurrent`) goes right before `fn`, `on` or `when`, after `pub`
  and `static` (section 11.3).
- **`ref="name"`** on an element of the component's markup names it in that component's code and markup (`lamp.lit`,
  `sound(lamp, ...)`). Refs are lexical: only the component that writes the `ref` sees it.
- **Name lookup**, innermost first: locals, then the component's params, state, `let`s, refs and functions, then
  declarations (the file's own, then its imports), then the prelude. A ref named `lantern` hides the item `lantern` in
  that component.
- **`id="name"`** names an element map-wide as `#name`. Ids are unique in the program; a component that sets an `id`
  in its own markup can be placed only once. `#id.member` reaches the `pub` members of the component placed there,
  then the element its author marked `ref="member"` between its tags (`#biscuit.find` for a quest's step).
- **Records**: an element whose root is `<record>` takes no space and is data. A component rooted in `<record>` is a
  **record type**: `T.all` lists every record of that type in source order (runtime code only; in compile-time code
  it is an error).
- `x.children` lists the elements placed directly in `x` (an instance), in order: no text, nothing under a reactive
  `{% if %}`. A component reaches what it was given through a ref on the element it places them in:
  `<record ref="parts">{children}</record>`, then `for p in parts.children`. A `for` over the `children` param itself in
  runtime code or a build is an error.
- **Component names as values**: an item component is an `ItemType` (`party.has(oswins_lantern)`); a record type
  gives `T.all`; a type name reaches `pub static` members.
- `enum Name { a, b }` declares an enum. `test "name" { markup statements }` declarations are checked but **never run**. A test's markup
  is one element of any kind (`<lamp ref="l"/>`, an `<area>`); it needs no `<map>` around it.

## 6. Properties

```rml
inherit property gloom: real = 0.0;            // declared once, by a library or the map
style ruin { wear: 0.8, moss: 0.5 }
style fen extends ruin { palette.wall: "mangrove_planks" }

component shrine() -> Prop {
    <lantern/>
    let dark: bool = gloom > 0.5;               // read by name, as set where the shrine stands
}

component m() {
    <map title="Fen" style={fen}>
        <area gloom={0.8} palette.path="gravel"><shrine/></area>
    </map>
}
```

- An **inherited property** set as an attribute on any element holds for everything inside it, components included,
  until set again. A component reads it by name; it sees the value where it is used (where its element is placed).
- Names may be namespaced (`palette.wall`); a property may share its name with a namespace (`road`, `road.width`).
- **Styles** are named bundles of property values: `style={a}` or `style={[a, b]}` on any element. Attributes on the
  element win; later styles in the list win; `extends` copies another style first. A style applies only where written.
- Built-in and std properties (`rmlc api` lists each with its default):
  - looks: `wear`, `moss`, `clutter` (0 to 1), `stone_mix`, `lintel`;
  - land: `biome`, `roughness`, `edge` (`forest`, `cliffs`, `sea`: what keeps players near the route), `cave`;
  - `palette.*`: the blocks std draws with, by role: `wall roof post frame stone floor trim glass path`, `gate` (std
    places), `cloth` (std rooms);
  - `road` (a road design) and `road.*`: `width lanes border mix mix_share winding thing every side`.
- An undeclared attribute that is no near-miss is a **placeholder property**: a warning, and it does nothing (the
  examples' `light`, `time`, `weather` are such). A near-miss of a known name is an error with "did you mean".
- **Placement properties** `side`, `at`, `facing`, `weight` may be written on any element that stands in the world; the
  parent's layout reads them (section 8). On an item, drop, trade, lore, page, record, road design or the map they are
  an error.

## 7. Compile time and runtime

- **Compile time**: markup, templates, param defaults, property values, `build` functions, and functions called only
  from them. Randomness there is drawn once (section 10).
- **Runtime**: handlers, `when` blocks and the functions they call, compiled to the datapack. Randomness there draws
  each time it runs.
- A plain function may be called from both; each call must do only what its time allows. `{% for %}` ranges,
  `style=` and `layout=` values must be known when compiled.
- State read in markup, in a property value or in a build makes that part reactive (section 9). `T.all` is
  known only at runtime.

## 8. Placement and layout

There are no coordinates. Where an element sits in the tree is where it stands in the world.

### 8.1 The route
- `<map>` lays its children (`<area>`s, landforms, `<turn>`s) one after another along a winding road, joined by
  stretches of connecting road. An `<area>` is a stretch of that road with what stands along it.
- In an area, children with a `side` stand along the road in source order: `left`, `right`, `center` (on the road),
  `across` (spanning it). Unsided containers (sites, side paths) alternate sides. Loose props without `side`
  go at `at` spots or at random free spots off the road. Everything faces the road unless `facing` says otherwise.
- **`length`** (a param of `<area>`, an `int`, often drawn: `length={60~80}`) is how many blocks of road the area takes.
  Left out, the area is as long as its contents need. When its contents need more, the build fails with an error
  saying how much is missing: make it larger, leave it out, or move things.
- **Spare length**: when `length` is more than needed, the gaps between things along the road are made even. Children
  with `weight={n}` instead take the spare length in proportion: a landform or container grows to fill its share,
  anything else stands in the middle of it.
- `at="road_entry"` / `at="road_exit"` put a thing first / last along the area's road, across it (a gate).
- An `<area>` inside another area (or a site along a route) is a **side path**: a short winding path off the road on
  its `side`, its children along it, the last one at its end.
- `<turn dir="left" angle={45}/>` (90 by default), `<turn angle={-45}/>` (signed: negative is left) or
  `<turn align="nearest"/>` (`left`, `right`: to the block grid)
  between areas, or between things along an area's road, turns the route. A route that runs into itself, or comes back
  within 10 blocks of itself, is a build error naming the turn to change.
- `<spawn/>` (at most one per map) is where players start, facing its front; without one, at the start of the road.
- `edge` (property) sets the scenery beyond the playable strip; invisible barriers are added where the land alone
  doesn't keep players in. `<area underground>` runs its road through a tunnel in a mountain, carving space for what
  stands along it. `<area walls="palisade">` encloses it.
- `<area fog={0.6} dark={0.3}>`: fog over the area and a dark sky, each 0.0 (clear) to 1.0 (the heaviest), rounded to
  8 steps; the edge blends over about 20 blocks. Plain params (not inherited); the areas inside it share its fog unless
  they set their own. A value may follow the state (`fog={murk / 8.0}`): the area is repainted, a few chunks a tick,
  when its step changes. A map with fog defines biomes, so singleplayer warns about experimental settings when it opens
  the world (a server doesn't); `rmlc build` notes it.

### 8.2 Layout words
`layout` is a param like any other: `<group>` takes a `Layout` (`contents` if left out), `<area>` an `AreaLayout`
(`route` or `village`). A component may take a `layout` param and pass it on (std's `<fenced layout="overlay">`).
Other elements arrange their children themselves, and writing `layout` on them is an error: `<map>` along its route,
`<building>` and `<wing>` by the building generator (floors stacked, cellars below, wings, stairs, shell), `<floor>`
and `<roof>` into rooms by `weight` (inner walls and doors), `<room>` at its spots; the rest in rows.

| Layout | Places children | On |
|---|---|---|
| `route` | along a road, in order, by `side` | `<area>` (its default), `<group>` |
| `village` | round the first child (a square), biggest first, a street to the gate and a lane to each door | `<area>` (std's `<village>`) |
| `room` | at named spots (`at="wall"`...), keeping doors and stairs free | `<group>`; what `<room>` does |
| `stack` | on top of each other, centred | `<group>` |
| `contents` | not at all: the children join the parent's layout | `<group>` (its default) |
| `grid` | in equal cells (`spacing`, `jitter` on the group) | `<group>` |
| `scatter` | at random free spots, a block apart | `<group>` |
| `overlay` | each child gets the whole space of the build whose markup group it is, avoiding earlier ones | `<group>` |

- `<group layout="room" size={3x2}>` is a fixed space: what doesn't fit is an error.
- Things that don't fit are an error saying how much is missing. Records, quests, items, drops, trades take no space.

### 8.3 Spots and facing
- `at="name"` stands an element on a spot its parent offers: a built-in spot or a `box.mark` of a build in the parent
  (the parent's own build, or a sibling's). An unknown name is an error listing what is offered.

| Parent | `at` spots | `facing` points |
|---|---|---|
| `<area>` (route) | `center edge corner road_entry road_exit` | `center road_entry road_exit` |
| `room` layout | `center edge corner wall floor door behind` | `center door` |
| `village` | `edge road_entry road_exit` | `center road_entry road_exit` |
| a component with markup and a build | `behind`, its marks | `center` |
| `<hill>`, `<mountain>` with things on top | `slope` | `center` |
| other containers | none | `center` |

- `facing=`: `road` (default), `away`, `north`/`east`/`south`/`west`, or a spot or mark to look at. Things turn in
  quarter turns.
- Everything is written **facing forward**: its front at -z. Layout turns it.
- `weight={n}`: a room's share of its floor; along a road, a share of the spare length.
- A placement attribute (or `length`) that nothing reads is a build error ("nothing reads `side` on this `<well>`").

### 8.4 Buildings
`<building>` stacks `<floor>`s (`<floor below>` for cellars) under a `<roof>`, each floor split into `<room>`s by
`weight`; `<wing>`s join it; the shell (walls, windows, doors, stairs, roof) is generated from `palette.*`, `wear` and
`moss`. Attachments (`<chimney at="ridge"/>`) go among its children. Std's buildings (`<house>`, `<tavern>`...) are
ready-made; their extra rooms are slots. Parameters: `rmlc api`.

### 8.5 Roads
- The road between and through areas is paved with `palette.path`, `road.width` blocks wide (1, 3, 5 or 7; default 3).
  Where two areas differ it widens a block at a time.
- `road.thing={<lamppost/>} road.every={20} road.side="alternate"` stands one thing along every road inside.
- `road={<road ...>}` (std/roads.rml) sets a richer design: a border, mixed paving, a deck over water, and any number of
  `<along every={n}>` children, each standing its children along the road. `road={<boardwalk/>}` crosses water on a deck.

### 8.6 Landforms
Native landforms (`hill mountain sea_stack lake marsh shore ridge river shallows`; std adds `pool beach causeway`; an islet is `<hill rise={2}>`)
shape the land. With children, a landform holds them on its top; around an `<area>` it shapes the whole area. A
landform goes where a `Region` may: in the map and in areas. Heights are blocks above the sea, except a hill's `rise`.
Only a landform the road crosses sets the road's height; the road climbs at most 1 block in 3 (steeper is an error).
Terrain never changes at runtime.

### 8.7 Late placement
In a `build`, `place(<x/>, at: vec(...))` asks for an element to be placed once the ground is there; it returns the
placed element (`none` if dropped). Not areas, landforms or turns. Details: `rmlc api`, part 2.

### 8.8 Spots of std components
`<square>`, `<plaza>`, `<thicket>`, a building's rooms are `room` layouts; std buildings mark spots (a smithy's
`anvil`, a cottage's `bed`, a chapel's `altar`) that its children may stand at: `<pip at="bed"/>`.

### 8.9 Builds
`fn build(box: Box)` draws the component's blocks at compile time, in its own box: (0, 0, 0) is the bottom centre, the
front at -z; layout measures what it drew and turns and places it. `box.set(x, y, z, block, facing: "west")`,
`box.clear`, `box.fill`, `box.mark("name", x, y, z)` (a spot for `at=`, clicks and `here`). Its markup's children (a
`<group layout="room">`) stand on what it draws. Limits: 10 000 iterations per loop, 1 000 000 statements, 200 000
blocks, coordinates within ±256; `rmlc build --limit name=N` raises a limit whose hitting is an error or a warning
(`--help` lists them; a warning that cuts something off names its limit). `fn build(box: Box, ground: Ground)` runs
once the ground is there (`box.size` is the room it got). Attachments (`build(box, shell)`) and road designs (`build(box, roads)`): `rmlc api`, part 2.

## 9. State and reactivity

- `state x: T = v;` is one value per component instance, kept in the world and shared by all players. Runtime state
  is `int`, `real`, `bool` or an enum. The initial value is set when the world first loads; `/reload` keeps state.
- **Reactive markup**: markup reading state follows it. An attribute (`<lamp lit={lamp_lit}/>`), a property
  (`<area gloom={if cleansed { 0.0 } else { 1.0 }}>`) or `{% if %}` condition reading state is compiled for each value
  and swapped in the world when the state changes. A `build` that reads such a value is built in each variant; it may
  read `bool` and enum values (at most 16 combinations per build). An `int` read there is an error, unless a
  `when x changes` block of the component writes the box at runtime.

```rml
component cat_spot() {
    <group>
        {% if found %}<cat name="Biscuit" ai={false} invulnerable on:talk={pet}/>{% endif %}
        <lever on:use={call}/>
    </group>
    state found: bool = false;
    fn call() { found = true; }
    fn pet() { party.say("Purr."); }
}
```

- Nested reactive `{% if %}`s are drawn in every combination, up to 64 variants per unit (more is a warning; inner ones
  then change only with the outer one). Swaps over 10 000 blocks warn, over 100 000 are an error.
- Terrain shape, layout and positions never change at runtime; things in a reactive `{% if %}` reserve the room of
  their largest case.
- What a reactive value may read: state, `pub` state and `let`s of other components, inventories (`party.has`,
  `count`), an entity's `alive` and `health`, `party.inside(x)`, block state, and pure functions of these. Reading
  something the runtime can't watch (`player.holds`, `party.near`, `party.random()`) is an error saying so. `chance()`
  there draws at compile time.
- A runtime `{% if %}` where the world can't change afterwards (an item's name, an item a script gives) is an error.
- **Block state**: a lever's `powered` and a door's, trapdoor's or fence gate's `open`. As an attribute it is how the
  block starts (`<lever powered/>`) or a value it follows (`<oak_door open={gate_open}/>`). In code, `lever.powered` reads
  it (players change it too) and `lever.powered = true;` sets it; the last writer wins. An `on:use` handler runs after the block has
  moved. Redstone isn't followed.
- **Containers**: `locked` is a field like `open`. `<chest locked>` can't be opened while it holds; `x.locked = false;`
  opens it, `x.locked` reads it, and a reactive `locked={c}` follows `c` (the last writer wins). Only a container itself has it, not an element holding one:
  give the chest a `ref` and write `box.locked`.
- **Only on the block itself**: `powered`, `open` and `locked` in code need a `ref` or `#id` of the block itself.
  Through a component they are an error, even when its root is that block; a component exposes one with a state the
  block follows: `component coffer(locked: bool) { <chest locked={is_locked}/> pub state is_locked: bool = locked; }`,
  read as `x.is_locked`. Rooms, floors and buildings: `lock_doors()` / `unlock_doors()` (iron doors in their place).

## 10. Randomness and seeds

- `a~b` is a random int (or real, or duration) from `a` to `b` inclusive; `x | y | z` one of the alternatives;
  `chance(p)` true with probability `p`; `{% pick %}` one branch by weight.
- At **compile time** each random expression in the source has one **shuffle bag for the whole map**: its draws, in
  every instance and loop turn, go round all its outcomes before repeating, so five lamps with `3~5` get varied heights.
  Two-outcome expressions (`chance`, `x | y`, a two-branch pick, a two-value range) draw independently. Editing one
  expression may reshuffle its own later draws, nothing else.
- Layout choices are keyed by the element's place in the tree.
- `--seed N` changes every draw; the same sources and seed give the same world, byte for byte.
- At **runtime**, `a~b`, `chance(p)` and `|` (of numbers, bools, enums or text) draw every time they run.
- Precedence: `~` binds tighter than `*`, `|` looser than everything: `2 * 3~5` is `2 * (3~5)`; `(8~15) * 1s` needs
  its parentheses.

## 11. Scripts

### 11.1 Statements and expressions
- Statements: `let x = e;` (`let x: T = e;`), `x = e;`, `x += e;`, `x -= e;`, `if c { } else if d { } else { }`,
  `for i in a..b { }`, `for x in list { }`, `while c { }`, `return e;`, `wait`, `fork`, `parallel`, `emit`, a dialogue
  line, `choose`, a call. `;` ends each.
- `if c { a } else { b }` is also a value; the `else` is required.
- Calls: positional arguments first, then named ones (`sound(bell, "block.bell.use", volume: 2.0)`).
- **Precedence**, loosest first; levels marked "none" don't chain (`a < b < c` is an error):

| Level | Operators | |
|---|---|---|
| 1 | `\|` random choice | `a \| b \| c` is one choice |
| 2 | `..` `..=` | none |
| 3 | `\|\|` | left |
| 4 | `&&` | left |
| 5 | `== != < <= > >=`, `is` | none |
| 6 | `??` | right |
| 7 | `+ -` | left |
| 8 | `* / %` | left |
| 9 | `~` | none |
| 10 | prefix `! -` | |
| 11 | `.name`, `(args)`, postfix `?` | |

- **Evaluation order** is strictly left to right; each name is read when reached; arguments in the order written.
  `&&`, `||`, `??`, `if` and `|` compute only the side they need. `x += f()` is exactly `x = x + f()`.
- A text's `{x}` shows `x` as it is when the line is reached.
- Runtime numbers are the same as compile-time ones (32-bit `int`, hundredths for `real`). Division by zero is an
  error when the compiler computes it; at runtime it gives the left operand.
- `here` is this component's element in the world; `party` is every online player; `player` is section 11.2's.
- `command("...")` runs a raw Minecraft command (its text known when compiled), for what the language has no word for.

### 11.2 Events and handlers
- Bind an element's event to a function: `<lever on:use={pull}/>`. The function may take the element first (a param
  it fits), then any prefix of the event's values: `fn hit(boss: ref Entity, by: ref Entity?, amount: real)`.
- `on name(params) { }` as a member is a handler on the component's root. It hears the root's own events (`on talk`
  in a component rooted in a villager), the events of the elements of its markup, what the components placed there
  `bubble`, and the broadcasts `start` and `join`. It listens to every element of its markup that sends the event,
  except a right-click on a place (an area, a building, a floor, a room): that is noticed only where `on:use` or
  `on:talk` is bound on the place, since a click box over a place would catch every click inside it.
- Every event goes out the same way, built-in or custom (section 11.7): from the element it happened to, through the
  markup of the component that element is written in, past each `on:name={f}`, to that component's `on name` members,
  and out of the component only with `bubble name;`. Nothing stops it before. An element's own event is also the event
  of each component it is the root of: `<npc on:talk={f}/>` hears the villager at `npc`'s root. An element sends a
  built-in event when something listens to it (a binding on it, or an `on` member it reaches); then the bindings
  around it hear it too. An item is used in a hand: its `use` leaves the item component only with `bubble use;`.
- A handler, bound or a member, may take the element the event comes from first (a param it fits), then any prefix of
  the event's values: `on use(lever: ref Prop) { if lever == red { ... } }`. The element is the one in the markup of
  the handler's component that the event comes through.
- A custom event may have a built-in's name (`emit talk;`): it is one more sender of `talk`, and a handler must fit
  every sender that reaches it.
- Events are not declared: a component sends what it `emit`s and what it `bubble`s (`rmlc api` lists them). Binding an
  event the element never sends is an error listing what it does send: the built-in events of its kind (the
  "Sent by" column) and the custom events of its component and of components written inside it. `start` and `join`
  can't be bound.
- Events **start** their handlers and don't wait for them. A started handler runs at once, up to its first wait, then
  the event goes on.

| Event | When | Sent by | `player` |
|---|---|---|---|
| `talk`, `use` | a right-click on the element; `use` on an item component's root item: using the item | entities, places, buildings, props; `use` also items | who clicked |
| `enter`, `leave` | a player comes into / leaves the element's space; checked every 10 ticks | places (areas, rooms, floors), buildings, props | that player |
| `pickup` | a `<pickup>` is taken; goes on outward like an `emit` | a `<pickup>` and what holds it | who took it |
| `hurt(by, amount)` | an entity loses health; checked every 5 ticks, several hits between checks are one | entities | the attacker, if a player |
| `death(by)` | an entity dies | entities | the attacker, if a player |
| `spawn` | a spawner or `spawn_near` makes the entity | entities | none |
| `tick` | every `tick={1s}` of the entity | entities | none |
| `start` | once per world, on the first tick with a player online | `on start` members | none |
| `join(first)` | a player joins the map; `first` on their first join | `on join` members | who joined |
| custom (`emit`) | section 11.7 | its component | maybe (`Player?`) |

- `player` is `Player?` (may be none) in handlers marked none above, in `pub fn`s, custom-event handlers and `when`
  blocks, and anywhere after a wait (the player may have left). There, actions need `player?.x(...)` or a check. A
  function that needs a player takes a `Player` param, passed `player`.
- An entity with a `talk` or `use` handler should be written `ai={false} invulnerable` (else a warning): nothing is
  implied.

### 11.3 Functions and policies
- `fn f(a: int, b: ref Prop) -> int { return a; }`. `pub fn` is callable from outside (`#bell.ring()`, `lamp.light()`).
- A function **can wait** if it contains `wait`, `wait until`, a dialogue line, `choose`, or a call statement of a
  function that can wait (`fork` and `emit` don't count). A function **comes back to itself** if running it can run
  it again before it ends: it calls itself (perhaps through other functions), sets state that wakes a `when` which
  calls it, or emits an event whose handler calls it (`fork` counts here too). Every function, handler and `when`
  block that can wait **must have a policy** (an error otherwise); the policy says what a new call does while one
  runs:

| Policy | A call while one runs | Use for |
|---|---|---|
| `exclusive` | is ignored (a caller waiting for it goes on) | conversations, one-shot sequences |
| `queued` | waits its turn; runs as soon as the running one ends, before that one's caller goes on | announcements |
| `restarting` | stops the running one at once (with what it waits for) and starts over | timers |
| `concurrent` | runs alongside, with its own variables | per-player effects, helpers whose callers decide |

- `on start` needs no policy. A policy on code that neither waits nor comes back to itself is a warning.
- Code that comes back to itself without waiting needs no policy: it follows its policy if it has one, else it is
  `concurrent`. So plain recursion, and a one-shot `when c && !done { done = true; ... }`, need no word.
- An `exclusive` or `queued` function that waits for a call of itself is an error. A function that waits may call
  itself; each call has its own variables.
- A function with a result that comes back to itself can only be `concurrent` (or have no word): an ignored, queued
  or stopped call would have no result to give back. The error shows the chain: "`a` calls `b`, which emits `x`,
  handled by `on x`, which calls `a`".
- Whether code comes back to itself is decided per component, not per placement: a store to one lamp's state counts
  as waking every lamp's `when`.

### 11.4 `when`
- `when c { }` runs its block each time `c` turns true, and on the world's first load if `c` holds then. `/reload`
  doesn't run it again.
- `when v changes { }` runs each time `v` (an `int`, `real`, `bool` or enum) changes; on first load only if it already
  differs from its initial value.
- `c` and `v` are reactive values (section 9's sources); something the runtime can't watch is an error.
- `player` may be none in the block. A block that waits needs a policy.
- Several `when`s woken by one change run in tree order, then source order.

```rml
component beacon() -> Prop {
    <campfire on:use={stoke}/>
    state fuel: int = 0;
    fn stoke() { fuel += 1; }
    when fuel >= 3 { party.say("The beacon blazes."); }
    when fuel changes { party.say("Fuel: {fuel}"); }
}
```

### 11.5 Waiting
- `wait 2s;` waits that long; the duration must be known when compiled (`wait if c { 8s } else { 15s };` chooses
  between known ones). Afterwards the call goes on as the player who started it, if still online.
- `wait until c;` checks `c` now and then every tick until it holds.
- A call of a function that waits waits for it to end.
- `fork f(x);` starts `f` without waiting for it: it runs at once up to its first wait, then the caller goes on.
- `parallel { a(); b(); }` runs each statement as a branch at once and goes on when all have ended. Branches read the
  function's locals but don't change them (a change is lost, with a warning); no `return` in a branch.

### 11.6 Dialogue and choices
- `speaker: "line";` sends the line in chat to players within 32 blocks of the speaker, then waits for it to be read
  (0.5 s plus 25 characters a second, at most 8 s). The speaker is a ref, an `#id`, a local or param holding an
  element, or a quoted name (`"Oswin's Echo": "..."`, spoken from the component's place). The name shown is the
  element's `name`.
- `choose { "Yes" => { ... }, "Only if" if c => stmt, }` shows the options to the call's player as clickable chat
  lines (`rmlc build --choices dialog`: a dialog screen) and waits for an answer:
  - An option whose condition doesn't hold for a player isn't shown to them.
  - Everyone the question was shown to may answer; the first answer counts. The answer is shown to everyone as a
    spoken line of whoever answered.
  - The chosen body runs as the player who answered; after the `choose`, `player` is them (`Player?`).
  - In an `exclusive` or `queued` function (or one such a function waits for), a call while the question is open shows
    it again to the caller. Outside a lock, a newer question to the same player replaces the open one.
  - With no player to ask, or nobody shown it left online, nothing is chosen and the function goes on. There is no
    timeout: write an option for "not now".
  - Option labels are text known when compiled: a string or a `<text>` without `{...}`.

```rml
component well_keeper() {
    <villager ref="nan" name="Nan" ai={false} invulnerable on:talk={talk}/>
    state paid: bool = false;
    exclusive fn talk() {
        nan: "A coin for the well?";
        choose {
            "Here." if party.has(emerald) => {
                party.take(emerald, 1);
                paid = true;
                nan: "Bless you.";
            },
            "No." => { nan: "Suit yourself."; },
        }
    }
}
```

### 11.7 `emit` and `bubble`
- `emit name(values);` sends a custom event from this component. It arrives at the element where the component was
  placed and goes outward through the markup of the component that placed it, running each `on:name={f}` on the way;
  then that component's `on name` members hear it. The component's edge stops it, unless that component says
  `bubble name;`, which passes it on from that component's own placement, and so on. Nothing else stops it: neither
  bindings nor members. Built-in events go out the same way (section 11.2).
- A handler takes the element the event comes from (here the emitting component's placement) or not, then a prefix of
  the emitted values: `on ending(choice: Ending) { }`, `on ending { }` or `on opened(v: ref Prop, n: int) { }`.
- Children given through `children` or a slot belong to whoever wrote them: their events go to the writer's markup,
  not to the component holding them.
- `emit` in a `static` member is an error.

```rml
component valve() -> Prop {
    <lever on:use={turn}/>
    fn turn() { emit opened(1); }
}
component works() {
    <area>
        <valve on:opened={count}/>
        <valve/>
    </area>
    state open: int = 0;
    fn count(v: ref Prop, n: int) { open += n; }
    on opened { party.say("A valve turns."); }
    bubble opened;
}
```

### 11.8 Quests
Quests are std components (`import "std/quests.rml";`): `<quest id title main active>` holding `<step>`s (each with
quoted text and an optional `done={condition}`) and `<reward share>`s of items. Steps run in order; a step with `done`
completes itself when `done` holds while it is active; others by `#q.advance()`. Drive it with `#q.start()`,
`#q.advance()`, `#q.complete()`, `#q.abandon()`; read `#q.started`, `#q.completed`, `#q.running`, `#q.step.active`,
`#q.step.completed`. Events: `on:done`, `on:progress`, `on:started`, `on:abandoned` on the quest, `on:completed` on a
step. Every player gets a quest journal on their first join. Full list: `rmlc api`.

```rml
import "std/quests.rml";

component pip() {
    <villager ref="pip" name="Pip" baby ai={false} invulnerable on:talk={talk}>
        <quest id="biscuit" title="Where's Biscuit?">
            <step ref="find">"Find Pip's cat."</step>
            <step ref="home" done={party.has(cod)}>"Bring Pip a fish for it."</step>
            <reward share="each"><emerald count={3}/></reward>
        </quest>
    </villager>
    exclusive fn talk() {
        if !#biscuit.started {
            pip: "Have you seen my cat?";
            #biscuit.start();
        }
    }
}
```

### 11.9 Items
- An **item component** is a component whose root is a vanilla item: `<honey_bottle name="Lamp Oil" consumable={false}>`
  with `<lore>"..."</lore>` lines. Use `-> Item` when the root's name is also a block (`lantern`).
- **Items as the game sees them**: `party.has(honey_bottle)` counts every honey bottle, item components made of one
  included; `party.has(lamp_oil)` counts lamp oil and every item component built on it (`component fine_oil() {
  <lamp_oil/> }`); `honey_bottle.vanilla` counts only plain honey bottles (an error on an item component). The same
  for `count`, `holds` and `take`.
- Item attributes: `count`, `name` (not italic), `rarity`, `glint`, `stack` (1 to 99), `consumable={false}` (can't be
  eaten or drunk), `equippable={false}` (can't be worn), `bound` (can't be dropped, kept on death); a `<written_book
  title author>` holds `<page>`s.
- An item whose root has `on:use={f}` is **usable**: right-clicking it runs `f` (once a second at most).
- `player.has/count/holds/take(item)`, `party.has/count/take(item)` go by item type; `take` is all or nothing and
  returns whether it took. `give(x, n)` takes an item type or an item element (`<journal_page n={2}/>`), built when
  compiled. `count` arguments must be known when compiled.
- An item component's `state` is per component instance (shared by every stack of it), not per stack.
- Items in the world: in a container's children, an entity's `<drop share>`, a `<pickup share>` (right-click to take),
  a `<reward>`, a villager's `<trade>` (`<trade><emerald count={2} slot="cost"/><iron_sword slot="result"/></trade>`;
  a vanilla cost takes item components made of it too; an item component as cost takes only its own stacks: the
  game's trade costs match exactly).

### 11.10 Entities
- An entity element (`<villager>`, `<zombie>`) is placed once with the world. Attributes: `name`, `max_health`, `ai`,
  `invulnerable`, `dormant` (still and unhurtable until `wake()`), `bossbar` (a `BarColour`), `profession` (a
  `Profession`), `effects={[effect("speed")]}`, `tick={1s}`, equipment as slot children (`<iron_sword
  slot="mainhand"/>`), `<drop share>`, `<trade>`: `rmlc api`.
- In code: `boss.health`, `boss.alive`, `boss.wake()`, `boss.teleport_to(x)`, `boss.look_at(x)`, `boss.effect(...)`,
  `boss.set_max_health(n)`, `boss.show_name(text)`, `boss.remove_riders()`.
- `<spawner respawn={30s} leash={16} trigger="near">` holds one entity element per mob (a slot); a dead mob is made
  again in its slot after `respawn`. There is no `count`: write several children or a `{% for %}`.
- **Floating text** is a `<text_display>`: `text` (styled text), `billboard` (a `Billboard`: `center`, the default,
  faces whoever looks), `background={false}` (no plate), `see_through` (shows through blocks), `scale`, `shown`.
  These are a text display's only; its text and the rest follow the state like any entity's settings
  (`shown={seen}`).
- **An entity among an entity's children rides it**: it moves with it. Only a `<text_display>` can ride yet, and a
  rider takes no handlers: `<husk on:death={fade}><text_display text="Agnes" shown={seen}/></husk>` names a mob that
  is invisible (whose own name the game hides). A mob that dies leaves its riders standing: `fn fade(m: ref Entity) {
  m.remove_riders(); }`. A reactive `{% if %}` or spawner that removes the mob removes them too.
- `spawn_near(here, <zombie/>)` makes an entity at runtime (it fires `spawn`).
- An entity that a spawner or `spawn_near` makes many of can be named only in its own handlers (through the handler's
  element param).

### 11.11 Text
- `party.say(t)`, `party.title(t, subtitle: s)`, `player.tell(t)`, `player.actionbar(t)`.
- **Styled text** is a `<text>` element: `<text><gold>"Quest: "</gold>{title}</text>`. Inside: strings, `{values}`,
  the sixteen colours (`<gold>`, `<gray>`, `<dark_red>`...), `<b> <i> <u> <s>`, `<hover text={...}>`, `<click
  run|url|copy|suggest="...">`, and `{% if %}`/`{% for %}`/`{% pick %}`. A runtime number in a click value is an
  error. Raw Minecraft strings (`command`, a book's `title`) take plain text only.

## 12. The runtime's limits

Unsupported runtime code is a **build warning**, and the statement is left out of the map (an `if` with it, its
branches too). Read `rmlc build`'s warnings.
- State types: `int`, `real`, `bool`, enums. No `text`, list or optional state.
- Passing `text` to a function isn't supported (so std's `quest.hint` does nothing); text in a local `let` of
  constant text is fine.
- Lists at runtime only as a `for` over `T.all` or `x.children` (unrolled when compiled). No other runtime list.
- Optional values at runtime: numbers, bools, enums, entities and `player`; no optional text, elements or lists, no
  optional function results or handler params.
- Durations, `count`s and `volume`/`pitch` known when compiled.
- `choose` labels known when compiled.
- Changing a local inside `parallel` is lost.
- Order: calls due in the same tick run in no promised order; calls ready at once run oldest first.
- "On load" means once, when the world first loads: initial state is set, `when`s that hold run, `on start` runs on
  the first tick with a player. `/reload` keeps state and runs none of them again.
- A loop without a wait runs within one tick (the game stops a function after 65 536 commands).
- Declared but doing nothing yet (a warning where used, or no effect): `cutscene { }`, `camera`, `party.fade_out/
  fade_in`, `Entity.swing()`, `Entity.walk_to` (teleports), `loot=` on containers, `quest.hint`, `test` declarations
  and `sim`/`assert`.

## 13. Errors and warnings

Each diagnostic gives `file:line:col`, the source line with a marker, and notes that say what is allowed and how to fix
it. **Errors** stop the build; **warnings** don't, but each one is something that won't work as written.

What an author meets most:
- A **placeholder**: an unknown tag or property that isn't a near-miss of a known name is a warning ("not defined yet:
  treated as a placeholder"). A placeholder property does nothing; a placeholder tag is a marker in the world with its
  children packed beside it. A tag or attribute one letter off a known one is an error with "did you mean".
- "can't go here": a child whose kind its parent doesn't take; the note lists what is allowed.
- "`x` may be none": an action on an optional (section 4); the notes give `x?`, `x ?? d` and a check.
- "can wait, so it may be started again while it runs: say what happens then": add a policy (section 11.3).
- "is markup to place, so it has no ...": a blueprint used as an instance; put a `ref` on the placed element.
- "only known at runtime": `T.all`, state or a runtime value where the compiler needs a value now.
- "places itself": a component with the name of the vanilla id it wraps; rename it.
- Build errors: an area too short (with the missing length), a placement nothing reads, an unknown spot, a road that
  runs into itself (a `self_intersection.png` is written to the output folder), a landform too steep for the road.
- "isn't supported at runtime yet" (build warning): section 12.
