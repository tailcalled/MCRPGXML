# Coverage: what the maps reach

Which parts of the compiler the maps run, which only the tests run, and which nothing runs. The
maps are meant to reach as much as valid input can; the coverage gallery (`examples/gallery/`, one
small area per feature) is the one that does most of it.

**Measured 2026-12-03** with the gallery added (compiler as of commit `"A text param may start with a runtime number"`), seed 0, default options. Line numbers drift; every
item also names a function.

## Measuring again

```sh
scripts/coverage.sh                          # both measurements, then the gaps
scripts/coverage.sh maps --name gallery examples/gallery/map.rml tests/maps/gallery_south.rml   # some maps alone (seconds once built)
scripts/coverage.sh gaps gallery             # what that map misses, against the last tests run
scripts/coverage.sh clean                    # delete the instrumented builds (about 260 MB)
```

- **tests** is the whole `cargo test` suite. Many tests compile the example maps too.
- **maps** is an instrumented `rmlc` running `check` and `build` on every `examples/*/map.rml` and
  `tests/maps/*.rml` (16 maps), in a target folder of its own, so nothing from the tests is mixed in.
  It uses the default options; `BUILD_ARGS="--debug --choices dialog"` adds more.
- Reports go to `out/coverage/<name>/`. `out/coverage/gaps-<name>/maps-miss.txt` has the source
  lines the maps miss and `nothing.txt` those nothing reaches, by file and function.
- **Test code is left out of the numbers.** Stable Rust can't exclude it from coverage, so
  `scripts/coverage_report.py` finds `#[cfg(test)]` items in the source text and drops their lines
  (and whole files such as `script/sim.rs`). Only `regions.txt`, llvm-cov's own table, still counts
  test modules inside source files.
- **Time:** maps 3 minutes with the build, 1 once built, seconds for one map. Tests 8 minutes, of which
  5 are compiling, on a machine that was also busy with other builds. The script runs the unit tests
  in six processes of one thread each: as threads of one process they share coverage counters and
  take four times as long.

A line counts as reached when any part of it ran, so the untaken half of a one-line `if` is not seen.
Neither is a value that passes through shared code: most of the vanilla blocks and items, or a param
that is only copied along. That is what the planned `rmlc coverage` is for.

## A new exhibit

The gallery is a tour as well as a test, so a feature gets an exhibit a visitor understands, in the same commit:

```
component events() {
    <exhibit title="Who hears a bell" file="scripts.rml"
             shows="A bell calls out that it was struck. The yard hears both bells, because the belfry passes the call on."
             todo="Strike each bell from its side and see which lamps flash.">
        <labelled text="A bell by itself"><gong on:rung={near_rung}/></labelled>
        <labelled text="The yard heard one"><bulb lit={heard}/></labelled>
    </exhibit>
    ...
}
```

- It goes into the file of its topic, and into that `<topic>` in `map.rml` (a side path), or after it if it needs a road of its own. The order
  is by what impresses: technical things last.
- `title`, `shows`, `todo` and `file` have no defaults; `tests/gallery.rs` checks that the texts fit the board, that the file is the right one and
  that every lever and button stands on a `<labelled>`.
- **Its effect shows where the player stands**: `<bulb lit={...}/>`, `<column height={n}/>`, blocks in an `{% if %}`, particles, sounds, a line saying what ran.
  What a lever starts can be undone or done again.
- Its `// Smoke:` lines check the effect as well as the state behind it.

## Totals

| | Lines | Functions |
|---|---|---|
| All code | 52,315 | 4,934 |
| tests | 46,900 (89.6 %) | 4,529 (91.8 %) |
| maps, all 16 | 40,480 (77.4 %) | 3,959 (80.2 %) |
| the gallery alone | 39,867 (76.2 %) | 3,887 (78.8 %) |
| the gallery with `--debug --choices dialog` | 40,232 (76.9 %) | 3,916 (79.4 %) |
| *maps before the gallery (14, `5fa99c0`)* | *38,405 (73.5 %)* | *3,799 (77.1 %)* |
| reached by tests but not by maps | 6,599 (was 8,175) | |
| reached by nothing | 5,236 (was 5,702) | |

**The gallery rebuilt as a tour** (2026-12-04, same command, compiler of that day: 57,170 lines): before 43,798 lines (76.6 %) and
4,431 functions (79.4 %), after 43,879 (76.8 %) and 4,451 (79.8 %). Lost with it, by chance of where things now stand: a village so tight
that its entrance street has no clearance (`layout/cluster.rs`), and a barrier sealing a way off the road (`terrain/walk.rs`).

(The gallery's rows include `tests/maps/gallery_south.rml`: areas that need a road that doesn't head
east.)

Some code can't be reached by `check` and `build` at all: the renderer (`render/`, `version/looks.rs`),
the demo world, `explain`, the other subcommands in `main.rs`, and `gen-colors`
(`version/texture_colors.rs`, `zip.rs`, `compress.rs`). Without it (49,348 lines), **maps reach 81.9 %**
(77.8 % before), the gallery alone 80.7 %, tests 91.0 %.

## By module

Percentages are of lines, then functions. "Only tests" and "nothing" are line counts, against all maps.

| Module | Lines | Tests | Maps | Gallery | Fns, tests | Fns, maps | Only tests | Nothing |
|---|---|---|---|---|---|---|---|---|
| `syntax/` | 2986 | 89% | 71% | 71% | 93% | 77% | 537 | 335 |
| `check/` | 8241 | 90% | 65% | 63% | 95% | 75% | 2007 | 845 |
| `expand/` (with `explain`) | 5108 | 86% | 71% | 70% | 92% | 76% | 782 | 695 |
| `reactive.rs`, `switches.rs`, `swaps.rs` | 825 | 92% | 88% | 87% | 93% | 93% | 36 | 64 |
| `build.rs` | 344 | 97% | 74% | 71% | 93% | 77% | 77 | 12 |
| `layout/` | 7917 | 92% | 86% | 84% | 95% | 90% | 484 | 608 |
| `terrain/` | 5331 | 96% | 93% | 92% | 96% | 92% | 149 | 231 |
| `structure/` | 1562 | 98% | 97% | 96% | 88% | 86% | 24 | 29 |
| `script/` | 12153 | 91% | 86% | 85% | 91% | 86% | 540 | 1146 |
| `realize.rs`, `items.rs` | 1370 | 93% | 87% | 84% | 95% | 92% | 76 | 98 |
| `version/` | 2848 | 85% | 69% | 68% | 87% | 73% | 471 | 407 |
| `world/`, `datapack/` | 907 | 92% | 84% | 83% | 94% | 81% | 74 | 70 |
| `nbt.rs`, `rng.rs`, `files.rs` | 385 | 90% | 68% | 68% | 89% | 67% | 85 | 37 |
| `compile.rs` | 502 | 57% | 75% | 75% | 69% | 76% | 38 | 87 |
| `main.rs` | 259 | 0% | 14% | 14% | 0% | 6% | 0 | 224 |
| `render/` | 1254 | 77% | 0% | 0% | 83% | 0% | 965 | 289 |
| `demo.rs`, `zip.rs`, `compress.rs` | 323 | 82% | 3% | 3% | 73% | 8% | 254 | 59 |

Nearly all that is left in `layout/`, `script/`, `expand/` and `realize.rs` is diagnostics and
fallbacks; `check/` and `syntax/` are low because most of their lines are about wrong input.

## What the gallery leaves out

The old gap list (52 items, in the history of this file) is covered but for these. A feature that
tests reach and no map does:
- **A building without a `size` that grows because its rooms didn't fit**, and other retries that
  depend on the seed (`measure`, layout/building.rs:568).
- **`rmlc build --debug` and `--choices dialog`**: not in the "maps" row, since they need the options
  (`BUILD_ARGS`). The gallery is built with both in `tests/gallery.rs` and on the smoke server.
- **`test` blocks**: the gallery has one, which checks; nothing expands or runs tests from the command
  line yet (`test_root`, expand/markup.rs).

Left out because of a bug or a limit (docs/BACKLOG.md has each with a reduced example):
- something `at` a sibling's mark, in a map with a `<turn>` (`put_leg`'s "at a mark" half): the
  road-crossing check takes it for an overlap.

Left out because hardly anyone would write it: a single word longer than a book page (`split_page`,
items.rs) or a sign (`wrap_sign`, shell.rs); `x?.f()` where `x` is known to be none when the map is
compiled (`absent`, eval.rs). And comparing two players' rooms (`by.room == player.room`,
`binary`, lower.rs), which the console can't check.

## What a valid map can't reach

Most of what maps miss is diagnostics, which need wrong input. They belong to the tests, and
the tests reach most of them:
- **`check/`**: 2,007 lines only tests reach. Nearly all are errors and the text helpers behind them
  ("did you mean", "it takes: ...", type names in `show`), duplicate and repeated ids
  (`check_placements`, `check_duplicate_ids`), more than one `<spawn/>`, handlers that don't fit.
- **`syntax/`**: error recovery (`skip_until`, `recover_item`, `recover_stmt`), bad durations, and the
  text of the syntax tree (`rmlc parse --dump`).
- **`layout/crossing.rs`**: the "road crosses itself" error and its picture (`check`, `draw`).
- **`terrain/`**: the too-steep error (`profile`). `walk.rs` is mostly the player-reachability
  checks the tests run (`escape`, `reaches`, `over_caves`, `cave_exits`).
- **`script/`**: the "can't observe", "isn't supported at runtime yet" and "must be known when the map is
  compiled" messages (`sources.rs`, `box_stmt.rs`, `doors.rs`).
- **Placeholders**: an undefined component with children is drawn as a marker and an outline
  (`items_of`, layout/mod.rs; `outline`, realize.rs). It is valid input but unfinished, so it
  belongs in `tests/maps/placeholder.rml`, not in the gallery.
- **Flat and hilly test ground** (`layout/ground.rs`, `hills.rs`, `biome` in realize.rs): only
  `rmlc render --ground` and the tests.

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
- `main.rs`: every subcommand but `check` and `build` (224 lines). Tests call the library, so option
  parsing, exit codes and `write_attachments` (`self_intersection.png`) are never run.
- `compile.rs`: `BuildReport::overlays` and `Compiled::views`, so `rmlc render MAP`; and
  `look_views`, `site_views`, `decode_rgba` in `render/`.
- `gen-colors`: the texture reading in `version/texture_colors.rs` (311 lines; it needs the client jar).
- Sites (buildings, areas) in a hidden case of a reactive `{% if %}` that splits into several pieces
  (`settle_free`, terrain/mod.rs).
- `choose` where every option has a condition, so maybe none is shown (`choose`, choose.rs:219).
- Entities sent to a full room, which then stand at the building's door (`door_spot`, tree.rs).
- A turn of more than 100 degrees (`arc_radius`, route.rs), and a spiral whose newel can't stand in the
  middle of its tower (`pick_newel`, building.rs).
- A spawner's mob that speaks (`say`, script/stmt.rs).

### Defensive branches
Most of the rest is fallbacks that can't happen if the earlier
passes did their job: `None => return` after a lookup, `_ => ...` in a match on checked values,
`WorldError` handling, search loops that give up, and the "isn't supported at runtime yet" warnings of the script
compiler (several hundred lines in `script/`: features that aren't built, rather than ones that aren't tested).
Nothing to do there.

## The probes

Which maps in `tests/maps/` the gallery makes redundant, and what moving each would take (a proposal;
nothing is removed yet). The four runtime probes are used three times: by a smoke command in
docs/SCRIPT.md, by an interpreter test that runs the same steps, and by the param audit.

| Map | The gallery has | Still only there | To remove it |
|---|---|---|---|
| `param_probe` | every slot, `<ridge>` | `difficulty="hard"` | nothing: the param audit passes without it (tried). Delete it and its line in CHECKER.md |
| `jetty_probe` | a free-standing jetty | a jetty with a wing, a chimney on a jettied gable | two more buildings in `walls`; `structure_tests` copied its houses already and only names it |
| `script_probe` | numbers, events, frames and policies, quests | `holds`/`count`/`take` asked of a villager with the item in hand, the `give` item argument | one area in `items.rml` with 5 `// Smoke:` lines; then the interpreter test below |
| `runtime_probe` | `choose`, pickups, books, styled text, items without their use, usable items | bound items (claimed, thrown, put in a chest), a step whose `done` held before it was active | a `bound` area with the probe's 6 console steps |
| `entity_probe` | events, methods, boss bars, spawners, `spawn_near`, drops, doors | `sys/stand` on a slab, a region's `enter` from its handlers, the bar's maximum | 4 steps in `people` and `methods` |
| `reactive_probe` | everything reactive, containers, signs, records, `when`, `box` at runtime | a container keeping what a player took or put in, a maximum health change keeping the share, a drop chosen at the death, the script's effect staying | about 10 steps in `changing_containers` and `moods` |
| `access_probe`, `placeholder` | | fixtures of one test each | keep |

The interpreter tests are what is worth keeping from the runtime probes: they run the smoke steps in a
second without a server. One test could do that for the whole gallery by reading its `// Smoke:`
lines (`run` as commands, `expect` as conditions; it would need the simulator to know the few `execute`
conditions it doesn't model yet, `if data` above all). That is the step to take first; the four
probes and their commands in docs/SCRIPT.md can go once it passes.

## Suspected bugs found while reading
All three are fixed (2026-12-03).
1. A shadowed optional local overwrote the outer one (`let x: int? = none;` in a branch). The same
   happened to a param shadowed by a local or loop variable, to a second `let p = party.random();`, and
   to a local called `t0` in an expression with calls (`script/local_tests.rs`).
2. `x ?? 7` was left out of the map when `x` was an optional local given a plain number (`let x: int? =
   v.health;`). So were `x != none`, assigning to any optional local, passing one to an `int?` param, and a
   narrowed one in arithmetic or text (`script/local_tests.rs`).
3. `box.fill` and `box.wall` in a `build` made every block before checking the 200,000 limit: up to 135 million,
   about 16 GB. The volume is checked first now, and `shell.claim` takes only coordinates of the build box
   (`script/box_tests.rs`).
