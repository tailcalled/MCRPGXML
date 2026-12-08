# Architecture

The language is described in `docs/LANGUAGE.md`; this file is about the compiler that implements it.
Both are young. When implementing makes a language rule look unnatural, raise it rather than bending
the code around it (see CLAUDE.md, "Status").

## Pipeline

```
.rml files ─► syntax (lex, parse; spans, diagnostics)            [done: rmlc parse]
           ─► check: resolve + type-check (imports per file, namespaces, #ids, refs; types drive
              resolution of vanilla element names, enum/id string literals, handler binding)
                                                                 [done: rmlc check]
           ─► expand (components, params, inherited props, styles, {% %} incl. pick, seeded ~ and |;
              runtime-dependent values and {% if %}s kept as residuals)   [done: rmlc explain]
           ─► initial state (the seam for the reactive stage: one variant for now)
           ─► build + measure (run `build` scripts in local boxes)            [v0: rmlc build]
           ─► layout, in 2D (route / contents / scatter / grid / stack / room / cluster;
              building / floor for buildings; landforms are containers)          [v0: rmlc build]
           ─► terrain (route profile from landforms, membrane solve, landforms, detail, rivers,
              sites' soft levels, barriers, water; then every site settles on its ground)
                                                                                [v1: rmlc build]
           ─► late placement: what `build`s place (`place`) on the finished ground, in rounds, then
              spliced into the tree once; positioned builds and roads' builds run here
                                                                                [done: rmlc build]
           ─► script compile (state → scores; handlers and functions → mcfunction in
              continuation-passing style; events, items in hand)                       [v0: rmlc build]
           ─► realize (blocks, entities, placeholder markers, the scripts' click boxes;
              reactive variants and diffs later)                                [v0: rmlc build]
           ─► write: world folder (level.dat, region .mca, server.properties.example) + datapack
                                                                                [done: rmlc build, rmlc demo-world]
```

**Late elements.** A stage after the splice sees them as ordinary elements. A new stage before it
(or one that walks the tree some other way) must handle late elements itself, and the late probe
test (`tests/late_probe.rs`) must pass: add what the stage makes to its fixture's assertions.

Every stage is a pure function of the sources plus the seed; only the last step touches the
filesystem. Compile-time random expressions draw from map-wide shuffle bags (`expand::bags`, one
per expression, in traversal order); layout's choices are keyed by element tree path (`rng`).

## Modules (`src/`)

| Module | Responsibility |
|---|---|
| `main.rs` | `rmlc` CLI (`clap`). Thin: each subcommand calls one library function. |
| `syntax` | Lexer, parser and AST for both halves of the language (declarations/script and markup), source spans, diagnostics. Builds a faithful tree with a `NodeId` on every node; resolution and type checking are the next pass. `native ...;` declarations exist only for the checker's prelude. Errors give file:line:col and what was expected; the grammar is in `docs/GRAMMAR.md`. |
| `world` | Sparse, version-neutral world model the layout stage draws into: `block` (states, coordinates), `grid` (`World`: 16³ sections of interned block/biome ids, `fill` writes whole sections/rows), `things` (chests, signs, items, entities), `turn` and `frame` (`Frame`: a structure's local positions and block states to the world, turned and shifted as layout placed it; every local-to-world mapping goes through it), `level` (spawn, game mode, game rules), `region` (Anvil container). `world::render` assembles the whole world folder as a `FileTree`. |
| `datapack` | Datapack model (`pack.mcmeta`, functions built line by line with comments, function tags incl. `#minecraft:load`/`#minecraft:tick`, structure templates) and its files. No registry content (it triggers the "Experimental Settings" warning). |
| `files` | `FileTree`: output files in memory (sorted paths), and the one thin layer that writes them to disk. |
| `nbt` | NBT tag model, big-endian writer (Java modified UTF-8), SNBT formatter for commands. |
| `compress` | gzip/zlib helpers (`flate2`). |
| `rng` | Seeded SplitMix64 PRNG; `fork(label)` derives child streams from the *key* (not the draw count), so layout's randomness is keyed by tree path; the shuffle bags seed from it too. |
| `check` | Name resolution and type checking (`rmlc check`), one pass because types drive resolution. `prelude.rml` declares the built-ins (element kinds, native elements, vanilla signatures, script API); `env` collects declarations and per-file scopes; `markup` computes component kinds, resolves tags by expected type, `ref`/`#id`/`slot`, attributes and children; `expr` checks expressions and statements bidirectionally (string literals adapt to enums and registry ids); `events` checks `on`/`bubble`/handler signatures and `#id` placement; `policy` wants a concurrency policy on code that can wait, only `concurrent` on a function with a result that comes back to itself (`reentry`: the call graph through calls, `emit` and the `when`s a store wakes, per component), and warns about one on code that does neither; `places` declares the sink of every place a value is written (whole, re-apply, display, decided, fixed) and the errors for a runtime value where it can't change; `sources` checks that a value that follows the state reads only what announces its changes, and which functions are pure (`Checked::fn_reads`); `compile_time` is the rule for functions run when the map is compiled (shared with expansion). Output: `Checked`, with per-file tables keyed by `NodeId` (types, tag targets, attribute targets, slots, name refs, calls, handlers, conversions) for expansion. Undefined standard components and properties are placeholder warnings. Details and open language questions: `docs/CHECKER.md`. |
| `api` | `rmlc api`: the prelude and `std/` as headers for map authors (signatures, doc comments, `pub` members, no bodies), read from the sources, plus the compiler's own tables (value types, events, layout words). Part 1 is for making maps, part 2 (the prelude after its `// ##### ... #####` line) for writing components; sections are the files' `// ===== ... =====` lines. Each std component's kind and events come from checking std. Tests: every declaration listed, every component documented. |
| `expand` | Component expansion (`rmlc explain`): the checked program plus a seed becomes an instance tree (`Instance`: path, kind, attributes with provenance, effective properties, handlers, state initial values, children). `value` holds compile-time values (two-decimal fixed `real`, scoreboard rounding) and `Residual`s for values that read runtime state; `eval` is the expression evaluator (names, calls and conversions come from the checker's tables); `markup` instantiates components, binds params/slots/children, applies styles and inherited properties, expands `{% for %}`/`{% if %}`/`{% pick %}`, and turns runtime `{% if %}`s into `Switch` nodes; `explain` renders the tree. Element values in a `Value` are kept blueprints (`Value::Markup`: a count and a handle into the expander's arena of thunks); the expander is kept in `Expansion::builder` and lent to builds, then attachments, then hands its bags to the script. Randomness: `bags`, one shuffle bag per random expression (its place in the source) for the whole map, drawn in traversal order and continued by the build stage, attachments and the script. Details and open questions: `docs/EXPANSION.md`. |
| `reactive` | The seam for the reactive stage: `Initial` (built once by expansion, `Expansion::initial`; it covers the elements scripts give or spawn) gives every runtime read its initial value and resolves each `Switch` to its initial case (`Index`: the one `#id`/`ref` index, shared with `script::tree::Tree`), so build, layout and realize see one variant; `Initial::forced` takes a combination of runtime choices as given and `Decisions` lists the choices of one place written at runtime (its *looks*, docs/SCRIPT.md "Where reactive `{% if %}` works"). |
| `switches` | After layout: every case of each reactive `{% if %}` placed in the room layout reserved (`layout::switch_cases`: the cases layout measured and settled, `Placed::cases`), with the entities in each and the switches they are nested in, for the runtime to summon and remove (`script::reactive`); and the units whose blocks change (outermost switches with blocks, reactive builds). |
| `swaps` | Reactive blocks: realize draws every variant of each unit and `swaps::diff` keeps what differs from the initial world, as one structure template per (look, chunk) the runtime places (docs/SCRIPT.md, "Reactive blocks"); the size budget. |
| `build` | The build stage: runs `fn build(box)` of every `build` component (via `expand::interp`, the compile-time statement interpreter on the expansion evaluator) in its local box, facing forward (front at -z); `BuildBox` holds the blocks and marks; a reactive build also runs in every combination of its boolean reads, and `Builds::extent` is the union of their boxes. |
| `layout` | Layout v0 (`docs/LAYOUT.md`), in 2D: measure (bottom-up footprints, children at offsets) and place (world positions at one stand level; the terrain moves sites to their ground afterwards). `route` (the map's road and each area's lanes, anchors and scatter), `pack` (rows, grid, scatter, stack, the occupancy grid), `marks` (`at="hearth"`: children at a build's `box.mark`), `spots` (the built-in spots each layout offers to `at` and `facing`, reserved names, turning to face a spot), `landform` (terrain features as containers: their children on their top), `ground` (the `Ground` trait: where things stand, a site's chosen level and natural ground, water; `FlatGround` stand-in for tests). Parents turn children in quarter turns to face the road (`Item::turned`); a reactive `{% if %}` reserves its largest case. Buildings: `building` (the `building` and `floor` layouts: floors, rooms, stairs, wings, marks and the attachments built at them through `Measurer::attach`, `settle` to the ground), `room` (the `room` layout: furniture at room spots), `cluster` (villages); `hills` is rolling test ground (docs/STRUCTURES.md). |
| `late` | The late phase (docs/LAYOUT.md, "Late placement"): `mod` runs the rounds (positioned builds, then each request expanded, checked, built, measured, settled and kept or left out), `spots` knows which room is taken, `ground` the light settle and supports, `splice` puts what was kept into the expanded and laid-out trees. `expand::late` is the expander's part: `place` requests and expanding them. |
| `roads` | Road networks (docs/LAYOUT.md, "Road styles"): from the laid-out roads and the terrain, every column of each area's roads and its lines, for the road's build in std/roads.rml. `expand::roads` is the expander's part: expanding the inherited `road` for each area, and what its build reads. |
| `structure` | Native building helpers (`docs/STRUCTURES.md`), in a local frame written facing forward: `Style` (palette roles and `wear`/`moss` resolved to blocks, weathering), `Blocks` (with the stair-shape and fence/pane joins the game doesn't compute on load), `brush` (fills, wall runs, roofs: gable, steep, hip, shed, flat, cone, spire; doors), `plan` (a building's plan from layout: bodies (wings), floors and cellars, attic, stairs, windows, attachments), `shell` (draws a plan over the real ground: foundation or stilts, walls by their look, frame, windows, doors, stairs with landings, roof, steps; then wings, then attachments where it left nothing), `paving` (a village's streets and enclosure). The `Box` helpers in `expand::interp` use the same brushes. |
| `script` | The runtime script compiler (`docs/SCRIPT.md`): `int`/`real`/`bool`/enum state as one score per instance (`names`: holders, functions and tags named after tree paths); `tree` (paths, refs, ids, positions from layout); `flow` (the IR: every function and every runtime value as registers and blocks of ops; `expr`/`stmt`/`native`/`choose`/`boxes`/`text` build it from source and expansion residuals, strictly left to right with real short-circuit; `link` reads the call graph off it (what can come back to itself, what runs a waiting call in place); `live` (liveness: frame saves, the stack); `policy` (wrappers for functions that never wait but come back to themselves); `value` (values of the runtime machinery as functions); `print` (blocks to mcfunction: inlining, fall-through, condition fusion, score naming)); `calls` (which functions can wait); `frames` (every call of a function that waits runs on a frame of its own, a marker entity holding its variables, player and resume point; one dispatcher per tick; `exclusive`/`queued`/`restarting` policies); `events` (`use`/`talk` via interaction entity + advancement, `start`, static `emit`/`bubble` resolution); `held` (the `join` event; item components used by right-click: an instant `consumable` whose `consume_item` advancement runs the item's `use` handlers, the spent copy swapped back; bound items kept through drops and deaths); `poll` (what reads inventories, checked the tick after an `inventory_changed` advancement fires); `choose` (in `flow::choose`: options as clickable chat for whoever is asked, records of who was shown which question, or an inline dialog with `--choices dialog`, answered through `/trigger`); `pickup` (`<pickup>`: an item display with a click box that gives its items by `share` and fires `pickup`); `entities` (entities named by tag, or by id inside their own handlers; `hurt`/`death` through a health poll that reaches each watched mob through a marker riding it, naming the attacker (`execute on attacker`) and running as it when it is a player, `tick`, `spawn`, `enter`/`leave` by box checks; entity methods and fields, boss bars, drops); `spawners` (`<spawner>` zones run by the datapack: one mob per slot (each entity in it), respawn, leash, trigger, sweeping a hidden one; `spawn_near`); `reactive` (entities of reactive `{% if %}`s summoned and removed when the state they read changes, once their chunks are loaded); `sinks` (values re-applied when the state changes: entity names, data and equipment, containers, signs; drops, pickups and spawner slots decided when they happen); `sources` (how each reactive value notices a change: state assignments, the inventory poll, the entity poll for `alive`/`health`, the region poll for `party.inside`, a pure function's dependency set; the "can't observe" errors); `boxes` (`box.set`/`fill`/`clear` in a build component's handlers, through the element's frame (`world::Frame`, from `build::Builds::frame`): a queue in storage that writes each block once its chunk is loaded, in order; the call site is `flow::boxes`); `party.give`/`player.give` of item types and compile-time item elements; item checks and takes (`party.has`, `player.holds`, `party.take`...) lower to `clear`/`execute if items` with an item predicate. `sim` (tests only) interprets the generated commands with the server's scoreboard semantics. `net` (tests only) is the safety net: generated and kept programs, reference against compiled code, and what the server run checks (docs/SCRIPT.md, "The safety net"). |
| `reference` | The reference interpreter: the runtime scripts of an expanded map run from the checked syntax tree, with the evaluator's operators and nothing of the script compiler. `calls` (statements, calls that wait, policies), `eval` (expressions), `choose` (questions), `reads` (which states a `when` reads). The judge of compiled code, and the beginning of `rmlc test`. |
| `terrain` | The landscape under the layout (`docs/TERRAIN.md`): `features` (the skeleton: landforms with their footprints, areas' ambience, the route, from the 2D layout), `profile` (the route's height from the landforms along it, gradient errors, half blocks), `solve` (screened membrane, cascadic multigrid), `noise` (position-keyed value noise, eroded and ridged octaves), `shape` (targets, solve, local landforms, detail, rivers, the road, sites' soft levels, barriers), `water` (still water: banks, the sea's flood, the rim), `paint` (rock, soil, water, road, biomes, plants, trees, the forest wall), `walk` (a generous walker that checks nobody gets past the barrier). `Terrain` implements `layout::ground::Ground` and `settle`s the layout onto itself. |
| `realize` | The placed initial world becomes `World` blocks (building shells and village paving drawn by `structure` over the ground) (turned: block states via `version::block_states`, build boxes, marks, entity yaw), block entities (chests with their items, signs) and entities (with their equipment); the scripts' click boxes (interaction entities); placeholders become coloured markers with a sign; the datapack's load, tick and player-placing functions (the scripts are added to it after). |
| `items` | What an item element is as an `ItemStack` (shared by chests, entity equipment and scripts' `give`s); an item component's stacks are tagged with its name (`custom_data`), their identity for item checks. |
| `compile` | `rmlc build`: the pipeline from a checked program to a world folder, and the `BuildReport` (where things went, as `KEY=value` lines for the smoke test). |
| `version` | **All** Minecraft-version-specific constants and schemas (26.3): DataVersion, pack format, folder names, game rule names (`mod.rs`); chunk/entity NBT (`chunk.rs`); `level.dat`, `world_gen_settings.dat` (void overworld), `game_rules.dat` (`level.rs`); block colours and rough shapes for the renderer (`looks.rs`, table in `data/26.3/block_colors.txt`); the recommended `server.properties` for hosts, written as `server.properties.example` in the world folder (`server.rs`); the vanilla registry ids (blocks, items, entity types, sounds, particles, effects, biomes) compiled in from `data/26.3/*.txt` (`registries.rs`, regenerated from the server jar by `scripts/gen-registries.sh`); every block's state properties (`data/26.3/block_states.txt`, same script) and how a quarter turn changes them (`block_states.rs`); the items' use components (`data/26.3/item_uses.txt`, same script; removed by `consumable={false}`, `equippable={false}`). |
| `render` | Pictures of a `World` for checking output by eye (`rmlc render`, `docs/RENDER.md`): `topdown` (hillshaded map, translucent water, chunk grid, coordinate margin), `oblique` (2:1 isometric view of a box, painted by `x+y+z`, from any of four corners), `overlay` (labelled points, outlines, routes in world coordinates), `image`/`font`/`png` (raster, 5x7 bitmap font, own PNG encoder over `compress::zlib`). Block colours and rough shapes come from `version::looks` (`data/26.3/block_colors.txt`, hand-made, plus family rules). |
| `demo` | Hand-built demo world (`rmlc demo-world`) exercising the back end; the smoke test's default world. |

## Testing

- Unit tests in each module; reference bytes for NBT, region headers and the PRNG.
- `tests/`: every file under `examples/` must parse; the lamplighter map and each of its test
  files check with zero errors and exactly the expected placeholder warnings (`check_examples.rs`);
  `examples/tiny` expands to a golden `rmlc explain` output (`tests/golden/tiny_explain.txt`,
  `UPDATE_GOLDEN=1` rewrites it), and the lamplighter map and its test worlds expand without
  errors (`expand_examples.rs`).
- `src/terrain/tests.rs`: a small map with every landform: the road's gradient never exceeds
  the limit, water never spills (terrain grids and every water block in the world), things stand
  on the ground and on landform tops, nobody walks past the barrier (several seeds, and the
  lamplighter map), biomes follow areas, determinism and seeding, the too-steep error, a site's
  level is soft and rounded (not a rectangular pad), and how far an edit reaches.
- `tests/build_examples.rs`: `examples/tiny` builds byte-identically twice and its build report
  matches the world, and its datapack matches `tests/golden/tiny_datapack.txt`; the lamplighter
  map builds without errors, mostly as placeholder markers. `tests/script_probe.rs`: the
  smoke test's script map (`tests/maps/script_probe.rml`) builds cleanly.
- `src/script/`: runtime arithmetic against the compile-time evaluator, and small maps run in
  the test interpreter (`script::sim`); see `docs/SCRIPT.md`, "Testing". `src/reference/` and
  `src/script/net/`: what programs mean against what their compiled code does, with the kept
  programs in `tests/scripts/`; `scripts/net-server.sh` checks the simulator on the real server.
- `src/late/tests.rs`: late placement on small maps (uneven ground, water, a deck): where things
  stand, `blocked`, the caps, the placement check, hidden cases, the errors. `tests/late_probe.rs`:
  every example map with and without a late fixture: each stage's output holds its parts, and
  everything else is as it was.
- `scripts/gen-registries.sh`: regenerates `data/26.3/*.txt` (ids and block states) with the data generator of the local
  server jar (no download; same one-JVM-at-a-time lock and free-RAM check as the smoke test).
- `scripts/coverage.sh`: Rust code coverage, measured separately for the test suite and for `rmlc check`
  and `build` on the example and probe maps, and what lies between them (docs/COVERAGE.md).
- `scripts/smoke-test.sh`: generate the demo world (twice, checking the bytes match), load it on
  the 26.3 server from `server/` in a scratch directory, check blocks, block entities, biomes,
  entities, game rules and the datapack from the console, and fail on warnings or errors in the
  log. `--map FILE` builds that map with `rmlc build` instead and checks what its report lists
  (datapack loaded, road at spawn, heightmaps, a block, container, build prop, entity, marker,
  the scripts' click box); `--use`, `--call ID` and `--expect COND` run script functions from
  the console and wait for conditions (docs/SCRIPT.md has the commands for the tiny map and the
  script probe).
  No wall-clock dependence beyond generous hang guards (CLAUDE.md); one server at a time
  (lock file in the shared git dir), and only with >= 3 GB RAM free.
