# Coverage: what the maps reach

Which parts of the compiler today's maps run, which only the tests run, and which nothing runs.
It is the shopping list for the coverage gallery (docs/BACKLOG.md, "Coverage gallery").

**Measured 2026-12-03 at commit `a5287f9`**, seed 0. Line numbers drift; every item also names a function.

## Measuring again

```sh
scripts/coverage.sh                          # both measurements, then the gaps
scripts/coverage.sh maps --name gallery tests/maps/gallery.rml   # one map alone (a few seconds; needs no tests run)
scripts/coverage.sh gaps gallery             # what that map misses, against the last tests run
scripts/coverage.sh clean                    # delete the instrumented builds (about 260 MB)
```

- **tests** is the whole `cargo test` suite. Many tests compile the example maps too.
- **maps** is an instrumented `rmlc` running `check` and `build` on every `examples/*/map.rml` and
  `tests/maps/*.rml` (13 maps), in a target folder of its own, so nothing from the tests is mixed in.
  It uses the default options; `BUILD_ARGS="--debug --choices dialog"` adds more.
- Reports go to `out/coverage/<name>/`. `out/coverage/gaps-<name>/maps-miss.txt` has the source
  lines behind the gap list below and `nothing.txt` those nothing reaches, by file and function.
- **Test code is left out of the numbers.** Stable Rust can't exclude it from coverage, so
  `scripts/coverage_report.py` finds `#[cfg(test)]` items in the source text and drops their lines
  (and whole files such as `script/sim.rs`). Only `regions.txt`, llvm-cov's own table, still counts
  test modules inside source files.
- **Time:** maps 2 minutes with the build, seconds for one map once built. Tests 8 minutes, of which
  5 are compiling, on a machine that was also busy with other builds. The script runs the unit tests
  in six processes of one thread each: as threads of one process they share coverage counters and
  take four times as long.

A line counts as reached when any part of it ran, so the untaken half of a one-line `if` is not seen.
Neither is a value that passes through shared code: most of the vanilla blocks and items, or a param
that is only copied along. That is what the planned `rmlc coverage` is for.

## Totals

| | Lines | Functions |
|---|---|---|
| All code | 51,461 | 4,847 |
| tests | 45,579 (88.6 %) | 4,416 (91.1 %) |
| maps | 37,762 (73.4 %) | 3,728 (76.9 %) |
| reached by tests but not by maps | 7,988 | |
| reached by nothing | 5,711 | |

Some code can't be reached by `check` and `build` at all: the renderer (`render/`, `version/looks.rs`),
the demo world, `explain`, the other subcommands in `main.rs`, and `gen-colors`
(`version/texture_colors.rs`, `zip.rs`, `compress.rs`). Without it, **maps reach 77.8 %** of 48,494
lines and tests 89.9 %. Roughly half of the remaining gap is diagnostics (see below; an estimate from reading it).

## By module

Percentages are of lines, then functions. "Only tests" and "nothing" are line counts.

| Module | Lines | Tests | Maps | Fns, tests | Fns, maps | Only tests | Nothing |
|---|---|---|---|---|---|---|---|
| `syntax/` | 2976 | 89% | 67% | 93% | 76% | 643 | 340 |
| `check/` | 7861 | 89% | 64% | 95% | 73% | 2006 | 854 |
| `expand/` (with `explain`) | 4979 | 85% | 62% | 92% | 68% | 1147 | 745 |
| `reactive.rs` | 407 | 88% | 87% | 88% | 86% | 4 | 49 |
| `switches.rs` | 232 | 94% | 82% | 100% | 95% | 26 | 15 |
| `swaps.rs` | 186 | 100% | 90% | 100% | 100% | 18 | 0 |
| `build.rs` | 344 | 97% | 72% | 93% | 73% | 86 | 12 |
| `layout/` | 7665 | 90% | 79% | 93% | 81% | 838 | 743 |
| `terrain/` | 5287 | 95% | 92% | 96% | 91% | 159 | 241 |
| `structure/` | 1562 | 94% | 91% | 87% | 84% | 48 | 89 |
| `script/` | 12125 | 89% | 81% | 90% | 84% | 953 | 1324 |
| `realize.rs` | 1214 | 92% | 85% | 95% | 92% | 89 | 99 |
| `items.rs` | 163 | 98% | 72% | 95% | 81% | 41 | 4 |
| `version/` | 2840 | 85% | 67% | 86% | 71% | 516 | 430 |
| `world/` | 711 | 93% | 86% | 94% | 82% | 53 | 49 |
| `datapack/` | 196 | 88% | 77% | 92% | 78% | 24 | 21 |
| `nbt.rs`, `rng.rs`, `files.rs` | 380 | 90% | 69% | 89% | 68% | 80 | 37 |
| `compile.rs` | 497 | 56% | 75% | 68% | 76% | 38 | 87 |
| `main.rs` | 259 | 0% | 14% | 0% | 6% | 0 | 224 |
| `render/` | 1254 | 77% | 0% | 83% | 0% | 965 | 289 |
| `demo.rs`, `zip.rs`, `compress.rs` | 323 | 82% | 3% | 73% | 8% | 254 | 59 |

Terrain and structures are in good shape: the maps reach nearly everything the tests do. The gaps
are in `expand/` (late placement is untouched), `layout/` (a few whole layouts and building shapes)
and the less common runtime features in `script/`.

## Gaps for the gallery

Features that tests reach and no map does, plus the untested ones a map could show (**untested**:
nothing runs them today; a gallery area would be their first use). Those marked * were tried in a
scratch map for this report and compile without errors.

### Compile-time elements and values (`expand/`)
1. **Elements as values**: the whole of `expand/elements.rs` (0 % from maps). Iterating markup
   (`for x in children` in a function, `{% for x in children %}`), also with `{% if %}`, `{% for %}`
   and `{% pick %}` in that markup (`node_elements`, elements.rs:51); reading one element's `.tag` and
   params (`elem_read`:223, `view_of`:136); `x is T` at compile time (`is_test`:264, `kind_is`:315).
2. A library's own checks, `warning(...)` with `at:` and `notes:` (`report`, eval.rs:1219). `error(...)`
   stops the build, so only a test can show it.
3. `sin` and `cos` in a `build` (`call`, eval.rs:1069).
4. `while` and `box.clear` in a `build` (`stmt`, interp.rs:797; `expr_stmt`, interp.rs:1074).
5. `{..rest}` onto another component: through a chain of `..rest` components (`element`,
   markup.rs:876), and onto a component that has the param itself (markup.rs:866, **untested***).
6. `{% for %}` in markup text, and styled text with a runtime colour, hover text or click action on an
   element's own text (`eval_text`, eval.rs:561).
7. Arithmetic on durations, mixed int and real operands, and styled text joined with `+` (`binary`,
   value.rs:746); in markup, `a~b` whose bounds are runtime values (`random`, eval.rs:411).
8. Box helpers **untested***: `box.fill`, `box.wall`, `box.door`, `box.window` in a `build`
   (`box_helper`, interp.rs:1193; `brush::fill`, `brush::wall`). And `mark.beside(name)`
   (`shell_call`, eval.rs:1184).

### Syntax
9. `/* */` comments and raw strings (`skip_trivia`, `raw_string` in lexer.rs), escapes in strings
   (`string`, lexer.rs:656), compound and decimal durations such as `1m30s` (`duration`, lexer.rs:517).
10. `import ... as name` with `<name.component/>`, `name.Enum.variant` (`import`, parser/mod.rs:673;
    `resolve_tag`, check/markup.rs:315; `static_member`, check/expr.rs:2382), and registry prefixes
    in tags, `<block:...>` (`tag_name`, parser/markup.rs:187).
11. `let x: T = ...` with its type (`stmt`, parser/stmt.rs:113) and a `choose` option whose body is one
    statement without braces (`choose_option`, parser/stmt.rs:375).
12. `test` blocks (parser, `check`, `test_root` in expand/markup.rs). `rmlc build` ignores them, so a
    map shows only that they check.

### Layout
13. **`layout="grid"`** with `spacing` and `jitter` (`pack::grid`, pack.rs:146) and
    **`layout="scatter"`** (`pack::scatter`, pack.rs:193): no map places either.
14. `facing="away"` (`facing`, layout/mod.rs:1061); a prop that isn't square and turns a quarter to
    face a spot, so its container is laid out twice (`two_pass`, layout/mod.rs:1097).
15. `<turn align="right">` and `"nearest"`, and an `align` that has nothing to do (`turn_delta`, route.rs:75).
16. **Side paths in a stretch of road that isn't heading east** (`Canvas::put_paving`, canvas.rs:251, **untested***) and
    things `at` a build's mark in one (`put_leg`, canvas.rs:193, **untested**). An area's props with
    `at="center"`, `"edge"` or `"corner"` (`leg`, route.rs:541) are **untested** too.
17. A component rooted in a `<group layout="room">` without a `size`, which grows (`arrange`,
    layout/mod.rs:1372, **untested**).
18. Small props among a village's buildings (`cluster`, cluster.rs:137), and a village too tight for a
    clear entrance street (cluster.rs:311).

### Buildings
19. **A wing `to` a room** (`place_wing`, building.rs:1141; `wing_side`:1179), **at a `corner`**
    (`front_left` has a test; the other three are **untested***) and with `align="end"`.
20. **A round tower with several rooms a floor**: climbed by a spiral round a newel (`split_floors`,
    building.rs:956) or by one up its wall (`wall_spiral`:3522, `wall_rails`:3635). The maps only have
    one room a floor.
21. **`roof="shed"`** (`brush::roof`, brush.rs:280), `roof="open"` (`RoofShape::parse`), and a roof with
    several rooms in it (`stairs_and_attic`, building.rs:1467; inner walls in `draw_body`, shell.rs:841;
    **untested***).
22. `walls="plain"`, and `walls="stone_base"` (`draw_body`, shell.rs:445, **untested***).
23. An attachment whose build calls `box.mark` or `box.pave` (`shell`, realize.rs:1065), one that shows
    nothing in some state (`attachment_units`, realize.rs:1168), and a plain block `at` a shell's mark
    (`attach`, building.rs:2212, **untested**).

### Terrain
24. A hill or mountain that wraps a whole `<area>` (`top_sd`, shape.rs:1966), and a road crossing a
    landform's top (`profile`, profile.rs:62).
25. Roads of sand, red sand or planks, for the slabs on slopes (`road_slab`, paint.rs:207; `shaped_like`:230).
26. An underground tunnel running north to south (`grid_step`, cave.rs:188), and a river that falls
    southward (`river_valley`, shape.rs:2423). These depend on the route's heading; a turn before them does it.

### Items, entities and containers
27. **A trade with a second cost** (`offers_nbt`, version/chunk.rs:860).
28. **A container whose `locked` follows the state** (`locks_watch`, script/locks.rs:54; `lock_runtime`:110).
29. A written book with more text than a page holds, plain words too long for a line or styled text split
    over pages (`split_rich`, items.rs:160), and a book page with a click action (`styled_run`, chunk.rs:160).
30. A usable item whose handler reads an inherited property (`use_id`, items.rs:152).
31. A container item that changes with the state: one with a runtime number in its name or lore, and
    one with several looks of the same item (`container_functions`, sinks.rs:1157 and 1168).
32. Entity settings that follow the state: `speed` (`field_commands`, sinks.rs:734), and re-applied
    settings on an entity that a reactive `{% if %}` also makes and removes (`reapply_self`:1273,
    `reapply_all`:1307). Reactive `sitting`, `baby`, `variant` are **untested** (`reapply_data`,
    version/chunk.rs:759).
33. A `<pickup>`, and a spawner slot, whose content follows the state (`pickup`, script/pickup.rs:109;
    `spawner_fns`, script/spawners.rs:274). A `<pickup>` inside a reactive `{% if %}` is **untested** (`not_taken`).
34. An NPC that walks about and can still be talked to: its click box follows it (`follow_poll`,
    entities.rs:1365).
35. Sandstone, red sandstone, tuff and blackstone as `palette.stone` (`masonry_mix`, version/families.rs:256),
    and crimson or warped trees (`wood_forms`, families.rs:184).

### Runtime scripts
36. **Runtime `a | b | c`** over numbers, bools, enums and reals (`choice`, lower.rs:429).
37. **`party.inside(place)` and `party.near(place, r)` as a group**: counting them in a handler
    (`lower_call`, lower.rs:1409) and `party.inside(x).say(...)` (`native`, stmt.rs:1359).
38. `player.room == none`, and the room of whoever attacked, `by?.room` (`binary`, lower.rs:960;
    `runtime_ent_context`, entities.rs:1526). Comparing two players' rooms is **untested** (lower.rs:976).
39. An optional number kept in a local (`let hp = by.health;`, `let_`, stmt.rs:395), and `by.health == 3`
    (`binary`, lower.rs:915, **untested***).
40. Passing `by` (an `Entity?`) to another function (`bind_args`, lower.rs:332), and passing on one of a
    spawner's mobs (lower.rs:308, **untested***).
41. `.alive` of one of many mobs (`alive_ir`, entities.rs:412), and a reactive value that reads an
    entity's `health` (`watch_sources`, sources.rs:378; `watch_fn`, entities.rs:856).
42. A `static when` (`whens`, script/when.rs:126), and a type's `pub static` members used by its name,
    `note.tally()` (`elem_of`, lower.rs:176).
43. Runtime reads of an inherited property, `palette.wall` in a handler (`lower_member`, lower.rs:1080
    and 1161).
44. Real arithmetic: division of reals, int with real, comparison with `!=` (`ir::binary`, ir.rs:353;
    `arith`, ir.rs:737).
45. `particles(..., offset: vec(x, y, z))` (`offset`, stmt.rs:1893), with `vec` in a local, and a growing
    disc, `disc:` with `wave:` (`with_radius`, particles.rs:47).
46. `emit` with an argument that is computed by a function call (`emit`, stmt.rs:841).
47. Built-ins **untested***: `command("...")` (`native`, stmt.rs:1599), `x.look_at(y)` (`entity_call`,
    stmt.rs:1851), text joined with `+` (`binary`, lower.rs:940).

### Reactive blocks
48. **A build that reads state inside a reactive `{% if %}`**: the two change independently
    (`reactive_build`, switches.rs:388; `reactive_watch` and `reactive`, script/reactive.rs:266 and 523;
    `draw_combination`, realize.rs:672). The largest single gap in the reactive code.
49. A build that reads an enum state (`variant_reads`, build.rs:370).
50. Containers and signs inside a reactive `{% if %}` that follow other state too (`sink_block_resets`,
    sinks.rs:1228; `container_functions`:1087), and a watched mob made again by one, so that `.alive` turns
    true again (`summons`, script/reactive.rs:650). All **untested**.
51. A function in a reactive value that does more than `return` an expression: `let`, `if`, `for`, or
    with params (`dep_block`, sources.rs:260; `residual_user_call`, lower.rs:1843; mostly **untested**).

### Build options
52. `rmlc build --debug` (all of `script/debug.rs`) and `--choices dialog` (`show_dialog`,
    script/choose.rs:286). Both need the option, not a feature in the map: build the gallery a second
    time with `BUILD_ARGS="--debug --choices dialog"`.

Already reached by the maps and so not needed for coverage: every native landform, `stilts`, cellars,
jetties, cluster villages, the policies (`exclusive`, `queued`, `restarting`), `parallel`, waits, quests,
boss bars, drops, spawners, locked doors, `box.set` at runtime.

## What a valid map can't reach

Roughly half of what maps miss is diagnostics, which need wrong input. They belong to the tests, and
the tests reach most of them:
- **`check/`**: 2,006 lines only tests reach. Nearly all are errors and the text helpers behind them
  ("did you mean", "it takes: ...", type names in `show`), duplicate and repeated ids
  (`check_placements`, `check_duplicate_ids`), more than one `<spawn/>`, handlers that don't fit.
- **`syntax/`**: error recovery (`skip_until`, `recover_item`, `recover_stmt`) and bad durations.
- **`layout/crossing.rs`**: the "road crosses itself" error and its picture (`check`, `draw`).
- **`terrain/`**: the too-steep error (`profile`). `walk.rs` is mostly the player-reachability
  checks the tests run (`escape`, `reaches`, `over_caves`, `cave_exits`).
- **Placeholders**: an undefined component with children is drawn as a marker and an outline
  (`items_of`, layout/mod.rs:877; `outline`, realize.rs:485). It is valid input but unfinished, so it
  belongs in `tests/maps/placeholder.rml`, not in the gallery.
- **Flat and hilly test ground** (`layout/ground.rs`, `hills.rs`, `biome` in realize.rs): only
  `rmlc render --ground` and the tests.

Of the 5,711 lines nothing reaches, 854 are in `check/` and most of those are also messages: an enum
variant through an alias (`variant`, expr.rs:2472), unknown names in an aliased import
(`static_member`:2400, `resolve_tag`, markup.rs:320 and 345), a bare `return;` where a value is needed
(`check_stmt`, expr.rs:681).

## Reached by nothing

### Looks dead
No caller outside tests, or none at all. Because the crate is a library, `pub` functions get no
"unused" warning from Rust.

| Function | Where |
|---|---|
| `Sink::is_live` | check/places.rs:299 |
| `Decisions::number_of` | reactive.rs:484 |
| `target_path` | script/lower.rs:2001 |
| `add_armed_timer` | script/timers.rs:189 |
| `attach_mark` | script/tree.rs:142 |
| `shell_path` (the free function; `tree.rs` has its own in use) | layout/building.rs:3901 |
| `on_road` (shape.rs uses a local closure of that name) | terrain/features.rs:716 |
| `Terrain::extent` | terrain/mod.rs:405 |
| `Realized::errors`, `Function::blank` | realize.rs:127, datapack/mod.rs:95 |
| `set_container` and `container_items`, which only it calls | version/commands.rs:562, version/chunk.rs:801 |
| `particle`, `particle_here`, `replace_equipment_self`, `set_health_self`, `slot_empty` | version/commands.rs:389, 747, 521, 786, 1343 |
| `World::set_biome`, `LevelSettings::set_rule` | world/grid.rs:297, world/level.rs:84 |
| the second `spawner`/`pickup` arm of `items_of`, behind two arms that already match both | layout/mod.rs:674 |

Used only by tests: `placeholder_names` (check), `compile_flat` (compile),
`gunzip` (compress), `expand_test`, `real_mul_32` (expand), `contains_xz` (layout), `next_u32`,
`weighted_index` (rng), `is_block_entity_type` (version/chunk). They could be `#[cfg(test)]`, except
where a test in `tests/` needs them.

### Untested features
Those a map can show are marked **untested** in the gap list. The others:
- `main.rs`: every subcommand but `check` and `build` (224 lines). Tests call the library, so option
  parsing, exit codes and `write_attachments` (`self_intersection.png`) are never run.
- `compile.rs`: `BuildReport::overlays` and `Compiled::views` (214, 422), so `rmlc render MAP`; and
  `look_views`, `site_views`, `decode_rgba` in `render/`.
- `gen-colors`: the texture reading in `version/texture_colors.rs` (311 lines; it needs the client jar).
- Sites (buildings, areas) in a hidden case of a reactive `{% if %}`, settling on their ground
  (`settle_free`, terrain/mod.rs:472).
- Numbers in the loot tables of reactive containers (`json`, `float`, version/loot.rs:55): an item
  component with a number, such as `stack={8}`, in a container that follows the state.
- A speaker named by id, `#mira: "..."` (`say`, script/stmt.rs:1245), and a spawner's mob that speaks (:1239).
- `choose` where every option has a condition, so maybe none is shown (`choose`, choose.rs:216).
- Entities sent to a full room, which then stand at the building's door (`door_spot`, tree.rs:443).
- A turn of more than 100 degrees (`arc_radius`, route.rs:101).

### Defensive branches
Most of the rest is fallbacks that can't happen if the earlier
passes did their job: `None => return` after a lookup, `_ => ...` in a match on checked values,
`WorldError` handling, search loops that give up, and the "isn't supported at runtime yet" warnings of the script
compiler (several hundred lines in `script/`: features that aren't built, rather than ones that aren't tested).
Nothing to do there.

## Suspected bugs found while reading
Not fixed here.
1. **A shadowed optional local overwrites the outer one.** In `let x = by.health; if a > 0 { let x: int? = none; ... }
   a = x ?? 7;` the inner `let` sets the score `x.set` that the outer `x` uses, so the outer value is gone
   after the branch. `let_` (script/stmt.rs:413) numbers repeated names for other values but not for
   `none`. Confirmed in the generated functions.
2. **`??` on an optional local that was given a plain number is left out of the map.** `let x: int? =
   dummy.health; a = x ?? 7;` passes the checker, then the script compiler warns "`??` on a value that is never none
   isn't supported" and drops the whole assignment (`coalesce`, script/lower.rs:596). It should use the number.
3. **`box.fill` and `box.wall` in a `build` can use up the memory.** `box_helper` (expand/interp.rs:1193) collects
   all blocks before it checks the 200,000 limit. Coordinates reach from -256 to 256, so one call can make 135
   million blocks. Measured: 1.5 million took 180 MB, so the largest would need about 16 GB. The volume should
   be checked first, as runtime `box.fill` does.
