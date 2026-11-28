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
           ─► layout (route / contents / scatter / grid / stack; cluster / split / anchor /
              overlay still packed in rows)                                     [v0: rmlc build]
           ─► script compile (state → scores; handlers and functions → mcfunction in
              continuation-passing style; events, quests)                       [v0: rmlc build]
           ─► realize (blocks, entities, placeholder markers, the scripts' click boxes;
              reactive variants and diffs later)                                [v0: rmlc build]
           ─► write: world folder (level.dat, region .mca, server.properties.example) + datapack
                                                                                [done: rmlc build, rmlc demo-world]
```

Every stage is a pure function of the sources plus the seed; only the last step touches the
filesystem. Compile-time random expressions draw from map-wide shuffle bags (`expand::bags`, one
per expression, in traversal order); layout's choices are keyed by element tree path (`rng`).

## Modules (`src/`)

| Module | Responsibility |
|---|---|
| `main.rs` | `rmlc` CLI (`clap`). Thin: each subcommand calls one library function. |
| `syntax` | Lexer, parser and AST for both halves of the language (declarations/script and markup), source spans, diagnostics. Builds a faithful tree with a `NodeId` on every node; resolution and type checking are the next pass. `native ...;` declarations exist only for the checker's prelude. Errors give file:line:col and what was expected; the grammar is in `docs/GRAMMAR.md`. |
| `world` | Sparse, version-neutral world model the layout stage draws into: `block` (states, coordinates), `grid` (`World`: 16³ sections of interned block/biome ids, `fill` writes whole sections/rows), `things` (chests, signs, items, entities), `level` (spawn, game mode, game rules), `region` (Anvil container). `world::render` assembles the whole world folder as a `FileTree`. |
| `datapack` | Datapack model (`pack.mcmeta`, functions built line by line with comments, function tags incl. `#minecraft:load`/`#minecraft:tick`, structure templates) and its files. No registry content (it triggers the "Experimental Settings" warning). |
| `files` | `FileTree`: output files in memory (sorted paths), and the one thin layer that writes them to disk. |
| `nbt` | NBT tag model, big-endian writer (Java modified UTF-8), SNBT formatter for commands. |
| `compress` | gzip/zlib helpers (`flate2`). |
| `rng` | Seeded SplitMix64 PRNG; `fork(label)` derives child streams from the *key* (not the draw count), so layout's randomness is keyed by tree path; the shuffle bags seed from it too. |
| `check` | Name resolution and type checking (`rmlc check`), one pass because types drive resolution. `prelude.rml` declares the built-ins (element kinds, native elements, vanilla signatures, script API); `env` collects declarations and per-file scopes; `markup` computes component kinds, resolves tags by expected type, `ref`/`#id`/`slot`, attributes and children; `expr` checks expressions and statements bidirectionally (string literals adapt to enums and registry ids); `events` checks `on`/`bubble`/handler signatures and `#id` placement; `policy` warns about a concurrency policy on a function that never waits. Output: `Checked`, with per-file tables keyed by `NodeId` (types, tag targets, attribute targets, slots, name refs, calls, handlers, conversions) for expansion. Undefined standard components and properties are placeholder warnings. Details and open language questions: `docs/CHECKER.md`. |
| `expand` | Component expansion (`rmlc explain`): the checked program plus a seed becomes an instance tree (`Instance`: path, kind, attributes with provenance, effective properties, handlers, state initial values, children). `value` holds compile-time values (two-decimal fixed `real`, scoreboard rounding) and `Residual`s for values that read runtime state; `eval` is the expression evaluator (names, calls and conversions come from the checker's tables); `markup` instantiates components, binds params/slots/children, applies styles and inherited properties, expands `{% for %}`/`{% if %}`/`{% pick %}`, and turns runtime `{% if %}`s into `Switch` nodes; `explain` renders the tree. Randomness: `bags`, one shuffle bag per random expression (its place in the source) for the whole map, drawn in traversal order and continued by the build stage. Details and open questions: `docs/EXPANSION.md`. |
| `reactive` | The seam for the reactive stage: `Initial` gives every runtime read its initial value and resolves each `Switch` to its initial case, so build, layout and realize see one variant. |
| `switches` | After layout: every case of each reactive `{% if %}` placed in the room layout reserved (`layout::switch_cases`), with the entities in each and the switches they are nested in, for the runtime to summon and remove (`script::reactive`). Blocks in reactive cases keep their initial look (a warning). |
| `build` | The build stage: runs `fn build(box)` of every `build` component (via `expand::interp`, the compile-time statement interpreter on the expansion evaluator) in its local box, facing forward (front at -z); `BuildBox` holds the blocks and marks; a reactive build also runs in every combination of its boolean reads, and `Builds::extent` is the union of their boxes. |
| `layout` | Layout v0 (`docs/LAYOUT.md`): measure (bottom-up footprints, children at offsets) and place (world positions). `route` (the map's road and each area's lanes, anchors and scatter), `pack` (rows, grid, scatter, stack, the occupancy grid), `marks` (`at="hearth"`: children at a build's `box.mark`), `spots` (the built-in spots each layout offers to `at` and `facing`, reserved names, turning to face a spot), `ground` (the `Ground` trait; `FlatGround` stand-in). Parents turn children in quarter turns to face the road (`Item::turned`); a reactive `{% if %}` reserves its largest case. |
| `script` | The runtime script compiler (`docs/SCRIPT.md`): `int`/`real`/`bool`/enum state as one score per instance (`names`: holders, functions and tags named after tree paths); `tree` (paths, refs, ids, positions from layout); `lower` (source expressions and expansion residuals to the runtime IR); `ir` (exact scoreboard arithmetic, conditions); `text` (chat components, case splits for bools/enums/reals); `calls` (which functions can wait, recursion); `stmt` (statements in continuation-passing style: branches, loops, `wait`, dialogue, calls that wait, `parallel`, built-ins; pieces that wait *yield*); `frames` (every call of a function that waits runs on a frame of its own, a marker entity holding its variables, player and resume point; one dispatcher per tick; `exclusive`/`queued`/`restarting` policies); `events` (`use`/`talk` via interaction entity + advancement, `start`, static `emit`/`bubble` resolution); `quest` (steps completing when the state they read is assigned, or polled once a second when they read inventories; rewards; `share="one"` on a quest that completes by itself is an error); `reactive` (entities of reactive `{% if %}`s summoned and removed when the state they read changes, once their chunks are loaded); `party.give`/`player.give` of item types and compile-time item elements; item checks and takes (`party.has`, `player.holds`, `party.take`...) lower to `clear`/`execute if items` with an item predicate. `sim` (tests only) interprets the generated commands with the server's scoreboard semantics. |
| `realize` | The placed initial world becomes `World` blocks (turned: block states via `version::block_states`, build boxes, marks, entity yaw), block entities (chests with their items, signs) and entities (`make_entity`: equipment, a trader's offers; also used for the entities the runtime summons); the scripts' click boxes (interaction entities); placeholders become coloured markers with a sign; the datapack's load, tick and player-placing functions (the scripts are added to it after). |
| `items` | What an item element is as an `ItemStack` (shared by chests, entity equipment and quest rewards); an item component's stacks are tagged with its name (`custom_data`), their identity for item checks. |
| `compile` | `rmlc build`: the pipeline from a checked program to a world folder, and the `BuildReport` (where things went, as `KEY=value` lines for the smoke test). |
| `version` | **All** Minecraft-version-specific constants and schemas (26.3): DataVersion, pack format, folder names, game rule names (`mod.rs`); chunk/entity NBT (`chunk.rs`); `level.dat`, `world_gen_settings.dat` (void overworld), `game_rules.dat` (`level.rs`); block colours and rough shapes for the renderer (`looks.rs`, table in `data/26.3/block_colors.txt`); the recommended `server.properties` for hosts, written as `server.properties.example` in the world folder (`server.rs`); the vanilla registry ids (blocks, items, entity types, sounds, particles, effects, biomes) compiled in from `data/26.3/*.txt` (`registries.rs`, regenerated from the server jar by `scripts/gen-registries.sh`); every block's state properties (`data/26.3/block_states.txt`, same script) and how a quarter turn changes them (`block_states.rs`). |
| `render` | Pictures of a `World` for checking output by eye (`rmlc render`, `docs/RENDER.md`): `topdown` (hillshaded map, translucent water, chunk grid, coordinate margin), `oblique` (2:1 isometric view of a box, painted by `x+y+z`, from any of four corners), `overlay` (labelled points, outlines, routes in world coordinates), `image`/`font`/`png` (raster, 5x7 bitmap font, own PNG encoder over `compress::zlib`). Block colours and rough shapes come from `version::looks` (`data/26.3/block_colors.txt`, hand-made, plus family rules). |
| `demo` | Hand-built demo world (`rmlc demo-world`) exercising the back end; the smoke test's default world. |

## Testing

- Unit tests in each module; reference bytes for NBT, region headers and the PRNG.
- `tests/`: every file under `examples/` must parse; the lamplighter map and each of its test
  files check with zero errors and exactly the expected placeholder warnings (`check_examples.rs`);
  `examples/tiny` expands to a golden `rmlc explain` output (`tests/golden/tiny_explain.txt`,
  `UPDATE_GOLDEN=1` rewrites it), and the lamplighter map and its test worlds expand without
  errors (`expand_examples.rs`).
- `tests/build_examples.rs`: `examples/tiny` builds byte-identically twice and its build report
  matches the world, and its datapack matches `tests/golden/tiny_datapack.txt`; the lamplighter
  map builds without errors, mostly as placeholder markers. `tests/script_probe.rs`: the
  smoke test's script map (`tests/maps/script_probe.rml`) builds cleanly.
- `src/script/`: runtime arithmetic against the compile-time evaluator, and small maps run in
  the test interpreter (`script::sim`); see `docs/SCRIPT.md`, "Testing".
- `scripts/gen-registries.sh`: regenerates `data/26.3/*.txt` (ids and block states) with the data generator of the local
  server jar (no download; same one-JVM-at-a-time lock and free-RAM check as the smoke test).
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
