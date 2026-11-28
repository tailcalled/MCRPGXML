# The checker (resolution and type checking)

`src/check/` runs after parsing (`rmlc check <file>`). Types drive resolution, so the two are
one pass: what `<chest/>` means depends on the slot, a string literal becomes an enum value or a
registry id when one is expected, and `on:use={f}` binds by `f`'s signature. This file records
how it works and the language questions found while writing it. `docs/LANGUAGE.md` is the design;
where this file and the design disagree, the design wins and this file lists the question.

## What it does

- **Prelude** (`src/check/prelude.rml`, parsed like any file): element kinds, opaque built-in
  types (`Party`, `Box`...), the prelude enums (`Side`, `Layout`, `Share`, `Difficulty`, `Rarity`,
  `SpawnTrigger`), placement properties, a few standard inherited properties, the native elements
  (`map area group pick floor room spawner quest step reward drop trade pickup lore page`), one
  shared signature per vanilla registry (`native vanilla block/item/entity`), and the script API
  the examples use. It uses `native ...;` declarations, which only the prelude may contain.
- **Scopes**: a file sees its own declarations, then those of files it imports without `as` (their
  own declarations only: no re-export), then the prelude. `import ... as lamp` makes a file's names
  reachable only as `lamp.x`. Two plain imports declaring one name is an error only when the name is
  used. Duplicate declarations in a file are errors.
- **Tags**, by expected type: user component, native element, or vanilla id whose registry's kind
  fits the slot (block = `Prop`, item = `Item`, entity = `Entity`). `item:`/`block:`/`entity:`
  force a registry. Several registries fitting and nothing deciding (a component root) is an error
  suggesting the prefixed forms. `<group>` and `<pick>` are transparent: their children are
  checked against what the group's parent expects.
- **Content model**: children go to `children` or to the param named by `slot=`, and must fit
  its type; text children only where `children: text`; required params must be given (as an
  attribute or a slot child); a component's kind is its root's kind, or `-> Kind`.
- **Attributes**: fixed (`ref id slot style layout`, `on:`), then a param, then a placement
  property, then a declared inherited property. No component may declare a param named like a
  fixed attribute; a `ref` script must name can't be a script keyword.
- **Names**: locals, then the component's params, state, refs and functions, then declarations,
  then built-ins. A dotted name's first segment decides: import alias, enum, property namespace,
  or a value whose member follows; a first segment that is two of the first three is an error.
- **Expressions and statements**: bidirectional checking. See "Numbers" and "String literals".
- **Events**: the custom events that can arrive at a component's markup are, for each component
  placed in it, that component's `emit`s plus what it `bubble`s (if that can arrive inside it).
  `on x(params)` must match every `emit x(...)` that can arrive; `bubble x` must name one that can.
  `on:x={f}` must name an event the element fires (built-ins on any element, plus the placed
  component's outgoing events) and `f` must take: nothing, the firing element, the event's values,
  or the element and then the values.
- **`#id`s**: global and unique; unknown ones are errors with a suggestion. A component that sets
  an `id` inside its own markup and is placed twice (or in a `{% for %}`) in one world (the map, or
  one test) is an error naming both placements. A component placing itself is an error.
- **Leniency**: an unknown tag, attribute or built-in API member that isn't a near-miss of
  something defined is a *placeholder*: one warning per name (later uses are counted in a note),
  typed `Unknown`, which fits everything and has every member. A near-miss (edit distance 1, or 2
  for names of 8+ characters) is an error with "did you mean". Members of user components and
  unknown names in script are always errors.
- **Output** (`Checked`): the program, the declarations (`Env`), and per-file tables keyed by
  `NodeId`: expression types, element targets and types, attribute targets, child slots, name
  references, calls with their argument-to-param mapping, handler bindings, resolved type
  annotations, and the conversions applied.

### Numbers

`int` widens to `real` implicitly (exact: the fixed-point value is the int × 100), in arguments,
assignments and mixed arithmetic (`0.3 + 1` is `real`); the widening is recorded as
`Conversion::IntToReal`. `real` never becomes `int` implicitly. `int / int` stays `int` (rounds
down). A `real` literal with more than two decimals is an error. Durations: `d + d`, `d - d`,
`n * d`, `d * n`, `d / n` are durations, `d ~ d` too; comparisons need two numbers or two
durations. `text + text` joins text.

### String literals

A string literal where an enum, a registry id (`Block`, `ItemType`, `EntityType`, `Sound`,
`Particle`, `EffectType`, `Biome`) or an `Event` is expected is checked as one and recorded as a
conversion. With `{...}` interpolation it is an error there. Block states (`lantern[hanging=true]`)
are accepted and only the id before `[` is checked. The id lists are the real 26.3 registries
(`data/26.3/`, from the server jar's data generator; regenerate with `scripts/gen-registries.sh`).

## Not checked yet

- Compile-time-only vs runtime-only features (`box` in a handler, `player` in `build`).
- The limits of reactive attributes (§9: few-valued state only; no reactive terrain shape).
- Static quest checks (§13: a step nothing can complete).
- Block state property names and values.
- Whether a built-in event can actually fire on that kind of element (any element may bind any
  built-in event for now).

## Open questions from the checker

Each lists the options seen and what is implemented now (the narrowest reading).

1. **Ambiguous vanilla roots.** `component oswins_lantern() { <lantern .../> }`: `lantern` is a
   block and an item, and a component root has no slot to decide. Options: (a) require the prefix,
   `<item:lantern>`; (b) let `-> Item` on a component with markup be the root's expected type;
   (c) decide by which signature accepts the attributes and children (`name=`, `<lore>` → item).
   **Implemented: (a), and (b) also works** (a declared kind is used as the root's expected type).
   The examples now write `<item:lantern>`, `<item:tripwire_hook>` and `<block:bell>`.
2. **Floors that are one room.** LANGUAGE.md says `<floor>` has `children: [Room]`, but the
   lighthouse put shades, a pedestal, the beacon and the warden straight into floors. Options:
   (a) strict `[Room]`; (b) a floor whose children aren't rooms is one implicit room (natural for
   towers). **Implemented: (a)**; the lighthouse now wraps them in `<room>`s (the loop floors get a
   second room, "the landing").
3. **Items lying in rooms.** A journal page sat directly in a `<room>`. Options: (a) an item in a
   world slot must be in a `<pickup>`; (b) an item where props go is implicitly a pickup.
   **Implemented: (a)**; the lighthouse wraps it. Under placeholder parents (`<ruined_chapel>`,
   `<tunnel_mouth>`) the examples still place `<journal_page>` directly; that will become an error
   under (a) once those components exist.
4. **Vanilla items as values.** Tests wrote `a.count(emerald)`. Options: (a) a string literal
   adapting to `ItemType` (`"emerald"`); (b) a bare vanilla name resolves where an `ItemType` is
   expected (symmetric with `player.holds(oswins_lantern)`). **Implemented: (a)**; the error notes
   the string form. (b) is easy if wanted: it is the same rule as tags.
5. **Event names as values.** `sim.emitted(shrine, lit)` named an event as a bare word. Options:
   (a) an `Event` type that string literals adapt to, validated against every emitted or built-in
   event; (b) bare event names in `Event` slots; (c) check against the events of the first
   argument's component (dependent on the other argument). **Implemented: (a)**, written `"lit"`.
6. **Ids in partial worlds.** Emberwick's gate and Mira use `#the_road_dark`, which the map
   declares; a test that places only `<emberwick/>` has no such quest in its world. Options:
   (a) ids are checked against declarations in the loaded program (the test imports the map);
   (b) per world: every id that a placed component references must be placed in the same world
   (error, or a warning in tests); (c) move the quest into Emberwick. **Implemented: (a)**;
   `tests/emberwick.rml` now imports `map.rml`. (b) is what the simulator will actually need.
7. **`count` on item components.** `<glowcap count={4} slot="cost"/>`, but `glowcap` declares no
   params. Options: (a) item-kind components take `count` (stack size) implicitly; (b) `count` is a
   placement property for every element ("place N"), shadowed by a declared param (`murk_shade`'s
   `count` means something else); (c) item components must declare it. **Implemented: (a).**
8. **Placeholder or typo?** An unknown attribute that is a near-miss of a param, placement or
   property is an error; anything else is a placeholder property (one warning). Options: (a) this
   edit-distance rule; (b) the standard library's future property names listed up front; (c) every
   property must be declared (strict, many errors today). **Implemented: (a)**, with the threshold
   tuned so e.g. `spacing` isn't taken for `facing`.
9. **`side="on"`.** `on` is now a script keyword, so `Side.on` can't be written. Options: rename
   the variant (`center`, `middle`, `road`); or let enum variants be keywords since they're mostly
   written as strings. **Implemented: `center`** (matching `at="center"`); `<wrecked_cart>` uses it.
10. **`p.choose(...)` in tests.** `choose` is a keyword, so the sim method is now `p.answer(...)`
    (walkthrough test and LANGUAGE.md §13 updated).
11. **Mixed `int`/`real`.** Options: (a) int widens to real (exact) everywhere; (b) no implicit
    conversion (`real(x)`), keeping "string literals are the only conversion" literally true.
    **Implemented: (a).** LANGUAGE.md §3 should say so if accepted.
12. **Ambiguous tags under placeholders.** Inside an undefined component nothing says what a slot
    takes, so `<chest/>` there picks block, then entity, then item, silently. Revisit when those
    components exist (then the slot decides).
13. **Handler shapes for events with values.** `emit ending(Ending.bell)` bound with
    `on:ending={f}`: `f` may take nothing, the element, the values, or the element then the values.
    LANGUAGE.md only describes the element form.
14. **New id types.** LANGUAGE.md lists `Block`, `ItemType`, `EntityType`, `Sound`, `Particle`.
    The examples also need mob effects (`effect("speed")`) and biomes (`biome="meadow"`), so the
    checker adds `EffectType` and `Biome` (and `Event`, item 5).
15. **Standard properties in the prelude.** `wear`, `moss`, `clutter` (`real`), `biome` (`Biome`)
    and the palette roles the examples use (`palette.wall/roof/post/frame/stone/floor/trim/glass/
    path`, `Block`) are declared in the prelude so their values are checked. `light`, `time`,
    `edge` and the rest stay placeholders: their value sets aren't designed. These belong in the
    standard library once it exists.
16. **Same property, two types.** `water={0.45}` (Mirefen) and `water="sea"` (Gull's Tooth) use one
    undefined property with a number and a word. When it is defined, one of them changes.
17. **`biome` on a villager** (`<villager biome="plains">`) is the inherited `biome` property, so
    it also sets the biome for anything inside the villager. Probably fine (it reads as the
    villager's type), but it is the property, not a villager param.
18. **Tests reaching inside.** Tests may read state and refs of placed components (§13) and also
    call their private functions; ordinary code reaches only `pub fn`s.
19. **Element values carry no `ref`/`id`.** `spawn_near(boss, <murk_shade/>)` makes elements at run
    time; naming them statically would be wrong, so `ref`/`id` there is an error.
20. **Durations** that aren't a whole number of ticks (`0.01s`) are a lexer error rather than
    rounded.
