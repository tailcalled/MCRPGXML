# The language (design draft)

Status: **draft for discussion**, written alongside the example adventure in
`examples/lamplighter/`. The example is the real spec for now: where this doc and the example
disagree, that's a bug to discuss. Working name for source files: `.rml` (RPG markup language).

## 1. Goals

- **Compositional.** A map is a tree of components. A component is a function from
  (params, children, inherited properties) to a subtree of smaller components. At the bottom are
  a few primitives (`<box>`, `<fill>`, `<block>`, `<entity>`...) and compile-time `build` scripts.
  Built-in components are written the same way user components are.
- **No coordinates, few references.** Where something is comes from where it sits in the tree
  (flow layout), like HTML. Things refer to each other by name only when they must, and names
  are looked up outward through the enclosing elements.
- **The generator fills in the details.** Source says *what* and *roughly how* ("a ruined
  two-floor house with a workshop"); seeded procedural code does the blocks.
- **Easy for an LLM.** One way to do each thing, strict syntax, errors that list what's allowed.
- **Deterministic.** Sources + seed => identical world. Each random choice is keyed by the
  element's path, so editing one element doesn't reroll the rest.

### Kept from HTML/CSS/Vue, and dropped

| Kept | Dropped / changed |
|---|---|
| Nested tags; content models (`<td>` only in `<tr>`) | Namespaces, DTDs, CDATA, entities (`&lt;`), processing instructions |
| Inherited properties (like `color`) flowing down the tree | Selectors, specificity, cascade order |
| Classes, as `style=` bundles applied explicitly | Rules that match elements from elsewhere in the file |
| Flow layout: position comes from order and nesting | Absolute positioning, `z-index`-style escape hatches |
| CSS variables, `calc()`, functions | ...as bolt-ons: expressions `{...}` are native everywhere |
| Custom components with slots (Vue/web components) | Shadow DOM; `v-bind`/`v-model` zoo |
| Vue single-file components: markup first, `<script>` below | Inline JS everywhere; script lives below the markup |
| Event handlers bound by name (`on:talk=fn`) | Arbitrary code inside attributes |
| DOM-style event bubbling | Capture phase, `preventDefault` vs `stopPropagation` subtleties |

## 2. Syntax

A file is a sequence of elements. The syntax looks like XML, but it's smaller and stricter:

- Elements: `<name attr=value ...>children</name>` or `<name .../>`. The closing tag must repeat the name.
- Identifiers are `snake_case` everywhere: tags, attributes, names, script variables. (Minecraft ids
  are snake_case too, so `oak_planks` needs no quoting.) The one exception is event bindings, `on:event`.
- Comments: `<!-- ... -->` between elements; `//` inside `<script>`.
- **Attribute values** have no quotes unless they need them:
  | Form | Example | Meaning |
  |---|---|---|
  | bare token | `12`, `0.5`, `oak`, `9x11`, `2s`, `villager:plains:librarian`, `has(fen_glass)` | One token with no spaces. The attribute's declared type decides how it is parsed. |
  | flag | `<chest locked>` | Boolean true. |
  | string | `"Oswin's Lantern"` | Text. Needed for spaces or `/`, `>`, `=`. |
  | random range | `3~5`, `0.2~0.6` | One seeded pick in the range, inclusive, chosen per placed instance. |
  | random choice | `oak\|birch`, `"Agnes"\|"Hob"` | One seeded pick from the options. |
  | list | `[emerald*2 shield]` | Space-separated; `item*n` is a stack. |
  | expression | `{floors + 1}`, `{if cleansed then 0 else 1}` | Compile-time expression (or reactive, see §8). |
- **Text** (mixed content) is allowed only inside text elements: `<say>`, `<option>`, `<page>`,
  `<lore>`, `<notice>`, `<step>`, `<title>`, and in item-building components that pass it on
  through `<slot/>`. Whitespace is collapsed. Inline formatting: `<b>`, `<i>`, `<c color=gold>`.
  `{name}` interpolates a value. Escapes: `\<`, `\{`, `\\`. That's all.
- `<script>` content is raw text up to `</script>`, parsed by the script grammar (§9).
- Unknown elements and unknown attributes are errors, with a "did you mean".

## 3. Kinds and content models

Every element has a **kind**, and each kind accepts certain child kinds. Kinds stack up roughly by scale:

```
map ─ journey ─ stage / road ─ site ─ building ─ floor ─ room ─ prop / container ─ item
                                 └── actor (npc, mob, spawner) can appear in stage, site, room, floor
logic (quest, dialogue, shop, script) can appear in any element, and refers to its parent for place
```

A component declares its kind (`<component name=wayshrine kind=site>`), and its template's root
must have a compatible kind. So the compiler can check where a component is used before expanding
it, and an error can say: "`<wayshrine>` is a site; a `<room>` accepts props, containers, actors."

**Logic takes its place from its parent.** `on:enter` on a room means "when a player enters this
room". `checkpoint(here)` in a wayshrine means "at this shrine". A quest inside an NPC belongs to
that NPC. This is what removes coordinates and most references from the source.

## 4. Properties

Every attribute is a property. There are two kinds:

- **Params** are declared by a component (`<param name=height type=int default=3~5/>`) and are
  visible only inside that component's template and script (lexical, like function arguments).
- **Inherited properties** are declared once, globally (`<property name=gloom ... inherit/>`), and the
  standard library declares many (`palette`, `wear`, `moss`, `light`, `clutter`, `time`, `biome`...).
  Setting one on any element sets it for the whole subtree, *including inside the components used
  there* (dynamic scope), until something closer sets it again. This is how a `ruined` wrapper
  makes every house, wall and lamp inside it ruined, without them knowing about each other.
  It is the "mixin" mechanism: a component reads `wear` and adapts; whoever places it decides the wear.

Non-inherited properties that aren't params (`side`, `at`, `size`, `name`, `when`, `on:*`) are
**placement properties**: the parent's layout reads them.

Helpers:
- `<with prop=value ...>children</with>` sets inherited properties without adding anything spatial.
- `<style name=ruined wear=0.85 moss=0.5/>` defines a bundle, applied with `style=ruined` or
  `style=[ruined coastal]`. Attributes written on the element win over the style; later styles in
  the list win over earlier ones. No selectors: a style applies only where it is written.
- `<palette name=... wall=... roof=...  extends=...>` is a bundle of block roles. Components ask for
  `palette.wall`, never a block id, so a palette swap reskins everything below it.

## 5. Components and templating

```
<component name=valve_chamber kind=room>
  <param name=valve type=int/>
  <param name=locked_by type=item_type default=none/>
  <template> ...markup... <slot/> ... </template>
  <script> ...state, handlers, functions... </script>
</component>
```

- Using it: `<valve_chamber valve=3 locked_by=sluice_key><murk_shade count=3/></valve_chamber>`.
- `<slot/>` is where the user's children go. Named slots: `<slot name=roof/>`, filled by children
  with `slot=roof`.
- A component may have only a `<script>` with a `build` function (no template): a generated prop.
- Templating elements (compile time, no spatial meaning):
  `<if test={...}>` / `<else>`, `<for var=i in={2..floors}>`, `<repeat n=4~6>`,
  `<pick>` (one child, seeded), `<with>`.
- Template expressions: numbers, text, booleans, arithmetic, comparisons, `and/or/not`,
  `if a then b else c`, ranges `a..b` (for iteration; `a~b` is the random range), property and
  param names, dotted palette roles, and pure standard functions (`min`, `max`, `clamp`, `len`...).

## 6. Names, imports, files

- `<import from="lib/lamplight.rml"/>` brings in everything a file defines. A library file has no
  `<map>`. Exactly one file, the one you pass to the compiler, has the `<map>`.
- **Definitions** (components, item types, palettes, styles, properties) are global once imported.
  Collisions are errors. Namespacing can come later if libraries grow.
- **Instance names** (`name=fen_shrine`, `name=biscuit` on a quest, dialogue names) are looked up
  **outward through the placed tree**: start at the element that uses the name, go to its parent,
  and search that parent's subtree. The first ancestor whose subtree contains exactly one match wins;
  two matches at the same level is an "ambiguous name" error. So `mira` can say `unlock(oswins_chest)`,
  and Biscuit the cat can be sent `to: pips_house` without either knowing the village layout.
  (See open question 3.)

## 7. Layout

Layout is a two-pass flow, like CSS: children report a footprint (measure, bottom-up), then
parents place them (arrange, top-down). All of it is seeded by tree path.

- **`<journey>`** places its stages and roads one after another along a winding spine. The spine
  turns but never crosses itself. Everything off the spine is filled with the inherited `edge`
  terrain (`mountains`, `sea_cliffs`, `bog`...). That's what makes the map linear without invisible
  walls. Neighbouring stages blend their terrain over the road between them.
- **`<stage>`** is one stretch of the spine with its own terrain properties (`biome`, `relief`,
  `water`, `trees`, `underground`...). Its children are placed **in order along its stretch**,
  each with `side=left|right|on|across`. Sites that don't fit are an error that says how much is
  missing, not a silent overlap.
- **`<branch>`** hangs a side path off a site (`side`, `depth`); it is how dungeons get side
  rooms and how optional areas exist without breaking the linear spine.
- **`<village>`** packs its children around its first child (the square), biggest first. Streets
  are generated between them, and buildings face the nearest street.
- **Buildings** stack `<floor>`s; a floor splits its footprint into `<room>`s by `size` weight.
  Stairs, doors and windows are generated.
- **Rooms** place props by semantic anchors: `at=wall|corner|center|edge|door|behind_counter...`,
  `facing=door|center|road`.
- **No spatial constraints between distant elements** ("visible from the village"): that needs a
  global solver and was rejected (user, 2026-11-27).

## 8. State, events, and reactivity (runtime)

- **State** is declared in scripts: `state burning = lit`. It is runtime, shared by all players,
  and **per component instance**: every wayshrine has its own `burning`. Root (`<map>`) state is global.
  In an `actor` component, state belongs to each spawned entity.
- **Events.** Built-in: `start`, `talk`, `use`, `enter`, `leave`, `spawn`, `wake`, `hurt`,
  `death`, `every <duration>`. Custom: `emit name` / `emit name(value)`.
  Events **bubble** up the placed tree: the wayshrine emits `lit`, the stage handles it (lifts its
  gloom), the map handles it too (counts lamps). A handler can call `stop()` to end the bubbling.
- **Binding.** `on:use=try_light` on an element in a template calls `try_light` in the script of
  the component whose template that is (as in Vue). `on lit { ... }` in a script handles an event
  arriving at the component from below.
- **Conditions in markup** are the only inline logic: `when=`, `done_when=`, `open_when=` take a
  condition: state names, quest steps (`the_road_dark.lantern`), `has(item)`, `count(item)`,
  comparisons, `and/or/not`. Anything more belongs in the script.
- **Reactive properties.** If an attribute expression mentions runtime state
  (`gloom={if cleansed then 0 else 1}`, `lit={burning}`, `flooded={not drained}`), that subtree is
  **reactive**. The compiler builds it once per possible value and emits the difference as a block
  swap that runs when the state changes. Rules that keep this tractable:
  - Only state with a few values (bools, small enums, small int ranges) can drive reactivity.
  - Terrain *shape* is never reactive. Decor, light, water, blocks inside a site, and spawners
    (`when=`) can be.
  - The compiler reports the size of each reactive swap, and errors above a budget.

## 9. The script language

Imperative and event-driven. One language, two ways to run it:

- **Static (compile time):** the `build(box)` hook of a component runs in the compiler's
  interpreter and places blocks in the component's own box (local coordinates, origin at the
  bottom centre). It can read params and inherited properties, loop, and call `random()`, which is
  seeded by tree path.
- **Runtime:** handlers and functions compile to mcfunction. Integers and booleans become
  scoreboard values, entities become tags/selectors, and text becomes tellraw/title JSON.
  `wait 2s`, `wait until cond` and `while` loops with waits compile to a scheduled state machine,
  so cutscenes and boss timers read top to bottom.
- A function that uses neither static-only features (`box`, floats, lists) nor runtime-only ones
  (`player`, `wait`, entities) can be called in both. The checker says which mode each function is
  in, and errors on a mix.

Syntax sketch (see the example for more):
```
state valves_open = 0
on valve_opened {
  valves_open += 1
  if valves_open < 3 { say_all("({valves_open} of 3)"); return }
  wait 3s
  drained = true
}
fn build(box) { for y in 1..height { box.set(0, y, 0, palette.post) } }
```
Statements: `let`, assignment (`=`, `+=`...), `if / else if / else`, `for x in a..b`, `while`,
`return`, `wait`, `emit`, function calls. Calls take positional arguments, then named ones
(`sound(here, "block.bell.use", volume: 6)`). Context values: `self` (this element or entity),
`here` (its position), `player` (the player who triggered the event), `players` (everyone).
Escape hatch: `command("raw mcfunction line")`, runtime only, flagged in the compile report.

## 10. Multiplayer

The party shares one world state: quest progress, flags and opened doors are global. Inventories,
positions and health are per player. `player` in a handler is whoever triggered it. While one
player is in a dialogue, nearby players see it too, and the first click on a choice decides for
everyone. `checkpoint(here)` moves everyone's respawn point.

## 11. Compiler and tooling (planned)

Pipeline: parse files → resolve imports → expand components (params, inherited properties, seeded
picks) → check kinds and names → layout → realize blocks (including reactive variants) → compile
scripts (static ones run now) → write the world folder and datapack.

LLM-facing commands:
- `check`: parse and type-check only, with all errors at once.
- `render`: a top-down map PNG plus a 3D view per site, so a model can look at what it made.
- `explain <path>`: the expanded tree under an element, and for each property, where its value came
  from (param, style, inherited from which ancestor, random pick). This plays the role of the
  browser devtools "computed styles" panel.

## 12. Open questions

1. **Inventory checks in multiplayer.** Does `has(x)` / `count(x) >= 5` mean "the triggering
   player", "any player", or "the party combined"? And when a quest rewards a `unique` item, does
   each player get one? Draft assumption: conditions check the triggering player when there is one,
   otherwise any player; rewards go to every player.
2. **Reactive budget.** How much of a stage may change when it is cleansed? Swapping all decor in a
   150-block marsh is many blocks. It can be done with structure templates in the datapack (cheap to
   place) or with fill/setblock (simple but slow). Needs research.
3. **Name lookup through the placed tree (dynamic) or the source (lexical)?** Placed-tree lookup is
   what lets `lost_cat` find `pips_house`, but it also means a component can reach into whatever
   surrounds it. The stricter alternative is to pass names in as params (`<lost_cat home=pips_house/>`).
4. **Should events bubble by default?** It is convenient (the map counts lamps without wiring),
   but it is spooky action at a distance.
5. **Dialogue UI.** Clickable chat lines, or the 26.x dialog screens? Dialogs may need registry
   content, which triggers the "Experimental Settings" warning; inline `/dialog show` might avoid
   that. Needs research.
6. **Failure and death.** Draft: respawn at the last checkpoint; an encounter resets when every
   player inside it is dead or has left. Bosses heal on reset.
7. **Fog.** The Murk is the whole premise, and vanilla has no per-area fog without biome or
   environment-attribute registry content. Particles plus the darkness effect may be enough. Needs research.
8. **Scale.** The draft road is about 600 to 800 blocks long, for roughly 60 to 90 minutes of play. Is that the right size?
