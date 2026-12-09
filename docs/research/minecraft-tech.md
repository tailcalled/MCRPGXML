> Copied from the sibling project MCFantasyLife on 2026-11-27. The Minecraft facts apply here;
> mentions of MCFantasyLife modules or files (src/..., scripts/...) refer to that project, not this one.

# Minecraft Java 26.4 (and 26.3): technical facts for the world/datapack generator

> **rmlc targets 26.4 since 2026-12-08.** This file was researched on 26.3; section 30 lists what 26.4
> changed, checked against the 26.4 jar and server, and corrects the sections below where they differ
> (chunk `status`, per-block biomes, the consume sound). Anything section 30 doesn't mention is a 26.3
> fact assumed to hold in 26.4.

Researched 2026-11-23. Target: **Java Edition 26.3** ("Wilderness Bound", released 2026-09-15).

## How this was verified

- **[JAR]** means checked directly against the locally installed client jar
  `~/.minecraft/versions/26.3/26.3.jar`, read only. Sources were its `version.json`, bundled data files, and class constants and bytecode read with `javap` and `strings`. The client jar contains the dedicated-server and GameTest classes too. This is the most reliable source here.
- **[WIKI]** means taken from minecraft.wiki. The URLs are listed in each section.
- **UNCERTAIN** marks anything not verified against the jar or a primary source.
- **[SERVER]** means confirmed on 2026-11-23 by loading our generated world on the real 26.3 dedicated
  server (`scripts/smoke-test.sh`), or by inspecting a fresh world that server created. See section 8.

Installed versions (`ls ~/.minecraft/versions`): `1.21.4`, `1.21.11` (json only), `25w02a`, `25w03a`,
`26.1-snapshot-3` (json only), `26.3`, `26.4-snapshot-10` (json only). 26.4 is in snapshots now, so expect
another round of format changes soon (see section 7).

Key numbers [JAR, `version.json` in 26.3.jar and in the 26.4 server jar]:

| | 26.3 | 26.4 (target) |
|---|---|---|
| `world_version` (DataVersion) | 5023 | **5136** |
| Data pack format | 121.0 | **129.0** (`data_major` 129, `data_minor` 0) |
| Resource pack format | 97.1 | 104.0 |
| Protocol | 777 | 778 |
| Java | 25 (`java-runtime-epsilon`) | 25 (`java-runtime-epsilon`) |

For comparison: 1.21.4 is DataVersion 4189 and data pack format 61 [JAR]. 26.1 is 4786 / 101.1, and 26.2 is 4903 / 107.1 [WIKI].

---

## 1. Data pack format and `pack.mcmeta`

- **The data pack format for 26.3 is 121.0** [JAR, WIKI https://minecraft.wiki/w/Pack_format]. Since 25w31a (1.21.9), formats have a
  `major.minor` form. The minor number changes for non-breaking changes and the major number for breaking ones.
- In 26.3, Mojang's own bundled packs declare it like this [JAR, `data/minecraft/datapacks/*/pack.mcmeta`]:
  ```json
  { "pack": { "description": "...", "min_format": 121, "max_format": 121 } }
  ```
- Rules [WIKI https://minecraft.wiki/w/Pack.mcmeta]:
  - `min_format` and `max_format` are **required** since 1.21.9. Each takes an int or `[major, minor]`.
    For `min_format`, an int means `[n, 0]`. For `max_format`, an int means "any minor of n".
  - `pack_format` is now optional. It is still required if the pack also targets versions with data format < 82,
    which are the pre-1.21.9 versions.
  - `supported_formats` was removed in 1.21.9. It is only allowed or needed when targeting old versions. The wiki page is
    internally inconsistent here (UNCERTAIN), so don't emit it for a 26.x-only pack.
  - Optional fields: `features.enabled` (experimental feature flags), `filter.block`, and `overlays.entries[]`
    (each entry has `directory`, `min_format`, `max_format`). Overlays are the official way to ship one pack
    that spans several formats.
- **Recommendation:** emit `"min_format": 121, "max_format": 121` for 26.3. A wider `max_format` loads on later versions, which only show a
  warning, but content may break on a major bump.
- **Folder names are singular since 1.21 (24w19a/24w21a)** [WIKI https://minecraft.wiki/w/Data_pack]:
  `function/`, `loot_table/`, `advancement/`, `recipe/`, `predicate/`, `item_modifier/`, `structure/`, and
  `tags/function/`, `tags/block/`, `tags/item/`, `tags/entity_type/`. The plural names no longer load.
- Data registries present in the 26.3 jar under `data/minecraft/` [JAR]: `advancement`, `banner_pattern`,
  `block_transformer`, `cat_variant`, `cat_sound_variant`, `chat_type`, `chicken_*`, `context_float_provider`,
  `context_int_provider`, `cow_*`, `damage_type`, `dialog`, `dimension_type`, `enchantment`,
  `enchantment_provider`, `frog_variant`, `instrument`, `jukebox_song`, `loot_table`, `painting_variant`, `pig_*`,
  `predicate`, `recipe`, `structure`, `sulfur_cube_archetype`, `tags`, `test_environment`, `test_instance`,
  `timeline`, `trade_set`, `trial_spawner`, `trim_material`, `trim_pattern`, `villager_trade`, `wolf_*`,
  `world_clock`, `zombie_nautilus_variant`, `worldgen/*`.
  - **26.3 renamed worldgen folders** [JAR + WIKI https://minecraft.wiki/w/Java_Edition_26.3]: `worldgen/feature`
    (was `configured_feature`) and `worldgen/carver` (was `configured_carver`). New in 26.3: `worldgen/material_rule`,
    `worldgen/material_condition`, `worldgen/block_state_provider`.

## 2. Are `<world>/datapacks/` packs auto-enabled? Do prompts appear?

**Auto-enable: yes, in both singleplayer and on a dedicated server.** Both use the same `MinecraftServer` pack configuration code.
[JAR] `MinecraftServer` contains the log strings
`"Found new data pack {}, loading it automatically"` and
`"Found new data pack {}, but can't load it due to missing features {}"`.
A pack that is in neither `level.dat` `DataPacks.Enabled` nor `DataPacks.Disabled` is therefore enabled
automatically on load. The exception is a pack that requires feature flags the world lacks. Feature flags can only be turned on at world creation, via
`enabled_features` in `level.dat`, a generator can write that field itself. A pack listed in `Disabled` stays disabled.
The server-side `initial-enabled-packs` and `initial-disabled-packs` (`server.properties`, [JAR]) only matter when the server creates a new world.

**Confirmation prompts (singleplayer only):**
- **Risk: an "experimental settings" warning appears whenever the datapack defines dynamic-registry content.**
  [JAR] `ResourceManagerRegistryLoadTask` gives registry entries from packs that are not vanilla "known packs"
  `Lifecycle.experimental()`. `LevelStorageSource.getLevelDataAndDimensions` folds
  `allRegistriesLifecycle()` into the world's lifecycle. `WorldOpenFlows` shows a confirm screen when the lifecycle is not
  stable. That screen uses `selectWorld.backupQuestion.experimental` = "Worlds using Experimental Settings are not supported" and
  "This world uses experimental settings that could stop working at any time ... Here be dragons!".
  The wiki says the same: "a valid file in any of [these folders] flags the pack as using experimental settings", and
  the folders it lists include `enchantment`, `damage_type`, `dialog`, `test_instance`, `test_environment`,
  `trim_*`, `jukebox_song`, `painting_variant`, `worldgen/*`, `dimension*`, `timeline`, `world_clock`,
  `villager_trade`, and `trade_set` (https://minecraft.wiki/w/Data_pack).
  Functions, loot tables, recipes, advancements, predicates, item modifiers, tags and structures do **not** trigger it.
  These worlds also can't be uploaded to Realms.
  UNCERTAIN: whether the screen has a "don't show again" option. Either way, the player can click through it.
- A dedicated server shows no prompts. It only logs warnings.
- A world with an older DataVersion shows an upgrade/backup prompt in singleplayer (see section 5).
- `--safeMode` (server flag, [JAR]) loads only the vanilla pack.

## 3. What a datapack can do that command blocks can't

Datapack-only features. These are data files, so a command cannot define them:
- **Functions** (`.mcfunction`) with `#minecraft:load` / `#minecraft:tick` function tags. These remove the need for clocks and
  for the chunk to be loaded, which command blocks need. **Function macros** (`$` lines with `$(key)`, called as
  `/function ns:f {k:v}` or `with storage|entity|block`) let you build commands dynamically (https://minecraft.wiki/w/Function_(Java_Edition)).
- **Custom recipes** (`recipe/`): crafting, smelting, smithing, stonecutting, and so on.
- **Loot tables** (`loot_table/`) for blocks, entities and chests, plus **item modifiers** (`item_modifier/`) used with `/item modify`.
- **Advancements as event triggers.** Hidden advancements with criteria like `inventory_changed`, `player_killed_entity`,
  `consume_item`, `location`, `enter_block`, `using_item`, or `placed_block`, plus a `rewards.function`, are the standard
  event-hook mechanism. They are much cheaper than polling every tick.
- **Predicates** (`predicate/`) as reusable files. UNCERTAIN: `execute if predicate` may also accept inline SNBT predicates.
- **Custom enchantments** (`enchantment/`), **damage types** (`damage_type/`), trims, jukebox songs, painting
  variants, mob variants, villager trades and trade sets (26.1+), **block transformers** (26.3: the `block_transformer`
  item component *must* reference this registry, and inline definitions were removed), dimensions, dimension types, and
  all worldgen (biomes, features, structures, jigsaw pools). Note: all of these trigger the experimental warning from section 2.
- **Dialogs** (`dialog/`, added in 1.21.6). A dialog can be stored in the registry, but `/dialog show <targets> <dialog>` also accepts an inline
  SNBT dialog, so command blocks can show dialogs without a datapack (https://minecraft.wiki/w/Dialog).
- **Tags** (custom block, item and entity groupings), **structure templates** (`structure/*.nbt`), and **test instances**.

Things `/give` plus item components can do from a command block (https://minecraft.wiki/w/Data_component_format):
custom name and lore, `item_model` (needs a resource pack for new art), `custom_data` (for marking items so
functions can recognise them), `enchantments` (existing registry entries only), `attribute_modifiers`,
`food` and `consumable` (with on-consume effects such as `apply_effects` and `play_sound`), `use_cooldown`, `use_remainder`, `equippable`,
`tool`, `weapon`, `blocks_attacks`, `death_protection`, `glider`, `damage_resistant`, `unbreakable`,
`can_place_on` and `can_break` (adventure mode), `tooltip_display`, written books with `click_event` `run_command`, and
entity or container contents. New in 26.3: `attack_animation`, `interact_animation`, `brewing_fuel`, `cooking_fuel`,
`compostable`, `villager_food`, `waxed`, and others ([WIKI https://minecraft.wiki/w/Java_Edition_26.3]). What these components *cannot* do on their own:
react to events (you still need a polling command or an advancement), define new recipes or loot, or define new
enchantments.

## 4. In-game test framework (GameTest)

Datapack side [JAR + WIKI https://minecraft.wiki/w/GameTest]:
- `test_instance/<id>.json`. A vanilla example from the jar:
  ```json
  {"type":"minecraft:function","environment":"minecraft:default","function":"minecraft:always_pass",
   "max_ticks":1,"setup_ticks":1,"required":false,"structure":"minecraft:empty"}
  ```
  The types are `minecraft:block_based` and `minecraft:function`. **`function` tests reference the built-in
  `test_function` registry. That is Java code for Mojang and modders. It is not an `.mcfunction`, and datapacks cannot add test functions.**
  For a pure datapack, use `block_based` tests. These place a structure containing **test blocks** in `start`, `log`, `fail`
  and `accept` modes, driven by redstone. Your own command blocks or functions inside the structure can then decide pass or fail.
  UNCERTAIN: the full field list (`rotation`, `manual_only`, `max_attempts`, `required_successes`, `sky_access`, and so on).
  Check it on misode.github.io/test-instance/ before relying on it.
- `test_environment/<id>.json`. Types found in the jar [JAR classes `TestEnvironmentDefinition$*`]: `all_of`,
  `game_rules`, `clock_time` (replaced `time_of_day` in 26.1 and requires `clock`), `weather`, `function`
  (setup and teardown `.mcfunction`s, which is the hook for datapack logic), `timelines` (26.1), and `difficulty` (26.2).
- Both registries are dynamic, so a pack containing tests triggers the experimental warning (section 2). Keep tests in a
  **separate test datapack** that you don't ship inside the playable world.

`/test` command (permission level 2, available in normal gameplay since 1.21.5,
https://minecraft.wiki/w/Commands/test): `run`, `runmultiple`, `runclosest`, `runthat`, `runthese`, `runfailed`,
`verify`, `locate`, `reset*`, `clear*`, `create`, `pos`, `stop`. [JAR] `Commands` registers `TestCommand`
unconditionally, outside the IDE-only block, so `/test` also works on a **dedicated server** from the console or RCON.

**Headless running: supported, and the current status in 26.3 is confirmed.** [JAR] The jar includes `net.minecraft.gametest.Main` →
`GameTestMainUtil`. Its options, read from the class constants: `--universe <path>` (default `gametestserver`; "Any existing
folder will be replaced"), `--packs <dir>` ("A folder of datapacks to include in the world"; zips or folders with
`pack.mcmeta` are copied into the world's `datapacks/`), `--tests <glob>` (namespaced selector with wildcards; empty means all),
`--report <path>` (JUnit-like XML), `--verify` (100 runs per rotation), `--repeatCount <n>`, and `--help`.
Launch it from the server bundler jar with:
```
java -DbundlerMainClass=net.minecraft.gametest.Main -jar server.jar --packs ./packs --report out.xml
```
[WIKI] The exit code is 0 when all tests pass, otherwise the number of failures. -1 means the server stopped before the tests ran, and 1 means a crash.
**Caveat for our approach:** the GameTest server **always creates a fresh world**. It can't run tests inside the world we
generate. It only places test structures in its own throwaway world. To test the generated world itself, run a normal
dedicated server on it and drive `/test` or functions via RCON (`enable-rcon` in `server.properties`). No `server.properties` key
runs tests automatically.

## 5. World format: writing a world from scratch (26.3)

**Folder layout. This changed a lot in 26.1** [WIKI https://minecraft.wiki/w/Java_Edition_level_format, https://minecraft.wiki/w/Java_Edition_26.1]:
```
<world>/level.dat
<world>/datapacks/
<world>/data/minecraft/{world_gen_settings,game_rules,weather,world_clocks,scoreboard,...}.dat
<world>/dimensions/minecraft/overworld/{region,entities,poi,data}/
<world>/dimensions/minecraft/the_nether/...      (was DIM-1)
<world>/dimensions/minecraft/the_end/...         (was DIM1)
<world>/players/{data,advancements,stats}/
```
[JAR] The game has a **`FileFixerUpper`** ("Applying file structure changes for world ...") that migrates the old
pre-26.1 layout based on `DataVersion`. In principle, then, a world written in a 1.21.x layout with a 1.21.x DataVersion
will be migrated and data-fixed on load. That path shows an upgrade/backup prompt in singleplayer, and the 26.3 snapshot 7
changelog warns about upgrade corruption ("entire chunks being empty"). UNCERTAIN whether that bug is fixed in the release. Writing native 26.3 is safer.

### `level.dat` (gzipped NBT; root compound `{ Data: {...} }`)
Fields that 26.3 reads [JAR `PrimaryLevelData`, `LevelSettings`, `WorldDataConfiguration`, `LevelVersion`]:
`DataVersion` (int, **5023**), `Version{Id:5023, Name:"26.3", Series:"main", Snapshot:0b}`, `LevelName`,
`GameType` (int), `allowCommands` (byte), `difficulty_settings{difficulty:"normal", hardcore:0b, locked:0b}`
(26.1+; replaces `Difficulty` and `hardcore`), `DataPacks{Enabled:["vanilla","file/<ourpack>"], Disabled:[]}`,
`enabled_features` (only when using experimental flags), `initialized` (byte), `spawn{dimension, pos, yaw, pitch}`,
`Time` (long), `LastPlayed` (long), `version:19133`, `WasModded`, `ServerBrands`, `singleplayer_uuid`,
`removed_features`, `version_history` (26.3, list of ints).
- Almost all of these are read with defaults (`asLong(0)`, `asBoolean(false)`, `orElse(...)`) [JAR]. **The practical
  minimum** is `DataVersion`, `Version`, `LevelName`, `GameType`, `allowCommands`, `difficulty_settings`, `DataPacks`,
  `spawn`, and `initialized:1b`. If `initialized` is false, the game runs first-time world init, which picks its own spawn and may
  place a bonus chest. UNCERTAIN: the exact behaviour with a missing `spawn`. Set it explicitly.
  **[SERVER] confirmed:** this minimum (plus `version`, `version_history`, `WasModded`, `Time`, `LastPlayed`)
  loads with no warnings, and the explicit `spawn` (`pos` is an int array) is kept. Note: a dedicated server
  overwrites `difficulty_settings.difficulty` with `difficulty` from `server.properties` (default `easy`).
- `version` must be 19133 (Anvil).
- **Game rules, the world seed and generator settings are no longer in `level.dat`** (26.1). They live in
  `data/minecraft/game_rules.dat` and `data/minecraft/world_gen_settings.dat`. [JAR] If `world_gen_settings.dat`
  is missing or invalid, the game logs "Unable to read or access the world gen settings file! Falling back to the default
  settings with a random world seed" and generates vanilla terrain with a random seed. Write it whenever un-generated chunks
  should use a specific seed or a flat or void generator. Its contents are `WorldOptions` (`seed`, `generate_structures` (renamed
  from `generate_features`), `bonus_chest`) and `dimensions`. These are wrapped in the SavedData envelope `{DataVersion, data:{...}}`.
  ~~UNCERTAIN: the exact envelope.~~ **[SERVER] confirmed:** gzipped, root `{data:{seed:<long>,
  generate_structures:<byte>, bonus_chest:<byte>, dimensions:{"minecraft:overworld":{type, generator}, ...}},
  DataVersion:<int>}`. Generator JSON shape is the same as `worldgen/world_preset/*.json`. The server kept our
  seed (`/seed` = 42) and our void flat generator.
- Game rule IDs are snake_case (`keep_inventory`, `command_blocks_work`, ...) [JAR `GameRules`]. They changed in 1.21.11.
- Fire spread: `doFireTick`/`allowFireTicksAwayFromPlayer` are gone; the integer `fire_spread_radius_around_player` (default 128, min -1 = everywhere) gates it. `ServerLevel.canSpreadFireAround` asks `ChunkMap.anyPlayerCloseEnoughTo(pos, r)`, i.e. a non-spectator at distance `< r`, so **0 = fire never spreads** [JAR `GameRules`, `ServerLevel`, `ChunkMap`].

### Region files (Anvil, `.mca`). Unchanged across 1.21 to 26.3 [WIKI https://minecraft.wiki/w/Region_file_format]
`r.<rx>.<rz>.mca` (rx = chunkX >> 5). File layout: an 8 KiB header made of 1024 big-endian location entries (3-byte sector offset plus 1-byte
sector count, in 4 KiB sectors) followed by 1024 timestamps. Each chunk payload is a 4-byte length, a 1-byte compression type (2 = zlib, which is the
default, 1 = gzip, 3 = none, 4 = LZ4, 127 = custom), then the data. Pad the file to a multiple of 4096. A chunk larger than 255 sectors goes into an
external `c.x.z.mcc` file, flagged by compression type + 128. Entities are stored in separate region files under `entities/`, and POI under `poi/` (this can be omitted).

### Chunk NBT (26.3) [JAR `SerializableChunkData`, `StateHolder`, `ChunkStatus`; WIKI https://minecraft.wiki/w/Chunk_format]
Root tags: `DataVersion`, `xPos`, `zPos` (absolute chunk coordinates), `yPos` (-4 for the overworld), **`Status`** (capital S in 26.3;
**`status` in 26.4**, section 30; for example `"minecraft:full"`), `LastUpdate`, `InhabitedTime`, `sections`, `block_entities`, `Heightmaps`,
`block_ticks`, `fluid_ticks`, `PostProcessing`, `structures{starts, References}`, `isLightOn`,
`blending_data`, `UpgradeData`.
- Section: `Y` (byte), `block_states{palette, data}`, `biomes{palette, data}`, `BlockLight`, `SkyLight`.
- **The block state palette entries changed in 26.3 (snapshot 7).** Each entry is `{id:"minecraft:oak_log", properties:{axis:"y"}}`.
  These were `Name` and `Properties` until 26.2 [JAR `StateHolder.ID_TAG="id"`, `PROPERTIES_TAG="properties"`].
  A default state can also be written in compact form as just the block ID.
  **[SERVER]** Real 26.3 saves write the palette as a list of plain strings when every entry is a default
  state; otherwise as a list of compounds where default states appear as `{"": "minecraft:stone"}` (26.x NBT
  wraps non-compound elements of mixed lists that way). Writing every entry as `{id:..., properties?:...}`
  also loads correctly (that is what we emit).
- Packing: block indices use `max(4, ceil(log2(paletteLen)))` bits per entry, ordered y*256+z*16+x. Entries do not span longs.
  `data` is omitted if the palette has one entry. Biomes use 4x4x4 cells (64 entries) with `ceil(log2(n))` bits and no minimum (in 26.3).
  **26.4 stores biomes per block** (4096 entries in block order, same bit rule): section 30.
- Heightmaps: 256 values in 9-bit entries for a 384-tall world, 7 values per long (37 longs). Values are relative to the world bottom. Types are
  `MOTION_BLOCKING`, `MOTION_BLOCKING_NO_LEAVES`, `OCEAN_FLOOR`, `WORLD_SURFACE` (plus `*_WG` in proto-chunks).
- Status values in 26.3 [JAR]: `empty`, `structure_starts`, `structure_references`, `biomes`, **`terrain`**
  (replaced `noise`, `surface` and `carvers` in 26.3), `features`, `initialize_light`, `light`, `spawn`, `full`.

**What can be omitted or regenerated:**
- Lighting: omit `BlockLight` and `SkyLight` and set `isLightOn:0b` (or omit it). The game then relights the chunk on load [JAR `IS_LIGHT_ON_TAG`, `lightCorrect`].
  **[SERVER] confirmed:** chunks written with `isLightOn:0b` and no light arrays were re-saved with `isLightOn:1b` and `SkyLight` arrays, with no log warnings.
- Heightmaps: [JAR] `SerializableChunkData` calls `primeHeightmaps` for missing heightmaps on load. They can probably be omitted.
  UNCERTAIN: this may only apply to some types. Writing correct heightmaps is cheap.
  **[SERVER]** We write the four full-chunk types (9-bit, 37 longs); accepted without warnings. Omitting them is still untested.
- `block_ticks`, `fluid_ticks`, `PostProcessing`, `structures`, `blending_data`, `UpgradeData`, `block_entities` (if none),
  and POI can be omitted. Without POI files, beds, workstations and portals are not registered as POI. UNCERTAIN: whether vanilla rebuilds the POI for a
  section. Villagers may not find job sites until the blocks are re-placed.
- Entities go in `entities/r.x.z.mca`. Each chunk there is `{DataVersion, Position:[I;x,z], Entities:[...]}` (UNCERTAIN; check against a real 26.3 save).

**Partial worlds:** yes **[SERVER] confirmed** (our blocks were present after load; full chunks were not regenerated).
Write only the chunks you want, with `Status:"minecraft:full"`. Any chunk missing from a region file
(location entry 0) is generated normally from `world_gen_settings.dat` when it is first needed. Chunks marked `full` are treated as
complete and are never regenerated. Caveats:
- Seams: new terrain does not blend with our chunks. Blending applies only to old-version chunks (UNCERTAIN whether hand-written
  `blending_data` would help). Use a void or flat generator, or a buffer ring, to hide edges.
- Features (trees, ores) generated in neighbouring new chunks may spill into our full chunks. UNCERTAIN; test this. The safe option is a
  generated ring of protected terrain, or a void or flat outside world.
- Writing proto-chunks (`Status` < `full`) to ask the game to "finish" generation on top of our blocks is possible but fragile. Avoid it.

## 6. Structure templates (`.nbt`) and placing them

Format, verified by parsing vanilla `igloo/top.nbt` from the 26.3 jar [JAR]: a gzipped compound with:
`DataVersion` (5023), `size:[x,y,z]`, `palette:[{id, properties?}]` (or `palettes:[[...],...]` for random variants, as in shipwrecks),
`blocks:[{pos:[x,y,z], state:<palette idx>, nbt?:{block entity}}]`, and
`entities:[{pos:[dx,dy,dz], blockPos:[x,y,z], nbt:{...}}]`. **The palette also uses `id`/`properties` in 26.3**, the same as chunks.
Templates written with an older `DataVersion` are data-fixed on load, so stamping DataVersion honestly is a valid version strategy.

Placement from a datapack (`data/<ns>/structure/<path>.nbt`, https://minecraft.wiki/w/Commands/place):
- `/place template <id> [pos] [rotation] [mirror] [integrity] [seed] [strict]`. This places blocks at a position, from functions or command blocks.
  Can be used without the experimental warning, because the `structure/` folder is not a registry.
- `/place jigsaw <pool> <target> <max_depth> [pos]` and `/place structure <structure> [pos]`. These need
  `worldgen/template_pool`, `worldgen/structure` and `worldgen/structure_set`, which are dynamic registries and so trigger the experimental warning.
- `/place feature` accepts inline feature definitions (26.3).
- Structure blocks (LOAD mode) and the 26.2+ `minecraft:template` worldgen feature (26.3 added `processors`) also work.
- For our generator, writing blocks straight into chunks is simpler. Use templates for things that must be (re)placed at runtime.

## 7. Breaking changes 1.21.x to 26.3 to isolate behind a version layer

World and save format:
- **26.1:** world folder restructure (`dimensions/<ns>/<path>/`, `players/`, namespaced `data/minecraft/*.dat`).
  `level.dat` lost game rules, `WorldGenSettings`, weather, the dragon fight and others. Difficulty became `difficulty_settings` with a string value.
  `Player` became `singleplayer_uuid`. `generate_features` became `generate_structures` (https://minecraft.wiki/w/Java_Edition_26.1).
- **26.3:** block state NBT `Name`/`Properties` became `id`/`properties` (chunks *and* structure templates). Chunk status values
  `noise`, `surface` and `carvers` became `terrain`. `level.dat` gained `version_history`. Explorer maps got their own item IDs.
- **26.4:** root `Status` became `status`. Biomes are stored per block (4096 entries instead of 64).
  Checked against the 26.4 jar and server: section 30.
- 1.21.x entity and item NBT changes: entity `attributes` and modifier `id` (1.21). Equipment moved to an
  `equipment` compound, and text components in NBT and commands are SNBT instead of JSON, with snake_case
  `click_event`/`hover_event` (1.21.5) (UNCERTAIN details; see https://minecraft.wiki/w/Java_Edition_1.21.5).

Datapacks:
- Pack format numbers change every release. `min_format`/`max_format` replaced `pack_format` in 1.21.9.
- 1.21.11: game rule IDs became snake_case. The game-test `game_rules` environment uses `rules`.
- 26.1: data-driven villager trades (`villager_trade`, `trade_set`), world clocks and timelines (`/time` is now clock-based,
  and `/time set` markers changed), and the `#dirt` tag split.
- 26.2: entity predicates use component-style keys (`"minecraft:entity_type"`, `"minecraft:effects"`), and **unknown predicate
  keys are now rejected**. Type-specific predicates were renamed. `/team ... color` accepts only snake_case.
  `HurtByTimestamp` was removed (https://minecraft.wiki/w/Java_Edition_26.2).
- 26.3: worldgen registries renamed (`configured_feature` to `feature`, `configured_carver` to `carver`), many density-function,
  noise and feature types renamed or removed, `#brewing_fuel` tag removed (replaced by a component), the `block_transformer`
  component must reference the registry, `/item` and `execute if items` take slot sources, `/publish` lost its gamemode argument,
  `/give` returns errors instead of 0, new `/compute`, and **sign text is no longer resolved by default** (`allow_op_features`)
  (https://minecraft.wiki/w/Java_Edition_26.3).

Suggested version-layer boundary: (a) the pack.mcmeta format range, (b) DataVersion and the `Version` compound, (c) the folder
layout, (d) the `level.dat` and SavedData schemas, (e) block state, palette and status serialization, plus biome storage, (f) heightmap
and section packing, (g) entity, item and text component NBT, (h) command syntax in emitted functions (snapshot-test the output
by loading it in a headless server; function parse errors appear in the log on `/reload`).

## 8. Verified on the 26.3 dedicated server (2026-11-23)

From `scripts/smoke-test.sh` runs and a reference world the server created itself (`level-name=ref_world`):
- Folder layout of section 5 is exact: `data/minecraft/*.dat` (world_gen_settings, game_rules, weather,
  world_clocks, scoreboard, ...), `dimensions/minecraft/<dim>/{region,data}`. The server creates every file we
  leave out; we only write `level.dat`, `world_gen_settings.dat`, region files and `datapacks/`.
- `pack.mcmeta` with only `description`, `min_format: 121`, `max_format: 121` loads with no warning.
  `datapack list` shows `[file/fantasylife (world)]` enabled.
- A full chunk saved by vanilla has no `entities` key (proto-chunks have `entities: []`), and has
  `structures{References,starts}`, `block_ticks`, `fluid_ticks`, `PostProcessing`. We omit all of these; no warnings.
- A new 26.3 world lists `minecart_improvements`, `redstone_experiments`, `trade_rebalance` under
  `DataPacks.Disabled`; we write the same.
- The dedicated server loads no spawn chunks without players ("Loading 0 persistent chunks"); use
  `forceload` to inspect blocks from the console.
- `forceload add|remove <from> <to>` covers at most 256 chunks per command (26.3 jar,
  `ForceLoadCommand`, message `commands.forceload.toobig`); larger areas fail. Forcing is a per-chunk
  flag, not a counter: one `forceload remove` unforces a chunk whoever forced it.
- Still untested: auto-enable of a pack *not* listed in `DataPacks` (we list ours) and singleplayer
  prompts. (Omitting heightmaps and entity region files: see 8b.)

### 8b. Verified for MCRPGXML's back end (2026-11-28) [JAR, SERVER]

From `scripts/smoke-test.sh` in this repo (demo world loaded on the 26.3 server, then the saved
files inspected):
- **Heightmaps can be omitted.** [JAR] `SerializableChunkData.read` sets the saved heightmaps, then
  calls `Heightmap.primeHeightmaps` for every type in `status.heightmapsAfter()` that was missing.
  [SERVER] Our chunks have no `Heightmaps`; `execute positioned over motion_blocking` found the
  right surface, and the re-saved chunks have all four types (37 longs each).
- **Entity chunks** (`dimensions/minecraft/overworld/entities/r.X.Z.mca`) as
  `{DataVersion, Position:[I;cx,cz], Entities:[...]}` load: a villager written with only `id`,
  `Pos`, `Motion`, `Rotation`, `UUID`, `CustomName` (plain string), `CustomNameVisible`, `NoAI`,
  `Invulnerable`, `PersistenceRequired`, `Tags` was found by `@e[...,name=...]`; the game filled
  in `VillagerData` (`minecraft:none`, plains) and the rest.
- **`data/minecraft/game_rules.dat` may be partial**: `{data:{"minecraft:advance_time":0b,...},
  DataVersion}` with only the rules we set; `gamerule advance_time` reported false, no warnings.
- Chest `Items:[{id, count:<int>, components:{"minecraft:custom_name":..., "minecraft:lore":[...]},
  Slot:<byte>}]` and `CustomName` load and match `execute if data block`.
- **A dedicated server overwrites `level.dat` `GameType`** with `gamemode` from `server.properties`
  (default survival), as it does for difficulty. Singleplayer uses ours (adventure); a server
  needs `gamemode=adventure` (`force-gamemode=true` also resets players on join [WIKI]).
- **Spawn protection blocks using blocks, not just breaking them** [JAR, 26.3]: `ServerGamePacketListenerImpl.handleUseItemOn`
  checks `MinecraftServer.isUnderSpawnProtection` and `ServerLevel.mayInteract` before `useItemOn`, so non-operators
  can't open chests or press buttons within `spawn-protection` (default 16) of spawn. Adventure maps want `spawn-protection=0`.
  All of `level-name`, `gamemode`, `force-gamemode`, `difficulty`, `spawn-protection` are keys of 26.3's `DedicatedServerProperties` [JAR].
- The server bundler accepts `-DbundlerRepoDir=<dir>` (read from `net/minecraft/bundler/Main`), so
  one unpacked library cache serves runs from any working directory.

## 9. Datapack commands verified for Milestone 1 (2026-11-23)

Checked against the 26.3 jar (`javap`, bundled data) and on the 26.3 server (console + `scripts/smoke-test.sh`).
All syntax lives in `src/version.rs`.

- **Day length: native clock rate.** [JAR `TimeCommand`, SERVER] 26.3 has `/time [of <clock>] rate <float>`
  (0.00001..1000, "Clock minecraft:overworld will now advance at 0.5x normal rate"). 20 min/day = rate 1, so
  `--day-length N` emits `time rate 20/N` on load. Measured: rate 0.5 advanced the clock ~52 ticks in ~4.5 s.
  No `advance_time false` + `time add` loop is needed. Not yet checked in-game: that the client's sky follows the rate.
- **`/time` is clock-based.** `time query daytime` is gone. `time query time` returns the overworld clock's total ticks
  (keeps growing across days); `time query gametime` still exists. `time set day|night|noon|midnight` jumps *forward*
  to the next time marker of `minecraft:day` timeline (day 1000, night 13000, noon 6000, midnight 18000);
  `time set <n>` sets the total. Also `time pause|resume`. `time query timeline minecraft:day` failed to parse on the
  console ("Can't find element 'minecraft:timeline'"), so we compute `total / 12000` for the shift number instead.
- **Game rules** [JAR `GameRules`, SERVER]: `keep_inventory`, `immediate_respawn`, `respawn_radius` (was spawnRadius),
  `players_sleeping_percentage`, `mob_griefing`, `pvp`, `spawn_mobs`, `spawn_monsters`, `spawn_patrols`,
  `spawn_phantoms`, `spawn_wandering_traders`, `advance_time` (was doDaylightCycle). Command: `gamerule <id> <value>`.
- Scoreboard objective names longer than 16 characters work (`fantasylife.done_woodcutter`). Criterion
  `minecraft.custom:minecraft.leave_game` is valid.
- **Loot tables changed shape in 26.3** [JAR data]: pools/entries use `"condition": {...}` (single, with `"type"`) and
  `"modifier": [{"type": "minecraft:set_count", ...}]` instead of `conditions`/`functions`/`function`. We use
  `minecraft:set_custom_data` with an SNBT string `tag`; loads without warnings and drops tagged items [SERVER].
- Player data keys [JAR]: `Inventory` (slots 0-35), `equipment` (`head`,`chest`,`legs`,`feet`,`offhand`),
  `LastDeathLocation.pos`. Item stacks in lists: `{id, count, components, Slot}` (`Slot` is a byte).
  Mob keys: `DeathLootTable`, `equipment:{mainhand:...}`, `drop_chances`. Item entity: `Age`, `PickupDelay`.
  Interaction entity: `interaction`, `attack`, `width`, `height`, `response`.
- Text components are SNBT: `click_event:{action:"run_command",command:"/trigger ..."}` [JAR `ClickEvent$RunCommand`];
  SNBT strings support `\n` [JAR `SnbtGrammar`]. Sign block entity: `front_text:{messages:[4 components]}`, `is_waxed`.
- Book: `written_book_content={title, author, pages:[component, ...]}` (parses on load; layout untested in-game).
- `/summon` with any data skips random spawn gear (no `finalizeSpawn`), so arena mobs get weapons explicitly.

## Sources
- Local jar: `~/.minecraft/versions/26.3/26.3.jar` (`version.json`, data files, class constants)
- https://minecraft.wiki/w/Java_Edition_26.3, https://minecraft.wiki/w/Java_Edition_26.3_Snapshot_7,
  https://minecraft.wiki/w/Java_Edition_26.3_Snapshot_10, https://minecraft.wiki/w/Java_Edition_26.2,
  https://minecraft.wiki/w/Java_Edition_26.1
- https://minecraft.wiki/w/Pack_format, https://minecraft.wiki/w/Pack.mcmeta, https://minecraft.wiki/w/Data_pack
- https://minecraft.wiki/w/Java_Edition_level_format, https://minecraft.wiki/w/Chunk_format,
  https://minecraft.wiki/w/Region_file_format
- https://minecraft.wiki/w/GameTest, https://minecraft.wiki/w/Commands/test, https://minecraft.wiki/w/Commands/datapack
- misode.github.io was not fetched directly (it is a JS app). Use its generators to check JSON schemas for test instances, dialogs and so on.

---

Sections 10-13 were researched 2026-11-24 for Milestone 2b (tasks R1-R3). They are web research only:
nothing here was checked against the jar or the server yet. Each **UNVERIFIED** item names the
exact check to run. Some statements are marked **[CODE-MEMORY]**: they come from the researcher's
knowledge of decompiled vanilla code from 1.20/1.21, not from a page fetched today. Treat them as
likely but unconfirmed for 26.3.

## 10. Map item data files (R1, starter map)

**What a map is.** A held map (`minecraft:filled_map`) does not carry its picture. The item only
stores a number, its **map id**. The picture and the map's settings live in a separate data file in
the world folder, one file per id. So the generator can draw a map by writing that file itself and
then hand out a `filled_map` item with the same id.

### Where the files go (26.x)
- **`<world>/data/minecraft/maps/<id>.dat`**, e.g. `data/minecraft/maps/0.dat`. Until 26.1 this was
  `<world>/data/map_<id>.dat`. 26.1 Snapshot 6 moved the files into the namespaced `data/minecraft/maps`
  folder and dropped the `map_` prefix ([WIKI Map_item_format](https://minecraft.wiki/w/Map_item_format),
  [WIKI 26.1 Snapshot 6](https://minecraft.wiki/w/Java_Edition_26.1_Snapshot_6)).
- Maps are **shared across dimensions**, so they go in the top-level `<world>/data/`, not in
  `dimensions/minecraft/overworld/data/`. The overworld folder only holds `raids.dat`, `world_border.dat`
  and `chunk_tickets.dat` ([WIKI Java_Edition_level_format](https://minecraft.wiki/w/Java_Edition_level_format),
  [Mojang 26.1 Snapshot 6 changelog](https://www.minecraft.net/en-us/article/minecraft-26-1-snapshot-6)).
- **Id counter:** `idcounts.dat` was renamed to **`last_id.dat`** in 26.1 Snapshot 6 ([WIKI 26.1 Snapshot 6](https://minecraft.wiki/w/Java_Edition_26.1_Snapshot_6)).
  **VERIFIED (2026-11-24, 26.3 jar + server):** the file is **`<world>/data/minecraft/maps/last_id.dat`**
  (`MapIndex` SavedData id `minecraft:maps/last_id`), gzipped `{data:{map:<int, last id used>}, DataVersion:5023}`.
  `getNextMapId` returns `map + 1`. Server test: with our `0.dat`, `1.dat` and `last_id` = 1, a crafter
  zooming out map 1 made `2.dat` and wrote `map:2`; our files were not rewritten by `save-all`.
  (The 26.3 jar is not obfuscated, so `javap -c -p -constants` on its classes shows the real names.)
- **Why the counter matters:** a player who crafts and opens a new map gets id `last + 1`. If we write
  map 0 but no counter, the first map a player makes may get id 0 and **overwrite our starter map** for
  everybody. Always write `last_id.dat` with the highest id we used.

### NBT layout of `<id>.dat`
Gzipped NBT, root `{data:{...}, DataVersion:5023}` ([WIKI](https://minecraft.wiki/w/Map_item_format)):

| Field | Type | Meaning |
|---|---|---|
| `scale` | byte 0-4 | zoom; one pixel = 2^scale x 2^scale blocks (128, 256, 512, 1024, 2048 blocks across) |
| `dimension` | string | `"minecraft:overworld"` (a dimension id since 1.16) |
| `xCenter`, `zCenter` | int | world coordinates at the centre of the map |
| `trackingPosition` | byte | 1 = show player markers |
| `unlimitedTracking` | byte | 1 = show a small dot for players far off the map edge |
| `locked` | byte | 1 = locked (see below) |
| `banners` | list | banner markers (may be empty) |
| `frames` | list | item-frame markers (may be empty; managed by the game) |
| `colors` | byte array, 16384 | 128x128 pixels, index `x + z*128`, row 0 = north edge, column 0 = west edge |

- Notes: maps are always 128x128 pixels. When the game creates a map it snaps the centre to a grid
  ([WIKI Map](https://minecraft.wiki/w/Map)), but a file we write can use any centre. `xCenter`/`zCenter`/`scale`
  only control where player markers are drawn.
- **Banner and frame entry keys changed in 1.21.5 (25w05a, "filled map data format changed"),** and the
  wiki still shows the old `Color`/`Name`/`Pos{X,Y,Z}` and `EntityId`/`Rotation`/`Pos` keys. The 1.21.5
  frame record has `pos`, `rotation` and `entityId` ([mappings.dev 1.21.5 MapFrame](https://mappings.dev/1.21.5/net/minecraft/world/level/saveddata/maps/MapFrame.html)),
  so the on-disk keys are probably snake_case codec keys (`pos` as an int array, `color`, `name`).
  **VERIFIED in the 26.3 jar (`MapBanner` codec):** `{pos:[I;x,y,z], color:"<dye>", name:<text component, optional>}`.
  Banner markers are dropped only by `checkBanners`, which skips locked maps, so a locked map keeps named
  markers without real banner blocks. The server loaded a map file with such banners without complaint;
  how the labels look in game is **UNVERIFIED** (needs a client).
- The top-level field names (`xCenter`, `trackingPosition`, ...) kept their camelCase spelling through 1.21.5,
  as far as the wiki shows. **VERIFIED for 26.3** (`MapItemSavedData` codec, and a map file made by the 26.3
  server): `dimension`, `xCenter`, `zCenter`, `scale` (byte), `colors`, `trackingPosition`, `unlimitedTracking`,
  `locked` (booleans as bytes), `banners`, `frames`; the last six are optional.

### Giving the map
- The item component is **`minecraft:map_id`** (int). Example: `give @s minecraft:filled_map[minecraft:map_id=0]`
  ([WIKI Data_component_format](https://minecraft.wiki/w/Data_component_format)).
- **`minecraft:map_decorations`** adds icons that are stored on the item, not in the map file. This is the
  explorer-map "X marks the spot" mechanism, and a good way to mark job sites:
  `map_decorations={mine:{type:"minecraft:target_x",x:120.0d,z:-40.0d,rotation:180.0f}}`
  (`x`/`z` are world coordinates, as doubles). Types include `red_marker`, `blue_marker`, `target_x`,
  `target_point`, `red_x`, the 16 `banner_<colour>` icons, village and structure icons, plus the 26.3 additions
  `abandoned_camp`, `ancient_city`, `desert_pyramid`, `mineshaft`, `ocean_ruin_warm`
  ([WIKI map_decorations](https://minecraft.wiki/w/Data_component_format/map_decorations)). These icons
  have no text labels; only banner markers in the map file carry names.
- **26.3 removed `minecraft:map_color`** ("maps are no longer drawn as a tinted overlay"). Do not emit it.
  Explorer maps are now separate item ids, so the starter map must be plain `minecraft:filled_map`
  ([WIKI 26.3](https://minecraft.wiki/w/Java_Edition_26.3)).
- `map_post_processing` is internal (copy/lock in crafting) and should not be written.

### Locked maps
- **A locked map never changes, even when the terrain changes.** It can be copied (copies are also locked)
  and cannot be zoomed out ([WIKI Map](https://minecraft.wiki/w/Map)). **We must write `locked:1b`.**
  Otherwise, as soon as a player holds the map, the game redraws the pixels around the player from the
  real terrain and overwrites our picture.
- Player markers on a locked map: in vanilla code, the marker update (`tickCarriedBy`) runs for every
  held map, and only the terrain redraw checks `locked` [CODE-MEMORY]. So a locked map with
  `trackingPosition:1b` should still show a "you are here" arrow (in 26.3 the arrow shows the player's
  facing, [WIKI 26.3](https://minecraft.wiki/w/Java_Edition_26.3)). **UNVERIFIED:** check in game
  by holding the starter map and walking.
- Players off the map get an edge pointer up to a distance that depends on scale (256 blocks at scale 0,
  up to 4096 at scale 4) ([WIKI Map](https://minecraft.wiki/w/Map)).

### Colours
- A pixel byte = `base_id * 4 + shade`. Base ids run **0-61** (0 = transparent, so bytes 0-3 draw nothing).
  Bytes above 127 are stored as negative signed bytes (e.g. 248 -> -8)
  ([WIKI Map_item_format](https://minecraft.wiki/w/Map_item_format)).
- Shade multipliers: each RGB channel times `m/255`, rounded down, with **shade 0 = 180, 1 = 220, 2 = 255
  (the base colour), 3 = 135** ([WIKI](https://minecraft.wiki/w/Map_item_format)). Vanilla terrain only uses
  shades 0-2. Shade 2 is "higher than the pixel to the north", 0 is "lower", 1 is level; water uses depth plus a
  checkerboard [CODE-MEMORY; the wiki confirms only the north-neighbour rule and that shallow water is lighter,
  [WIKI Map](https://minecraft.wiki/w/Map)]. Since our map is locked, we can choose shades freely, e.g. by
  height difference to the north, for a relief look.
- Common base colours (RGB) from the wiki table: 1 GRASS 127,178,56; 2 SAND 247,233,163; 7 PLANT 0,124,0
  (leaves, flowers); 8 SNOW 255,255,255; 10 DIRT 151,109,77 (dirt, dirt path); 11 STONE 112,112,112 (stone,
  cobblestone, ores); 12 WATER 64,64,255; 13 WOOD 143,119,72 (oak planks); 26 COLOR_BROWN 102,76,51 (dark oak);
  28 COLOR_RED 153,51,51 (bricks); 34 PODZOL 129,86,49 (spruce); 59 DEEPSLATE 100,100,100. The full 62-row
  table with example blocks is on the wiki page ([WIKI](https://minecraft.wiki/w/Map_item_format)).
- **Our table** (`src/version/map.rs`) was dumped from the 26.3 jar itself: a scratch Java program on the
  server jar's classpath ran `Bootstrap.bootStrap()` and printed `MapColor.byId(i).col` and every block state's
  `getMapColor(...)` for the blocks we place. Logs (top vs bark), wheat (age 6-7 is yellow) and waterlogged
  barriers depend on the state.
- **Block -> colour is not a data file.** The base colours are constants in the `MapColor` class, and each
  block's colour is set in Java code (`Blocks`, `.mapColor(...)`), sometimes by state. Logs, for example,
  use one colour for the top (axis y) and another for the bark [CODE-MEMORY]. Nothing in `data/` or `assets/`
  lists it. The generator therefore needs its own table covering just the blocks we place, copied from the wiki
  table. To verify a few entries against 26.3: `javap -c` the `MapColor` static initializer for the RGB
  ints, or (more practical) look at a map of a test area drawn by the game.
- 26.3 changed how the client draws maps (no tinted overlay), but nothing found says the palette or the
  byte encoding changed ([WIKI 26.3](https://minecraft.wiki/w/Java_Edition_26.3)). **UNVERIFIED**: confirm
  with a test map in game.

## 11. Pre-placed flowing water (R2: rivers, rapids, waterfalls)

**Background.** Water in Minecraft does not flow continuously. A water block only recomputes itself
when it gets a **scheduled fluid tick**. Such a tick is scheduled when the water is placed by the game
or when a neighbouring block changes (a "block update"). Spreading runs at **one block per 5 game
ticks**, up to **7 blocks** sideways on flat ground, and without limit downward
([WIKI Water](https://minecraft.wiki/w/Water)). A generator that writes blocks straight into chunks
causes no block updates.

### What happens to written water on load
- **It stays frozen as written until something nearby causes a block update.** The wiki says water only
  changes "when specifically triggered by a block update", and that generated structures not triggering
  block updates is the main cause of water "glitches" ([WIKI Water](https://minecraft.wiki/w/Water)).
  Loading a chunk does not tick its fluids unless the chunk carries scheduled ticks (below).
- Frozen flowing water still looks and behaves like flowing water. The texture animates, and the push
  on swimmers and items is computed from the neighbouring water heights when needed, not stored
  [CODE-MEMORY]. So a correct frozen layout is indistinguishable from a live one.
- The danger: **any** later block update next to the water re-runs the rules there, and the change can spread down
  the river. A player placing or breaking a block, a door, our own `setblock`/`fill`, or a wind charge
  toggling something are all enough. If the written layout is not what vanilla would compute, the river
  visibly rearranges or spills.
- **Conclusion: write water that is already a vanilla fixed point.** Then it does not matter whether it
  ever ticks.

### Water block states
- In chunks, all water is the block `minecraft:water` with a `level` property ([WIKI Water](https://minecraft.wiki/w/Water)):
  `level=0` is a source. `level=1..7` is flowing water; the block level is reversed relative to the
  internal fluid amount, so `level=1` is the strongest flow, 7 blocks of reach left, and `level=7` the
  weakest. `level=8` is falling water (water with water above it). Values 9-15 only come from commands.
  There is no `flowing_water` *block*; `minecraft:flowing_water` is only a fluid id, used in fluid ticks.
- Game rule `water_source_conversion` (default true) controls the "infinite source" rule: a flowing block next
  to **two or more sources**, standing on a solid block or a source, becomes a source
  ([WIKI Water](https://minecraft.wiki/w/Water), [WIKI Game_rule](https://minecraft.wiki/w/Game_rule)).

### Chunk fields for scheduled ticks (26.x)
- **`fluid_ticks`**: a list of compounds `{i:<fluid id>, x, y, z (absolute ints), t:<delay ticks, may be
  negative>, p:<priority int>}`. **`block_ticks`** has the same shape for blocks. These have kept these names since
  21w43a ([WIKI Chunk_format](https://minecraft.wiki/w/Chunk_format)). A vanilla 26.3 full chunk contains both
  keys (section 8 [SERVER]). Ticks run only once the chunk is within simulation distance of a player.
  - `i` must match the fluid actually at the position: `minecraft:water` for a source and
    `minecraft:flowing_water` for flowing/falling water. The tick is dropped if the type differs
    [CODE-MEMORY]. **UNVERIFIED:** check by saving a world while water is mid-flow and reading a chunk's `fluid_ticks`.
- **`PostProcessing`**: a list of 24 lists (one per section, bottom up) of shorts. Each short packs a
  section-relative position as nibbles `0ZYX`: `x | y<<4 | z<<8` ([WIKI Chunk_format](https://minecraft.wiki/w/Chunk_format)).
  When the chunk starts ticking, the game updates these positions, and for fluids it runs a fluid tick
  without needing the right fluid id [CODE-MEMORY]. The wiki describes it only for proto-chunks becoming
  full. **UNVERIFIED** whether a chunk already saved as `full` still applies it; check by `javap -c` on
  `LevelChunk.postProcessGeneration` and `SerializableChunkData` (is `PostProcessing` read for level chunks?).
- Either field makes the game finish the flow itself. Settling takes a few seconds once a player is
  near, and players may see it happen.

### Recommended layouts (all stable without any ticks)
1. **Still water (lakes, calm river stretches, plunge pools): all sources.** Sources never change. Every
   horizontal neighbour and the block below must be solid or water, or the first block update spills water out.
2. **Waterfall:** a source (or the last source of a pool) at the lip; below it a column of `level=8` (falling)
   water down to the landing; the landing is a **source pool** at least 1 deep. A falling block above water
   does not spread sideways [CODE-MEMORY], so a 1-wide column is stable. Put solid blocks beside the lip
   source if the fall must stay 1 wide.
3. **Rapids / cascade = a staircase of source pools.** Each pool is one block (or more) lower than the one
   before. Each pool can be any length, because sources do not decay. At each step the game puts one row of
   flowing water (`level=1`, i.e. one step from a source) on top of the first row of the lower pool. That row
   has the visible slope and a downstream push. Write that row too; even if we leave it out, an update only adds
   it back, which is harmless. Channel walls must be solid at water height.
4. **Long sloped flowing runs** (a real current over a distance) work only up to 7 blocks from the last
   source or landing point. Each cell's level must equal (strongest horizontal neighbour - 1), cells with water
   above are `level=8`, and no cell with reach left may border air it could flow into. Water also prefers to
   flow toward a drop within 4 blocks, so in wide channels the game would not fill side cells by itself. Pre-filled
   side cells that follow the level rule are still stable [CODE-MEMORY].
   Avoid layouts where a flowing block touches two sources while standing on solid ground or a source, since
   it turns into a source.

**Suggested test (for L4):** write the rapids/waterfall into a test chunk **with** `fluid_ticks` on every
water block, run the server with a player or `forceload` for ~200 ticks, save, and compare each water
block's `level` against what the generator wrote. Identical means the layout is a true fixed point. This
uses game ticks, not wall time.

## 12. Summoned breeze, vex and phantom (R3, mountain route)

General rules for all three (Java):
- **Despawning:** a `/summon`ed monster is **not** persistent by default. It despawns at once when no player
  is within 128 blocks. With no player within 32 blocks it has a 1/800 chance per tick after 30 s idle (10 s in
  light above 12). All of them vanish on Peaceful. `PersistenceRequired:1b` in the summon NBT stops
  natural despawning; so does a name tag or the mob picking up an item
  ([WIKI Mob_spawning](https://minecraft.wiki/w/Mob_spawning)). **Summoned mobs do not count toward the
  mob cap** (same source), so the datapack's own caps are the only limit.
- **Home leash:** `home_pos:[I;x,y,z]` + `home_radius:<int>` are generic mob fields that limit
  pathfinding ([WIKI Entity_format](https://minecraft.wiki/w/Entity_format)). The wiki says bats, slimes,
  magma cubes, **phantoms** and ender dragons may ignore it. Our golem test showed that goal-based mobs
  also refuse targets outside home (`docs/research/golem-guards.md`).
- **Adventure mode:** hostile mobs treat adventure players like survival players. Only creative and
  spectator players are exempt. The wiki confirms this explicitly for phantoms only, which do not attack
  creative players ([WIKI Phantom](https://minecraft.wiki/w/Phantom)). The rest is [CODE-MEMORY], to confirm in R4-style server tests.
- `/summon` with any NBT skips random spawn equipment (section 9), and probably all spawn setup.

### Breeze
- **No trial spawner needed.** Naturally it only appears from trial spawners in trial chambers, but it is an
  ordinary entity with a spawn egg ([WIKI Breeze](https://minecraft.wiki/w/Breeze)), so `/summon minecraft:breeze`
  works like any mob. **UNVERIFIED** in 26.3 only in the sense that nothing was run.
- 30 HP. It shoots wind charges at players or iron golems within **16 blocks** (cooldown 32 ticks). A hit does 1 HP
  (1.5 on Hard), but the wind burst knocks players back and can cause **fall damage**. It leaps up to **15 blocks
  sideways and 5 up**, and takes no fall damage ([WIKI Breeze](https://minecraft.wiki/w/Breeze)).
  **Design warning:** on a narrow mountain path, breezes can knock players off ledges. Put them on wide
  shelves, or accept that as the hazard.
- Breeze rods drop only when a player or a tamed wolf kills it; it also drops 10 XP.
- It has no breeze-specific NBT. Its AI is "brain"-based like the warden's, not goal-based. Its idle stroll
  probably uses the same random-position helpers that respect `home_pos`, but its attack leaps do not
  [CODE-MEMORY]. **UNVERIFIED:** summon one with `home_pos`/`home_radius:6` and watch whether it stays
  within the radius over a few hundred ticks. Plan a teleport-back leash in any case.

### Vex
- Flies and **passes through any block**, including mountain rock ([WIKI Vex](https://minecraft.wiki/w/Vex)). Expect vexes
  to come out of cliffs. 14 HP. It deals 3/4/6 HP unarmed (Easy/Normal/Hard, Java) or more with the iron sword an
  evoker gives it; a summoned vex needs its sword put in `equipment` explicitly.
- **Wandering:** with `bound_pos:[I;x,y,z]` set, an idle vex picks random air spots in a **15x11x15** box
  around it. A plain `/summon` has no `bound_pos` and wanders freely, so **set `bound_pos` in the summon NBT**.
  Once it has a target it chases it (with an evoker, up to about 128 blocks) and then floats back
  ([WIKI Vex](https://minecraft.wiki/w/Vex)). NBT renamed in 1.21.5 (25w07a): `BoundX/Y/Z` -> `bound_pos`,
  `LifeTicks` -> `life_ticks` ([WIKI 25w07a](https://minecraft.wiki/w/Java_Edition_25w07a)).
- **Lifetime:** `life_ticks` counts down by 1 per tick. At 0 the vex takes damage, the counter resets to 20,
  and this repeats until it dies. Evoker vexes start dying after 30-119 s. Vexes from `/summon`, spawn eggs or
  spawners have no limit ([WIKI Vex](https://minecraft.wiki/w/Vex)). Writing `life_ticks:<n>` in the summon NBT
  should give the limit [CODE-MEMORY: the limit is on when the tag is present]. Good for "spirit
  ambush" mobs that clean themselves up. Damage per pulse is 1 HP [CODE-MEMORY], so about 14 more seconds.
- Vexes do not burn in daylight.

### Phantom
- **Burns in sunlight**, like most undead ([WIKI Phantom](https://minecraft.wiki/w/Phantom)). Phantoms on the
  route are therefore night-only, which fits "monsters by night". Kill or remove them at dawn, or they burn
  and drop loot. If a day phantom is ever wanted, an infinite `fire_resistance` effect should prevent the
  burn damage [CODE-MEMORY], **UNVERIFIED**.
- **Natural spawning needs insomnia** (3+ days without sleep; game rule `spawn_phantoms`), but that is about
  natural spawns only. A summoned phantom targets players from up to **64 blocks** regardless
  [WIKI Phantom; insomnia independence is CODE-MEMORY, **UNVERIFIED**]. Turning `spawn_phantoms` off stops
  random insomnia phantoms without affecting ours.
- **Does not stay near its spawn point.** It circles an `anchor_pos` (int array; defaults to the spawn
  location) about 15-25 blocks out and 24-35 blocks up, and swoops every 8-12 s. After each swoop, the anchor
  **moves to a point above the target player** ([WIKI Phantom](https://minecraft.wiki/w/Phantom)). It ignores
  `home_pos` ([WIKI Entity_format](https://minecraft.wiki/w/Entity_format)). Phantoms will follow a player along
  the route and into town. **A datapack leash is required**, e.g. remove (or teleport back) any route phantom
  more than N blocks from its anchor marker, or when no player is in its segment.
- `size` (int 0-64; renamed from `Size` in 1.21.5) makes it bigger and stronger. 20 HP, 2 HP damage
  (3 on Hard) at size 0. It avoids cats within 16 blocks ([WIKI Phantom](https://minecraft.wiki/w/Phantom)).
  It needs open sky above the path; under overhangs it may fly into terrain.
- 26.3 fix: phantoms deflect arrows (MC-298762, [WIKI 26.3](https://minecraft.wiki/w/Java_Edition_26.3)).
  Check that this does not make them unhittable for an archer job.

## 13. Pillagers and vindicators as bandits (outside raids)

- **They are hostile without any raid.** Pillagers attack players, iron golems, wandering traders and adult
  villagers. They see targets from 32 blocks, shoot from up to 8 blocks every 3 s, and pursue up to 64 blocks (Java)
  ([WIKI Pillager](https://minecraft.wiki/w/Pillager)). Vindicators are hostile in general
  ([WIKI Vindicator](https://minecraft.wiki/w/Vindicator)).
- **Weapons must be given explicitly.** In Java, `/summon pillager` with no crossbow gives a passive pillager
  that never attacks ([WIKI Pillager](https://minecraft.wiki/w/Pillager)). Summoned vindicators need an
  `iron_axe` in `equipment.mainhand` too (summon skips spawn gear, section 9).
- **Patrols** ([WIKI Patrol](https://minecraft.wiki/w/Patrol)): 1-8 pillagers following a captain who wears an
  ominous banner. NBT: `PatrolLeader:1b` (captain), `Patrolling:1b` (member). Patrolling mobs walk toward a
  `patrol_target` far away and then pick a new one [CODE-MEMORY], so they leave the area. **Do not use
  `Patrolling` for bandit camps.** Plain summoned illagers use normal random strolling, which respects
  `home_pos`/`home_radius`.
- **Avoid the captain mechanic.** A captain killed outside a raid drops an **ominous bottle** (level I-V).
  Drinking it gives Bad Omen, which becomes Raid Omen in a village and **starts a raid**
  ([WIKI Pillager](https://minecraft.wiki/w/Pillager), [WIKI Patrol](https://minecraft.wiki/w/Patrol)).
  Our town has beds and villagers, so this could trigger a real raid in the city. Bandit leaders should not
  have `PatrolLeader:1b`; give them a different (non-ominous) banner on the head with `drop_chances` 0 for
  the look. As a safety net, set game rule **`raids` = false** (1.21.11+ name; it replaced the inverted
  `disableRaids`, [WIKI Game_rule](https://minecraft.wiki/w/Game_rule)).
- Raider NBT key names other than `PatrolLeader`, `Patrolling` and `patrol_target` (e.g. `CanJoinRaid`,
  `Wave`, `RaidId`) were not confirmed for 26.3. **UNVERIFIED**: `strings` on the `Raider` and
  `PatrollingMonster` classes. 1.21.5 made `patrol_target` not preserved when removed
  ([WIKI 25w07a](https://minecraft.wiki/w/Java_Edition_25w07a)).
- Johnny: a vindicator with `Johnny:1b` (or named "Johnny") attacks almost every mob, including other
  illagers, so do not use it for bandit groups ([WIKI Vindicator](https://minecraft.wiki/w/Vindicator)).
- Illagers do not burn in daylight, so they work as day bandits. Patrol members only despawn when more than
  128 blocks away from players [CODE-MEMORY]; use `PersistenceRequired:1b` plus our own cleanup anyway.

## 14. Giving individual mobs their own look (resource pack + datapack)

Researched 2026-11-24 from the web only (wiki, Mojira). Nothing here was checked against the 26.3
jar or server. **[CODE-MEMORY]** has the same meaning as in sections 10-13.

**Background.** A *resource pack* changes how things look on the client: textures, models and
sounds. A datapack cannot do that. A plain retexture is global, so replacing
`textures/entity/illager/pillager.png` changes **every** pillager. To make individual mobs look
different, the per-entity data has to choose the look. That data is the items the mob is wearing or
holding (data components), plus a few per-entity fields. The resource pack then supplies the
models and textures those fields point to.

**Correction to DESIGN.md "dressed bandits (player-head skins, dyed leather)":** dyed leather
armour **is not visible on pillagers or vindicators in Java** (see 14.2). Player heads and other
head items are visible.

### 14.1 Item look per stack: `item_model` (works on any item, any holder)
- The `minecraft:item_model` component (a string ID) names an *items model definition*. That is a
  JSON file at `assets/<ns>/items/<id>.json` in the resource pack. A missing ID shows the
  missing-model placeholder ([WIKI item_model](https://minecraft.wiki/w/Data_component_format/item_model),
  [WIKI Items_model_definition](https://minecraft.wiki/w/Items_model_definition)). Definitions
  were added in 1.21.4 (24w45a). 26.1 added a `transformation` field (same source).
- The definition can be a plain `model`, or it can branch. `select` on `custom_model_data`
  (strings list) and `select` on `display_context` are the useful branches. The `display_context`
  values include `gui`, `head`, `ground`, `fixed`, `on_shelf`, first-person and third-person hands
  ([WIKI Items_model_definition](https://minecraft.wiki/w/Items_model_definition)). One item can
  therefore show an icon in the inventory and a 3D hat when worn.
- **Per-stack icons and held models work.** The component lives on the stack, so two crossbows
  can look different while both stay `minecraft:crossbow`, which keeps the pillager AI working. A
  custom crossbow definition must copy vanilla's charge/pull branches, or the charging animation
  disappears [CODE-MEMORY].
- Block/item model limits: element coordinates must be within **-16..32**. Display `scale` is
  capped at **4** and item `translation` at **±80**. The `head` display slot is used for "items
  equipped on the heads of certain mobs" ([WIKI Model](https://minecraft.wiki/w/Model)).

### 14.2 Worn equipment per stack: `equippable.asset_id` + `assets/<ns>/equipment/*.json`
- `minecraft:equippable` fields: `slot`, `asset_id`, `camera_overlay`, `allowed_entities`,
  `equip_sound`, `dispensable`, `swappable`, `damage_on_hurt`, `equip_on_interact`,
  `can_be_sheared`, `shearing_sound`. `asset_id` points at `assets/<ns>/equipment/<id>.json`.
  **Without an `asset_id`, an item in the head slot is drawn as its item model, and an item in any
  other slot is drawn as nothing**
  ([WIKI equippable](https://minecraft.wiki/w/Data_component_format/equippable)).
- The equipment asset is `{"layers": {<layer_type>: [{"texture": "ns:path", "dyeable": {...}?,
  "use_player_texture": bool?}]}, "trim_overrides"?: [...]}`. The texture resolves to
  `assets/<ns>/textures/entity/equipment/<layer_type>/<path>.png`. Layer types:
  `humanoid` (head/chest/feet), `humanoid_leggings` (legs), `humanoid_baby` (26.1+), `wings`
  (chest item with `glider`), `wolf_body`, `horse_body`, `llama_body`, `happy_ghast_body`,
  `nautilus_body`, and the `*_saddle` layers. `trim_overrides` is new in 26.3 (snapshot 6)
  ([WIKI Equipment](https://minecraft.wiki/w/Equipment)). Any item, including a stick or leather
  tunic with a new `asset_id`, can therefore wear a fully custom armour texture.
- **Who draws humanoid armour layers:** players, piglins, piglin brutes, all skeleton variants
  (stray, wither skeleton, bogged, parched), all zombie variants (husk, drowned, zombie villager,
  zombified piglin, frostbite), giants, armour stands and mannequins
  ([WIKI Equipment](https://minecraft.wiki/w/Equipment)). The `wings` layer is drawn by the same
  humanoid mobs [CODE-MEMORY: `HumanoidMobRenderer` adds the wings layer; UNVERIFIED].
- **Illagers do not draw armour in Java.** The Armor page lists pillager, vindicator and evoker
  as "can't see armour" only in a Bedrock-only sense, then says "all other mobs can be equipped with
  armor via commands, but the armor cannot be seen". Java illagers fall under that sentence. Villagers are
  explicitly "armour does not render (JE)" ([WIKI Armor](https://minecraft.wiki/w/Armor), "Mob
  armor"). Illagers are also absent from the humanoid list above. **So chestplates, leggings and
  boots, dyed or custom, are invisible on pillagers and vindicators.** A vanilla helmet in the head
  slot is invisible too, because the head layer skips items whose equipment asset has humanoid
  layers [CODE-MEMORY; UNVERIFIED for 26.3].
- **Illagers do draw head-slot items** (the custom head layer). Raid captains show their banner on
  the head ([WIKI Pillager](https://minecraft.wiki/w/Pillager)). MC-124456 "Vindicators, evokers and
  illusioners do not render items on head" was fixed in 18w45a
  ([Mojira MC-124456](https://bugs-legacy.mojang.com/browse/MC-124456)). **The way to dress an
  illager is therefore a head-slot item with no `asset_id`** (or no `equippable` at all) whose
  `item_model` points at a 3D hat/hood/mask model with a `display.head` transform. The model's
  elements are limited to -16..32 and its scale to 4, so a hood, helmet, hat, beard or mask fits
  easily. Shoulder pieces are possible too, but the model turns with the head's yaw and pitch, so
  avoid capes and body armour this way.
  Mainhand items (crossbow, axe) get custom models via `item_model` too. Set
  `drop_chances` to 0 so players do not loot the costume pieces.
- The illager texture's hat/hood overlay area is not drawn for vindicators and evokers ("Won't Fix",
  [MC-116911](https://mojira.dev/MC-116911)). Ignore it.

### 14.3 Player heads with custom skins (`profile` component)
- `minecraft:profile` takes `name`, `id`, `properties` (signed `textures` blob from Mojang),
  and, since **1.21.9-pre1**, the override fields `texture`, `cape`, `elytra` and `model`
  (`wide`/`slim`) ([WIKI profile](https://minecraft.wiki/w/Data_component_format/profile),
  [WIKI 1.21.9-pre1](https://minecraft.wiki/w/Java_Edition_1.21.9_Pre-Release_1)).
  `texture` is a namespaced ID relative to `textures/` without `.png`, e.g.
  `entity/player/wide/steve` (same sources).
  **So a head can use a skin PNG shipped in our resource pack:**
  `player_head[profile={texture:"mcfl:entity/bandit/forest_1"}]`. No Mojang skin server lookup and no
  base64 blob is needed. **UNVERIFIED** in 26.3: whether a profile with only `texture` (no
  name or id) renders on a worn head. The Mannequin page says a profile defaults to `{}`, which suggests it does.
- Without our resource pack, the `properties` route (base64 `textures` value pointing at a
  `textures.minecraft.net` URL) works in vanilla, but it needs the client to download the skin.
- **On illagers:** player heads are skull blocks, which the head layer draws (same layer as
  banners, 14.2), so they appear. **UNVERIFIED (looks):** the illager head is 8x10x8 with a long
  nose, and a worn skull is about 9.5 px [CODE-MEMORY], so the chin or nose may poke through. Check
  in game before committing to this look. A custom `item_model` hood is the safer choice for illagers.
- On zombies and skeletons player heads fit as they do on players.

### 14.4 Per-entity texture variants and the mannequin
- **Data-driven variant registries** in 26.3 cover only `cat`, `chicken`, `cow`, `frog`, `pig`,
  `wolf` (+ sound variants), `zombie_nautilus` and `painting` (section 1, [JAR]). **There is
  nothing for illagers or zombies.** New entries in these registries trigger the
  experimental-settings warning (section 2). A resource pack can retexture the *existing* vanilla
  variants without adding registry entries, which causes no warning.
- **Villager-type outfits are a free per-entity switch:** villagers and zombie villagers carry
  a biome type (desert, jungle, plains, savanna, snow, swamp, taiga) and a profession, and each has
  its own overlay texture ([WIKI Zombie Villager](https://minecraft.wiki/w/Zombie_Villager)). Zombie
  villagers are hostile **and draw humanoid armour** (14.2). The NBT name/format (`VillagerData:{type,
  profession, level}`) is **UNVERIFIED** for 26.3. Retexturing these is global, so naturally spawned
  zombie villagers (5% of zombie spawns) would look like bandits too.
- **Zombie/skeleton "costume" mobs (best full-body option)** [CODE-MEMORY, well-known map-maker
  technique; UNVERIFIED in 26.3]: give a zombie (melee) or skeleton (archer) an infinite
  `invisibility` effect with hidden particles. Invisible mobs still draw their armour, held items
  and head item. Then dress it in custom-`asset_id` armour whose `humanoid` and
  `humanoid_leggings` textures are painted as clothes, plus a player head with a `texture`
  profile. The result is a fully custom human with zombie or skeleton AI. Points to handle:
  - The armour layer is slightly inflated, so the body looks a bit bulky.
  - Zombies and skeletons burn in daylight unless something is in the head slot. A head item counts
    [CODE-MEMORY].
  - Zombies turn into drowned in water.
  - The undead groan sounds stay. `Silent:1b` mutes them per entity.
  - Smite and undead-targeting effects still apply.
- **Mannequin (1.21.9+, Java only)** ([WIKI Mannequin](https://minecraft.wiki/w/Mannequin)):
  a player-model entity with a `profile` (skin), `hidden_layers`, `main_hand`, `pose`, `immovable`,
  `description`, 20 HP, armour and held items. It can be hurt and killed and drops nothing.
  **It has no AI:** `NoAI` is not even among its fields, the page describes no movement or
  attacks, and hostile mobs ignore it (only "Johnny" vindicators attack it). It is
  decorative, so use it for NPCs, shopkeepers and statues. Making one "fight" would need a
  datapack puppet: teleport it every tick onto an invisible real mob and forward hits with
  advancements. That is fragile, and whether the walk animation plays is **UNVERIFIED**.

### 14.5 Shipping the resource pack
- **Format:** resource pack format for 26.3 is **97.1** ([JAR] header table, [WIKI
  Resource_pack](https://minecraft.wiki/w/Resource_pack), [WIKI 26.3](https://minecraft.wiki/w/Java_Edition_26.3)).
  `pack.mcmeta` follows the same `min_format`/`max_format` rules as section 1: emit
  `"min_format": 97, "max_format": 97` (UNVERIFIED that minor `.1` needs `[97,1]`; minor bumps
  are non-breaking, so `97` should be fine). This belongs in `src/version.rs`.
- **Singleplayer:** zip the pack as `resources.zip` in the world folder. It loads when the world opens,
  sits above the vanilla pack, and is **not** sent to LAN guests
  ([WIKI Resource_pack](https://minecraft.wiki/w/Resource_pack), "Preloaded resource packs").
  A Mojira report likewise puts it "in your World's Save File"
  ([MC-89421](https://mojira.dev/MC-89421)). The wiki wording ("the world directory's ...
  `resources.zip`") is ambiguous about a subfolder. [CODE-MEMORY] says the world root
  (`LevelResource("resources.zip")`). **UNVERIFIED:** whether
  1.20.3+ shows a yes/no prompt. [CODE-MEMORY] says it does: `WorldOpenFlows` asks with the
  "server recommends a custom resource pack" screen, and declining loads the world without the pack.
  Check by running `strings` on `WorldOpenFlows` in the jar, or by opening a test world. A broken or
  incompatible `resources.zip` has historically bounced players back to the title screen
  ([MC-260577](https://mojira.dev/MC-260577)), so validate the zip in tests.
- **Dedicated server** ([WIKI Server.properties](https://minecraft.wiki/w/Server.properties)):
  the server ignores `resources.zip`. Set `resource-pack=<http(s) URL to zip>`,
  `resource-pack-sha1=<lowercase hex>` (optional but recommended; it lets clients cache the pack
  and check it), `resource-pack-id=<UUID>` (1.20.3+), `require-resource-pack=true` (players who
  decline are disconnected), and `resource-pack-prompt=<text component>`. The size limit is
  **250 MiB**. **The vanilla server cannot host the file itself:** the URL must be reachable by
  every client. Options are a static file host or GitHub release asset, or any small HTTP server
  next to the game server. Plain `http://` works. A `localhost` URL only works for a player on the
  same machine.
  The generator should write the zip, its sha1, and a ready `server.properties` snippet.
- Without the pack, everything still plays. Custom `item_model`s show the missing-model
  placeholder and custom equipment assets draw nothing. A design that relies on looks should
  therefore require the pack on servers, and the map should mention it in singleplayer.

## 15. Spike S1: Milestone 3 mechanisms on 26.3 (2026-11-25)

Tested on the real 26.3 dedicated server (scratch flat world, console only, no player connected) and
in the unobfuscated 26.3 jar (`javap`). **[SERVER]** = run on the server; **[JAR]** = read from the
code. Anything that needs a real player click is UNVERIFIED until a client test. Time was measured
with `time query gametime`.

**Test setup gotcha:** a dedicated server with no players **stops ticking after 60 s**
("Server empty for 60 seconds, pausing"; `pause-when-empty-seconds=60` is the default). Headless
tests that wait on game ticks must set `pause-when-empty-seconds=-1` in `server.properties`.

### 15.1 Ability items: `consumable` + `consume_item` advancement (recommended)
Item (parses on 26.3 [SERVER]; `consume_seconds:0` is accepted, negative values are rejected):
```
stick[custom_data={fl_ability:'fire_bolt'},
      consumable={consume_seconds:0,animation:'none',has_consume_particles:false,sound:'minecraft:intentionally_empty'},   (26.3; in 26.4 leave `sound` out: section 30)
      use_cooldown={seconds:3,cooldown_group:'fantasylife:fire_bolt'},
      use_remainder={id:'minecraft:stick',components:{'minecraft:custom_data':{fl_ability:'fire_bolt',fl_spent:1b},
                     'minecraft:item_model':'minecraft:blaze_rod','minecraft:use_cooldown':{seconds:3,cooldown_group:'fantasylife:fire_bolt'}}},
      item_model='minecraft:blaze_rod',item_name='Fire Bolt',max_stack_size=1]
```
Advancement (loads without errors [SERVER]):
`{"criteria":{"used":{"trigger":"minecraft:consume_item","conditions":{"item":{"predicates":{"minecraft:custom_data":{"fl_ability":"fire_bolt"}}}}}},"rewards":{"function":"<ns>:on_ability"}}`;
the function revokes the advancement first.

How it runs [JAR: `Item.use`, `Consumable.startConsuming/onConsume`, `ItemStack.use`,
`ServerPlayerGameMode.useItem`]:
- The base item must not override `use()`. Stick or paper work; carrot-on-a-stick, bows and food do not.
  `Item.use` sees `consumable`. With `consume_seconds` 0 (`consumeTicks() <= 0`) it consumes **at once**
  on the right-click: no eating animation, no hold.
- `onConsume` fires `CriteriaTriggers.CONSUME_ITEM` **before** shrinking the stack. The trigger exists
  only for a `ServerPlayer`, so **it cannot fire without a real player**, and we could not test it headless.
  The consume sound always plays in 26.3, so set `sound` to `minecraft:intentionally_empty` there. **In 26.4 that sound is
  gone; leave `sound` out, which means no sound** (section 30).
- **Cooldown:** after a successful use, `use_cooldown` puts the cooldown group on the player's cooldown
  list. `ServerItemCooldowns` sends it to the client, which draws the overlay. `useItem` returns PASS
  while the stack's group is on cooldown, so **reuse is blocked on the server**, not only in the HUD.
  The group is shared by every stack with the same `cooldown_group`, so a re-given copy is still on cooldown.
- **Cooldowns are not saved.** `ItemCooldowns` is a runtime map, and `ServerPlayer` has no save key for it.
  They reset on relog and on respawn. Keep an authoritative cooldown in a scoreboard (game time of
  last use) and treat `use_cooldown` as the overlay + spam guard.
- **Getting the item back:** consuming empties the stack; then `use_remainder` replaces it in the same
  hand. The remainder is a fixed template (`ItemStackTemplate`) and cannot contain itself, so
  `use_remainder` gives the item back **once**. Pattern: the remainder is the same ability marked
  `fl_spent:1b`, with `use_cooldown` kept on it so the overlay group matches. The tick function swaps any
  `*[custom_data~{fl_spent:1b}]` in `weapon.mainhand`/`weapon.offhand` back to the full item. The server
  handles packets between ticks, so the swap lands on the next tick. A reward function cannot fix the hand
  itself: the server writes the result stack into the hand **after** the trigger.
- Right-clicking a usable block (door, chest) or an entity (interaction) uses that instead of the item.
- UNVERIFIED (client): how the overlay looks, a possible flicker from client-side prediction, and how
  the instant consume feels in adventure mode.

Alternatives compared [JAR]:
- `minecraft:using_item` trigger: fires every tick **while** using (needs `consume_seconds` > 0). The
  item is never consumed if released early, but `use_cooldown` is only applied when a use **finishes**,
  so there is no overlay on a tap. Worse.
- Carrot-on-a-stick + `minecraft.used:minecraft.carrot_on_a_stick` stat: `FoodOnAStickItem.use` awards
  the stat but returns PASS (unless the player is riding a pig), so `use_cooldown` never applies (no
  overlay, no block). It also ignores `consumable`, and the scoreboard sees the use a tick late. Use it
  only if no cooldown is needed.
- 26.3 has no command that sets item cooldowns (the jar has no cooldown command class).

### 15.2 `Owner` on arrows and wolves
- **Arrows [SERVER]:** `summon arrow ... {damage:30d,...}` then
  `data modify entity <arrow> Owner set from entity <shooter> UUID`, then set `Motion`. On the hit the
  victim's attacker was the owner (`execute as <victim> on attacker` returned it) and the death message
  read "KillPig was shot by OwnerHusk". `Owner` can also be put directly in the summon NBT as `[I;a,b,c,d]`.
- **`execute on owner` does not work on projectiles; use `on origin`** [SERVER]: `on origin` returned the
  owner for both an arrow and a small fireball; `on owner` returned nothing.
- **Player kill credit [JAR]:** `LivingEntity.hurtServer` calls `setLastHurtByPlayer` when the damage
  source's entity (the arrow's owner) is a player, as with a vanilla bow. The owner must be online
  (resolved by UUID at hit time). UNVERIFIED with a real player; same code path as a bow.
- **Wolves [SERVER]:** `data modify entity <wolf> Owner set from entity <owner> UUID` makes it tame
  (collar appears); `execute as <wolf> on owner` returned the owner, and the wolf walked to its owner.
  The owner was a husk here: any living entity works as an owner. Caveat: NBT taming calls `setTame(true, false)`
  [JAR], skipping the taming side effects, so **health stayed 8** (a hand-tamed wolf gets 40). Summon
  with `attributes:[{id:"minecraft:max_health",base:40d}],Health:40f` (or the value from `game.rs`).
- **Wolf kill credit [JAR]:** `hurtServer` gives player credit when the attacker is a tame `Wolf` with a
  player owner (`getOwnerReference`), so Call Wolf kills count for the druid. UNVERIFIED with a player.

### 15.3 `Motion` on mobs [SERVER]
`data merge entity <mob> {Motion:[1.5d,0.6d,0.0d]}`: an AI husk moved 8.8 blocks and a pig 10.7
blocks along x within 41 ticks, then ground friction stopped them. **A `NoAI:1b` mob did not move at all**,
so passive bosses (`NoAI`) ignore knockback until their AI is turned on. Use about 0.4-0.8 for a bash.
Setting `Motion` on players does not work because the client moves the player (that is why blinks and
charges teleport in steps).

### 15.4 Moving fireballs [SERVER]
- `summon small_fireball <pos> {Motion:[0.5d,0.0d,0.0d]}` flies (it accelerates along its motion;
  `acceleration_power` defaults to 0.1). It hit a husk 6 blocks away within 41 ticks: 20 → 14.1 HP
  and set on fire (`Fire:63`). With zero `Motion` it hangs in the air forever. To aim along a look vector,
  copy a `^ ^ ^1` offset into `Motion`. That sets the direction only; the speed builds up.
- `summon fireball ... {Motion:[...],ExplosionPower:1b}` flies and explodes: with `mob_griefing`
  true it removed 1 plank and left fire. With `mob_griefing` false (our map), a second one broke no blocks.
- **Small fireballs place fire on the block they hit unless the owner is a mob and `mob_griefing` is
  false** [JAR `SmallFireball.onHitBlock`, SERVER]. With `mob_griefing` false, an ownerless one placed
  fire and a husk-owned one did not. **A player-owned Fire Bolt will place fire.** With
  `fire_spread_radius_around_player` 0 (our map), that fire **burned for 2,300+ ticks without going
  out** (the plank survived). D3 must kill bolts before they hit a block, or clear `fire` around the impact.
  Bolts also live forever in loaded chunks; kill them after a max age.
- Credit: setting `Owner` to the caster works as for arrows (`on origin` resolves it).

### 15.5 Interaction entity over a bed [JAR; UNVERIFIED in a client]
Client picking (`LocalPlayer.pick`) raycasts blocks, then entities, and picks the **entity only if it is
strictly closer** than the block hit; on a tie the block wins. A bed is 9/16 of a block high. Cover each bed half with
its own interaction slightly larger than the bed:
`summon interaction <x> <y> <z> {width:1.05f,height:0.6f,response:1b}`. Summoned at block coordinates,
it lands centred: `0 -60 -20` became `0.5,-60,-19.5` [SERVER]. Every ray that would reach the bed then crosses
the box first, so the click goes to the interaction and the bed's own use (spawn point, sleep) never runs.
If the box only **equals** the block's footprint, side clicks tie and go to the bed. Interactions are
always pickable [JAR `Interaction.isPickable`].

### 15.6 Container `lock` with a `custom_data` key [SERVER + JAR]
- `setblock <pos> chest{lock:{predicates:{'minecraft:custom_data':{fl_house:3}}}}` (optionally with
  `items:'minecraft:tripwire_hook'`) loads and is stored as
  `lock:{predicates:{"minecraft:custom_data":"{fl_house:3}"}}`. `data modify block <pos> lock set value {...}`
  works on an existing chest.
- The lock is an ordinary item predicate (`LockCode(ItemPredicate)`), tested against the player's
  **main hand only** [JAR]. `canUnlock` always lets spectators through. The same predicate was tested on an armour
  stand's main hand with
  `execute as <stand> if predicate {type:'minecraft:entity_properties',entity:'this',predicate:{equipment:{mainhand:{predicates:{'minecraft:custom_data':{fl_house:3}}}}}}`.
  It matched a key with `{fl_house:3,fl_bound:1b}` (partial match, so extra keys are fine) and rejected
  `{fl_house:4}` and an untagged hook.
- **Inline/loot predicates use `type`, not `condition`, in 26.3** ("No key type" with `condition`), the
  same change as loot tables (section 9).
- UNVERIFIED (client): the "locked" message, and that a click with the key really opens the chest.
  Hoppers ignore locks, but adventure-mode players cannot place them.

### 15.7 Iron door opened by `setblock` [SERVER]
Place both halves, then rewrite only the lower half with the full state:
`setblock X Y Z iron_door[half=lower,facing=north,hinge=left,open=true]`. The upper half followed at
once through the door's shape update, and `open=false` closed both. No items dropped. **Do not use the `strict`
mode**: it skips neighbour updates, so the upper half stayed closed (a split door). Repeat every property
(`facing`, `hinge`) or the door turns. Redstone power next to the door would override it, so keep
it away from power. No sound plays; add `playsound` for feedback.

### 15.8 Natural regeneration game rule [SERVER + JAR]
`gamerule natural_health_regeneration false` (26.3 name). The old `naturalRegeneration` is rejected
as an unknown argument. The jar's `GameRules` list also includes `fire_spread_radius_around_player`,
`mob_griefing`, `raids`, `spawn_wardens` and `projectiles_can_break_blocks`.

**No blocker for M3.** Design adjustments:
- The ability re-give needs a tick swap (`fl_spent`) on top of `use_remainder`.
- Keep an authoritative scoreboard cooldown, because item cooldowns reset on relog and death.
- Fire Bolt must clean up its fire.
- NBT-tamed wolves need their health set.
- Use `on origin`, not `on owner`, for projectiles.

### 15.9 D3 follow-up checks (2026-11-25) [SERVER]
- `attribute <t> minecraft:max_health modifier add fantasylife:combat_health_5 4 add_value` works;
  `modifier value get <id>` fails when missing; adding an existing id fails, so a replace is
  "add the new id, then remove the old one" (keeps current health from being cut).
- **Wolves:** setting `Owner` with `data modify` re-reads the wolf and resets max health to 8 even
  if it was summoned with `attributes`/`Health:40f`. Set `Owner` first, then
  `attribute @s minecraft:max_health base set 40` and `Health:40f` (stays 40).
- A `marker` in a small fireball's `Passengers` rides it, and **stays behind** (no vehicle) when
  the fireball hits a block or is killed: Fire Bolt's fire cleanup runs from it. `ride ... mount`
  also works for marker on fireball.
- Aim vectors: `execute rotated <yaw> <pitch> summon minecraft:marker run tp @s ^ ^ ^1` moves the
  new marker one block along the rotation (read its `Pos` before and after).
- `damage <t> 6 minecraft:fireball by <bolt> from <owner>` works; a second hit inside the
  target's invulnerability frames is refused ("Target is invulnerable").

## 16. Scoreboard arithmetic (2026-11-29) [JAR]

What `scoreboard players operation <a> <obj> <op> <b> <obj>` computes, which the compiler's
compile-time evaluator must match exactly (docs/EXPANSION.md, "Numbers").

**How it was verified.** Read-only disassembly of the 26.3 server classes (the jar is not
obfuscated), with the Java 25 runtime bundled with the launcher:
`javap -c -p -cp server/versions/26.3/server-26.3.jar net.minecraft.commands.arguments.OperationArgument`
(and `javap -v` for the bootstrap table mapping each operator to its lambda), plus
`javap -c -p ... net.minecraft.util.Mth` for the helpers. Not yet run on the server.

- Scores are Java `int`s: `+=`, `-=`, `*=` are `iadd`/`isub`/`imul`, so they **wrap** at 32 bits
  (`+=` is a method reference to `Integer::sum`; `-=`, `*=` are lambdas doing `isub`, `imul`).
- `/=` calls `Mth.floorDiv(a, b)`, which is `Math.floorDiv`: rounds toward negative infinity
  (`-7 / 2 = -4`, `7 / -2 = -4`; `MIN_VALUE / -1 = MIN_VALUE`).
- `%=` calls `Mth.positiveModulo(a, b)`, which for ints is `Math.floorMod`: the result has the
  sign of the divisor (`-7 % 2 = 1`, `7 % -2 = -1`, `-7 % -2 = -1`). "positive" is a misnomer for
  negative divisors.
- **Division or modulo by zero** (`b == 0`) throws `ERROR_DIVIDE_BY_ZERO`
  (`arguments.operation.div0`) before anything is stored: the command fails and the left score
  keeps its value. (Older versions silently skipped the operation; same end result for the score,
  but now it is a command failure, so `execute store success` would see 0.)
- `=` copies, `<` and `>` are `Math::min` / `Math::max`, `><` swaps.

## 17. Commands the script compiler relies on (2026-11-29) [JAR, SERVER]

Checked for `src/script/` (docs/SCRIPT.md). [JAR] by read-only `javap` of the 26.3 server
classes and the vanilla data in the jar; [SERVER] by `scripts/smoke-test.sh` on the 26.3
server with `examples/tiny`, `tests/maps/script_probe.rml` and the lamplighter map (every
generated function and advancement loads with a clean log; the probe's scores come out as
the compiler's interpreter predicts).

- **Score holders and objective names have no length limit.** [JAR] `ScoreHolderArgument.parse`
  reads up to the next space (a leading `@` is a selector, `*` the wildcard, `#...` a fixed
  name); `ObjectiveArgument` has no length check. So holders like
  `#tiny_hollow/map/first_light/step.done` work [SERVER].
- **`return run function f`** inside `execute if ... run` ends the calling function once `f`
  returns, when `f` ends in an explicit `return` (the compiler always writes one; without
  one it is a failure: section 29) [SERVER: the probe's
  `if`/`else if` chain and loops give the expected scores].
- **`schedule function <id> <n>t append`** runs later as the server [SERVER: the probe's
  `wait 10t`]. `execute as @a[tag=...,limit=1] at @s run ...` in the scheduled function
  restores the player [UNVERIFIED with a real player online].
- **Interaction click advancement.** [JAR] `PlayerInteractTrigger$TriggerInstance` has optional
  `player`, `item` (item predicate) and `entity`, the last two being a single
  `LootItemCondition` in 26.3; the vanilla `husbandry/feed_snifflet.json` uses
  `"entity": {"type": "minecraft:entity_properties", "entity": "this", "predicate": {...}}`.
  `EntitySubPredicates` registers `entity_tags` (`EntityTagPredicate`: `any_of`, `all_of`,
  `none_of`). Our advancement (criterion `minecraft:player_interacted_with_entity`, entity with
  `"minecraft:entity_tags": {"all_of": ["<tag>"]}`, reward function) loads without warnings
  [SERVER]. **UNVERIFIED in a client**: that right-clicking the interaction fires it.
- An `interaction` entity written into the entity chunk with `width`, `height` (floats),
  `response:1b` and `Tags` is found by `@e[type=minecraft:interaction,tag=...]` [SERVER].
- `random value <lo>..<hi>` exists [JAR `RandomCommand`]; not yet run by a smoke test.
- **Frames** (docs/SCRIPT.md "Frames", 2026-11-28) [SERVER: the probe's concurrency checks
  pass with a clean log]: `execute in minecraft:overworld positioned <x y z> summon
  minecraft:marker run function <f>` runs `f` as the new marker; scores on markers (`@s` as a
  holder); `scoreboard players reset @s` (every objective) and `kill @s` remove a marker so it
  no longer matches `@e`; `@e[type=minecraft:marker,tag=...,x=..,y=..,z=..,distance=..0.5]`
  finds them from any context once `in minecraft:overworld` sets the level; `execute store
  result score ... run time query gametime` works as a wake clock; `forceload add` from the
  load function. [JAR] A selector with a position only searches the source's level and the
  entity sections in its box (`EntitySelector.findEntities` calls `ServerLevel.getEntities(type,
  AABB, ...)`); without one it walks every entity of every level. `scoreboard players
  operation` creates an unset source (and target) at 0 (`performOperation` uses
  `getOrCreatePlayerScore` for both). UNVERIFIED: that `execute` applies each subcommand to
  every context before the next (Brigadier's `ContextChain` runs modifiers over all sources),
  so `as @e[...] if score ...` tests every entity before any `run`; the frame code doesn't rely
  on it either way (each frame re-checks before it runs). UNVERIFIED: resuming as a real
  player online (`execute as @a if score @s <ns>.pid = ...`).


## 18. Items: identity, predicates, counting and taking (2026-11-28) [JAR, SERVER]

For the script compiler's item checks (docs/SCRIPT.md, "Items"; syntax in
`src/version/commands.rs`). **[JAR]**: read-only `javap -c -p` of the 26.3 server classes,
extracted from the bundler (`server/server.jar` → `META-INF/versions/26.3/server-26.3.jar`),
with the launcher's Java 25 `javap`. **[SERVER]**: `scripts/smoke-test.sh` on
`tests/maps/script_probe.rml` (the full command is in docs/SCRIPT.md, "Testing"), console only.

- **`execute if items`** [JAR `ExecuteCommand.addConditionals`, `countItems`]: `execute
  (if|unless) items (block <pos>|entity <targets>) <slots> <item_predicate>`, plus a new
  `execute if slots <source> <slots>` (counts non-empty slots). The value (for `store result`)
  is the **sum of the counts** of the matching stacks. The `<slots>` argument is a
  `SlotSourceArgument` in 26.3: it first tries `SlotRanges.tryRead` (the old names:
  `container.*`, `container.<n>`, `hotbar.*`, `inventory.*`, `weapon`, `weapon.mainhand`,
  `weapon.offhand`, `weapon.*` (both hands), `armor.*`, `armor.head`..., `player.cursor`,
  `player.crafting.*`, `enderchest.*`, `horse.*`, `mob.inventory.*`, `saddle`, `contents`), and
  only then a slot source from the `slot_source` registry or inline (`ResourceOrIdArgument`).
  So plain ranges still work [SERVER: `if items block <chest> container.* ...` counted 2 and 3;
  `if items entity @s weapon.* ...` run as a villager found her main-hand item].
- For a player, `container.0`..`35` are the 36 non-equipment slots (0-8 the hotbar), 499 the
  cursor, 200+ the ender chest; hands and armour come from the equipment slots (`weapon.*`,
  `armor.*`) [JAR `Player.getSlot`].
- **Item predicates** [JAR `ItemPredicateArgument`, `ComponentPredicateParser`]:
  `<id | #tag | *>[<test>, ...]`, a test being `<component>=<exact value>`,
  `<sub_predicate>~<value>`, `!<test>`, and `|` for alternatives. `minecraft:custom_data~{...}`
  is a partial NBT match (extra keys are fine; also §15.6). Our predicates:
  `*[minecraft:custom_data~{rml:{item:"probe_gem"}}]` and
  `minecraft:emerald[!minecraft:custom_data~{rml:{}}]` (an emerald without our tag; `{rml:{}}`
  matches any compound under `rml`). [SERVER: both, with the expected counts.]
- **`clear <targets> [<item_predicate> [<maxCount>]]`** [JAR `ClearInventoryCommands`,
  `Inventory.clearOrCountMatchingItems`]: targets are players only. It covers the whole
  `Inventory` container (36 slots plus the equipment slots: armour, off hand, body, saddle),
  the 2x2 crafting grid and the item on the cursor. `maxCount` 0 counts without removing
  (`simulate`), otherwise it removes up to `maxCount` (summed per player; each target is
  cleared up to `maxCount` on its own). The result is the total matched or removed over all
  targets; **zero is a command failure** (`clear.failed`), and so is "no player found".
  [SERVER: `execute store result score ... run clear @a <pred> 0` with nobody online stored 0
  into a score that held 99.] `maxCount` is a literal int (no score), which is why a party take
  removes powers of two. Command feedback is suppressed inside functions.
- **Item components on stacks** [SERVER]: chest items written as
  `{id, count, components:{"minecraft:custom_name":"...", "minecraft:lore":[...],
  "minecraft:custom_data":{rml:{item:"probe_gem"}}}}` load as written (`if data block <chest>
  Items[{components:{"minecraft:custom_data":{rml:{item:"probe_gem"}}}}]` holds), so
  `custom_data` is stored as a compound.
- **Item arguments** (`give`, `item replace ... with`) [SERVER]:
  `minecraft:emerald[minecraft:custom_name="Probe Gem",minecraft:lore=["For the smoke
  test."],minecraft:custom_data={rml:{item:"probe_gem"}}]`; component values are SNBT, a plain
  string is a literal text component. `item replace block <chest> container.20 with <that> 1`
  made a stack the component predicate matched; `give` uses the same parser, and functions
  with these `give` lines load cleanly.
- **Entity equipment** [JAR `LivingEntity` save key `equipment`, `EquipmentSlot` names
  `mainhand offhand head chest legs feet body saddle`; SERVER]: `equipment:{mainhand:{id, count,
  components}}` on a villager in the entity chunk loads (her main hand matched).
- `schedule function <id> <n>t replace` replaces an earlier schedule of the same function
  (the other mode is `append`) [JAR `ScheduleCommand` literals; loads on the server].

**UNVERIFIED without a real client**: `clear` and `give` on an actual player (counting, taking,
which slots go first), `weapon.*` finding an off-hand item on a player, and how `give` behaves
with a full inventory (the wiki says the rest drops as an item entity at the player).


## 19. Villager trades and summoned entities (2026-11-28) [JAR; SERVER: see below]

For trades (docs/SCRIPT.md, "Trades") and reactive entities ("Reactive entities"). **[JAR]**:
read-only `javap -c -p` of the 26.3 server classes (`server/versions/26.3/server-26.3.jar`).

- **Offers are still entity NBT in 26.3**, despite the data-driven `villager_trade` /
  `trade_set` registries of 26.1 (those only generate trades): `AbstractVillager` saves and
  loads `Offers` with `MerchantOffers.CODEC`, a map with one list field `Recipes` of
  `MerchantOffer.CODEC`: `buy` (an `ItemCost`, required), `buyB` (optional `ItemCost`), `sell`
  (an `ItemStack`, required), `uses` (int, 0), `maxUses` (int, default 4), `rewardExp` (bool,
  true), `specialPrice` (int, 0), `demand` (int, 0), `priceMultiplier` (float, 0), `xp` (int, 1).
  Defaults in parentheses (`lenientOptionalFieldOf`).
- **`ItemCost`** is `{id, count (positive int, default 1), components}` where `components` is a
  `DataComponentExactPredicate`: the paid stack must have each listed component with exactly that
  value; unlisted components don't matter. So `components:{"minecraft:custom_data":{rml:{item:
  "x"}}}` accepts any stack whose `custom_data` is just our identity tag, renamed or not. A stack
  with more in it (`inst`, `bound`, `src`) doesn't match: a usable item's cost lists its
  `minecraft:use_cooldown` instead, the same on every stack of the type [SERVER: the offer
  loads and keeps it; UNVERIFIED in a client: paying].
- **Offers are generated only when missing**: `AbstractVillager.getOffers` calls `updateTrades`
  (vanilla trades for the profession) only if `offers` is null, i.e. no `Offers` were loaded.
  `Villager.setVillagerData` sets `offers` to null when the profession changes. `ResetProfession`
  (brain behaviour) resets a villager's profession only if its `Xp` is 0 and its level is at most
  1, so `Xp:1` keeps a job and its offers. `VillagerData` is `{type, profession, level}` (type and
  profession required). Types: desert jungle plains savanna snow swamp taiga. Professions: none
  armorer butcher cartographer cleric farmer fisherman fletcher leatherworker librarian mason
  nitwit shepherd toolsmith weaponsmith [JAR `VillagerType`, `VillagerProfession`].
- **NoAI villagers**: `Mob.isEffectiveAi` is false with `NoAI`, so `LivingEntity.aiStep` never
  calls `serverAiStep`: no brain, so no restocking, levelling up or job changes. Trading still
  works: `Villager.mobInteract` (not AI) checks only spawn egg, alive, not trading, not sleeping,
  then baby (unhappy, `SUCCESS`) or `getOffers().isEmpty()` (shake head, `CONSUME`), else
  `startTrading` and `SUCCESS`.
- **The interact advancement fires on a trade**: `ServerGamePacketListenerImpl` (the interact
  handler) runs `player.interactOn(...)` and, if the result is an `InteractionResult.Success`,
  `CriteriaTriggers.PLAYER_INTERACTED_WITH_ENTITY.trigger(player, item, target)`. `SUCCESS` and
  `CONSUME` are both `Success`, so clicking a trader both opens the trade screen and fires
  `player_interacted_with_entity` for the villager itself. **UNVERIFIED in a client.**
- **`summon`** [JAR `SummonCommand`]: the only position check is `Level.isInSpawnableBounds`;
  there is no "position loaded" check. It loads the given tag (with `id` added), then `snapTo`s
  the command's position keeping the loaded rotation, and fails on a duplicate UUID. Our summons
  leave out `UUID` and `Pos`. What happens to an entity summoned into an unloaded chunk was not
  checked, so the runtime only changes reactive entities when their chunks are loaded (`execute
  if loaded`).

[SERVER], 2026-11-28, `scripts/smoke-test.sh --map tests/maps/reactive_probe.rml` and the
lamplighter map (commands in docs/SCRIPT.md, "Testing"), clean log: our `Offers`, `VillagerData`
and `Xp` load as written (`data get entity` shows them; fields equal to their defaults, like
`uses:0` or `priceMultiplier:0f`, are left out when the game saves, so checks must not ask for
them); `execute in minecraft:overworld run summon <id> <x y z> <data>` with `Tags`, `CustomName`,
`NoAI`; `execute in minecraft:overworld if loaded <x y z>`; `kill @e[tag=...]` (a named mob's
death is logged as "<name> was killed", hence the move below the world first).

## 20. Quest log, choices, books, item uses, pickups (2026-11-29) [JAR, SERVER]

For the first play-test's runtime fixes (docs/SCRIPT.md, "Quests", "Choices", "Items",
"Pickups"). [JAR]: read-only `javap -c -p -constants` of the 26.3 server classes and the data
generator's reports (`--reports`: `commands.json`, `minecraft/components/item/*.json`).
[SERVER]: `scripts/smoke-test.sh --map tests/maps/runtime_probe.rml` (the command is in
docs/SCRIPT.md, "Testing"), every check passing with a clean log.

- **Game rule** `spawn_mobs` (was `doMobSpawning`): `GameRules.SPAWN_MOBS`, read by
  `ServerChunkCache` before natural spawning; `spawn_monsters` is a separate rule. [SERVER:
  `gamerule spawn_mobs` reads 0 from our level.dat.]
- **Sidebar**: `scoreboard objectives add <obj> <criteria> <display component>`, `objectives
  modify <obj> numberformat blank`, `objectives setdisplay sidebar <obj>`, `players display name
  <holders> <obj> <component>`, `players reset * <obj>` (`commands.json`; `ScoreboardCommand`).
  Holders starting with `#` never show in the sidebar; ours are tree paths. [SERVER: all load
  and set the scores the probe expects.] How it looks: needs a client.
- **Triggers**: `scoreboard objectives add <obj> trigger`, `scoreboard players enable <targets>
  <obj>`; `/trigger <obj> set <n>` works for any player only while enabled and disables it
  again (`TriggerCommand`: `commands.trigger.failed.unprimed`). Selector `@a[scores={obj=1..}]`.
- **Inline dialogs**: `dialog show <players> <dialog>`, `dialog clear <players>`
  (`commands.json`: `minecraft:dialog` argument). `ResourceOrIdArgument.parse` decodes an inline
  SNBT definition with the dialog codec while the function is parsed, so a bad definition is
  a load error [SERVER: ours load]. Fields: `CommonDialogData` `title`, `external_title`, `body`,
  `inputs`, `can_close_with_escape`, `pause`, `after_action` (`close`, `none`,
  `wait_for_response`); types `notice confirmation multi_action dialog_list server_links`;
  `MultiActionDialog` `actions` (non-empty), `exit_action`, `columns`; `ActionButton` = label
  (`CommonButtonData` `label`, `tooltip`, `width`) + `action`; `PlainMessage` `contents`,
  `width`. A static action is a click event: `{type:"minecraft:run_command", command:"..."}`
  (`ClickEvent$RunCommand` has one field, `command`). `ButtonListDialog.onCancel()` is
  `exitAction().flatMap(action)`: closing a multi-action dialog with Escape runs its exit
  action (the client's screen calls it; UNVERIFIED in a client).
- **Chat links**: style key `click_event` with `{action:"run_command", command:"/trigger ..."}`
  (`Style$Serializer` keys: `bold click_event color font hover_event insertion italic
  obfuscated shadow_color strikethrough underlined`). Whether the client wants the leading `/`
  in a dialog's command and in a chat link: we follow rpg-runtime.md §2 (dialog without, chat
  with); UNVERIFIED in a client.
- **Written books**: `minecraft:written_book_content` = `WrittenBookContent`: `title` (a
  `Filterable<String>` of `Codec.string(0, 32)`: at most 32 characters, required), `author`
  (string, required), `generation` (0..3, default 0), `pages` (list of `Filterable<Component>`,
  each page's JSON at most 32767 characters; default empty), `resolved` (default false).
  `Filterable.codec` is `{raw, filtered?}` with the bare value as an alternative: we write bare
  strings, the game saves `{raw:"..."}` [SERVER: `if data block ... pages:[{raw:"The first
  page."}]` holds]. A string tag is a literal text component in 26.x NBT. Opening and reading
  the book: needs a client.
- **Removing a default component**: `DataComponentPatch` keys with a `!` prefix and a unit value:
  `"!minecraft:consumable":{}` in NBT, `item[!minecraft:consumable]` in an item argument.
  Removing one the item doesn't have is normalised away. [SERVER: the chest's oil keeps
  `"!minecraft:consumable":{}`; an item display's item keeps `"!minecraft:food"`.] `Item.use`
  starts from the `consumable` component, so a honey bottle without it can't be drunk (needs
  a client to see).
- **Use components** (data generator, `data/26.3/item_uses.txt`): 162 items have one of
  `consumable food use_remainder equippable glider death_protection jukebox_playable instrument
  blocks_attacks kinetic_weapon piercing_weapon`; e.g. honey_bottle `consumable food
  use_remainder`, glow_berries `consumable food`, potion `consumable use_remainder`, shield
  `blocks_attacks equippable`, elytra `equippable glider`, goat_horn `instrument`, iron_spear
  `kinetic_weapon piercing_weapon`. Every item also has `use_effects` and `attack_animation`
  (not uses). Ender pearls, bows, buckets and the like act from their item class, not a component.
- **Other item components** we write: `minecraft:rarity` (`common uncommon rare epic`),
  `minecraft:enchantment_glint_override` (bool), `minecraft:max_stack_size` (1..99; not with
  `max_damage`) [SERVER: `max_stack_size:8` loads].
- **Item displays**: `Display$ItemDisplay` `item` (an item stack), `item_display` (an
  `ItemDisplayContext`: `none thirdperson_* firstperson_* head gui ground fixed on_shelf`);
  `Display` `billboard` (`fixed vertical horizontal center`), `transformation`, `brightness`,
  `view_range`, `shadow_radius`... [SERVER: our pickup's display loads with its tags and item,
  and `kill @e[tag=...]` removes it and its interaction box without a log line.]
- **Text displays** [CLIENT JAR 26.4 `Display$TextDisplay`, `Display`; read with `javap` in place,
  2026-12-09]: save keys `text` (a text component), `line_width` (200), `text_opacity` (-1),
  `background` (ARGB int; `INITIAL_BACKGROUND` 1073741824 = `0x40000000`, the dark plate as
  behind a name tag; 0: none), `shadow`, `see_through`, `default_background`, `alignment`; and
  the `Display` keys `billboard` (`fixed`, the game's default, `vertical horizontal center`),
  `transformation`, `brightness`, `view_range` (1.0), `shadow_radius`, `width`, `height`,
  `glow_color_override`, `teleport_duration`. **`view_range` 0 hides it:**
  `Display.shouldRenderAtSqrDistance(d)` is `d < (view_range * 64 * getViewScale())^2`, strictly,
  and `EntityRenderer.shouldRender` asks it first [CLIENT JAR; not yet seen by eye]. Our
  `<text_display shown={false}>` writes that (docs/SCRIPT.md, "Text displays and riders").
  An invisible mob's own name never shows (`LivingEntityRenderer.shouldShowName`), but a text
  display riding it is its own entity, so it should show [UNVERIFIED by eye]. It rides [SERVER
  26.4, 2026-12-10: the lamplighter's shades, summoned invisible husks, and the gallery's ghost,
  loaded from the world file, read back with `if data entity ... Passengers[{id:
  "minecraft:text_display",...}]`; `data` on an entity includes its passengers, JAR
  `Entity.saveWithoutId`].


## 21. Entities at runtime: health, riders, boss bars, spawned mobs (2026-11-28) [JAR, SERVER]

For docs/SCRIPT.md, "Entities" and "Spawners". [JAR]: read-only `javap -c -p` of the 26.3
server classes; [SERVER]: `scripts/smoke-test.sh` with `tests/maps/entity_probe.rml` (and ad-hoc
console commands on the same map), clean log.

- **A selector doesn't find a dying mob.** [SERVER] Right after `damage @e[type=zombie,limit=1]
  1000` (or `kill`), `execute if entity @e[type=minecraft:zombie]` counts 0, though the mob stays
  in the world for 20 more ticks [JAR `LivingEntity.tickDeath` removes it at `deathTime` 20]. Where
  the selector filters it out was not found (`EntitySelector`, `EntitySelectorParser` and
  `ServerLevel.getEntities` have no `isAlive` check; something else does). So polling a mob's
  health can't see it reach 0 through a selector.
- **A marker can ride a mob, and `on vehicle` reaches it while it dies.** [SERVER] `summon
  minecraft:zombie ~ ~ ~ {Passengers:[{id:"minecraft:marker",Tags:["pm"]}]}` makes the marker ride
  it (`execute as @e[type=minecraft:marker,tag=pm] on vehicle if entity @s[type=zombie]` succeeds);
  after the zombie's death, `execute as <marker> on vehicle run data get entity @s Health 100`
  succeeds and gives 0. The same `Passengers` list in chunk NBT is loaded by the same code
  (`EntityType.loadEntityRecursive`), and a vehicle teleported with `tp` takes its passengers
  along [JAR `Entity.teleportPassengers`; UNVERIFIED in game]. `Marker` refuses passengers of its
  own (`canAddPassenger`), not riding.
- **Mob settings load as written** [SERVER: `data get entity` on the probe's mobs]:
  `attributes:[{id:"minecraft:scale",base:1.5d}]` (and `max_health`, `knockback_resistance`) with
  `Health:30f` (read after the attributes, so it can exceed the default maximum), `active_effects:
  [{id,amplifier:0b,duration:-1,show_particles:0b,show_icon:0b}]`, `Sitting:1b` on a cat (with
  `NoAI` it keeps the pose), a cat's `variant:"minecraft:calico"` [JAR `VariantUtils`],
  `DeathLootTable`, `NoAI`/`Invulnerable`. [JAR] `AttributeInstance.Packed`: `base` is
  "optional, always present" with default 0, so an attribute entry without `base` sets the base
  to 0: write only absolute values. `drop_chances` is a map of equipment slot names to floats
  [JAR `Mob`, `DropChances.CODEC`].
- **Speed as a factor**: `attribute @s minecraft:movement_speed modifier add <ns>:speed 0.2
  add_multiplied_base` [JAR `AttributeCommand`; SERVER: the modifier shows in the mob's
  `attributes`].
- **Waking**: `data merge entity @s {NoAI:0b,Invulnerable:0b}` [SERVER: `damage` on the dormant
  mob says "Target is invulnerable to the given damage type"; after the merge it is hurt].
- **Boss bars**: `bossbar add <ns>:<path> "<name>"` (fails harmlessly when it exists),
  `bossbar set <id> color|max|visible|players ...`, `execute store result bossbar <id>
  value|max run ...`, `bossbar get <id> max` [JAR `BossBarCommands`; SERVER]. Colours: pink blue red
  green yellow purple white.
- `damage <target> <amount>` from the console, `kill` (a named mob's death is logged at INFO:
  "<name> was killed"), `effect give <targets> <effect> <seconds>|infinite <amplifier>
  <hideParticles>` [JAR `EffectCommands`; SERVER], `@a[x=,y=,z=,dx=,dy=,dz=]` (the box spans `[x,
  x+dx+1)` [JAR `EntitySelectorParser.createAabb`]), `execute on vehicle|passengers` [SERVER].
- **Sun**: an undead mob burns in daylight unless something is worn in its sun-protection slot
  (the head); a damageable item there takes the damage instead [JAR `Mob.burnUndead`, entity type
  tag `burn_in_daylight`]. There is no per-mob switch.
- **Loot**: a `DeathLootTable` that names no loot table drops nothing, without a warning [JAR
  `ReloadableServerRegistries.Holder.getLootTable` falls back to `LootTable.EMPTY`].
- **Item entities**: `summon minecraft:item ~ ~ ~ {Item:{id,count,components},PickupDelay:10s}`
  [SERVER: the probe's dropped gem matches its `custom_data`]. `Owner` (only that entity may pick
  it up) set with `data modify entity <item> Owner set from entity @s UUID` [JAR `ItemEntity` keys
  `Item`, `PickupDelay`, `Owner`, `Thrower`]: **UNVERIFIED in a client** (that only the owner can
  pick it up).
- **UNVERIFIED without a client**: fighting with a real player (hits seen by the poll, the boss's
  phases), players entering a box (`enter`/`leave`), boss bars on screen, `effect` on players
  (`party.near(...).effect`), dialogue heard near the speaking mob, the click box following a
  roaming or teleported entity.


## 22. The quest journal item and attackers (2026-11-29) [JAR, SERVER]

For docs/SCRIPT.md, "Quests" (the journal) and "Entities" (`by` in `hurt`/`death`). [JAR]:
read-only `javap -c -p -constants` of the 26.3 server classes (`server-26.3.jar` from the
bundler). [SERVER]: `scripts/smoke-test.sh` on `tests/maps/runtime_probe.rml` and the
lamplighter map (commands in docs/SCRIPT.md, "Testing"), clean logs. The pattern is §15.1's
(MCFantasyLife's ability items), checked again for what the journal uses.

- **Base item**: `Items.BOOK` is registered as a plain `Item` with `Item$Properties.enchantable(1)`
  (there is no `BookItem` class), so its `use` is `Item.use`, which starts from the `consumable`
  component (§15.1). Recipes match by item id, ignoring components (a journal can be crafted
  into a book and quill with ink and a feather; the runtime then gives a new one).
- **Component fields** (`DataComponents` has `consumable`, `use_remainder`, `use_cooldown`,
  `item_name`, `enchantable`, `enchantment_glint_override`, `max_stack_size`, `lore`,
  `custom_data`): `Consumable` codec fields `consume_seconds`, `animation` (`ItemUseAnimation`:
  `none eat drink block bow trident crossbow spyglass toot_horn brush`...), `sound`,
  `has_consume_particles`, `on_consume_effects`; `UseCooldown` `seconds`, `cooldown_group`;
  `UseRemainder` wraps an `ItemStackTemplate` (`id`, `count`, `components`, the last a
  `DataComponentPatch`, so `"!minecraft:enchantable":{}` removes one there too).
  `minecraft:intentionally_empty` was a sound event in 26.3 (removed in 26.4: section 30). [SERVER: the item
  argument with all of these, in `give` and `item replace`, loads in our functions.]
- **The trigger**: `ConsumeItemTrigger$TriggerInstance` has `player` and `item` (an
  `ItemPredicate`: `items`, `count`, plus `DataComponentMatchers`' `components` and
  `predicates`). `predicates."minecraft:custom_data"` is an `NbtPredicate`, whose codec is
  `TagParser.LENIENT_CODEC`: a string is parsed as SNBT, so `"{rml:{journal:1b}}"` keeps the
  byte (a JSON number would be an int, which doesn't match `1b`). [SERVER: the advancement
  loads.] It fires only for a real player (UNVERIFIED in a client, as in §15.1).
- **Slots**: `ExecuteCommand.countItems` sums the counts of matching stacks, so `unless items
  entity @s hotbar.8 *` means "the slot is empty". `SlotRanges` has `contents`, which
  `ItemEntity.getSlot` serves: `execute as @e[type=minecraft:item] if items entity @s contents
  <pred> run kill @s` kills dropped journals [SERVER: a summoned item with the journal's
  `custom_data` vanished after `quests/journal/keep`; a plain book stayed].
- **Attackers**: `execute on attacker` returns the entity's last attacker, players included
  (§15.2, [SERVER]); `hurt`/`death` handlers run through it as an attacking player. [SERVER: the
  lamplighter map's `sys/ent/attacker` functions load, and a console `damage` (no attacker) runs
  the warden's handlers as the warden.] UNVERIFIED in a client: a real player's hit, and how long
  the game keeps the last attacker.

## 23. Name tags, runtime max health, counting players (2026-11-29) [CLIENT JAR, JAR]

- **An invisible mob's name never shows.** [CLIENT JAR 26.3 `LivingEntityRenderer.shouldShowName`]
  `bl = !entity.isInvisibleTo(localPlayer)`; with a team, `ALWAYS` returns `bl`; without one the
  result is `renderNames && entity != camera && bl && !entity.isVehicle()`. So `invisibility`
  hides the tag whatever `CustomNameVisible` says (the fen-glass reveal on invisible shades
  showed nothing). A vehicle's tag is hidden too (without a team), but our watch markers ride
  server-side only: markers are never sent to clients, so the client sees no passenger.
- **`max_health` is a ranged attribute 1..1024, default 20** [JAR `Attributes.MAX_HEALTH`].
- **`/data` (and `execute store result entity`) on a mob reloads it**: `LivingEntity.
  readAdditionalSaveData` reads `attributes` (server side) before `Health`, which `setHealth`
  clamps to the maximum [JAR]. So set `attributes[{id:"minecraft:max_health"}].base` first, then
  `Health`. [SERVER: the lamplighter smoke test checks the Foreman's base and health after his
  `wake()`.]
- **`execute if entity <sel>` as a command's result is the number found** (`execute store result
  score ... run execute if entity @a` counts players online) [wiki, Execute: "if entity" returns the count; JAR not checked; the sim
  models it so]. [SERVER: the command loads; with no player online (the smoke test) it gives 0,
  which the lamplighter's bosses clamp to 1. Counting real players: UNVERIFIED without a client.]

## 24. `/place template` as a block diff (2026-11-29) [JAR, SERVER]

Read from `PlaceCommand.placeTemplate`, `StructureTemplate.placeInWorld`, `StructurePlaceSettings`,
`ExecuteCommand.isChunkLoaded` and `LevelChunk.setBlockState` in the 26.3 jar (`javap -c`), for
reactive blocks (docs/SCRIPT.md, "Reactive blocks"):

- **Only listed blocks are set.** `placeInWorld` loops over the template's block list; the command sets no
  bounding box on the settings (`getBoundingBox()` is null, so nothing is clipped) and no processors unless
  `integrity < 1`. Listed `air` is placed like any block; a position not listed is never touched. An
  empty block list makes the command fail ("template failed"), so empty templates are never written.
- **`strict`** (the last argument) passes flags `2 | 816` to `setBlock` and skips the
  `updateShapeAtEdge` / `updateNeighborsAt` pass that otherwise follows; flag 512 also skips `onPlace`, so a
  placed water source schedules no fluid tick. Without `strict` the flags are just 2 (send to clients), but every
  placed block then updates its neighbours, which makes water next to a changed block flow.
- **Light** is updated whatever the flags (`LevelChunk.setBlockState` calls `LevelLightEngine.checkBlock`
  when the light properties differ).
- **Waterlogging** can't be turned off from the command (`LiquidSettings.APPLY_WATERLOGGING` is the default).
  `placeInWorld` reads `level.getFluidState(pos)` *before* `setBlock`; after setting a block that isn't a source
  but is a `LiquidBlockContainer`, it calls `placeLiquid(level, pos, state, thatFluid)`, so a dry waterloggable
  block replacing a waterlogged one (or water) comes out **waterlogged** (and schedules a fluid tick, so the
  water then flows). Positions whose old fluid wasn't a source go into a second pass after every block is set:
  a source above or on the four sides (`UP, NORTH, EAST, SOUTH, WEST`; not below) that the template didn't
  place fills them too. [JAR, 2026-11-30; SERVER: the drained Great Hall's steps stayed waterlogged.] Fix:
  `setblock <pos> <state> strict` afterwards sets the exact state (`BlockInput.place` with flags `2 | 816`, no
  `placeLiquid`) [JAR `SetBlockCommand`].
- A chain of ~1600 `if block` conditions in one `execute` crashes the server (`StackOverflowError` in
  Brigadier's `CommandDispatcher.parseNodes`, which recurses per argument) [SERVER, 2026-11-30]; 64 is fine.
- **Loaded chunks:** `checkLoaded(ChunkPos(pos), ChunkPos(pos.offset(size)))` requires every chunk from the
  origin to one past the far corner to be loaded (`ServerLevel.isLoaded`). `execute if loaded` is stricter:
  the chunk must be entity-ticking with its entities loaded.
- **No block limit:** nothing in `placeTemplate` looks at `max_block_modifications`.
- Syntax: `place template <id> <x y z> none none 1 0 strict` (rotation names `none`, `clockwise_90`, `180`,
  `counterclockwise_90`; mirror `none`, `front_back`, `left_right`).
- Template blocks' `nbt` holds block entity data without `x`/`y`/`z` (`saveWithId`); our writer drops them.
- [SERVER, 2026-11-29] The tiny map's swaps (one block each) and the lamplighter's (a lamp, the 705-block
  hall drain over 6 chunks, the beacon, the Mirefen's tangles) place as expected from functions; templates load
  without warnings. Not seen without a client: how a big swap looks and how long it takes.

## 25. Babies, standing heights, `if loaded` (2026-11-29) [JAR, CLIENT JAR, SERVER]

- **Baby villagers** [JAR `AgeableMob`]: `readAdditionalSaveData` reads `Age` (`setAge`, which
  sets the synced `DATA_BABY_ID` when the sign changes), `ForcedAge` and `AgeLocked` (synced
  `AGE_LOCKED`). `getBabyStartAge()` is -24000; `isBaby()` is `canBeABaby() && getAge() < 0`
  (on the client `getAge()` is -1/1 from `DATA_BABY_ID`). `IsBaby` is read only by zombies
  (`Zombie`), not villagers. `LivingEntity.getScale()` is the `scale` attribute alone; the
  hitbox is the type's dimensions times `getAgeScale()` (0.5 for a baby). The client draws a
  baby villager with its own model (`BabyVillagerModel`, layers `VILLAGER_BABY`,
  `VILLAGER_BABY_NO_HAT`) and texture `textures/entity/villager/villager_baby.png`
  (`AgeableMobRenderer` picks the model by `isBaby`). [SERVER] `data get entity` of a villager
  written with `Age:-24000, AgeLocked:1b, NoAI:1b` matches one summoned with `{Age:-24000}`
  apart from those keys. Saved villagers also have `VillagerDataFinalized` (new in 26.x).
- **Standing heights** [JAR]: `BedBlock` is `Block.column(16, 3, 9)` plus legs (top 9/16);
  `SlabBlock.SHAPE_BOTTOM` is `Block.column(16, 0, 8)`; `CarpetBlock.SHAPE` is
  `Block.column(16, 0, 1)`. [SERVER] A `NoAI` villager written at `y + 9/16` over a bed's foot
  stays there (`Pos` 77.5625 in the lamplighter).
- **`execute if loaded`** [JAR `ExecuteCommand.isChunkLoaded`]: the chunk must be
  `FullChunkStatus.ENTITY_TICKING` and `ServerLevel.areEntitiesLoaded`. It says nothing about
  the chunks around it, so entities that wandered into a neighbouring chunk may not be loaded
  yet when it passes (why a hidden spawner sweeps its mobs, docs/SCRIPT.md "Spawners").

## 26. Riders loaded from the world need a position (2026-11-29) [SERVER]

A rider written in a vehicle's `Passengers` without `Pos` (or at y 0) loads riding its vehicle,
and `on passengers` from the vehicle finds it, but in a freshly generated world `@e[...]`
selectors don't find the rider itself (tested 18 s after its chunk loaded, still missing; its
`Pos` stayed at y 0). Once the chunk has been saved and loaded again, they do. Written at its
vehicle's position, it is found at once and the vehicle moves it to its seat (a marker on a
1.4-scale skeleton at y 99 sat at y 101.79). Symptom in play: the lamplighter's Warden, reached
through his watch marker (`execute as @e[type=marker,tag=...] on vehicle`), never woke in fresh
worlds; on a re-saved copy of the same world he woke fine. So `version::chunk::entity_nbt` writes
every rider at its vehicle's `Pos`. (Riders added by `/summon ... {Passengers:[...]}` need none;
§20.)

## 27. Macros, storage paths, loot tables, attributes (2026-12-01) [JAR, SERVER]

From the reactive sinks (docs/SCRIPT.md, "Re-applied values at runtime"), on the 26.3 server:
- `execute store result storage <ns>:sinks "a/b.c".n0 int 1 run ...` takes a quoted first key
  (slashes, dots and `#` inside), and `function <f> with storage <ns>:sinks "a/b.c"` passes
  that compound to a macro function [SERVER].
- **Loot tables changed shape**: an entry's item functions are a `modifier` list of objects
  named by `type` (`{"type":"minecraft:set_count","count":2}`, `set_components`), as the
  game's own tables have them (`loot_table/equipment/trial_chamber.json`) [JAR]. A table
  written the old way (`"functions":[{"function":...}]`) loads without an error and its
  functions are silently ignored: `loot insert` put in one plain stack [SERVER].
- `loot insert <pos> loot <table>` fills the first free slot (a slot freed by `data remove block
  <pos> Items[{...}]` in the same function is reused) [SERVER]; what doesn't fit is dropped
  [JAR `LootCommand`, unverified].
- `execute store result block <pos> Items[{components:{...}}].count int 1` sets a filtered
  stack's count; `attribute @s <attr> base set|reset`, `effect clear @s <id>` load and run
  [SERVER: the reactive probe].
- `attribute @s minecraft:max_health get <scale>` gives the value (with modifiers) times the
  scale as a command result, and `execute store result entity @s Health float 0.01 run ...`
  sets a mob's health in hundredths: a re-applied `max_health` keeping the share of health
  left (5 of 20 became 10 of 40) [SERVER: the reactive probe's Sleeper, 2026-12-02].

## 28. Levers, doors and bells used by hand (2026-12-04) [JAR, SERVER]

Read with `javap -p -c` in the 26.3 client jar (it holds the server classes); the parts about a
click need a real client to confirm.

- **Nothing about the player is asked** by `useWithoutItem` of `LeverBlock`, `ButtonBlock`,
  `BellBlock`, `DoorBlock`, `TrapDoorBlock` and `FenceGateBlock` (no `mayBuild`), so they work in
  adventure mode. Doors and trapdoors return `PASS` when their `BlockSetType.canOpenByHand()` is
  false: iron only (copper opens by hand). `ServerGamePacketListenerImpl.handleUseItemOn` first asks
  `isUnderSpawnProtection` (`spawn-protection=0` turns it off).
- **How a click is noticed**: `ServerPlayerGameMode.useItemOn` runs `state.useItemOn` with what is
  in hand, then (main hand, and the block wants to be tried with an empty hand: all of these do)
  `state.useWithoutItem`; if that consumes the action, it fires
  **`CriteriaTriggers.DEFAULT_BLOCK_USE`** (`minecraft:default_block_use`) with the block's
  position. The block has changed by then. The trigger's conditions are `player` and `location`, one
  loot condition each; `location` is tested at the block's centre with its state, so
  `{"type":"minecraft:location_check","predicate":{"position":{...},"block":{"blocks":...}}}` names
  one block. [SERVER: such an advancement loads, and the same predicate holds in `execute positioned
  <centre> if predicate`.] Sneaking with an item in either hand skips the block.
- **A bell** rings only if hit on a proper side (`isProperHit`: not its top or bottom, not above
  0.8124; standing on the floor, only the two sides its `facing` axis goes through; on one wall, the
  other two); else `PASS`, and no trigger. No command rings one: a redstone signal, a projectile or
  an explosion does.
- **Pressed again while pressed**, a button consumes the click (`CONSUME`), so the trigger fires
  again.
- **Setting the state** (`setblock ... strict`: no updates) sticks. Doors, trapdoors and gates only
  change by themselves in `neighborChanged`, when the signal there differs from their `powered`;
  unpowered with no signal they stay as they are, open or not. [SERVER: the gallery's `hatch`,
  `paddock` and `way_out`.] A lever set this way powers nothing, as no neighbour is told.
- **Flipped by hand**, a lever updates its neighbours and the block it is fixed to: an iron door or
  trapdoor beside it moves.
- **A fence gate** opened by a player facing its front turns round first (`facing` becomes the
  player's direction), to open away from them.

## 29. What single commands do (2026-12-04) [SERVER]

From the command facts (`src/script/net/facts.rs`, run by `scripts/net-server.sh`), which the simulator (`src/script/sim.rs`) has
to agree with:

- **An operation on a score that isn't set** makes it 0 first, on either side: after `a = never`, `never` is 0. Also when the operation
  then fails (`/=` by it). A comparison with an unset score is false and `matches` is false, so `unless` holds; nothing is made.
- **An objective that doesn't exist**: every command that names it fails, `execute unless score` too (it doesn't count as "unless").
- **Results**: `scoreboard players set` gives the value set, `add` and `operation` the new value.
- **`execute store`**: several `store`s in one command all get the result. A command that fails stores 0. When the
  context finds nobody (`as @e[...]` empty, an `if` that fails before `run`) nothing is stored: the score keeps its value. Without
  `run` the **last** condition is the command: 0 if it fails, but when an earlier one fails nothing is stored, as above.
- **A function without a `return`** has no result at all: `execute store ... run function f` leaves the score as it was, for `result` and for `success`.
  **`return run function f`** of such a function is a failure: 0, not successful. `return run <a command that fails>` and `return fail` are failures too.
  After `return run` nothing more of the function runs, whatever came out.
- **`execute as <several> run return run ...`** ends the function with the first one; the others don't run.
- **`random value 3..3` fails** (and stores 0): a range needs at least two numbers.
- **`execute as @e[...]`** finds entities of one block section in the order they were made, also after some were removed. All conditions are tested before the first
  `run`; then each context runs to its end, with every function it calls, before the next. One picked already still runs when an
  earlier one killed it, `@s` still names it, and its scores can be written and read.
- **`tag ... add`** fails when nobody's tags changed. `tellraw`, `title`, `effect give`, `playsound`, `clear`, `give` fail with nobody to get them.
- **The tick function runs before the clock goes on and before scheduled functions**: in one server tick first `#minecraft:tick` (at game time T), then
  the time becomes T+1, then the scheduled functions due at T+1. So a call from a click, the console or a scheduled function that sets `wake = gametime + 1` is
  resumed by the second tick function from there, not the next.
- **`schedule function f 2t append` twice** for the same tick runs `f` once.
- **The command limit** (65 536 per chain) counts `execute ... run return run function f` as two. The rest of the chain is dropped without a word.
- **A world's very first load** (and a server start; measured 2026-12-05 on the tiny map, the spawn chunk force-loaded by the load function, tick
  numbers counted by the tick function from 1): the load function runs before any chunk is there, at game time 0 on a new world.
  - `if loaded` at the spawn block fails in the load function, also right after `forceload add` there (`forceload` doesn't load the chunk
    in that tick), and on a server start also when the chunk was force-loaded before (it is in the saved world's list).
  - New world: `@e` first finds a marker summoned by the load function in tick 13, together with one summoned in tick 1 (never in the tick
    it was summoned); `if loaded` first holds in the tick function of tick 14 (game time 13); a scheduled function (scheduled again each tick
    from load, `1t`) sees it first at game time 14, and then finds the marker. So `@e` can find entities one tick before `if loaded` holds.
  - Server start of a saved world: a marker summoned by the load function *is* found in the load function itself, and one summoned in tick 1
    in tick 1, but the markers saved in that chunk are found only from tick 2, the tick `if loaded` first holds (the scheduled function
    sees it at its second run). So "a marker summoned on load is findable" is no sign that the saved ones are; `if loaded` is (as the jar
    says, section 25: the chunk must be entity-ticking and its entities loaded).
  - `/reload` (chunk there): `if loaded` holds in the load function, and `@e` finds what it summons at once.
  - Timing depends on chunk loading, which is asynchronous: wait for `if loaded`, never for a fixed number of ticks. How the script runtime
    does it: docs/SCRIPT.md, "The first load".
  - `reload` from the console returns before the load function has run (it runs a little later); a test waits for a line the load says.
- **Storage as a stack**: `data modify ... list append value {}`, `execute store result storage ... list[-1].a int 1 run ...`,
  `data get ... list[-1].a`, `data remove ... list[-1]` work as they read; `data get` of a list gives its length; a path into an empty list fails.
- **A macro function** called `with storage` a path that isn't there fails and doesn't run.

## 30. Minecraft 26.4 (2026-12-08) [JAR, SERVER]

rmlc targets 26.4 since 2026-12-08 (26.3 is no longer supported). The wiki's list of changes is in
`26.4-changes.md`; this section is what was checked against the 26.4 server jar (`server/server.jar`, sha1
`61082a6d...`, read with `javap` in place) and the 26.4 dedicated server. Everything in sections 1 to 29 that
this section doesn't mention was checked on 26.3 and is assumed unchanged; the smoke tests and the safety net's
server run passed on 26.4 with it (below).

Key numbers [JAR `version.json`]: `world_version` **5136**, data pack format **129.0**, resource pack format
104.0, protocol 778, Java 25 (`java-runtime-epsilon`). A fresh 26.4 world's `level.dat` has
`Version{Id:5136, Name:"26.4", Series:"main", Snapshot:0b}`, `version:19133`, `version_history:[5136]`, and the
same fields as 26.3 (section 5) [SERVER].

**Chunk NBT** [JAR `SerializableChunkData`; SERVER: a chunk the server saved after `fillbiome`]:
- The root status key is **`status`** (lowercase). `Status` is read only from old chunks, through the data
  fixer.
- **Biomes are stored per block.** Each section's `biomes{palette, data}` holds 4096 entries, indexed like
  blocks, `y * 256 + z * 16 + x` (`Strategy.getIndex` with 4 bits per axis). Bit width: `ceil(log2(n))`
  with **no minimum** (1 to 4 bits linear, 5 to 8 a hash map, above that global ids;
  `Strategy.createForBiomes`). Entries don't span longs: 1 bit = 64 longs, 2 bits = 128. A section of one
  biome is written as a palette alone, with no `data`, as before.
  [SERVER] `fillbiome 0 64 0 2 66 1 minecraft:desert` reported "18 biome entries set" (3x3x2 blocks), and
  the saved section `Y:4` had palette `[desert, deep_ocean, ocean]` at 2 bits, 128 longs, the first long
  `0x5555554055555540` (x 0..2 of rows z 0 and 1 are entry 0).
- A section may also have **`noise_biomes`** (the old 4x4x4 cells, `createForNoiseBiomes`: 2 bits per
  axis). It is written only for proto-chunks still being generated (`ProtoChunk.getNoiseBiomeChunk`); full
  chunks saved by the server have none [SERVER]. We don't write it.
- Natural terrain now saves blended borders per block (the saved ocean sections hold ragged per-block edges),
  so biome edges are no longer 4-block steps.

**Item components** [JAR `Consumable`]: `consumable.sound` is `optionalFieldOf("sound")` with no default,
and `emitParticlesAndSounds` plays nothing when it is empty (`LivingEntity.getConsumeSoundOverride` is empty
for players). So **leaving out `sound` means silence**. `minecraft:intentionally_empty` no longer exists
(not in the 26.4 `sound_event` registry): a `give` with it is a parse error that fails the **whole function
file** to load ("Failed to get element minecraft:intentionally_empty from registry minecraft:sound_event",
seen in the play session's log with a 26.3 build) [SERVER].

**Tooltips wrap** [CLIENT JAR 26.4 `Tooltip`]: with `tooltip_display.split_lines` true (the default), the
item's name and each lore line are wrapped at **170 GUI pixels** (`Tooltip.MAX_WIDTH`, `Font.split`) at word
breaks. About 28 to 34 characters of plain text. `split_lines:false` keeps the old one-line behaviour.

**`level.dat` `DataPacks.Disabled`** in a fresh 26.4 world: `minecart_improvements`, `redstone_experiments`,
`trade_rebalance`, the same as 26.3 [SERVER].

**Game rules and `server.properties`**: every game rule name we write or query (`advance_time`,
`advance_weather`, `mob_griefing`, `spawn_mobs`, `spawn_phantoms`, `spawn_patrols`, `spawn_wandering_traders`,
`respawn_radius`, `fire_spread_radius_around_player`, `command_block_output`, `fall_damage`) is in a fresh
26.4 world's `game_rules.dat` [SERVER]; every `server.properties` key we recommend is read by 26.4's
`DedicatedServerProperties` [JAR]. Villager types and professions are unchanged [JAR].

**Console commands during start-up** [JAR `DedicatedServer.handleConsoleInputs`, SERVER]: console lines are
queued and run on the server thread; a line is refused ("Rejecting command '...', server has not started",
a warning) only if it is handled while there is no level to run it in (`createCommandSourceStack` is null).
On a fresh world, `say` lines sent right after "Starting minecraft server version" and after "Preparing
level" were **not** refused: they ran just after "Done". Waiting for "Done" before sending (as
`scripts/smoke-test.sh` always has) is still the safe order.

**Registries** (`scripts/gen-registries.sh`, `data/26.4/`): additions only, plus two removals: sound
`intentionally_empty` and particle `item_snowball`. New: blocks (brittle ice, icicle, ice crystal, packed ice
bricks, snow bricks, calcite and polished calcite sets, chiseled packed ice, chiseled soulshale), the
`jukebox` block's new `playlist_mode` state, the `freezing` effect and particle, entities `frostbite` and
`ice_ball`, the `ice_caves` biome (temperature 0.0), music disc "Flurry". The biome JSON still has top-level
`temperature` and `temperature_modifier`.

**Checked in the game (2026-12-08)** [SERVER]: every `scripts/smoke-test.sh` command in docs/SCRIPT.md (the
Lamplighter twice, the gallery twice, tiny, and the script, reactive, runtime, place, entity and first-load
probes) plus the demo world passed on the 26.4 server, with no warning or error in the logs and every function
loaded; `scripts/net-server.sh` compared 2754 scores with 0 differences; `experiments/client/check.sh` passed
643 of 643. A world rmlc wrote round-trips: the server re-saved a demo-world chunk with a biome border inside
its sections (after a `setblock` in it), and its `status` and every section's biome palette and data came out
bit for bit as we wrote them. The server logs nothing when it data-fixes a chunk, so "no upgrade" rests on that
round trip and on every stamp (`level.dat`, SavedData files, chunks, entity chunks, structure templates) being
5136.

## 31. Unwaxed copper ages by itself, also with no player near (2026-12-09) [JAR, SERVER]

Every unwaxed copper block that isn't fully oxidized (`copper_bulb`, `cut_copper_stairs`, `copper_door`,
`lightning_rod`, `exposed_*`, `weathered_*`, ...) takes random ticks and ages one step per change
(copper -> exposed -> weathered -> oxidized), keeping its other properties: a lit `copper_bulb` becomes a lit
`exposed_copper_bulb` [JAR `ChangeOverTimeBlock.changeOverTime`: a random tick ages it with chance
0.0569 times `getNextState`'s roll, which is 0.75 for unaffected copper with no other copper within Manhattan
distance 4, and no change at all while such a neighbour is younger]. At the default `random_tick_speed` of 3 a
block gets a random tick about every 1365 game ticks, so one step takes about 32 000 ticks (some 27 minutes) on
average; the chance of a step within two minutes is about 7 %.

Forceloaded chunks tick like chunks near a player: the `forced` ticket type carries the simulation flag
[JAR `TicketType`: `forced` registered with flags 15], and random ticks run in every simulation chunk
(`ServerChunkCache.tickChunks` -> `ChunkMap.forEachBlockTickingChunk` -> `DistanceManager.forEachEntityTickingChunk`).
[SERVER, 26.4] A one-area map with a `copper_bulb[lit=true]`, forceloaded by the smoke test with no player
online and `random_tick_speed` 4096, showed `oxidized_copper_bulb[lit=true]` within the check's two minutes.
(On the whole gallery the same game rule slows the server to a crawl, about 6800 forced chunks, so the bulb
there didn't change in two minutes: a test of ageing needs a small map.)

Waxed copper (`waxed_*`) has no random ticks and never ages. A block the compiler means to keep its look, above
all one a reactive unit places and the smoke test checks, should be waxed; the compiler warns when a reactive
unit places unwaxed copper (`swaps::weathering`, ids from `version::families::unweathering_of`).
