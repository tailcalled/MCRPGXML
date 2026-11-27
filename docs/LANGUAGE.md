# The language (design draft, revision 2)

Status: **draft for discussion**, written alongside the example adventure in
`examples/lamplighter/` (`map.rml` is the root). The example is the real spec for now: where
this doc and the example disagree, that's a bug. Working file extension: `.rml`.

Revision 2 (2026-11-28) follows the user's review of revision 1; see §14 for the decision log.

## 1. Goals

- **Compositional.** A map is a tree of components. A component is a function from typed params
  (including child elements) to markup. At the bottom are a few native primitives and
  compile-time `build` functions. Built-in components are written the same way as user ones.
- **Markup is only for things physically in the world.** Components, params, quests, items,
  palettes, dialogue and logic are script.
- **No coordinates, few references.** Where something is comes from where it sits in the tree
  (flow layout). References are local (`ref`) by default; global ones are explicit (`#id`).
- **The generator fills in the details**: seeded procedural code does the blocks.
- **Easy for an LLM**: one way to do each thing, typed, strict, with errors that list what's allowed.
- **Deterministic**: sources + seed => identical world. Random choices are keyed by tree path.

### Kept from HTML/CSS/Vue/Jinja, and dropped

| Kept | Dropped / changed |
|---|---|
| Nested tags, checked like content models | Namespaces, DTDs, CDATA, entities, mixed text content |
| Inherited properties (like CSS `color`) | Selectors, specificity, cascade order |
| Classes, as `style={...}` bundles applied explicitly | Rules that match elements from elsewhere |
| Flow layout: position from order and nesting | Absolute positioning |
| Variables, `calc()`, functions, `if` | ...as bolt-ons: there is one typed expression language |
| Custom elements with named slots (`slot="head"`) | Shadow DOM |
| JSX-style attributes: `"text"` or `{expr}` | Unquoted attribute values |
| Vue: markup first, then the script; `emits` declarations | `v-` directives, event attributes in markup |
| Jinja `{% for %}` / `{% if %}` in markup | Template inheritance, filters, macros (components cover those) |
| DOM-style bubbling, but stopped at component boundaries | Capture phase, `stopPropagation` |

## 2. Files and lexical rules

A file is script: a sequence of declarations (§5). Markup appears as the body of a component
and as element values inside expressions (`reward: [<emerald count={3}/>]`).

- Comments are C-style everywhere, including between markup elements: `// line` and `/* block */`.
- Statements and declarations end with `;`. Blocks are `{ ... }`.
- `import "lib/lamplight.rml";` brings in everything that file declares. Order doesn't matter,
  and files may import each other. The program is the set of files reachable from the root file.
- Identifiers are `snake_case`, and declared types are `PascalCase`.
- Strings are `"..."`. They may span lines; in `text` values, runs of whitespace collapse to one
  space. `{expr}` inside a string interpolates; `\{`, `\"`, `\\` escape. `r"..."` is a raw string.

## 3. Types

Everything is typed: params, state, function signatures, events and record fields. Local `let`
bindings may leave the type out when it is obvious from the value (as in Rust).

| Type | Values |
|---|---|
| `int`, `bool`, `text` | `3`, `true`, `"hi"`. Runtime ints are 32-bit (scoreboards). |
| `float` | `0.5`. Compile time only; runtime code can't hold floats, but a float computed at compile time can be used. |
| `duration` | `2s`, `10t` (ticks), `rand(8, 15) * 1s` |
| `Size` | `7x7`, `31x23` (width x depth) |
| Minecraft ids: `Block`, `ItemType`, `EntityType`, `Sound`, `Particle` | String literals, checked against the 26.3 registries: `"soul_lantern"`, `"lantern[hanging=true]"` |
| enums | `enum Ending { beacon, bell }`; written as string literals: `"beacon"` |
| `[T]`, `T?`, `A \| B` | Lists, optionals (`none`), unions |
| Element kinds | `Map`, `Area`, `Site`, `Building`, `Floor`, `Room`, `Prop`, `Entity`, `Item`, ... |
| Declared things | `ItemType` (declared items), `Palette`, `Style`, quests, component instances (via `ref`/`#id`) |

**String literals adapt to the expected type**: where an enum, block, item, entity type, sound or
particle is expected, a string literal is checked as one. This is the only implicit conversion.

**Element kinds are the content model.** `<floor>` has `children: [Room]`, so putting a `<chest>`
directly in a floor is a type error that says what a floor accepts. A component's kind is the kind
of its outermost element, so `component workshop() { <room>...</room> }` is a `Room` and fits
anywhere a room does. A component without markup (only a `build` function) states its kind: `-> Prop`.

## 4. Markup

```
<chest id="oswins_chest" at="corner" locked>
    <oswins_lantern/>
    <journal_page n={1} text="The fog came in off the sea tonight..."/>
</chest>
```

- Attribute values are `"string"` or `{expression}`. A bare attribute (`locked`) means `{true}`.
- **No text content.** Text is always a `text`-typed attribute (`text=`, `name=`, `notices=`).
  So comments can't clash with prose, and parsing stays trivial.
- **Children** go to the component's `children` param, or to the param named by `slot="..."`:
  `<gray_stained_glass slot="head"/>` inside a `<zombie>` is its helmet. In the component's own
  markup, `{children}` (or `{head}`) places them. This is the HTML custom-element slot model.
- **Vanilla things are elements.** Item, block and entity ids work as tags (`<bread count={3}/>`,
  `<hay_block/>`, `<witch/>`), resolved by what the slot expects: in an item slot `<chest/>` is
  the item, in a room it is the block. If a name is still ambiguous (`armor_stand` is an item and
  an entity), the error suggests the explicit form: `<item id="armor_stand"/>`, `<entity id="..."/>`, `<block id="..."/>`.
  Declared items (`item oswins_lantern {...}`) become elements the same way.
- **There is no NPC/mob distinction.** Entities are entities. An "NPC" is an entity with a
  `name`, `ai={false}`, and a `talk` handler; a "mob" is one in a `<spawner>`.
- `<template prop={value}>...</template>` is a fragment: it adds nothing to the world and only
  sets inherited properties for its children.
- Templating is Jinja-style and runs at compile time:
  `{% for i in 2..=floors %} ... {% endfor %}`, `{% if c %} ... {% elif d %} ... {% else %} ... {% endif %}`.
  `<pick>` places exactly one of its children, chosen by seed.
- `ref="name"` names an element for this component's script. `id="name"` names it globally
  (see §7). `ref` and `id` on a component use refer to that component instance.

## 5. Declarations

| Declaration | Example |
|---|---|
| `component name(params) { <markup/> decls... }` | the building block (below) |
| `state name: T = value;` | runtime state, top-level (global) or in a component (per instance) |
| `inherit property name: T = default;` | a new inherited property (§6) |
| `item name { base: ..., title: ..., lore: [...] }` | a custom item, usable as `<name/>` |
| `palette name extends other { role: "block", ... }` | block roles |
| `style name { prop: value, ... }` | a property bundle |
| `quest name { title: ..., steps: {...}, reward: [...] }` | a quest (global, one shared log) |
| `enum Name { a, b }` | an enum type |

Inside a component, after its markup:

| Member | Meaning |
|---|---|
| `state x: T = v;` | per-instance runtime state |
| `fn f(args) -> T { }` | a private function |
| `pub fn f(args) { }` | callable from outside: `lighthouse.light_beacon()` |
| `on ref.event { }` | handles an event from one element of this component's markup |
| `on event { }` | handles an event bubbling up from anywhere in this component's markup |
| `emits event(T);` | lets an event bubble out of the component (§9) |
| `fn build(box: Box) { }` | compile-time block generation (§10) |

Params with defaults are optional. Defaults may be random (`height: int = rand(3, 5)`) and are
then picked once per placed instance.

## 6. Properties

An attribute on an element is one of three things:

- **A param** of that component, local to it (like a function argument).
- **An inherited property**, declared once (`inherit property gloom: float = 0.0;`; the standard
  library declares `palette`, `wear`, `moss`, `light`, `clutter`, `biome`, `time`...). Setting it
  on any element sets it for the whole subtree, *including inside the components used there*
  (dynamic scope), until something closer sets it again. Components read it by name (`wear`).
  This is the mixin mechanism: the lamp doesn't know it's in a ruin, but it reads `wear` and loses its cap.
- **A placement property** (`side`, `at`, `along`, `facing`, `weight`, `length`, `approach`,
  `when`, `ref`, `id`, `slot`, `style`): read by the parent's layout or by the compiler, and
  allowed on any element, including component uses.

`style={ruined}` / `style={[ruined, coastal]}` applies a bundle where it is written; attributes on
the element win, and later styles win over earlier ones. `palette={fen_stilts}` sets the palette;
components ask for roles (`palette.wall`), never block ids.

## 7. Names

- **Definitions** (components, items, palettes, styles, properties, quests, enums, top-level
  state) are global once imported. Collisions are errors.
- **`ref` names are lexical**: visible only to the script of the component whose markup they're
  in. Two instances of one component never see each other's refs, so duplicates are fine.
- **`#id` names are global and unique**: `id="pips_house"` anywhere, `#pips_house` from any
  script. A component that sets an `id` inside itself can be placed only once (a second use is an
  error naming both places). Use `#` for the few true singletons (Mira, the east gate, the village square).

## 8. Layout

Two passes, like CSS: children report a footprint (measure, bottom-up), then parents place them
(arrange, top-down). Everything is seeded by tree path.

- **`<map>`**'s children are **areas**, placed one after another along a winding route that
  never crosses itself. Everything off the route is filled with the inherited `edge` terrain
  (`mountains`, `sea_cliffs`, `bog`). That keeps the map linear without invisible walls.
- **Roads are implied** between consecutive areas; `approach="boardwalk"` on an area styles the
  road leading into it. A stretch of road with things on it is just a small `<area>`.
- **`<area>`** has terrain properties (`biome`, `relief`, `water`, `trees`, `underground`...).
  Its children are placed **in order along its stretch**, each with `side="left|right|on|across"`.
  Neighbouring areas blend their terrain. Sites that don't fit are an error saying how much is
  missing, never a silent overlap.
- **`<branch>`** hangs a side path off its parent; it is how dungeons get side rooms and how
  optional areas exist without breaking the linear route.
- **`<village>`** packs its children around its first child (the square), biggest first. Streets
  are generated between them, and buildings face the nearest street.
- **Buildings** stack their `<floor>` children (the number of floors is the number of children).
  A floor splits its footprint into its rooms by `weight`. Stairs, doors and windows are generated.
- **Rooms** place things by semantic anchors: `at="wall|corner|center|edge|behind|door"`,
  `facing="door|center|road"`. Kinds of room (workshop, bedroom) are components that wrap `<room>`.
- **No spatial constraints between distant elements** ("visible from the village"): that would
  need a global solver (user, 2026-11-27).

## 9. State, events, reactivity

- **State.** Top-level `state` is global. Component `state` is per instance (each wayshrine has
  its own `burning`). For an entity inside a `<spawner>`, handlers run per spawned entity. All
  state is shared by the whole party.
- **Element events**: `talk`, `use`, `enter`, `leave`, `spawn`, `hurt`, `death`, `tick(duration)`.
  `start` is broadcast to every component that handles it. Quest steps have events too:
  `on the_road_dark.lantern.done { ... }`. Custom events: `emit name(value);`.
- **Bubbling stops at component boundaries.** Inside a component's markup, events bubble freely
  up to its root (`on turned` in the Underdelve catches all three valves). An event leaves the
  component only if the component declares `emits name;`, and then it continues from where the
  component was placed.
- **Slotted children belong to their author.** Elements passed in as children are part of the
  *outer* component's markup. Their events bubble through the outer component, not through the
  component that hosts the slot. (The shades inside `<valve_chamber>` report to the Underdelve.)
- **Reactive attributes.** If an attribute expression reads runtime state
  (`gloom={if cleansed { 0.0 } else { 1.0 }}`, `lit={burning}`, `flooded={!drained}`,
  `when={biscuit.started}`), the subtree is **reactive**. The compiler builds it once per possible
  value and swaps the blocks or entities when the state changes. To keep this tractable:
  - only state with a few values (bools, enums, small int ranges) can drive it;
  - terrain *shape* is never reactive; decor, light, water, blocks inside sites, entities and spawners can be;
  - the compiler reports each swap's size and errors over a budget.
  This is the most ambitious part of the design; how to do the swaps cheaply needs research (§13).

## 10. The script language

Imperative and event-driven, C-family syntax, with explicit semicolons. One language, two ways to run:

- **Compile time (static):** `build(box: Box)` places blocks in the component's own box (local
  coordinates, origin at the bottom centre). Attribute expressions, defaults and `{% %}` blocks are
  static too. `rand`, `pick` and `chance` are seeded by tree path.
- **Runtime:** handlers and functions compile to mcfunction. `int`/`bool` state becomes
  scoreboards, entities become tags and selectors, and text becomes JSON text components.
  `wait 2s;`, `wait until cond;` and loops with waits compile to scheduled state machines.
- A function that uses neither static-only features (`box`, floats, lists) nor runtime-only ones
  (`player`, `wait`, entities) can be used in both. The checker infers each function's mode and
  errors on a mix.

Statements: `let x = e;`, assignment (`=`, `+=`, `-=`), `if / else if / else`, `for x in a..b`
(`..=` inclusive), `while`, `return`, `wait`, `emit`, `fork f();` (start without waiting),
`parallel { a; b; }` (run statements together, continue when all finish), and calls with
positional then named arguments (`sound(here, "block.bell.use", volume: 6.0)`).
`if` is also an expression: `if c { a } else { b }`. Operators: `+ - * / %`, `== != < <= > >=`, `! && ||`.

**Dialogue is ordinary code:**
- `speaker: "line";` shows a line from that speaker to nearby players, then waits until it's read.
  The speaker is a ref (`mira`), a global id (`#bram`), or a quoted name with no body
  (`"Oswin's Echo"`), so conversations between several NPCs are just several lines.
- `choose { "Option" => stmt, "Other" if cond => { ... }, }` offers clickable options to the
  player who started the conversation, and waits for a choice.

Context values: `here` (this component's position), `player` (who caused the current event),
`party` (all players). Escape hatch: `command("raw mcfunction");`, runtime only, flagged in the compile report.

## 11. Multiplayer

The party shares one world state: quest progress, flags and opened doors are global. Inventories,
positions and health are per player. Code always says whom it means:

- `player.has(x)`, `player.holds(x)`, `player.take(x, n)`: the player who caused the event.
- `party.has(x)`: any player has it. `party.count(x)`: the party's combined total.
  `party.take(x, n)`: taken from across inventories. `party.say`, `party.title`, `party.checkpoint`...
- Quest rewards: `reward_to: "each"` (everyone gets a copy, the default) or `"one"` (whoever completes it).

## 12. Cinematics (aspirational)

The goal is simple cutscenes written as ordinary script: `cutscene { ... }` locks the players,
runs its body, and restores them afterwards. Inside it: `camera.fly(from: #a, to: #b, over: 6s)`,
`camera.look_at(x)`, `npc.walk_to(#place)`, `npc.look_at(x)`, dialogue lines, `parallel { }`.
Places are always elements (`#village_square`), never coordinates. Feasibility in vanilla 26.3
was researched in `docs/research/rpg-runtime.md`: camera moves, walking (teleport-driven), gestures and fades look doable; steering mob AI and letterboxing are not. The API will shrink to what the in-game tests confirm.

## 13. Compiler and tooling (planned)

Pipeline: parse files → resolve imports and names → type-check → expand components (params,
inherited properties, seeded picks, `{% %}`) → layout → realize blocks (including reactive
variants) → compile runtime script → write the world folder and datapack.

LLM-facing commands:
- `check`: parse and type-check, reporting all errors at once.
- `render`: a top-down map PNG plus a 3D view per site, so a model can see what it made.
- `explain <path>`: the expanded tree under an element, and for each property where its value
  came from (param, style, which ancestor, which random pick). Like devtools' "computed styles".

## 14. Decision log

2026-11-27 (user): deterministic compiler, no LLM at runtime; a linear adventure in adventure mode
(designed around linearity, not forced); no spatial constraints between distant elements;
components all the way down, with built-ins mostly generated by scripts; event-driven imperative
scripts compiling to mcfunction or running statically; multiplayer with shared quest state.

2026-11-28 (user review of revision 1):
- Markup only for world content; components, params, quests etc. are script.
- Typed, consistently: params and script alike. Explicit semicolons. C-style comments everywhere.
- Equipment and trades as slotted item elements (`<gray_stained_glass slot="head"/>`).
- No unquoted attribute values. No `<with>`: `<template>` sets properties. No `floors=` count.
- No NPC/mob split. Component kinds inferred from the outermost element.
- Speakers are explicit, so dialogues can have several NPCs. Quests are top-level.
- No `max_players`. `import` is script syntax. No `<journey>`/`<stage>`/`<road>`: a map is a list of areas, with roads implied.
- Jinja-style `{% for %}`/`{% if %}`. No `purpose=`: room kinds are components wrapping `<room>`.
- Names: lexical `ref` by default, `#id` for global unique ids.
- Multiplayer items: explicit `player.` vs `party.` (combined counts); rewards per player by default, case by case.
- Events bubble within a component, leave only through `emits`, and slotted children bubble to their author.

Not yet decided, in rough priority order:
Research results: `docs/research/rpg-runtime.md` (2026-11-28; several points still unverified in-game,
with a test list at the end). In short:
1. **Reactive swaps: doable.** One structure template per chunk per state, holding only the changed
   blocks, placed with `/place template` when the chunk loads. No registry content, no forceload.
   Needs a timing test.
2. **Dialogue UI: easy.** Inline `/dialog show` (no registry, no warning) with buttons that run
   `/trigger`. Still to decide: who may answer a `choose` (draft: the player who started it; others' screens close).
3. **Cinematics: mostly doable.** A spectator camera on a smoothly moved display entity, NPCs
   moved by teleport (mannequins or no-AI mobs), `/swing`, `/rotate`, `/damage`, and fades via
   effects, titles or a camera-overlay helmet. Not feasible: steering real mob AI, letterboxing.
   Staged fights would have to be teleport-puppetry.
4. **Fog: partly.** Fog colour, sky, particles and music can change per area by switching vanilla
   biomes at runtime (`/fillbiome`, e.g. `pale_garden` for the Murk). Fog *distance* can't change
   without registry content; darkness/blindness plus particles stand in for thick fog.
5. **Failure and death**: draft: respawn at the last checkpoint; an encounter resets when everyone
   in it is dead or gone; bosses heal on reset.
6. **The primitive set.** The example uses many standard components (`<grove>`, `<hall>`,
   `<stilt_hut>`...). Deliberately unspecified for now; many will end up in the adventure's own library.
7. **Name and extension**: `.rml` was picked when files were markup; they're now mostly script.
8. **Scale**: about 600 to 800 blocks of route for 60 to 90 minutes of play.
