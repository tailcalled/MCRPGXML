# RPG runtime feasibility on vanilla Java 26.3

Researched 2026-11-28 for `docs/LANGUAGE.md` sections 8-12: cutscenes, dialogue, fog, reactive block
swaps, and talking to NPCs. Target: vanilla 26.3, world + datapack, **no resource pack**, multiplayer
with shared state.

Tags (same as `minecraft-tech.md`):
- **[JAR]**: the class or data file is present in `~/.minecraft/versions/26.3/26.3.jar`. This pass could
  only list the files in the jar, by searching its uncompressed zip index. It could not read class
  bytecode, so [JAR] confirms that a feature exists, not how it behaves.
- **[WIKI]**: minecraft.wiki. The URL is given inline.
- **[CODE-MEMORY]**: the researcher's knowledge of vanilla code from 1.20/1.21. It is likely right, but it is
  **UNVERIFIED** for 26.3.
- **UNVERIFIED**: not checked. Each one says what to test.

Background you need:
- **Registry content and the experimental warning.** Some datapack folders define "dynamic registry"
  entries, such as `dialog/`, `timeline/`, `worldgen/biome/` and `dimension_type/`. Any entry in these makes singleplayer
  show the "Experimental Settings" warning when the world opens (`minecraft-tech.md` section 2).
  Functions, advancements, predicates, loot tables, tags and `structure/*.nbt` files do **not** trigger it.
  Everything recommended below avoids registry content.
- **Per tick.** The game runs 20 ticks per second. A `#minecraft:tick` function runs once per tick, so
  "per-tick teleport" means 20 position updates per second. The client draws at 60+ fps, so motion only looks
  smooth if the client **interpolates** (fills in frames between updates).

Summary of verdicts:

| # | Question | Verdict |
|---|---|---|
| 1a | Smooth camera for all players | **Doable with tricks**: spectator mode + `/spectate` on an `item_display` with `teleport_duration` |
| 1b | NPCs walking a route | **Doable with tricks**: per-tick `tp` of a `NoAI` mob or mannequin. AI steering is **not feasible** |
| 1c | Acting (swing, hurt, look, pose) | **Easy**: `/swing`, `/damage`, `/rotate ... facing`, mannequin `pose` |
| 1d | Fades / letterbox | Fades **doable with tricks**. Letterbox is **not feasible** without a resource pack |
| 2 | Dialogue UI | **Easy**: inline `/dialog show` (no registry) whose buttons run `/trigger` |
| 3 | Per-area fog | Colour, particles and music are **doable with tricks** (vanilla biomes + `/fillbiome`). Fog *distance* is **not feasible** without registry content |
| 4 | Bulk block swaps | **Doable**: per-chunk "diff" structure templates and `/place template`, applied lazily |
| 5 | Talking to NPCs | **Easy**: an `interaction` entity + the `player_interacted_with_entity` advancement |
| 6 | Platforms that carry players | Down: **easy**. Up and sideways: **doable with tricks**. How it feels: to be judged in a client |

---

## 1. Cinematics

### 1a. Camera that moves smoothly for all players

**Recommended: spectate a moving display entity.**
- `/spectate <target> [<player>]` [JAR `SpectateCommand`] makes a player in **spectator mode** see
  through the target entity's eyes. The camera then follows the target's position and rotation. The server
  sends `ClientboundSetCameraPacket` [JAR]. The player must be in spectator mode first:
  `gamemode spectator @a[tag=cs]`, then `execute as @a[tag=cs] run spectate @e[tag=cam,limit=1] @s`.
- The camera is an `item_display` (or `block_display`) with no item, so nothing is visible.
  Display entities have **`teleport_duration`** (since 1.20.2): after a `tp`, the client moves the entity's
  **position and rotation** smoothly over that many ticks instead of jumping
  ([WIKI Display](https://minecraft.wiki/w/Display)). The range is 0-59 ticks [CODE-MEMORY].
  ```
  summon item_display <start> {Tags:["cam"],teleport_duration:2}
  # every tick (or every N ticks, with teleport_duration:N), move along a precomputed path:
  tp @e[tag=cam,limit=1] <x> <y> <z> <yaw> <pitch>
  ```
  The compiler can precompute the keyframes (as a spline) and emit one `tp` per tick, or one every 2-5
  ticks with a matching `teleport_duration`, so the client interpolates between them.
  This is a common map-maker technique. **UNVERIFIED in 26.3:** that the spectator camera follows
  the *interpolated* display position and rotation (and not the raw 20 Hz updates). Test: fly a camera in a
  circle and watch for stutter.
  - Since 1.21.5 the wiki says to keep `teleport_duration` and `interpolation_duration` both at 1 when
    changing several values together, to avoid desync ([WIKI Display](https://minecraft.wiki/w/Display)).
    That only matters if the camera's `transformation` is also animated, which we don't need.
- What spectator mode gives us: the hotbar, hearts and hunger are hidden, the player is invulnerable and ignored by mobs,
  and other players cannot see them. That is close to a real cutscene view. F1 (hide HUD) cannot be forced.
- **Gotchas:**
  - Pressing **sneak** stops spectating, and spectators can teleport to other players from the spectator menu
    (number keys) [CODE-MEMORY]. Fix: re-run `spectate` every tick for `@a[tag=cs]`.
  - A spectating player's server position follows the camera, so chunks load around the camera. Good.
  - If `spectators_generate_chunks` is true (the default, [WIKI Game_rule](https://minecraft.wiki/w/Game_rule)), a camera
    flying outside written chunks would generate terrain. Keep camera paths inside the map.

**Alternatives (worse):**
- *Per-tick `tp` of the player itself (adventure mode).* This works, but the client snaps to each
  teleport with no interpolation, so it looks like 20 fps, and mouse movement fights the forced rotation.
  Use it only for short "nudges".
- *Riding a moving entity* (`ride @s mount <entity>`, [JAR `RideCommand`]): the player stays in adventure
  mode and the camera position follows the vehicle, but the player still controls where they look, and sneak
  dismounts (re-mount every tick). Fine for a "cart ride" scene where the player may look around.
  UNVERIFIED: whether a player can ride a display entity, and whether the ride is smooth.

**Locking and restoring player state** (a compiler-generated pattern):
1. On cutscene start, for each player: `tag @s add cs`. Then `execute at @s summon marker` with a tag
   and a copy of the player's id score (`scoreboard players operation`), and `tp <marker> @s` so it also
   stores yaw and pitch. Save the game mode in a score if it can be anything other than adventure.
2. `gamemode spectator`, then `spectate` every tick (see above). Optional: `effect give @s night_vision`
   for dark scenes, or a team with `nametagVisibility never` to hide name tags of other spectators.
3. On end: `spectate` with no target (stops spectating, [CODE-MEMORY]), `tp @s <their marker>`, `gamemode adventure`,
   kill the marker, and `tag @s remove cs`. Teleport **before** switching mode, or the player drops from the camera position.
4. A player who disconnects mid-scene: detect the rejoin with the `minecraft.custom:minecraft.leave_game`
   score (`minecraft-tech.md` section 9) and run step 3 for them.

Verdict: **doable with tricks.** The display-entity interpolation is the part to verify first.

### 1b. NPCs walking a route

**Recommended: a `NoAI` puppet moved by per-tick `tp`.**
- `tp @e[tag=npc_x] <x> <y> <z> <yaw> <pitch>` every tick. The compiler precomputes the route and the ground height
  along it. For **mobs**, the client already interpolates position updates from the server over a few ticks
  [CODE-MEMORY], so 20 Hz updates look smooth (unlike for the player's own camera).
- **Leg animation:** living entities compute their walk animation from how far they moved each tick, on the client.
  A `NoAI` mob that is teleported in small steps should therefore swing its legs as if walking [CODE-MEMORY].
  Steps much over about 0.3 blocks per tick look like running. **Verified in a 26.3 client** (2026-12-04, `scripts/experiments.sh` station 5): the legs clearly walk.
- `NoAI:1b` turns off goals and pathfinding (nothing fights the teleports). Add `NoGravity:1b` only if the route
  leaves the ground. Add `Invulnerable:1b`, plus `PersistenceRequired:1b` for mobs that could despawn.

**The mannequin** (added in 1.21.9, [JAR `world/entity/decoration/Mannequin`], [WIKI Mannequin](https://minecraft.wiki/w/Mannequin)):
- What it is: a **player-shaped entity with no AI**. It is the best "human NPC" without a resource pack, because it can have
  any player skin.
- Fields: `profile` (skin: a player name string, or a compound with texture properties), `hidden_layers`
  (`cape`, `jacket`, `left_sleeve`, `right_sleeve`, `left_pants_leg`, `right_pants_leg`, `hat`),
  `main_hand` (`left`/`right`), `pose` (`standing`, `crouching`, `swimming`, `fall_flying`,
  `sleeping`), `immovable` (cannot be pushed), `description` (the text line under the name, which defaults to an "NPC" label),
  and `hide_description`. It also takes the usual living-entity fields: equipment, attributes, effects,
  `CustomName`, `CustomNameVisible`.
- It has 20 HP, can be damaged and killed, and drops nothing. Hostile mobs ignore it. `NoAI`, `home_pos`, `leash`
  and `PersistenceRequired` are **not** among its fields: it never moves by itself and never despawns.
- A `profile` given as a name makes the server look the skin up online. For a deterministic offline build, emit the
  texture `properties` directly. UNVERIFIED: the exact compound shape in 26.3.
- Walking animation when teleported: **UNVERIFIED** (see above). The wiki is silent on this. It is a living entity, so it should animate.

**Steering mob AI to a target without mods: not feasible in a controllable way.**
- There is no navigate or "walk to" command (the full 26.3 command list in [JAR] `server/commands/` has none).
  `home_pos`/`home_radius` only *limit* wandering (`minecraft-tech.md` section 12).
- Hacks that work in principle: a tamed wolf or cat follows its "owner", and any living entity can be the owner
  (`minecraft-tech.md` 15.2). A leashed mob follows its leash holder. Either way, the follower trails an invisible
  entity that we teleport. These are loose and unreliable for a scripted scene, and they only work for animals.
- Verdict: use per-tick `tp` puppets for scripted movement (**doable with tricks**). Leave real AI to combat.

### 1c. Simple acting

| Action | Command | Notes |
|---|---|---|
| Swing arm | `swing <targets> [mainhand\|offhand] [whack\|stab\|none] [<duration>]` | Added in 26.1, with `whack`/`stab` and duration in 26.3 Snapshot 7; permission 2 ([WIKI](https://minecraft.wiki/w/Commands/swing), [JAR `SwingCommand`]). "Not all entities will animate a swing": **UNVERIFIED** for mannequins and villagers (villagers have no arm-swing model) |
| Hurt flash + sound | `damage <npc> 0.5 minecraft:generic` | Plays the red flash and hurt sound through `ClientboundHurtAnimationPacket` [JAR]. `Invulnerable:1b` blocks the damage *and* the flash, so give a small amount and heal back with `data merge entity @s {Health:20f}`. Writing `HurtTime` with `data` does not reach the client [CODE-MEMORY] |
| Look at a thing | `rotate <npc> facing entity <target> eyes`, or `tp <npc> ~ ~ ~ facing <x y z>` | `/rotate` exists [JAR `RotateCommand`]. On `NoAI` mobs the body may lag behind the head: **UNVERIFIED** |
| Pose | mannequin `data merge entity @s {pose:"crouching"}` (`sleeping` lies down) | Armor stands allow per-limb `Pose:{Head:[..],RightArm:[..]}`, but snap with no interpolation and do not look human without a resource pack |
| Speak | `tellraw`, `title @a actionbar`, or a dialog (section 2) | Text only. `playsound` for voice-like sounds (e.g. `entity.villager.ambient`) |
| Held item | `item replace entity <npc> weapon.mainhand with <item>` | Works on mannequins and mobs |

Verdict: **easy.**

### 1d. Fades and letterboxing without a resource pack

- **Black screen (instant):** put an item with the `equippable` component in the player's head slot, with
  `camera_overlay` set to a vanilla texture. That texture is drawn over the whole screen, like the carved-pumpkin view.
  `camera_overlay` names `assets/<ns>/textures/<id>` ([WIKI equippable](https://minecraft.wiki/w/Data_component_format/equippable)),
  and `assets/minecraft/textures/block/black_concrete.png` exists [JAR]. So:
  `item replace entity @a[tag=cs] armor.head with paper[equippable={slot:"head",camera_overlay:"minecraft:block/black_concrete"}]`.
  Save and restore the real helmet. **UNVERIFIED:** that it covers the screen opaquely, and whether it still shows while spectating
  (the overlay may only draw in first person for the player's own head slot).
  Other vanilla overlays: `misc/pumpkinblur`, `misc/vignette`, `misc/nausea`, `misc/powder_snow_outline`,
  `misc/spyglass_scope`, `misc/underwater` [JAR].
- **Fade to dark:** `effect give @a blindness <sec> 0 true` gives thick black fog with only nearby blocks
  visible ([WIKI Blindness](https://minecraft.wiki/w/Blindness)). `darkness` gives a pulsing darkening. The
  `true` flag hides particles; the HUD icon still shows. Whether blindness fades in and out smoothly is **UNVERIFIED**.
- **Titles:** `title @a times <fadeIn> <stay> <fadeOut>` (in ticks), then `title @a title "..."` / `subtitle` /
  `actionbar`. Titles fade smoothly and work for chapter cards and captions.
- **New in 26.3: `/posteffect add|remove|clear|list <players> <id>`** applies a screen shader to a player
  ([WIKI](https://minecraft.wiki/w/Commands/posteffect), added in 26.3 Snapshot 3; [JAR `PostEffectCommand`]).
  The vanilla shaders are only `minecraft:blur`, `creeper` (green), `entity_outline`, `invert` and `spider`
  [JAR `assets/minecraft/post_effect/`]. `blur` is useful for dream or flashback scenes. There is no black/fade shader without a resource pack.
- **Letterbox bars:** **not feasible.** No vanilla texture is "black bars with a clear middle", and titles cannot draw
  arbitrary rectangles reliably. This becomes easy once a resource pack is allowed (a custom `camera_overlay` texture).

Verdict: fades and black screens are **doable with tricks**. Letterboxing is **not feasible** without a resource pack.

---

## 2. Dialogue UI

**Recommendation: inline `/dialog show`, with buttons that run `/trigger`.**

- `dialog show <targets> <dialog>` and `dialog clear <targets>` [JAR `DialogCommand`]. `<dialog>` is
  "a valid dialog definition in SNBT format, or a resource location of an existing dialog"
  ([WIKI Commands/dialog](https://minecraft.wiki/w/Commands/dialog)). **An inline definition needs no registry
  entry, so it causes no experimental warning.** Functions run at permission level 2, so the command works from the datapack.
- A datapack `dialog/` entry **does** trigger the warning. The wiki lists `dialog` among the folders that flag a pack as experimental
  ([WIKI Data_pack](https://minecraft.wiki/w/Data_pack); `minecraft-tech.md` section 2). The tags
  `#minecraft:pause_screen_additions` / `#minecraft:quick_actions` (vanilla files in [JAR]
  `data/minecraft/tags/dialog/`) can only point at registry dialogs, so a "quest log on the pause screen" needs
  registry content. Skip it.
- Dialog types ([WIKI Dialog](https://minecraft.wiki/w/Dialog)): `notice` (one button), `confirmation`
  (yes/no), `multi_action` (a list of buttons in `columns`, optional `exit_action`), `dialog_list`, `server_links`.
  Common fields: `title`, `external_title`, `body` (`plain_message` with `contents`, `item`), `inputs`
  (`text`, `boolean`, `single_option`, `number_range`), `can_close_with_escape` (default true), `pause`
  (default true; singleplayer only), `after_action` (`close`, `none` (only with `pause:false`),
  `wait_for_response`).
- **How a choice reports back.** A button `action` of type `run_command` runs the command **as the player, with the
  player's permissions**, as if typed in chat ([WIKI](https://minecraft.wiki/w/Dialog)). `/trigger` is the vanilla command that
  non-operators may run ([JAR `TriggerCommand`]), so:
  ```
  scoreboard objectives add talk trigger            # once, on load
  scoreboard players enable @a[tag=talking] talk    # before showing
  dialog show @a[tag=talking] {type:"minecraft:multi_action",title:"Old Bram",pause:false,
    can_close_with_escape:false,
    body:{type:"minecraft:plain_message",contents:"The lamps went dark at dusk."},
    actions:[{label:"Ask about the lamps",action:{type:"run_command",command:"trigger talk set 1"}},
             {label:"Leave",action:{type:"run_command",command:"trigger talk set 2"}}]}
  # tick: execute as @a[scores={talk=1..}] run function <ns>:dlg/bram_choice  (reads and resets the score)
  ```
  - Since 1.21.6, clicking a `run_command` action shows a confirmation screen **if the command needs a permission level above 0**
    ([WIKI 1.21.6](https://minecraft.wiki/w/Java_Edition_1.21.6)). `/trigger` is level 0, so it should run without a prompt.
    **UNVERIFIED in a client.**
  - `custom` / `dynamic/custom` actions "have no effect on vanilla servers". Do not use them.
  - `dynamic/run_command` with a `template` such as `"trigger talk set $(choice)"` can pass an input value (number range, single option).
- **Multiplayer (`LANGUAGE.md` section 10):** show the same dialog to every player near the speaker. The first `trigger`
  decides; the handler then runs `dialog clear @a[tag=talking]` and shows the next node to all of them.
  Use `pause:false`: pausing applies only in singleplayer, and a paused game would freeze the scene's timers.
- **Clickable chat** (`tellraw` with `click_event:{action:"run_command",command:"/trigger talk set 1"}`,
  `minecraft-tech.md` section 9) uses the same `/trigger` back-channel. It remains useful as a fallback, and for
  non-modal choices that should not block the screen.

Verdict: **easy**, with no experimental warning. Inline dialogs are the main UI and chat links the fallback.

**Implemented** for `choose` (2026-11-29; docs/SCRIPT.md, "Choices"; field names checked in the jar,
minecraft-tech.md §20): the dialog goes to the chooser only (not everyone near the speaker, as
LANGUAGE.md §11 settled), `pause:false`, a "Later" exit action (also run by Escape:
`ButtonListDialog.onCancel` is the exit action) that moves the options to clickable chat. Inline
definitions are decoded when the function loads, so the smoke test catches a malformed one; the
screen itself, the buttons running `/trigger` without a confirmation prompt, and Escape still need a
client.

---

## 3. Per-area atmosphere and fog

**How fog works in 26.x.** Since 1.21.11, fog, sky colour, ambient particles and music are **environment attributes**
([WIKI Environment_attribute](https://minecraft.wiki/w/Environment_attribute); [JAR `world/attribute/EnvironmentAttributes`]).
The relevant attributes are `visual/fog_color`, `visual/fog_start_distance`, `visual/fog_end_distance`, `visual/water_fog_*`,
`visual/sky_color`, `visual/sky_fog_end_distance`, `visual/ambient_particles`, `audio/background_music` and
`audio/music_volume`. Each value is layered from four sources: dimension type, then biome, then timeline, then weather.
**There is no command that sets an attribute** (no such command in [JAR] `server/commands/`).

| Way to set it | Registry content? | Per area? |
|---|---|---|
| Custom biome (`worldgen/biome/`) | yes, experimental warning | yes |
| Custom dimension type / dimension | yes, experimental warning | per dimension |
| Timeline (`timeline/`) | yes, experimental warning | no (time-based, global) |
| Weather | no (not data-driven) | no (global) |
| **Vanilla biomes placed by our generator, changed at runtime with `/fillbiome`** | **no** | **yes** |

**Trick: use existing vanilla biomes as "fog presets".** The world generator writes any biome ID into the chunk's
biome palette (4x4x4 cells, `minecraft-tech.md` section 5), and `/fillbiome <from> <to> <biome> [replace <filter>]` changes it at
runtime ([WIKI Commands/fillbiome](https://minecraft.wiki/w/Commands/fillbiome)). Vanilla biomes with a strong look:
- `minecraft:pale_garden`: grey sky `#b9b9b9`, fog colour `#817770`, water fog `#556980`, **music off**
  (`music_volume` 0) ([WIKI Pale_Garden](https://minecraft.wiki/w/Pale_Garden)). Grass and leaves turn pale too.
  This is the obvious "Murk" preset.
- Nether biomes placed in the Overworld: `basalt_deltas` (fog `#685f70` + falling **white ash** particles,
  [WIKI Basalt_Deltas](https://minecraft.wiki/w/Basalt_Deltas)), `soul_sand_valley` (ash), `crimson_forest`
  and `warped_forest` (spore particles). These biomes also bring Nether music and mob spawn lists, so keep
  natural spawning off (`spawn_monsters`/`spawn_mobs`). UNVERIFIED: how they look under an Overworld sky.
- Limits:
  - **Fog distance cannot be shortened this way.** As far as found, vanilla biomes set fog *colour*, and the Nether's
    short fog comes from its dimension type (third-party packs mention 96 blocks for the Nether, [Modrinth amethyst-nether](https://modrinth.com/datapack/amethyst-nether/version/v3.4+mod); UNVERIFIED).
    In the Overworld, the fog stays at render distance, so the colour mostly tints the horizon.
  - Colours blend smoothly between neighbouring biomes. UNVERIFIED: the blend radius.
  - `/fillbiome` is capped by the game rule `max_block_modifications` (default 32768, [WIKI Game_rule](https://minecraft.wiki/w/Game_rule)),
    and the area must be loaded. Clients should see the change at once via `ClientboundChunksBiomesPacket` [JAR class exists;
    behaviour CODE-MEMORY]. **UNVERIFIED**: test `fillbiome` near a player and check that the fog colour changes without relogging.
  - This makes "cleansing" a stage reactive: `fillbiome ... minecraft:plains replace minecraft:pale_garden`.

**Fallbacks for real "thick fog" (all per player, no registry):**
- `effect give @a[predicate=in_murk] darkness 3 0 true` (pulsing dark) or `blindness` (a black wall a few blocks
  away; too strong for normal play). Refresh every second for players inside the area, and let it expire when they leave.
- Particles from a tick or `every 1s` function around each player in the area: `particle minecraft:white_ash`,
  `ash`, `mycelium`, `campfire_cosy_smoke`, or `dust{color:[r,g,b],scale:4}`, spread with delta and count. Use
  `normal` (not `force`) so distant players do not receive them. The cost grows with players x particles.
- Fog limited to one dimension: a custom dimension would do it but is registry content. Not recommended.

Verdict: colour, particles and silence per area are **doable with tricks** (vanilla biomes + `/fillbiome` + effects +
particles, no experimental warning). True per-area fog distance is **not feasible** without registry content.

---

## 4. Bulk block swaps at runtime

The tools:

| Tool | Limit | Needs | Notes |
|---|---|---|---|
| `fill <from> <to> <block> [replace <filter>\|strict\|...]` | `max_block_modifications` (default **32768**), a raisable game rule ([WIKI Game_rule](https://minecraft.wiki/w/Game_rule)) | target loaded | One block type per call. `fill ... air replace water` drains a hall in one line per 32k-block box |
| `clone [from <dim>] <a> <b> [to <dim>] <dest> [replace\|masked\|filtered <f>] [force\|move\|normal] [strict]` | same game rule | source **and** target loaded | Does not copy entities [CODE-MEMORY]. A cross-dimension source (e.g. a hidden copy in `minecraft:the_nether`, which every world has) keeps copies away from players ([WIKI Commands/clone](https://minecraft.wiki/w/Commands/clone)) |
| `place template <id> [pos] [rotation] [mirror] [integrity] [seed] [strict]` | none documented ([WIKI Commands/place](https://minecraft.wiki/w/Commands/place)) | every chunk the template covers must be loaded | Reads `data/<ns>/structure/<path>.nbt`. **Not registry content**, so no warning (`minecraft-tech.md` section 6) |

`strict` (since 25w02a) skips block and shape updates. It is faster and keeps water and gravel frozen, but it can leave
split doors and unconnected fences (`minecraft-tech.md` 15.7).

**Recommendation: per-chunk "diff" templates.** (Built, 2026-11-29: docs/SCRIPT.md "Reactive blocks". What was
checked against the 26.3 jar and the server is in `minecraft-tech.md` §24.)
- A structure template only contains the blocks listed in its `blocks` array. **Positions not listed are left
  untouched** (that is what `structure_void` means in a saved structure) [**JAR, 2026-11-29**: `placeInWorld`
  iterates the block list only and `/place template` sets no bounding box; listed air is placed; SERVER: the tiny
  map's cobweb turns to air]. The compiler builds a reactive subtree in both states, diffs them, and writes
  only the changed blocks (including air, where something disappears) into the template. The cost then scales with what
  changes, not with the area.
- Split each reactive swap into **one template per chunk column** (16x16 footprint) per state. `place template`
  needs only that chunk loaded, and the work can be spread over several ticks (a few chunks per tick).
- **Lazy application (no forceload):** put a `marker` entity in each affected chunk, holding the version it has
  applied in a score. A tick or `every 10t` function runs
  `execute as @e[type=marker,tag=swap] if score @s ver < <state> ver at @s run function <ns>:swap/<id>`.
  Markers are only in `@e` while their chunk is loaded, so far-away chunks update when a player comes near.
  Players do not see an unloaded chunk anyway. **UNVERIFIED:** whether entities load at the same chunk level as blocks
  (whether a chunk can be visible to a player while its markers are not yet loaded).
  (Built as a marker per (unit, chunk) with its applied variant in a score, but polled only while a unit is
  pending, every 20 ticks, not every tick.)
- Template size: the 48x48x48 limit is the structure-block UI's, and no size limit for `/place template` was found.
  Per-chunk pieces stay small anyway. `place template` is **not** subject to `max_block_modifications` [JAR: no
  such check in `PlaceCommand.placeTemplate`]. It needs every chunk from `pos` to `pos + size` (one past the far
  corner) loaded, so a piece reaching its chunk's last column needs the next chunk too [JAR].
- `.nbt` files must use `DataVersion` 5023 and the `id`/`properties` palette (`minecraft-tech.md` section 6).

**`/clone` from a hidden copy** works too, but it doubles the blocks the generator writes. It also needs the source
force-loaded: `execute in minecraft:the_nether run forceload add <x1> <z1> <x2> <z2>` (at most 256 chunks per
command, `minecraft-tech.md` section 8), then wait until `execute if loaded <pos>` succeeds, clone, and
`forceload remove`. UNVERIFIED: whether `forceload add` loads chunks within the same tick. That is more moving parts for no gain
over templates.

**Cost:** no measured numbers were found (the search turned up bug reports only, e.g. a `/clone` of about 13k blocks every
tick causing lag, [MC-126698](https://bugs.mojang.com/browse/MC-126698)). The expensive parts are light
recalculation, neighbour updates (skipped by `strict`) and sending changed sections to clients. **UNVERIFIED rough
expectation:** a 10k-block change in one tick is a visible hitch (tens of ms) but not a crash. Spread over 5-10
ticks it should be unnoticeable. Measure on the test server with `/tick query` (ms per tick) while placing a 10k-block diff.

Example: a 150 x 150 marsh whose decor changes is about 100 chunk columns. If 5-10% of surface blocks change, that is
roughly 1-2k blocks, which is cheap. Flooding or draining a 30 x 30 x 8 hall is 7,200 blocks: one `fill ... replace water` or one template.

Verdict: **doable** with diff templates. The compiler should report changed-block counts per swap (as `LANGUAGE.md` 8 already plans).

---

## 5. Talking to NPCs

**Detecting a right-click: an `interaction` entity + an advancement.**
- `interaction` is an invisible, invincible entity with a custom hitbox: `width`, `height`, `response` (1b = hand swing and sound on click),
  and it records the last right-click in `interaction{player:[I;...],timestamp}` and the last left-click in `attack{...}`
  ([WIKI Interaction](https://minecraft.wiki/w/Interaction); fields confirmed in `minecraft-tech.md` section 9).
- Right-click fires the `minecraft:player_interacted_with_entity` advancement trigger, and left-click fires `player_hurt_entity`.
  `execute on target` (from the interaction) selects the last player who right-clicked it, and `on attacker` the last who left-clicked
  ([WIKI Interaction](https://minecraft.wiki/w/Interaction)).
  ```json
  {"criteria":{"talk":{"trigger":"minecraft:player_interacted_with_entity",
     "conditions":{"entity":[{"condition":"minecraft:entity_properties","entity":"this",
        "predicate":{"type":"minecraft:interaction","nbt":"{Tags:[\"npc_click\"]}"}}]}}},
   "rewards":{"function":"<ns>:npc/clicked"}}
  ```
  (The condition shape is a sketch. 26.2+ rejects unknown predicate keys and 26.3 uses `type` in inline predicates
  (`minecraft-tech.md` sections 7 and 15.6). **Checked 2026-11-29** (`minecraft-tech.md` §17): in 26.3 the `entity`
  condition is a single object, not a list, and the tag test is `"predicate": {"minecraft:entity_tags": {"all_of": [...]}}`;
  that JSON loads on the server. Whether a client's click fires it is still unverified.)
  The reward function runs as the player. It revokes the advancement, then finds the clicked NPC:
  `execute as @e[type=interaction,tag=npc_click] if data entity @s interaction run ...`, handles it, and runs
  `data remove entity @s interaction`. The NPC's id lives in a score on the interaction.
- Cover the NPC: make the interaction **slightly larger** than the NPC's hitbox (a mannequin or villager is 0.6 x 1.8, so use
  `width:0.8f,height:2.0f`). The client picks an entity only if it is strictly closer than whatever else the ray hits
  (`minecraft-tech.md` 15.5). The interaction then takes the click, so the NPC's own reaction never runs.
  For a walking NPC, teleport its interaction to it every tick.

**Villagers as NPCs:**
- With an interaction entity covering it, the **trade screen never opens**, because the click never reaches the villager.
  Without one, an unemployed or nitwit villager with no offers just shakes its head [CODE-MEMORY].
  Since 26.1 trades are data-driven (`villager_trade`, `trade_set`), so the old `Offers` NBT is **UNVERIFIED** in 26.3. Prefer the interaction overlay.
- Stop wandering, two options:
  - `NoAI:1b`: the villager is frozen solid, with no head movement.
  - Keep the AI and set `attribute <npc> minecraft:movement_speed base set 0`: it cannot walk, but its brain still
    **turns its head toward nearby players**, which looks alive [CODE-MEMORY; UNVERIFIED]. It may still panic, try to
    sleep, or gossip. Put NPCs on a team with `collisionRule never` so players don't push them, or use `immovable:1b` on mannequins.
- The mannequin is usually the better NPC: any skin, no trade screen, no AI to fight. Its default "NPC" label under the name
  can be replaced (`description`) or hidden (`hide_description:1b`) ([WIKI Mannequin](https://minecraft.wiki/w/Mannequin)).
  UNVERIFIED: whether right-clicking a mannequin itself fires the advancement. Use the interaction entity anyway.

**Making a named NPC face the player:**
- `CustomName:"Old Bram"` plus `CustomNameVisible:1b` gives a name tag.
- Facing: a cheap tick (or `every 2t`) function for NPCs with a player within about 6 blocks:
  `execute as @e[tag=npc,tag=!walking] at @s if entity @p[distance=..6] run rotate @s facing entity @p[distance=..6] eyes`
  (`/rotate`, [JAR `RotateCommand`]). During a conversation, use `facing entity <the talker>` instead.
  UNVERIFIED: that the mannequin's body follows its head smoothly (the client interpolates rotation for living
  entities [CODE-MEMORY]).

Verdict: **easy.**

---

## 6. Carrying players

Researched 2026-12-04 (two rounds), for lifts and ferries that really move. In this section **[READ]** means read in the bytecode of the
26.3 client jar (client and server share these classes), **[MEASURED]** means seen on a 26.3 server with a mannequin, which
moves as a player does but is moved by the server, and **[BELIEVED]** is neither. A real player is moved by their own client.
**[BOT]** is in between: a throwaway program that logged in over the network like a player, with a delay on purpose, moved by the
pushes it was sent, on flat ground, and had to be accepted by the server. (Shoves by a mob aren't sent: it took 0.05 per tick for granted while it was in
the mob's team. That a real client shoves like that is [READ].) What the user saw of the first round is in
`experiments/client/README.md`; the second round, stations 9 and 10, is described from "Pushes without registry content" on.

**What can be stood on** [READ]. Only three kinds of entities are solid (`canBeCollidedWith`): shulkers, boats, and happy ghasts.

| | Shulker | Happy ghast |
|---|---|---|
| Solid | while alive, always | an adult, for a player whose feet are over it; for everybody else only while it "keeps still" (`still_timeout` above 0; a big number lasts) |
| Size at scale 1 | 1 block; its lid adds up to 1 more | 4 blocks |
| `scale` | 0.0625 to **3** (more is cut off) | 0.0625 to **1**: 0.25 is a block, 0.75 is 3x3x3 |
| Grid | jumps to the middle of a block, unless it **rides** something | none |
| Mounting | never | only with a harness |

- Both can be invisible (the effect), `Silent`, `Invulnerable` and `NoAI`. Both stay in peaceful difficulty. A boat can't be
  invisible or scaled.
- Riding on a display both go exactly where the display goes [MEASURED], and the client moves them as smoothly as the display
  (`teleport_duration`) [BELIEVED]. A happy ghast sits 0.5 times its scale over its vehicle, a shulker 0.
- Put them in a team with `collisionRule never`, or they shove players aside as mobs do when they overlap [READ].
- **Trap** [READ, MEASURED]: the game looks for solid entities by the sections (16 blocks) of their own feet, and only up to 4 blocks
  under the box it asks about, 2 to the sides. A floor more than 4 blocks over its mob's position is missed where a section begins in
  between. This hits shulkers at scale 3 that are open.

**A solid thing that moves does nothing to whoever stands on it** [READ: `Entity.move`, `VoxelShape.collideX`, `LivingEntity.travelInAir`].
Collision only stops someone who moves *into* a face. So it makes no difference whether the floor is teleported, flies, or rides.
- *Rising:* it passes through the player. As soon as the feet are inside, even by 0.0003 blocks [MEASURED], it isn't a floor any more.
- *Sinking:* the player falls after it. A fall starts with 0.98 times the `gravity`, 0.078 blocks per tick. A floor that sinks slower
  keeps its passengers on the ground all the time: they walk, jump and sneak as usual. 12 blocks take at least 7.7 s; with
  the `gravity` attribute raised to 0.12, 5.1 s.
- *Sideways:* it slides away under the player, who keeps their place in the world. There is no exception for happy ghasts.

**How a happy ghast can be moved** [READ]:
- *Teleporting it every tick* works, with a player on it too.
- *`Motion`* is ignored with `NoAI`. Without `NoAI`, its move control sets the speed to 0 in every tick of "keeping still", which a player
  on (or up to 1 block beside) its back starts and which lasts 10 ticks more.
- *By itself* it doesn't move either while someone is on it, for the same reason. Even a rider can't steer it then.
So in vanilla nobody ever stands on a moving happy ghast.

**What does move players, worked out by their own client** (so without corrections, and drawn smoothly [BELIEVED]):

| | What happens [READ] | Use |
|---|---|---|
| A shulker **opens** | `Shulker.onPeekAmountChange` moves everyone its lid meets by as much as the lid moves, on the client too. The lid goes by a sine curve in 20 ticks, 3 blocks at scale 3. `Peek` set by command makes no noise | one stroke is an ideal lift of up to 3 blocks. 12 blocks take five shulkers, with a short stop between strokes [MEASURED] |
| **Levitation** n | speed becomes `(0.8 v + 0.01 n) * 0.98`: even after about 10 ticks, 0.0454 n blocks per tick. 12 blocks: 7 s at level 2, 4.8 s at level 3 | the floor can follow the same curve exactly [MEASURED]. No other speeds, no gentle stop |
| Negative **`gravity`** | the player falls upwards. Under a solid ceiling that rises slower than that, they rise with the ceiling, as one sinks with a floor | any speed, and gentle starts and stops [MEASURED]. Who sneaks rises a bit and can't stand up again before the end [READ] |
| An **explosion** near them | its push is *added* to the player's speed by the client (`ClientboundExplodePacket`, `handleExplosion`). `Motion` can't be set on players, and the enchantment effect `apply_impulse` replaces their speed by what the server thinks it is | a push per tick keeps someone going evenly, and their own steps come on top. Below |
| **Pistons** | the client moves everyone by 0.5 blocks in each of 2 ticks, up or sideways (sideways on top only with honey) | jerky: a block at a time |
| A **seat** | the client puts a rider where the vehicle is, between ticks as well | the smoothest, but they sit, and sneaking gets them off |

- On the way up one is never "on the ground", whatever lifts one: so there is no jumping, and the own steps work as in the air,
  with the same top speed but a fifth of the grip [READ]. `friction_modifier` and `air_drag_modifier` (new attributes) don't change the grip
  in the air. This is inherent: the game only says "on the ground" when a fall is stopped.
- Teleporting players by a little each tick keeps them on the ground, but the client moves the previous position along, so each step is a jump of the view, 20 a second.
- Bubble columns need water. Geysers (`potent_sulfur`, new) need water too, show a plume and shoot people up at 6 blocks per second or more.
  Wind charges have their own particles. Slow falling only limits falls, and a sinking floor doesn't need it.
- **The server's checks** [READ]: "moved wrongly" compares a step with what the server's own collisions allow, and passes when the floor is a
  little elsewhere on the server. The check against flying throws out whoever doesn't fall for 80 ticks with nothing but air round them, unless
  the server allows flight, they have levitation or a `gravity` of 0 or less. `light[level=0]` in the shaft isn't air, and prevents it. In creative mode neither check is made.

**Pushing players along.** An enchantment with the effect component `minecraft:tick` and the effect `explode`: no damage, `block_interaction: none`, the
particle `block` of air (the client draws none), the sound `intentionally_empty` (26.3; 26.4 removed it, and the effect's `sound` is
optional there [JAR 26.4 `ExplodeEffect`], UNVERIFIED that leaving it out is silent), `offset` a little beside the eyes. The push is
`(1 - distance / (2 radius)) * knockback_multiplier`, away from the middle, where the distance is measured from the feet but the direction to the eyes.
- To go v per tick, the push must be `v * (1 - 0.546)` on the ground and `v * (1 - 0.91)` in the air (two effects, told apart by `is_on_ground`).
  On 16 blocks, the mannequin ended 0.004 blocks off its place [MEASURED].
- The server learns a tick or two late that someone jumps, so a jump should carry them about half a block too far ahead [BELIEVED].
- A small radius that just reaches the own feet leaves others alone, unless they stand right behind.
- The item can be in the slot `armor.body`, the one for animal armour: players have it, but it isn't shown. It must be `equippable` there [MEASURED on a mannequin; READ for players].
- **Cost:** an enchantment is registry content, so singleplayer shows the "Experimental Settings" warning. Servers don't.

**The warning can't be avoided with the enchantment kept** [READ]. Each time singleplayer opens a world it loads all registries anew. An
entry whose file isn't from a pack the game knows (its own ones) is "experimental", even one that only replaces a vanilla file, and one such
entry is enough for the question (`ResourceManagerRegistryLoadTask`, `LevelStorageSource`, `WorldOpenFlows`). Nothing is saved in the world that says it has been
answered, so no saved state helps. An enchantment can't be written into an item instead either: items only name one. Functions, tags, predicates,
loot tables and advancements aren't such entries.

### Pushes without registry content

| Candidate | How it works [READ] | Verdict |
|---|---|---|
| **A mob that shoves** | mobs push whoever overlaps with them. The player's *own client* does it, adding to their speed: 0.05 per tick along the longer of the distances in x and z between the two middles, the other in proportion; it doesn't matter how far away the middle is | the best for going along. No packets, no damage, no sound, every game mode. Below |
| **Minecart with TNT** | `explosion_power` is any number, `explosion_speed_factor:0f` takes out the chance. `damage <cart> 1 arrow by <burning arrow>` sets it off *within the command*. `Silent` carts explode silently. Members of the cart's team aren't hurt if the team has `friendlyFire false` | the best for a given push at a given time, in any direction, also up. But its smoke is always drawn. Below |
| End crystal | `damage` sets it off within the command, always with power 6 | the same push, but it hurts: it is out of its team before it explodes. Player Motion's older technique |
| TNT | `explosion_power`, `fuse` | explodes in its own tick, when one's aim is a tick old. It leaves its team first, too |
| Creeper | `ExplosionRadius` in whole blocks (0 and less: no push; some older versions had negative radiuses) | as TNT, and it needs `mob_griefing` off |
| Wind charge, fireballs | the push is fixed for the first; fireballs have whole powers | gusts of particles, and the aim is a tick old |
| `damage` command | `knockback` replaces the speed by the server's idea of it, and it hurts | no |
| Vanilla enchantments | `wind_burst` explodes after a hit with a mace in a fall; `lunge` needs a stab with a spear, and replaces the speed | no |
| `gravity`, `friction_modifier`, `air_drag_modifier` | attributes that the player's client obeys at once | no push, but exact control of a rise, and of how much of a push stays |

The library [Player Motion](https://github.com/MulverineX/player_motion) (MIT; only its public pages were read, no code was taken) went from explosions to an enchantment with `apply_impulse`, with
the warning as its known cost, and its author warns against using it every tick.

**Explosions, in numbers** [READ, `ServerExplosion`; BOT]. Everybody within twice the power is pushed by
`(1 - distance / (2 power)) * (1 - explosion_knockback_resistance) * (share of their body that has a free line to the middle)`, with the distance from the feet and the
direction from the middle to the *eyes*. Clients add that to their speed. Not pushed are spectators and who is flying in creative. The attribute sets any strength exactly: 0.05 came out as 0.049998.
- *Damage* and push are separate: no damage in a team as above, in peaceful, or in creative. Elsewhere at least 1 point. On difficulty hard, in adventure mode, the bot kept its 20.
- *Smoke* is sent with the push, to everybody within 64 blocks, and drawn at any distance. There is no way to switch it off.
- The trick: `tp @s ~ ~1000 ~`, explode beside them, `tp @s ~ ~-1000 ~`, in one function. Relative teleports don't touch the client's speed, and the two cancel out. The smoke is 1000 blocks up, and nobody
  else is near. If the client draws a frame between the two, it shows the sky [BELIEVED: rare].
- **Its limit** [READ, BOT]: until the client has answered the *last* teleport, the server ignores where it says it is. With a teleport in every tick, and a connection that takes
  longer than about a tick there and back, the server loses track. In 9D, the bot kept within 0.12 blocks with 20 ms there and back; with 40 ms and more it was left behind after some seconds.
  So this is for a single push (a jump pad), or for singleplayer and local networks.

**The mob that shoves** [READ: `LivingEntity.pushEntities`, `Entity.push`, `EntitySelector.pushableBy`; MEASURED; BOT].
- On ground that keeps 0.546 of one's speed per tick, one shove per tick makes 0.11 blocks per tick (2.2 per second). Two mobs: twice that. With `friction_modifier` the speed can be chosen between 0.05 and more for each player.
- The middle must be far behind, or the push depends on where one stands. So the mob must be huge (`scale` goes to 16). What it costs is the number of blocks in its box, which the server goes through every tick.
- **Whom it shoves** is a matter of teams: in a team with `collisionRule pushOtherTeams`, members push *only members* (the names of the rules are the wrong way round). One team for each passenger with their mob: so nobody else is touched, and passengers don't push each other.
- **Any mob shoves this way**, a shulker too: on the client, each mob near the player calls `player.push(mob)`, so the mob's own `push` (empty in `Shulker`) plays no part. A fence that should shove people back out of it therefore needs a mob in each passenger's team, not in a `never` team as 9B's shulkers were (station 11 tries that) [READ, 26.3 client jar].
- **Trap:** a mob is found only by the section its feet are in (as above). Someone who looks at something through the mob would click the mob, and mannequins push back. With its feet more than 20 blocks down, neither happens. Hence the camel at scale 10.5: 18 blocks wide, 25 high, mostly in the ground.
- The server adds the shoves to its own idea of the player's speed too, where nothing uses them up. A hit by a monster under way makes that speed real, and may throw them off [READ, not tried]. Fights don't belong on such a platform.
- **A jump:** the ground takes as much of one's speed in the first tick of it as if one stood there, so the shove must reach 0.42 blocks over the floor. One then lands 0.38 blocks behind [MEASURED], 0.5 at most.

**Keeping one's place.** The server measures each passenger's place on the platform every tick. Sideways, the mob is moved a bit further to the side they have strayed to. Along the way, their own
`friction_modifier` is raised or lowered a little. Both take away 3% of the error per tick. A place is what one had when getting on or last pressing a movement key (the `input` predicate), so walking isn't fought.
A slow connection makes everybody seem to be behind; what that is at first, is left alone. The results:

| | off one's place |
|---|---|
| Mannequins, straight, round a corner, down, or up | up to 0.05; 0.12 in the corner while rising [MEASURED] |
| Mannequin shifted by 0.46 on purpose | under 0.15 after 76 ticks [MEASURED] |
| Bot, straight, at once / 100 ms there and back / 300 ms and up to 100 ms more by chance | up to 0.12 / 0.34 / 0.67, as the player sees it [BOT] |
| Bot, when the server only manages 18 / 16 / 14 ticks per second | up to 0.6 / 1.5 / 1.8 ahead [BOT]: 3x3 planks are too small for the last two |

**Going up while going along** [MEASURED]. Where the floor rises, `gravity` is set every tick so that one hovers up at the chosen speed: `g = v - next v / (1 - 0.02 d)`, with `d` the `air_drag_modifier`.
`d = 5` makes the air take as much of one's speed as the ground does, so the shoves work unchanged. The floor follows two ticks behind. Speeds under 0.003 don't count, so a start must be quicker than that. Walking is slow meanwhile: 0.04 blocks per tick against 0.2.

**A safety net.** Who is 0.7 blocks in the floor is teleported onto it. The mannequins never needed it. It can't be tighter: on a slow connection, someone who rises seems to be that low.

### Riders who walk

A passenger rides an invisible display (as in station 7), and a function reads their keys with the `input` predicate and their `Rotation`, and moves *the display* about on the platform.
The platform can go any way: along, round corners, up, turning if one turns the places with it. Nothing drifts, nobody falls off or through, server lag and connection don't matter to where one is, and the view
doesn't bob [READ: that is for players on the ground]. The costs: one's steps come a round trip and two ticks late; no jumping; others see one sitting; sneaking gets one off (one gets a new seat in the next tick [BOT]); things that
need one's own feet (pressure plates, climbing) don't work; every possible step on board must be programmed, with the walls.
A bot with 50 ms each way walked about, was stopped at the edges, sneaked, and arrived [BOT].

### Teleporting the passengers and the floor up together

[MEASURED; BOT] It works, at 0.1 blocks a tick, also with 50 ms each way. The player's step must be a hair bigger than the floor's (0.0002), or rounding puts their feet into it. The order of the two commands makes no difference to the client:
a player's teleport is sent at once, an entity's at the end of the tick [READ]. But the client moves the place it draws from along with a teleport [READ], so nothing smooths the steps: 20 jumps of the view a second, as
said above. And as long as it goes on, a player with a slow connection isn't seen walking by the others.

**The view bobs** by the player's speed while on the ground, at most at 0.1 blocks per tick [READ: `AbstractClientPlayer.updateBob`]. Anything that really moves a standing player at 0.1 or more bobs them fully; half as fast,
half as much. The video setting "View Bobbing" turns it off, a map can't.

### What fails, and where

| | shoved (9A to C) | blasts (9D) | riders who walk (9E) |
|---|---|---|---|
| slow connection | fine [BOT] | fails (above) | one walks late |
| server under 20 ticks per second | the client shoves on at its own pace: 0.6 blocks ahead at 18, off the platform at 16 [BOT] | a push per tick of the platform: no drift | fine |
| jump | 0.4 back, then drifts home | as that | there is none |
| a fence that moves along | in the right order of things one keeps about a tick's way from it; seen by a real player only | | a limit in the script |
| up | yes, but walking is slow | would need another push | fine |
| a blow from a monster | may throw one off | the same | one stays |
| more people than foreseen | they slide off: each needs a mob and a team | fine | fine |

**What a mannequin could show, what the bot, and what only a player can.** Mannequins (`check.sh`, every time): the route, the hand-over at both ends, drifting and being brought back, a jump, two passengers,
someone on the bank, getting on and off under way, down, up, a corner, the safety net. Bot (once, by hand): slow connections, a slow server, no damage, no sound, keys and sneaking in 9E, that the server accepts it all.
Only a player: whether it is smooth and even, own steps on the way (walking, sprinting, sneaking), the fence, the view in the instant of a blast, falling through on a real client, how much one minds.

**Cost** [MEASURED on a busy machine, so roughly]: a camel takes about 1 to 2 ms of the server's 50 ms per tick, so they are only there for passengers; a passenger pushed by blasts about 1 ms; a seat next to nothing.

**Where a `solid` picture stands** (opinion, before the user has tried the second round). Going along, also round corners and gently down, can be a dependable feature with the shoving mob: few passengers (say 8), up to
2 or 4 blocks per second, railings, no fights on board, a server that keeps up. Going up: only slowly, and with a floating feeling; a lift with standing people stays the weak point. Where it must always work (a story beat, a long ride,
anything that climbs or turns), riding with walking by keys is the safer base, and the two can share the platform, the picture and the route.

**Pistons from functions.** A step: the planks are at y; `fill` pistons at y-1 and redstone blocks at y-2; 2 ticks later the planks are at y+1.
Then the same one higher, over the old pistons, and clean up [MEASURED]; nothing stays in the world. Functions can't make the moving state
themselves: a `moving_piston` placed by command gets no block entity on the client, so the client neither draws nor feels it [READ: `MovingPistonBlock.newBlockEntity`
gives null, `handleBlockEntityData` skips missing ones].

**Handing over to real blocks.** Because feet must never be inside anything solid, a mob that takes over from blocks must start level or a little lower, and
blocks that take over from a mob must come level or a little lower than its top.

---

## Things to test first (in order of risk)
1. A spectator camera on an `item_display` with `teleport_duration`: is it smooth? (1a)
2. Does a teleported mannequin or `NoAI` mob animate its legs? Does `/swing` animate a mannequin? (1b, 1c)
3. Is `/fillbiome` to `pale_garden` visible at once to a connected client? (3)
4. A `camera_overlay` black screen: is it opaque, and does it show while spectating? (1d)
5. Diff-template placement time for 10k blocks via `/tick query`, and whether `max_block_modifications` applies to `place template`. (4)
6. Do `/trigger` dialog buttons run without the 1.21.6 confirmation prompt? (2)
