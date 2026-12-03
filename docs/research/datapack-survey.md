# What popular datapacks and maps do that RML can't yet

Surveyed 2026-12-03. Question: which popular vanilla creations would be impossible or very awkward
in RML today, and which *general* feature would make them easy? Target: adventure and RPG maps for a
few players, 26.3, no mods, shared quest state.

**How to read it**
- *Datapack*: a folder of commands and data files a world loads; what `rmlc build` writes. *Library*: a
  datapack other datapacks call. *Resource pack*: custom textures, models and sounds on the player's
  side; RML maps have none.
- **Download numbers** were read on 2026-12-03 and are rounded. Modrinth counts are inflated by
  modpacks that bundle a pack, so compare orders of magnitude, not places. "FAQ" is the question list of the
  Minecraft Commands community's wiki: what map makers keep asking.
- **[WIKI]**, **[TECH]** (this repo's `minecraft-tech.md`, checked against the jar or server) and
  **UNVERIFIED** (nobody here has run it on 26.3) mark how sure a vanilla fact is.
- RML judgements come from `docs/LANGUAGE.md`, `docs/SCRIPT.md`, `docs/BACKLOG.md`, the prelude
  (`src/check/prelude.rml`) and, where the docs are silent, the script compiler's source. Nothing was compiled for this report.
- **New syntax in the sketches is only an illustration**, not a design.

---

## 1. Summary: what to add, ranked

The gap is lopsided. RML is strong on the *shared world* (reactive blocks, quests, dialogue, NPCs, bosses)
and weak on the *player*: scripts can talk to a player and change their inventory, but can't heal, hurt,
move or place an effect at one, remember anything about one, or notice one dying. Items can be
named but not given stats. Nearly every popular RPG creation needs one of those.

| # | Feature | Argued for by | Value | Difficulty |
|---|---|---|---|---|
| 1 | **Players as targets**: `player.heal/damage/effect/teleport_to`, `sound(player, ...)`, `spawn_near(player, ...)`, `for p in party` | Travel points (Across the Time II has 40; Drehmal's towers are its story spine; Better Waypoints 213 k); traps, healing springs, spells | high | low-medium |
| 2 | **Item stats**: enchantments, attribute modifiers, durability, potion contents, dye, food, cooldown | Mob Captains 918 k, Spellbound Weapons 558 k; six weapon families and 36 enchantments in Across the Time II | high | low |
| 3 | **Per-player state**: `player state mana: int = 100;` | Roguecraft 431 k (mana, classes, skill points), Super Powers 200 k, reputation and spell levels in RPG maps; the FAQ's "scoreboard ID" | high | medium |
| 4 | **Death and respawn**: an event for each, and map rules for what is kept | Graves: at least eight independent packs (149 k, 64 k, 48 k...), Keep Some Inventory 737 k; FAQ; our own open question on failure | high | low (rules), medium (events) |
| 5 | **Mobs as groups, and aiming**: "the mobs near x", "what the player looks at", damage, push, projectiles | 61 gun packs (largest 2.4 M), all magic packs, boss attacks (True Ending 6.7 M); in every toolchain's library; four FAQ pages | high | medium-high |
| 6 | **Meters and markers**: a boss bar or action-bar line for any value, a countdown, a quest marker on the locator bar | Health Indicator 593 k, Roguecraft's mana bar, timers (a dozen packs), Vanilla Refresh 3.3 M | medium-high | medium |
| 7 | **Displays**: floating text, items and blocks as elements, and moving them over time | Drehmal's 139 story holograms; Spawn Animations 7.4 M; Animated Java; lifts, sliding doors, boss props | medium-high | low (text), medium (moving) |
| 8 | **Random loot**: named loot tables for chests, drops and rewards | Dungeons and Taverns 22.6 M and the structure packs around it; "loot" has 457 packs | medium | low-medium |
| 9 | **Music and ambience per place**, one track at a time, for the players there | Boss Music 144 k, Ultris 932 k (boss music), Drehmal's soundtrack per town | medium | low-medium |
| 10 | **Achievements** (vanilla advancements with a pop-up and a page) | BlazeandCave's 728 k, Across the Time II has 3,102 | medium | low |

**Why this order.** 1 and 2 are small additions to things that exist (methods on `Player`, attributes on items), and
unblock the most. 3 is the one real *language* decision, and the basis of classes, levels, spells, reputation and
personal bests. 4 fills a hole every map has: today a player who dies drops their gear on the ground (§2.3). 5
turns usable items (which RML has) into weapons and spells. 6 to 10 are mostly independent polish.

**Already queued, so not ranked**, though the survey supports them: cutscenes and fades (BlockBuster engine
and NPCs engine are built around a scripted camera), references to elements chosen at runtime (BACKLOG; a travel menu
wants them), runtime params in `give`, and library functions with constant arguments (BACKLOG, "Particle shapes
into std": every toolchain ships particle shapes as a library).

**Conflicts with our docs about what vanilla can do** are in §9.

---

## 2. Features about players

### 2.1 Players as targets (rank 1)

Today `Player` is a special type, not an element or entity. It has `tell`, `actionbar`, `has`, `holds`, `count`,
`take`, `give` and `room`, nothing else (prelude). `sound`, `particles`, `spawn_near` and `party.near`
take a `ref Element`, which a `Player` doesn't fit, so nothing can happen *at* a player. `for p in party` isn't a
loop scripts have (SCRIPT.md, "Records at runtime": any `for` over a list but elements known when compiled is unsupported).

**Fast travel.**
1. *What:* unlock shrines or towers, then jump between them. Across the Time II has 40 travel landmarks
   [S1]; in Drehmal unlocking "Terminus towers" is the main way the story advances [S2]; Better Waypoints 213 k [S3],
   Waypoints 6 k and others. Our own quests proposal expects waypoints next (`proposals/quests-in-std.md`).
2. *Vanilla:* `tp @s <place>`. Trivial, long stable, works in 26.3 [WIKI].
3. *RML:* **impossible.** `teleport_to` is an `Entity` method. `party.checkpoint(here)` moves the spawn point but
   not the players. The menu half is easy:
   ```
   fn travel() {
       choose {
           "The Mirefen shrine" if #fen_shrine.burning => { /* player.teleport_to(#fen_shrine) */ },
           "Stay." => {},
       }
   }
   ```
   `choose` with conditions works for a few fixed shrines. A std menu listing *every* lit shrine also needs options made from
   `wayshrine.all`, which `choose` can't do (its options are written out, with plain-text labels: SCRIPT.md, "Choices").
4. *General feature:* `player.teleport_to(place)` using the safe-spot rule `Entity.teleport_to` already has; later `{% for %}`-style
   options in `choose`. Also enables: boss arenas that gather the party, "fell in the void" rescue, story jumps, lifts
   by teleport, minigame starts.
5. High / low.

**Healing springs, traps, hazards, blessings.**
1. *What:* standing somewhere or using something heals, hurts or buffs *you*. Everywhere; a whole library module each in
   Bookshelf (`health`) [S4] and the old Datapack Utilities (player damage) [S5].
2. *Vanilla:* `effect give`, `damage <who> <n> <type> [by <whom>]` [WIKI]. There is **no heal command**, and `/data` can't
   change players. Libraries use the instant-health effect, which heals in fixed steps, and Bookshelf adds
   a trick with it to reach exact values; its docs warn about amplifiers over 28 [S4]. UNVERIFIED on 26.3.
3. *RML:* a spring is fine as a group effect: `on:enter` and `party.inside(pool).effect("regeneration", duration: 5s)`.
   Anything for one player is awkward: there is no `player.effect`, and no damage call at all, for players or mobs. The
   escape hatch is a raw command, unchecked and tied to one game version:
   ```
   fn drink() { command("effect give @s minecraft:regeneration 10 1"); }   // @s is the player who clicked
   fn spikes() { command("damage @s 4 minecraft:generic"); }
   ```
   (`command` is a constant: no `{...}`, so `damage` can't follow a number. No map or test uses it yet, COVERAGE.md item 47.)
4. *General feature:* `effect`, `damage(n, by:)`, `heal(n)` and `health` on **both** `Player` and `Entity`. Treating "player or
   mob" as one notion (`Living`) also fits `hurt(by: ref Entity?)`, where `by` may already be a player.
5. High / low. Only exact healing needs care.

**Something happening at or around a player.**
1. *What:* footstep particles, a sound only you hear, a companion appearing beside you, an ambush behind you, healing
   friends near you. Every class and spell pack.
2. *Vanilla:* run the command "as and at" the player. Stable.
3. *RML:* **impossible** except by `command`: `sound(player, ...)`, `particles(player, ...)`, `spawn_near(player, <shade/>)` and
   `party.near(player, 8)` are all type errors. `sound` always plays to everyone in range, never to one player.
4. *General feature:* accept a `Player` wherever a place is taken, and a `to:` (a player or group) on `sound` and `particles`.
   With it, **groups as receivers of everything**: today only `say`, `title`, `effect` and `size` work on `party.near/inside`
   (SCRIPT.md, "Entities"); `give`, `actionbar`, `teleport_to` don't. And a loop, `for p in party.inside(arena) { ... }`,
   in which `player` is each one in turn (a generated `execute as @a[...]`).
5. High / low-medium. A `for` over players whose body *waits* should start one call per player (they are frames already) or be rejected.

### 2.2 Per-player state (rank 3)

All `state` is one score shared by the party (SCRIPT.md, "State"). LANGUAGE.md §9 already says
"give a player their own counter with player-keyed state when that is needed". The survey says it is needed.

**Mana, classes, levels, skill points.**
1. *What:* each player has their own class, level, energy. Roguecraft 431 k: five classes, mana that regenerates,
   three bound abilities, skill points [S6]. Super Powers 200 k: 16 powers, a mana upgrade [S7]. Across the Time II: 34 spells with 10
   levels each, a reputation system [S1]. Small packs are countless ("spells" 41, "mana" 62, "classes" 24 on Modrinth).
2. *Vanilla:* this is what scoreboards are natively: one number per player per objective, kept while they are offline. The FAQ's
   "scoreboard ID" and "link an entity to a player" pages [S8] are the same need. Stable; works in 26.x.
3. *RML:* **impossible** to do right. The natural code compiles and is wrong in multiplayer:
   ```
   component frost_wand() {
       <stick name="Frost Wand" on:use={cast}/>
       state mana: int = 100;              // one number for the whole party and every wand
       fn cast() { if mana < 20 { return; } mana -= 20; }
   }
   ```
   A workaround is to keep tokens in inventories (`player.count(mana_shard)`), which players can drop or trade.
4. *General feature:* `player state mana: int = 100;` in any component: a score on the player, read and written through
   `player` (or a `Player` param). Proposed limits, which follow from existing rules: the **world is shared**, so a reactive
   `{% if %}`, build or entity setting can't read it (the same "can't be observed" error); text shown to that player can;
   with nobody there (`player` is none) it is optional like everything else on `player`. `static player state` gives one
   per type, e.g. std's `levels`. Enables: personal puzzles, dialogue that remembers *you*, dailies, parkour times and best
   scores, cooldowns, votes, stealth alarms, "already opened this chest".
5. High / medium. Initial values (give each player the default on first join) and players leaving mid-call are the fiddly parts.
   Runtime support exists in pieces (`<ns>.pid` and `<ns>.chooser` are per-player scores already).

### 2.3 Death, respawn, encounters (rank 4)

**Keeping gear, graves.**
1. *What:* you don't lose your things, or you can fetch them. At least eight grave packs on Modrinth (149 k, 64 k, 48 k, 46 k, 20 k...),
   Player Corpses 95 k, Keep Some Inventory 737 k (gear kept, resources dropped); also in the well-known Vanilla Tweaks collection [S9].
2. *Vanilla:* the game rule `keep_inventory`, off by default [WIKI]. Partial keeping is scripted.
3. *RML:* the generated worlds set nine game rules (`src/world/level.rs`) and `keep_inventory` isn't one, so **by default a player who
   dies drops everything, and it despawns after five minutes** (less what `bound` protects). A map can write `on start {
   command("gamerule keep_inventory true"); }` (untested), but no doc says so and an author won't think of it.
4. *General feature:* map rules as checked attributes: `<map keep_inventory natural_regen={false} pvp={false} ...>`, with
   keeping the inventory probably the right default for adventures (a user decision). Enables difficulty tuning generally
   (`natural_health_regeneration` off makes food and healers matter).
5. High / low.

**Acting on death, and resetting a fight.**
1. *What:* "each death costs 10 coins", a taunt from the boss, a wipe resets the arena. FAQ page "detect a player's death" [S10]; GM4
   has a library for it; Limitbreak and Roguecraft end a run when all are dead. LANGUAGE.md lists
   "Failure and death" as its first open question.
2. *Vanilla:* a `deathCount` score, or an advancement that fires before the respawn; the respawn shows as
   `time_since_death` reaching 1 [S10]. Our runtime already uses `deathCount` for bound items. The other two are UNVERIFIED on 26.3.
3. *RML:* no event for a player's death, respawn, damage or kill (LANGUAGE.md §9 lists the events; `join` is the only one about players). A
   fight reset is possible but roundabout, by remaking the boss when the arena empties:
   ```
   {% if fighting %}<murk_warden/>{% endif %}                     // remade with full health
   when fighting && party.inside(arena).size() == 0 { fighting = false; }
   ```
   It can't tell "all died" from "walked out", and everything else (summoned mobs, phase, doors) is reset by hand.
4. *General feature:* player events as broadcasts like `join`: `on player_death(by: ref Entity?)`, `on respawn`, perhaps `on
   player_hurt(amount)`. An `<encounter>` (starts, wiped, won, scales with the party) can then be **std code**, as quests are.
5. High / medium.

### 2.4 Player input (below the top ten)

1. *What:* double jump, dash, dodge, sneak to reload, shift to skip dialogue. Double Jump 68 k and 11 others; Guns++ reloads with sneak + right-click; NPCs
   engine advances lines with sneak.
2. *Vanilla:* since 1.21.2 a predicate can test the keys held: forward, backward, left, right, jump, sneak, sprint [S11]. In 26.2 its
   place moved to `minecraft:type_specific/player` [S12]. Polled each tick. UNVERIFIED by us.
3. *RML:* **impossible.** Only right-clicks arrive (`use`, `talk`).
4. *General feature:* `player.sneaking` as a readable field first: cheap, and enough for "sneak-click does the other thing" and for skipping
   dialogue lines. Key-press events later.
5. Medium / low for the field, medium for events.

---

## 3. Features about items and combat

### 3.1 Item stats (rank 2)

**Custom weapons and armour.**
1. *What:* a sword that hits harder, boots that make you fast, a ring in the off hand. Mob Captains 918 k (mobs dropping specially enchanted
   gear), Spellbound Weapons 558 k (20 weapons), Across the Time II (six families, 36 enchantments, 12 mythical weapons) [S1], Drehmal's
   artisan items with stat modifiers sold by smiths in most towns [S2].
2. *Vanilla:* item *components*, data on the stack: `enchantments`, `attribute_modifiers` (id, attribute, amount, operation, slot [S13]),
   `unbreakable`, `max_damage`, `potion_contents`, `dyed_color`, `trim`, `food`, `consumable` effects, `use_cooldown`, `damage_resistant`,
   `death_protection`, `profile` (player heads). All are plain item data: **no registry content, so no experimental
   warning**. Only *new kinds* of enchantment need a registry entry. One trap: setting `attribute_modifiers` replaces the base
   item's own list, so a sword must list its damage again (UNVERIFIED on 26.3; the compiler should do it).
3. *RML:* **impossible.** An item takes `count name rarity glint stack title author consumable equippable bound` and lore/pages (prelude).
   `glint` even makes a sword *look* enchanted without being so. The only progression available is vanilla tiers: wood,
   iron, diamond. A potion of healing, a dyed tunic or a skinned head can't be written either.
4. *General feature:* typed attributes, checked against the registry like effects are:
   ```
   component tide_cutter() {
       <iron_sword name="Tide Cutter" unbreakable
                   enchantments={[enchant("sharpness", 3)]}
                   modifiers={[modifier("movement_speed", +10%, slot: "mainhand")]}/>
   }
   ```
   One mechanism (a table from attribute to component in the version layer) covers chests, drops, trades, pickups, equipment and
   `give` at once, because `crate::items` builds every stack. Enables gear progression, shops worth visiting, potions, costumes.
5. High / low. The best value for effort in this list.

**Cooldowns, charges and ammunition.**
1. *What:* an ability ready again in 8 s; a gun with six shots. Kore ships cooldowns, Smithed and GM4 custom durability.
2. *Vanilla:* `use_cooldown` draws the grey overlay and blocks use, but is forgotten on relog [TECH §15.1]. Numbers on a stack are rewritten with `/item modify`.
3. *RML:* usable items have a fixed one-second cooldown (SCRIPT.md, "Using items"). An item's `state` is shared by all its stacks, by design.
4. *General feature:* a `cooldown={8s}` attribute (trivial); a number *on the stack* later. LANGUAGE.md rules the latter out as something the game
   can't do, which is wrong (§9.1). BACKLOG's "runtime params in `give`" already puts values in the stack's data.
5. Medium / low; per-stack numbers medium.

**Custom recipes.** A datapack `recipe/` file can output a custom item, and isn't registry content; ordinary recipes can't require a custom *ingredient*, only an item id [S14, S15], so "3
glowcaps" would accept any glow berries. `<trade>` already does exact barter. Low-medium value, low difficulty; skip until a map wants crafting.

### 3.2 Groups of mobs, aiming, projectiles (rank 5)

**Wands, guns, area spells.**
1. *What:* a fire bolt, a frost nova, a hammer slam. 61 Modrinth packs for "guns" (2.4 M, 622 k, 374 k, 285 k for a gun *library*, 281 k...), every class and magic pack.
2. *Vanilla:* three techniques, all described in the FAQ [S16, S17, S18]:
   - *Area:* `execute as @e[type=..., distance=..6] run damage ...`. Easy and stable.
   - *Ray:* a function steps forward along the player's view until it meets something. In every library surveyed: Bookshelf `raycast`/`view`
     [S4], JMC `Raycast`, Kore. For "is the player looking at X" there is also a `looking_at` predicate (renamed in 26.2 [S12]).
   - *Projectile:* summon a snowball, arrow or fireball and set its `Motion` and `Owner`. Arrows and fireballs were verified on 26.3, with the traps
     (a player's small fireball leaves burning fire; use `on origin`) [TECH §15.2, §15.4, §15.9].
3. *RML:* a usable item gives the trigger and nothing to do with it. There is no "the mobs near here": `party.near` finds only players, and an
   element with many mobs can be named only in its own handlers (SCRIPT.md, "Naming an entity"). There is no `damage`. What is left is raw commands:
   ```
   fn cast() {   // unchecked; breaks with renamed ids; constant numbers only; hits every zombie, quest NPCs included
       command("execute at @s as @e[type=minecraft:zombie,distance=..6] run damage @s 6 minecraft:magic");
   }
   ```
4. *General feature*, in three steps that stand alone:
   - a `Mobs` group like `Party`: `mobs.near(x, r)`, `mobs.near(x, r, of: murk_shade)`, with `damage`, `effect`, `size` and a `for`.
     The compiler knows its own hostile mobs by their tags, so "foes" can exclude NPCs by construction;
   - `player.looking_at(element)` and `player.aim(range)` (the mob looked at, an `Entity?`);
   - `shoot(from, <arrow .../>, at:, on:hit=...)` for projectiles.
   Enables player spells, **boss attacks** (below), turrets, traps, mirror puzzles, "look at the statue".
5. High / step 1 low-medium, steps 2-3 medium-high.

**Boss attacks.**
1. *What:* a slam you must run from, a beam, a charge. True Ending 6.7 M (dive with a shockwave, laser, fireballs) [S19], Ender Dragon Fight Remastered
   3.1 M, Ultris 932 k (eight bosses with patterns, stages, music) [S20]; "boss" has 159 packs.
2. *Vanilla:* warn with particles, wait, then hurt whoever is within a radius. Timers, particles and `/damage`; stable.
3. *RML:* warning, waiting, phases, health thresholds and adds are all easy (the Murk Warden does them). **The hit is missing**: only
   `party.near(boss, 5).effect(...)`, so a slam can apply `"wither"` or `"instant_damage"` (fixed steps that armour ignores, not credited to the boss), but can't deal an amount you choose or throw anyone back.
   A moving boss (charge, leap) is out too: `walk_to` teleports (SCRIPT.md, "Entities").
4. *General feature:* `party.near(boss, 5).damage(6, by: boss)`; a push (below); moving over time (§4.2).
5. High / low for the damage.

**Pushing players and mobs.** Knockback, jump pads, updrafts, dashes: Player Motion 6.6 k as a library (bundled in others; GM4 carries a fork), Double Jump 68 k. A mob can be
pushed by writing its `Motion`; **a player can't, but can be launched** in two indirect ways (§9.2). RML has neither. Feature: `x.push(...)` for mobs and players. Medium value, medium
difficulty, with real risk for players; a `levitation` or `jump_boost` effect covers many pads.

---

## 4. Features about what players see and hear

### 4.1 Meters and markers (rank 6)

**Bars, counters, countdowns.**
1. *What:* mana bar, "wave 3 of 5", "2:00 until the tide", who has how much health. Health Indicator 593 k, TNT Timer 371 k, a dozen timer packs (up to 34 k), Roguecraft's mana
   bar, Warden and miniboss bars (86 k, 23 k, 16 k). Kore has timers with boss bars built in; Bookshelf has a `sidebar` module [S4].
2. *Vanilla:* `bossbar` with name, value, maximum, and *which players* see it [S21]; the action-bar title, resent every couple of seconds because it fades; the sidebar, up to 15
   lines [S22]. All stable.
3. *RML:* awkward. A boss bar exists only as an entity's `bossbar=`, showing that mob's health. `player.actionbar` exists, `party.actionbar` doesn't. A countdown
   is a loop of titles, which fills the screen:
   ```
   fn tide() { let t = 60; while t > 0 { party.title("{t}"); wait 1s; t -= 1; } }
   ```
   (The user rejected a *quest* sidebar for its width. That doesn't rule out bars.)
4. *General feature:* a reactive element without a place, like `<record>`: `<bar title="The tide" value={t} max={60} color="blue" show={running}/>`, with
   `to=` for the players inside somewhere. It is one more re-applied sink, so it follows state with no script. With per-player state, a `<hud>` line on the action
   bar gives mana and stamina. Enables timed escapes, defend-the-point, party-wide progress, stealth meters.
5. Medium-high / medium (per-player bars need one bar per player; start with shared ones).

**Where do I go?**
1. *What:* a marker toward the next objective. Death Locator 31 k, a family of small locator-bar packs, 3 k for Waypoint Block. Our journal says what, not where.
2. *Vanilla:* since 1.21.6 the *locator bar* (above the hotbar) shows players and any living entity whose `waypoint_transmit_range` is above 0; `/waypoint` sets its
   colour and icon [S23]. Every player in range sees it, which suits *shared* quests. UNVERIFIED: that an armour stand works in 26.3 when its chunk isn't loaded (probably not:
   the wiki says waypoints go when the entity does), and whether an invisible one shows.
3. *RML:* **impossible** (no attribute but the listed ones can be set on an entity).
4. *General feature:* a reactive `beacon`-like attribute on any element (`waypoint={find.active}`), from which std's `<step target={...}>` follows. Without a resource pack the icons are the stock ones.
5. Medium-high / medium (needs a spike first).

### 4.2 Displays and movement (rank 7)

**Floating text.**
1. *What:* names over doors, hints, lore. Drehmal has 139 "holotexts" that tell its story [S2]; shop labels, damage numbers (Better Healthbar 49 k, Entity Health Bars 24 k), speech bubbles (NPCs engine).
2. *Vanilla:* the `text_display` entity: any styled text, background, width, always facing the reader or fixed [S24]. Stable since 1.19.4.
3. *RML:* no way to give a `<text_display>` its text: vanilla entities share one parameter list (prelude) without `text`. Signs exist on buildings and in builds.
   An entity's `name` does follow state, so a named entity could stand in for one short line (how it looks is untested).
4. *General feature:* `<label>"..."</label>` (or the vanilla name with its own params), placed by `at=` like any element, its text a re-applied sink like a sign's. More
   broadly, **params per entity type** instead of one shared list, which also fixes `<mannequin>` NPCs: the entity exists in 26.3 and takes a player skin, but RML can't set
   `profile` or `pose`, so every NPC is a villager or a monster. (Vanilla NPC 20 k, NPCs engine 6 k, Humanoid Villagers 16 k all exist for this.)
5. Medium-high / low.

**Things that move.**
1. *What:* sliding gates, lifts, drawbridges, floating platforms, a spinning crystal, an animated boss. Spawn Animations 7.4 M (mobs digging out of the ground);
   Animated Java, the standard tool for it, 325 stars [S25]; a Bookshelf module moves entities along curves [S4]; 13 small lift packs.
2. *Vanilla:* `block_display` and `item_display` entities shift, turn and scale smoothly on the client over a set time [S24]. They **don't collide**, so a moving floor needs hidden solid help
   and is hard. The gate that opens is easy: show displays while moving, then swap the real blocks.
3. *RML:* gates and bridges *pop* between states (reactive builds) or grow block by block (`box.set` with waits), which is fine for many. Smooth motion is **impossible**: no display elements, no motion over time, and `walk_to` teleports.
4. *General feature:* a `move(x, to:, over: 2s)` on entities and displays, which the planned cutscene work needs anyway (its camera *is* a moving display, rpg-runtime.md §1a). A reactive
   build could then take `transition={1s}`: the compiler knows both looks and could slide the blocks itself, as CSS does. That would be ours alone.
5. Medium-high / medium; riding a moving platform high (leave it out).

### 4.3 Music and ambience (rank 9)

1. *What:* the town has its tune, the boss its theme, the marsh its drone. Boss Music 144 k, Ultris, Drehmal's track per town [S2], Immersive Soundscapes.
2. *Vanilla:* `playsound` with the `music` category to chosen players, `stopsound` to end it [S26, S27]. No looping: a script replays it after the track's length. Custom music needs a resource pack, but the
   game's own discs, area music and ambience loops are there. The game's background music may overlap; whether `stopsound @a music` silences it is UNVERIFIED.
3. *RML:* awkward. `sound(hall, "music_disc.far", volume: 4.0)` plays from one spot, to everyone within range, in no music category, and can't be stopped; leaving the room doesn't end it.
4. *General feature:* an inherited property, `music="..."`, on areas and rooms, like `gloom`: the innermost place a player is in decides, changes when they cross a border, and follows state
   (`music={if fighting {"..."} else {"..."}}`). The region poll already knows who is where; track lengths go in the version layer. Per-player by nature, invisible in scripts.
   An `ambience` particle set could work the same way.
5. Medium / low-medium.

---

## 5. Features about the world and its rewards

### 5.1 Random loot (rank 8)

1. *What:* chests and drops that differ between runs and players. Dungeons and Taverns 22.6 M, DeCubed Dungeons 1.7 M, RPG Loot 18 k; 457 packs match "loot".
2. *Vanilla:* loot tables, a datapack file that isn't registry content; `loot give|insert|spawn`. Their format changed in 26.3 and is already handled for reactive containers [TECH §9, §27].
3. *RML:* compile-time variety is easy (`{% pick %}`, `3~5`), so each *seed* differs but a replay is the same. At runtime, single drops have `chance`, but "one of these five, weighted" has no
   form: `{% pick %}` in runtime code is drawn at compile time, and `<chest loot="...">` only warns (BACKLOG, "Looted containers").
4. *General feature:* a declared table, e.g. `component marsh_trinkets() { <loot rolls={2}> ... weight= ... </loot> }`, usable as the contents of a chest, a drop, a pickup, a `give` or a trade
   result. That settles the open design toward "loot the map defines". Enables daily rewards, gambling, fishing. With per-player state: chests each player opens once (wanted in co-op, though no popular datapack was
   found for it; today `<pickup share="each">` covers the fixed case).
5. Medium / low-medium.

### 5.2 Achievements (rank 10)

1. *What:* a pop-up with a frame and icon, and a page of what is left to find. BlazeandCave's 728 k, Advancements+ 104 k, Across the Time II's 3,102 [S1].
2. *Vanilla:* an advancement file with `display` (title, description, icon, frame, toast, hidden) [S28], granted by command. Not registry content. We emit hidden ones for clicks.
3. *RML:* not possible; `party.title` is the nearest. The game's own achievements also keep firing during a map.
4. *General feature:* an `<achievement title= icon= hidden>` record with `grant(player)`, or `done={...}` watched like a quest step's. Per-player by nature, kept by the game, and it gives players a completion page for free.
   Two map rules go with it: silence vanilla's announcements, and maybe hide its tabs.
5. Medium / low.

### 5.3 Companions (below the top ten)

1. *What:* a dog that fights, a horse you whistle for, a guard, an escort quest. Better Pets 69 k, Call Your Horse 201 k, Living NPC 7 k, Dragon Mounts 91 k.
2. *Vanilla:* there is no "walk to" command (rpg-runtime.md §1b). Real following exists only for tame wolves, cats and parrots; setting a wolf's owner is verified [TECH §15.2, with a
   health trap in §15.9]. Anything else is a puppet teleported in small steps. Villagers as escorts are unreliable.
3. *RML:* impossible (no owner, no follow). Mobs can't be told whom to fight either; teams would do it.
4. *General feature:* `tame_to(player)` for the animals that support it, and `side="party|foes"` on entities, compiled to teams, so allies and monsters sort themselves out.
5. Medium / medium. General escorts: high difficulty, poor results.

### 5.4 Smaller gaps

| Wanted | RML today | Feature | Value / difficulty |
|---|---|---|---|
| Time and weather by script (Sky Artifacts 340 k; the Lamplighter's examples already write a `weather=` nobody reads) | `command("weather rain")`; whole world only, both clocks are frozen by the map | `world.weather`, `world.time`, or a map property following state | medium / low |
| Numbers in a raw command | `command` is a constant (SCRIPT.md, "Built-ins") | `{...}` in `command` through a macro, as re-applied values already do | medium / low; the cheapest relief for everything missing above |
| Sitting on benches and chairs (Vanilla Refresh 3.3 M, Sit Anywhere 392 k) | impossible: nothing can be ridden | `player.sit(x)`: the rider mechanism minecarts would share | low-medium / low |
| Lend a kit for a minigame, then give the old inventory back (a FAQ page) | `take` per item type only | `player.stash()` / `unstash()` | low-medium / medium: losing items is unforgivable |
| A riddle answered by typing | `choose` offers fixed answers. Players without operator rights can only send a *number* back (`/trigger`), so a text box can't report text | number input in a dialog (`--choices dialog`) | low / medium |
| Shared money with a balance (Across the Time II's bank, Wallet 8 k) | fine: a `state coins: int`, or items and `<trade>` | none | - |

---

## 6. What RML already does well

Checked against the docs; these are common requests that need nothing new:
- **NPCs who talk, branch and remember** (shared memory), quest logs, rewards for all: the few dialogue packs (NPCs engine) are editors for what `npc: "...";` and `choose` give directly.
- **Villager shops** with custom items as price and goods; the FAQ's shop page offers two hand-made versions [S29].
- **Right-click items** (the FAQ's "detect an item click"), **bound items**, checks for custom items by identity.
- **Boss phases**, a boss bar, party scaling, adds: what Custom Boss Template hard-codes in editable files.
- **Waves**: spawners in reactive `{% if wave == 2 %}`, deaths counted by `on:death`.
- **A world that changes** with the story: no pack surveyed has a general way; the usual one is hand-saved structures.
- **Regions**, keys, locked doors and chests, checkpoints, join events, switches, flooding and draining.
- **Concurrency**: waits, coroutines with `exclusive`/`queued`/`restarting`, `parallel`. Sandstone's `sleep` and Bookshelf's `schedule` are the nearest, and have no policies.
- **State machines** (a Bookshelf module, a Kore helper): an `enum` state and `when ... changes`.
- **Area titles** (RPG Titles 41 k, Vanilla Refresh's subtitles): `on:enter={arrive}` and `party.inside(town).title(...)`, which shows it to everyone there; a title for only the one who entered waits for 2.1.

## 7. Looked at and left out

- **VeinMiner (110 M), tree felling, auto-smelting**: no mining in adventure mode.
- **Terrain, biome and structure packs** (Terralith 25 M, Tectonic 18 M, Towns and Towers 19 M): the biggest category by far, but world generation is registry content and we write our own terrain.
- **Cobblemon, Origins and "RPG Series" add-ons**: need mods; they fill Modrinth's and CurseForge's lists.
- **New enchantments** (VeinMiner Enchantment 19 M, Neo Enchant+ 268 k), **custom damage types, dimensions**: registry content, so the "Experimental Settings" warning, and no Realms.
- **Dynamic lights** (8 M): light blocks following players each tick; costly, cosmetic.
- **OneBlock and skyblock** (10.8 M for one map): survival, though OneBlock is the most downloaded map on CurseForge.
- **Morphs** (212 k), **manhunt, bingo, death swap**: games of their own; per-player state and teleporting would cover most of their needs.
- **Custom blocks, machines, backpacks** (1.3 M): survival storage; vanilla bundles do.
- **Chest menus** (fake inventories as buttons): replaced by dialogs since 1.21.6, and fragile.
- **Custom models, fonts, HUD art**: need a resource pack. The large ones looked at here use one (Across the Time II, Roguecraft; Drehmal's custom music needs one too). Not a language gap; a product decision.
- **Physics, vehicles, billiards**: impressive, high effort, rarely the point of an RPG.
- **Day counters, AFK tags, coordinates, sleep voting, homes, /tpa**: server conveniences.

## 8. If only a few days were spent

1. `keep_inventory` and friends as map rules; `cooldown=` on usable items; `{...}` in `command`.
2. Item stats (3.1).
3. `Player` accepted as a place; `player.teleport_to`, `effect`, `damage`, `heal`; the same on `party`, on groups and on mobs.
4. Then decide per-player state with the user, since std's future `levels`, `waypoints` and `encounter` all rest on it.

## 9. Where this disagrees with our docs

1. **"A stack can't carry its own number ... which the game can't do in place"** (LANGUAGE.md §9). The game can: `/item modify entity @s weapon.mainhand <modifier>` rewrites the item in a slot, and the modifier may be written in the
   command [S30]. Guns with their own ammunition (Guns++) and custom-durability libraries depend on this kind of thing. SCRIPT.md ("Using items") states the real reason correctly: it is per slot, so it was left out. It remains a
   fair design choice; only the reason in LANGUAGE.md is wrong. (Our runtime already replaces the used stack after every use.)
2. **"Setting `Motion` on players does not work because the client moves the player"** (minecraft-tech.md §15.3). True as written, but it doesn't follow that players can't be launched. Player Motion [S31] does it, additively, for one chosen player, and
   lists 26.3 (release 1.4.5, 2026-10-24). Its source on GitHub uses an enchantment with the `apply_impulse` effect, which is registry content and so brings the experimental warning. Its 1.3.0 release notes (for 1.21) describe doing it with the push of an
   end crystal's explosion, which needs none. Whether the explosion way still works in 26.3 is UNVERIFIED. The authors advise single bursts, not continuous pushing.
3. **Where a world's resource pack goes** (minecraft-tech.md §14.5 says the world folder's root, marked as from memory). The wiki now says `<world>/resourcepacks/resources.zip` [S32], and lists the move among 26.1's changes [S33]. Only matters if maps ever ship one.
4. **Does a mannequin swing its arm?** (rpg-runtime.md §1c: UNVERIFIED.) The wiki's 26.1 page says mannequins do, and that some entities don't [S33]. Still worth a look in a client.
5. Not vanilla, but seen on the way: the comment above `native vanilla item` in `src/check/prelude.rml` still describes an item `chance`, removed on 2026-12-01; and the Lamplighter's examples set `weather=`, which nothing implements.

---

## 10. Sources (all read 2026-12-03)

**Refused automated access and left alone:** Planet Minecraft (403), minecraftmaps.com (403), gm4.co (403; its GitHub listing was used instead). Vanilla Tweaks' picker loads its list by script, so a third-party summary was used [S9].
JMC's and Sandstone's documentation pages returned 404; only their READMEs were read. No pack or map was downloaded, and no code was copied; techniques are described from public pages. Pages were read through a summarising tool, so check a source before building on a detail.

**Rankings and counts**
- Modrinth search API, project type "datapack", sorted by downloads, overall and for adventure, magic, equipment, transportation, minigame and library, and for the words named in the text: e.g.
  https://api.modrinth.com/v2/search?facets=[["project_type:datapack"]]&index=downloads&limit=60
- CurseForge [data packs](https://www.curseforge.com/minecraft/search?class=data-packs&sortBy=total+downloads) and [worlds](https://www.curseforge.com/minecraft/search?class=worlds&sortBy=total+downloads) by downloads

**Numbered**
- [S1] Across the Time II, 146 k downloads, 1.21.11, needs its resource pack: https://www.curseforge.com/minecraft/worlds/across-the-time-2-time-for-regrets
- [S2] Drehmal wiki mirror, Story and Features: https://cloudflare-logs.drehmal-wiki.pages.dev/Story_and_Features
- [S3] Better Waypoints (all rights reserved): https://modrinth.com/datapack/better-waypoints
- [S4] Bookshelf library (MPL-2.0, 104 stars, 29 modules): https://github.com/mcbookshelf/bookshelf; docs: [health](https://docs.mcbookshelf.dev/en/latest/modules/health.html), [raycast](https://docs.mcbookshelf.dev/en/latest/modules/raycast.html), [view](https://docs.mcbookshelf.dev/en/latest/modules/view.html), [move](https://docs.mcbookshelf.dev/en/latest/modules/move.html), [animation](https://docs.mcbookshelf.dev/en/latest/modules/animation.html), [fsm](https://docs.mcbookshelf.dev/en/latest/modules/fsm.html), [sidebar](https://docs.mcbookshelf.dev/en/latest/modules/sidebar.html), [interaction](https://docs.mcbookshelf.dev/en/latest/modules/interaction.html)
- [S5] Datapack Utilities (MIT, archived) and its successors: https://github.com/ICY105/Datapack-Utilities
- [S6] Roguecraft (CC-BY-SA-4.0; needs a resource pack): https://modrinth.com/datapack/rogue-craft
- [S7] Super Powers (MIT): https://modrinth.com/datapack/svm-powers
- [S8] FAQ, scoreboard IDs: https://minecraftcommands.github.io/wiki/questions/linkentity; all questions: https://minecraftcommands.github.io/wiki/questions
- [S9] Vanilla Tweaks summary (third party): https://mineguard.pro/en/blog/vanilla-tweaks-datapacks-smp-2026; Graves (AGPL-3.0): https://modrinth.com/datapack/ly-graves
- [S10] FAQ, player deaths: https://minecraftcommands.github.io/wiki/questions/playerdeaths; Event Detection (Unlicense, 1.21.5): https://modrinth.com/datapack/event-detection
- [S11] Player input predicate: https://minecraft.wiki/w/Java_Edition_24w36a
- [S12] Predicate renames in 26.2: https://minecraft.wiki/w/Java_Edition_26.2_Snapshot_3
- [S13] https://minecraft.wiki/w/Data_component_format/attribute_modifiers; all components: https://minecraft.wiki/w/Data_component_format
- [S14] https://minecraft.wiki/w/Recipe_(Java_Edition)
- [S15] FAQ, custom crafting: https://minecraftcommands.github.io/wiki/questions/customcrafting
- [S16] FAQ, raycasts: https://minecraftcommands.github.io/wiki/questions/raycast
- [S17] FAQ, shooting where a player faces: https://minecraftcommands.github.io/wiki/questions/shootfacing
- [S18] FAQ, looking at something: https://minecraftcommands.github.io/wiki/questions/lookat
- [S19] True Ending (custom licence): https://modrinth.com/datapack/true-ending
- [S20] Ultris (custom licence; up to 1.20.1): https://modrinth.com/datapack/ultris
- [S21] https://minecraft.wiki/w/Commands/bossbar
- [S22] https://minecraft.wiki/w/Scoreboard
- [S23] https://minecraft.wiki/w/Waypoint and https://minecraft.wiki/w/Commands/waypoint
- [S24] https://minecraft.wiki/w/Display
- [S25] Animated Java: https://github.com/Animated-Java/animated-java
- [S26] https://minecraft.wiki/w/Commands/playsound
- [S27] https://minecraft.wiki/w/Commands/stopsound
- [S28] https://minecraft.wiki/w/Advancement_definition
- [S29] FAQ, shops: https://minecraftcommands.github.io/wiki/questions/shop
- [S30] https://minecraft.wiki/w/Commands/item
- [S31] Player Motion (MIT): https://modrinth.com/datapack/player_motion, https://github.com/MulverineX/player_motion, [release notes](https://api.modrinth.com/v2/project/player_motion/version)
- [S32] https://minecraft.wiki/w/Resource_pack
- [S33] https://minecraft.wiki/w/Java_Edition_26.1

**Also read**
- Commands and rules: https://minecraft.wiki/w/Commands/damage, https://minecraft.wiki/w/Game_rule, https://minecraft.wiki/w/Commands/ride, https://minecraft.wiki/w/Attribute, https://minecraft.wiki/w/Dialog, https://minecraft.wiki/w/Java_Edition_26.3
- Packs: [Guns++](https://modrinth.com/datapack/guns_plus_plus), [Vanilla Refresh](https://modrinth.com/datapack/vanilla-refresh), [Spellbound Weapons](https://modrinth.com/datapack/spellbound-weapons), [Better Healthbar](https://modrinth.com/datapack/betterhealthbar), [NPCs engine](https://modrinth.com/datapack/npcs-engine), [BlockBuster engine](https://modrinth.com/datapack/blockbuster-engine), [Vanilla NPC](https://modrinth.com/datapack/vanilla-npcs), [Custom Boss Template](https://modrinth.com/datapack/custom-boss-template), [Limitbreak](https://modrinth.com/datapack/limitbreak)
- Toolchains: [Beet](https://github.com/mcbeet/beet) (312 stars), [Sandstone](https://github.com/sandstone-mc/sandstone) (258), [Kore](https://github.com/Ayfri/Kore) (155; [docs](https://kore.ayfri.com/llms-full.txt)), [JMC](https://github.com/WingedSeal/jmc); [Gamemode 4](https://github.com/Gamemode4Dev/GM4_Datapacks) (137; 80 modules, libraries for player death and player motion)
- Maps: [Diversity 3](https://www.curseforge.com/minecraft/worlds/diversity-3) (1.0 M), [Terra Swoop Force](https://www.curseforge.com/minecraft/worlds/terra-swoop-force) (387 k), a [review of Across the Time](https://stickypiston.co/blog/stickypiston-minecraft-map-drops-across-the-time/)
