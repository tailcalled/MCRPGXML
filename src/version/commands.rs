//! The command, text-component and advancement syntax the script compiler emits (26.4).
//!
//! The script compiler (`crate::script`) decides *what* runs; this module spells it. Only
//! syntax that is version-specific or easy to get wrong lives here, each item with its source:
//! [JAR] read from the 26.3 server jar, [SERVER] seen working on the 26.3 server,
//! [WIKI] from the wiki only (see `docs/research/minecraft-tech.md`).
//!
//! - Scoreboard: `scoreboard players set|add|remove|operation|reset`, `execute store`. Score
//!   holders are any string without spaces, of any length; `#` names are hidden from the
//!   sidebar. Objective names have no length limit either [JAR `ScoreHolderArgument.parse`,
//!   `ObjectiveArgument`; minecraft-tech.md §9: `fantasylife.done_woodcutter` works].
//! - `execute if score <h> <obj> matches <range>` fails for an unset score, so
//!   `execute unless score h o = h o` is "h has no value yet" [WIKI; SERVER: state initial
//!   values in the smoke test].
//! - `return <n>`, and `execute if ... run return run function <f>` returning from the caller
//!   once `f` (which ends in an explicit `return`) is done [JAR `ReturnCommand`; SERVER: the
//!   `tests/maps/script_probe.rml` smoke test, an `if`/`else if` chain and loops].
//! - `schedule function <id> <n>t replace` [SERVER: loads, in the inventory poll]; frames
//!   (calls of functions that wait) use markers, `execute summon`, `time query gametime`
//!   [SERVER: the probe's concurrency checks; minecraft-tech.md §17].
//! - `random value <lo>..<hi>` (since 1.20.2) [JAR `RandomCommand`; UNVERIFIED on 26.3 server].
//! - Items: item predicates, `clear <players> <pred> <n>` (0 counts), `execute if items`, item
//!   arguments for `give` [JAR; SERVER: the probe map, minecraft-tech.md §18].
//! - Text components in commands are SNBT; the JSON-compatible subset we write
//!   (`{"text":"..","color":".."}`, `{"score":{"name":..,"objective":..}}`, lists) parses as
//!   SNBT [JAR `SnbtGrammar`; research §7, §9].
//! - Advancement triggers: `minecraft:player_interacted_with_entity` with an `entity`
//!   condition (a single loot condition in 26.3, `type: minecraft:entity_properties`) and the
//!   `minecraft:entity_tags` entity sub-predicate (`all_of`) [JAR `PlayerInteractTrigger`,
//!   `EntitySubPredicates`, `EntityTagPredicate`; vanilla `husbandry/feed_snifflet.json`;
//!   SERVER: loads without warnings. That a client's click fires it is UNVERIFIED].

use super::json_string;
use crate::nbt::snbt_quote;
use crate::world::ItemStack;

/// Every online player.
pub const ALL_PLAYERS: &str = "@a";
/// The command's executor (the player who caused the event, inside a handler).
pub const SELF: &str = "@s";
/// The executor if it is a player (nothing when a function runs as the server).
pub const SELF_PLAYER: &str = "@s[type=minecraft:player]";

/// The `execute` condition "the executor is a player" (`player != none`, `player?.f()`).
pub fn self_is_player() -> String {
    format!("if entity {SELF_PLAYER}")
}
/// One random online player.
pub const RANDOM_PLAYER: &str = "@r";

/// A number as a command argument: `12`, `12.5`, `-3.25`.
pub fn num(v: f64) -> String {
    let s = format!("{v}");
    if s == "-0" { "0".into() } else { s }
}

/// A world position as three command arguments.
pub fn pos(p: [f64; 3]) -> String {
    format!("{} {} {}", num(p[0]), num(p[1]), num(p[2]))
}

/// Players within `radius` blocks of `p` (independent of where the command runs).
pub fn players_near(p: [f64; 3], radius: u32) -> String {
    format!(
        "@a[x={},y={},z={},distance=..{radius}]",
        num(p[0]),
        num(p[1]),
        num(p[2])
    )
}

// --- Scoreboard --------------------------------------------------------------------------------

pub fn objective_add(name: &str) -> String {
    format!("scoreboard objectives add {name} dummy")
}

/// An objective with `criteria` (`dummy`, `trigger`) and a display name (a text component).
/// Adding one that exists fails harmlessly, so it can run on every load.
pub fn objective_add_named(name: &str, criteria: &str, display: &str) -> String {
    format!("scoreboard objectives add {name} {criteria} {display}")
}

/// Lets `targets` run `/trigger <obj>` once more [JAR `TriggerCommand`: an unprimed trigger
/// fails with `commands.trigger.failed.unprimed`; using it disables it again].
pub fn trigger_enable(targets: &str, obj: &str) -> String {
    format!("scoreboard players enable {targets} {obj}")
}

/// Every online player whose `obj` score is in `range`.
pub fn players_with_score(obj: &str, range: &str) -> String {
    format!("@a[scores={{{obj}={range}}}]")
}

pub fn score_set(holder: &str, obj: &str, v: i32) -> String {
    format!("scoreboard players set {holder} {obj} {v}")
}

/// `holder += v` with a literal (`add`/`remove` take non-negative amounts).
pub fn score_add(holder: &str, obj: &str, v: i32) -> String {
    if v >= 0 {
        format!("scoreboard players add {holder} {obj} {v}")
    } else {
        format!(
            "scoreboard players remove {holder} {obj} {}",
            i64::from(v).unsigned_abs()
        )
    }
}

/// `a <op> b` between two scores: `op` is one of `= += -= *= /= %= < > ><`.
pub fn score_op(a: &str, a_obj: &str, op: &str, b: &str, b_obj: &str) -> String {
    format!("scoreboard players operation {a} {a_obj} {op} {b} {b_obj}")
}

/// Sets `holder` to `v` only if it has no value yet (state initial values survive `/reload`).
pub fn score_init(holder: &str, obj: &str, v: i32) -> String {
    format!(
        "execute unless score {holder} {obj} = {holder} {obj} run {}",
        score_set(holder, obj, v)
    )
}

/// The condition "`holder` has no value yet", for `execute`.
pub fn unset(holder: &str, obj: &str) -> String {
    format!("unless score {holder} {obj} = {holder} {obj}")
}

/// An `execute` condition `if score holder obj matches <range>` (`range`: `1`, `..-1`, `5..`).
pub fn matches(holder: &str, obj: &str, range: &str) -> String {
    format!("if score {holder} {obj} matches {range}")
}

/// `unless score holder obj matches <range>`.
pub fn not_matches(holder: &str, obj: &str, range: &str) -> String {
    format!("unless score {holder} {obj} matches {range}")
}

/// `if score a obj <cmp> b obj` (`cmp`: `< <= = > >=`).
pub fn compare(a: &str, a_obj: &str, cmp: &str, b: &str, b_obj: &str) -> String {
    format!("if score {a} {a_obj} {cmp} {b} {b_obj}")
}

/// `unless score a obj <cmp> b obj`.
pub fn not_compare(a: &str, a_obj: &str, cmp: &str, b: &str, b_obj: &str) -> String {
    format!("unless score {a} {a_obj} {cmp} {b} {b_obj}")
}

/// `execute store success score holder obj <conditions>`: 1 if every condition holds, else 0.
pub fn store_success(holder: &str, obj: &str, conditions: &str) -> String {
    format!("execute store success score {holder} {obj} {conditions}")
}

/// `execute store result score holder obj run <command>`.
pub fn store_result(holder: &str, obj: &str, command: &str) -> String {
    format!("execute store result score {holder} {obj} run {command}")
}

/// `execute <conditions> run <command>`.
pub fn when(conditions: &str, command: &str) -> String {
    format!("execute {conditions} run {command}")
}

/// A uniform random int in `lo..=hi`, as a command whose result can be stored.
pub fn random_value(lo: i32, hi: i32) -> String {
    format!("random value {lo}..{hi}")
}

// --- Control flow ------------------------------------------------------------------------------

pub fn call(function: &str) -> String {
    format!("function {function}")
}

/// Ends the current function with a value.
pub fn return_value(v: i32) -> String {
    format!("return {v}")
}

/// Runs `command` and ends the current function with its result.
pub fn return_run(command: &str) -> String {
    format!("return run {command}")
}

/// The `execute` subcommand running the rest as each entity `selector` matches.
pub fn as_each(selector: &str) -> String {
    format!("as {selector}")
}

// --- Frames (calls of functions that wait; docs/SCRIPT.md "Frames") ---------------------------

/// The `execute` subcommand putting the rest in the overworld (where frames live), so a
/// selector with a position finds them wherever the command started.
pub const IN_OVERWORLD: &str = "in minecraft:overworld";

/// Marker entities at `at` (within half a block) carrying every tag in `tags`. With a
/// position the game only looks at the entity sections around it [JAR: `EntitySelector`
/// with a position calls `ServerLevel.getEntities(type, aabb, ...)`; without one it walks
/// every entity of every level].
pub fn markers_at(at: [f64; 3], tags: &[&str]) -> String {
    let mut s = String::from("@e[type=minecraft:marker");
    for t in tags {
        s.push_str(",tag=");
        s.push_str(t);
    }
    s.push_str(&format!(
        ",x={},y={},z={},distance=..0.5]",
        num(at[0]),
        num(at[1]),
        num(at[2])
    ));
    s
}

/// Summons a marker at `at` in the overworld and runs `function` as it [WIKI `execute
/// summon`, since 1.19.4; SERVER: the probe's frames].
pub fn summon_marker_run(at: [f64; 3], function: &str) -> String {
    format!(
        "execute {IN_OVERWORLD} positioned {} summon minecraft:marker run function {function}",
        pos(at)
    )
}

// --- Reactive entities (docs/SCRIPT.md "Reactive entities") ------------------------------------

/// Summons `e` where it stands, with its data (name, tags, equipment, offers...), in the
/// overworld. No UUID: the game gives the new entity a fresh one [JAR `SummonCommand`: the
/// tag is loaded, then `snapTo` the command's position; no "position loaded" check, only
/// `Level.isInSpawnableBounds`].
pub fn summon(e: &crate::world::Entity) -> String {
    format!(
        "execute {IN_OVERWORLD} run summon {} {} {}",
        e.id,
        pos(e.pos),
        crate::nbt::Tag::Compound(super::chunk::entity_data(e)).to_snbt()
    )
}

/// Removes every entity (of any type, anywhere) carrying `tag`, out of sight: `kill` is a
/// death (death puff, loot such as a cat's string) [SERVER: the reactive probe's log shows
/// "Probe Wolf was killed"], so they are first moved 1000 blocks down, below the world, where
/// the puff can't be seen and the drops fall out of the world (UNVERIFIED in a client). What
/// rides them as written (`rider`, the tag of riders: a name over a mob) goes with them: `kill`
/// of a vehicle leaves its riders standing. The `tp` takes them along [JAR
/// `Entity.teleportPassengers`] and they are removed down there; a player riding one is not.
pub fn remove_tagged(tag: &str, rider: &str) -> [String; 3] {
    [
        format!("execute as @e[tag={tag}] at @s run tp @s ~ ~-1000 ~"),
        format!("execute as @e[tag={tag}] on passengers if entity @s[tag={rider}] run kill @s"),
        format!("kill @e[tag={tag}]"),
    ]
}

/// The `execute` condition "the block at `at` is in a loaded chunk", in the overworld
/// (`execute if loaded`, since 1.19.4) [WIKI; SERVER: the smoke test's `ground_loaded`].
pub fn if_loaded(at: crate::world::BlockPos) -> String {
    format!("{IN_OVERWORLD} if loaded {} {} {}", at.x, at.y, at.z)
}

/// The `execute` condition "the block at `at` is not in a loaded chunk", in the overworld
/// (on a world's first load, at first: minecraft-tech.md, "A world's very first load").
pub fn unless_loaded(at: crate::world::BlockPos) -> String {
    format!("{IN_OVERWORLD} unless loaded {} {} {}", at.x, at.y, at.z)
}

/// The `execute` condition "the block at `x y z` is in a loaded chunk", in the overworld,
/// the coordinates as written (numbers, or macro arguments `$(x)`): [`if_loaded`] for
/// coordinates known only at runtime.
pub fn if_loaded_at(x: &str, y: &str, z: &str) -> String {
    format!("{IN_OVERWORLD} if loaded {x} {y} {z}")
}

/// The `execute` condition "the block at `at` is `state`" (a partial match: only the properties
/// given count), in the overworld.
pub fn if_block(at: crate::world::BlockPos, state: &crate::world::BlockState) -> String {
    format!("{IN_OVERWORLD} if block {} {} {} {state}", at.x, at.y, at.z)
}

/// Sets one block, with block updates (neighbours react as to a player's change), the
/// coordinates as written [WIKI `setblock <pos> <block> [replace]`; SERVER: the reactive
/// probe's gate, docs/SCRIPT.md "Testing"].
pub fn setblock_at(x: &str, y: &str, z: &str, block: &str) -> String {
    format!("setblock {x} {y} {z} {block}")
}

/// Fills a box (corners inclusive, in any order) with one block, with block updates
/// [WIKI `fill <from> <to> <block>`]. The game refuses more than [`FILL_LIMIT`] blocks.
pub fn fill_at(from: [&str; 3], to: [&str; 3], block: &str) -> String {
    format!(
        "fill {} {} {} {} {} {} {block}",
        from[0], from[1], from[2], to[0], to[1], to[2]
    )
}

/// The most blocks one `fill` changes: the game rule `max_block_modifications`, default 32768
/// [WIKI Game_rule; docs/research/rpg-runtime.md].
pub const FILL_LIMIT: i64 = 32768;

/// Sets the biome of every block in a box (corners inclusive) that is now a biome of the tag
/// `filter` (`#ns:path`) to `biome` [JAR 26.4 `FillBiomeCommand`: `fillbiome <from> <to> <biome>
/// replace <filter>`; SERVER: experiments/fog, G.5]. Every chunk of the box must be loaded; the
/// box's volume counts against `max_block_modifications` ([`FILLBIOME_LIMIT`]), whatever it
/// replaces. Clients get the changed chunks' biomes at once.
pub fn fillbiome(
    lo: crate::world::BlockPos,
    hi: crate::world::BlockPos,
    biome: &str,
    filter: &str,
) -> String {
    format!(
        "fillbiome {} {} {} {} {} {} {biome} replace {filter}",
        lo.x, lo.y, lo.z, hi.x, hi.y, hi.z
    )
}

/// The most blocks one `fillbiome` covers: the same game rule as `fill`
/// (`max_block_modifications`) [JAR 26.4 `FillBiomeCommand`; experiments/fog raised it for a
/// whole zone at once].
pub const FILLBIOME_LIMIT: i64 = FILL_LIMIT;

/// The `execute` condition "the biome at `at` is `biome`" (an id or a `#tag`), in the overworld
/// [WIKI `execute if biome`; SERVER: experiments/fog, G.5].
pub fn if_biome(at: crate::world::BlockPos, biome: &str) -> String {
    format!("{IN_OVERWORLD} if biome {} {} {} {biome}", at.x, at.y, at.z)
}

/// `data modify storage <s> <path> set value <snbt>`.
pub fn storage_set(storage: &str, path: &str, snbt: &str) -> String {
    format!("data modify storage {storage} {path} set value {snbt}")
}

/// `data modify storage <s> <path> append value <snbt>` (onto a list).
pub fn storage_append(storage: &str, path: &str, snbt: &str) -> String {
    format!("data modify storage {storage} {path} append value {snbt}")
}

/// `data modify storage <s> <path> set from storage <s> <from>`.
pub fn storage_copy(storage: &str, path: &str, from: &str) -> String {
    format!("data modify storage {storage} {path} set from storage {storage} {from}")
}

/// `data modify storage <s> <path> append from storage <s> <from>` (onto a list).
pub fn storage_append_from(storage: &str, path: &str, from: &str) -> String {
    format!("data modify storage {storage} {path} append from storage {storage} {from}")
}

/// `data remove storage <s> <path>`.
pub fn storage_remove(storage: &str, path: &str) -> String {
    format!("data remove storage {storage} {path}")
}

/// The `execute` condition "storage `<s>` has something at `path`" (`q[0]`: a list isn't
/// empty).
pub fn if_storage(storage: &str, path: &str) -> String {
    format!("if data storage {storage} {path}")
}

/// [`if_storage`] negated.
pub fn unless_storage(storage: &str, path: &str) -> String {
    format!("unless data storage {storage} {path}")
}

/// Removes the executing entity.
pub fn kill_self() -> String {
    "kill @s".into()
}

/// Clears every score of `holder` (all objectives).
pub fn reset_all(holder: &str) -> String {
    format!("scoreboard players reset {holder}")
}

/// Clears one score.
pub fn score_reset(holder: &str, obj: &str) -> String {
    format!("scoreboard players reset {holder} {obj}")
}

/// The game time in ticks, as a command whose result can be stored [minecraft-tech.md §9:
/// `time query gametime` still exists in 26.3].
pub fn gametime() -> String {
    "time query gametime".into()
}

/// Keeps the chunk holding block `(x, z)` of the overworld loaded with no player near
/// [minecraft-tech.md §8: the dedicated server loads no spawn chunks by itself].
pub fn forceload(x: i32, z: i32) -> String {
    format!("execute {IN_OVERWORLD} run forceload add {x} {z}")
}

pub fn tag_add(selector: &str, tag: &str) -> String {
    format!("tag {selector} add {tag}")
}

pub fn tag_remove(selector: &str, tag: &str) -> String {
    format!("tag {selector} remove {tag}")
}

// --- Effects -----------------------------------------------------------------------------------

/// A chat message to `targets`.
pub fn tellraw(targets: &str, component: &str) -> String {
    format!("tellraw {targets} {component}")
}

/// What `/title` shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleKind {
    Title,
    Subtitle,
    Actionbar,
}

pub fn title(targets: &str, kind: TitleKind, component: &str) -> String {
    let k = match kind {
        TitleKind::Title => "title",
        TitleKind::Subtitle => "subtitle",
        TitleKind::Actionbar => "actionbar",
    };
    format!("title {targets} {k} {component}")
}

/// A sound at a position, heard by every player in range (`master` volume slider).
pub fn playsound(sound: &str, targets: &str, at: [f64; 3], volume: f64, pitch: f64) -> String {
    format!(
        "playsound {sound} master {targets} {} {} {}",
        pos(at),
        num(volume),
        num(pitch)
    )
}

/// `count` particles around `at`, spread by `delta` on each axis.
pub fn particle(id: &str, at: [f64; 3], delta: f64, speed: f64, count: i32) -> String {
    let d = num(delta);
    format!(
        "particle {id} {} {d} {d} {d} {} {count}",
        pos(at),
        num(speed)
    )
}

/// `count` particles at `at` (three command coordinates, absolute or `~`), spread by `delta`
/// per axis.
pub fn particle_at(id: &str, at: &str, delta: [f64; 3], speed: f64, count: i32) -> String {
    format!(
        "particle {id} {at} {} {} {} {} {count}",
        num(delta[0]),
        num(delta[1]),
        num(delta[2]),
        num(speed)
    )
}

/// Particles that need options after their id (`dust{color:...}`, `block{block_state:...}`):
/// `particle <id>` alone fails for them. From memory of the wiki's particle list, UNVERIFIED on 26.3;
/// erring on the side of listing too many (those are a warning, never a broken command).
pub fn particle_needs_options(id: &str) -> bool {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    matches!(
        id,
        "block"
            | "block_marker"
            | "block_crumble"
            | "dust"
            | "dust_color_transition"
            | "dust_pillar"
            | "entity_effect"
            | "falling_dust"
            | "item"
            | "sculk_charge"
            | "shriek"
            | "trail"
            | "vibration"
            | "tinted_leaves"
            | "dragon_breath"
            | "flash"
            | "instant_effect"
            | "effect"
    )
}

/// A personal spawn point: used exactly, also for respawns (verified with the spawn fix).
pub fn spawnpoint(targets: &str, at: [i32; 3]) -> String {
    format!("spawnpoint {targets} {} {} {}", at[0], at[1], at[2])
}

/// Teleports to the middle of block `at`, facing `yaw`.
pub fn teleport(targets: &str, at: [i32; 3], yaw: f32) -> String {
    format!("tp {targets} {}.5 {} {}.5 {yaw} 0", at[0], at[1], at[2])
}

// --- Entities (docs/SCRIPT.md "Entities") -----------------------------------------------------
//
// [JAR] read-only `javap` of the 26.3 server classes; [SERVER] the entity probe's smoke test
// (`tests/maps/entity_probe.rml`). The NBT keys are `LivingEntity`/`Mob` save keys (`Health`,
// `NoAI`, `Invulnerable`, `CustomName`, `CustomNameVisible`).

/// Players within `radius` blocks of where the command runs (after `at <entity>`).
pub fn players_within(radius: u32) -> String {
    format!("@a[distance=..{radius}]")
}

/// Players whose box meets the block box from `min` of `size` blocks: the selector's box spans
/// `[x, x + dx + 1)` on each axis [JAR `EntitySelectorParser.createAabb`].
pub fn players_in_box(min: [i32; 3], size: [i32; 3], more: &str) -> String {
    format!(
        "@a[x={},y={},z={},dx={},dy={},dz={}{more}]",
        min[0],
        min[1],
        min[2],
        (size[0] - 1).max(0),
        (size[1] - 1).max(0),
        (size[2] - 1).max(0)
    )
}

/// The executor's health in hundredths, as a command whose result can be stored (`Health` is
/// a float; `data get` with a scale floors) [JAR `LivingEntity` save key `Health`].
pub fn health_hundredths() -> String {
    "data get entity @s Health 100".into()
}

/// The executor's health, rounded down.
pub fn health() -> String {
    "data get entity @s Health".into()
}

/// Wakes the executor (a dormant mob): AI on unless `no_ai`, hurtable unless `invulnerable`
/// (what the element is written with).
pub fn wake_self(no_ai: bool, invulnerable: bool) -> String {
    format!(
        "data merge entity @s {{NoAI:{}b,Invulnerable:{}b}}",
        u8::from(no_ai),
        u8::from(invulnerable)
    )
}

// --- Re-applied values (docs/SCRIPT.md, "Re-applied values at runtime") ----------------------

/// `data merge entity @s <data>`: the executor's data keys set to these values (a mob is
/// reloaded from its data [JAR `LivingEntity.readAdditionalSaveData`]).
pub fn merge_self(data: crate::nbt::Compound) -> String {
    format!(
        "data merge entity @s {}",
        crate::nbt::Tag::Compound(data).to_snbt()
    )
}

/// Removes the executor's name.
pub fn remove_name_self() -> String {
    "data remove entity @s CustomName".into()
}

/// The `item replace` slot argument of an equipment slot as entity NBT names it (`mainhand`
/// is `weapon.mainhand`, `head` is `armor.head`) [JAR `SlotRanges`].
pub fn equipment_slot(slot: &str) -> String {
    match slot {
        "mainhand" | "offhand" => format!("weapon.{slot}"),
        s => format!("armor.{s}"),
    }
}

/// Puts `item` (nothing: air) in the executor's equipment `slot` [JAR `ItemCommands`:
/// `item replace entity <targets> <slot> with <item> [<count>]`].
pub fn replace_equipment_self(slot: &str, item: Option<&ItemStack>) -> String {
    replace_equipment_self_count(slot, item, &item.map_or(1, |i| i.count).to_string())
}

/// [`replace_equipment_self`] with the count written as given (a macro argument, `$(c0)`).
pub fn replace_equipment_self_count(slot: &str, item: Option<&ItemStack>, count: &str) -> String {
    match item {
        Some(i) => format!(
            "item replace entity @s {} with {} {count}",
            equipment_slot(slot),
            item_argument(i),
        ),
        None => format!(
            "item replace entity @s {} with minecraft:air",
            equipment_slot(slot)
        ),
    }
}

/// Locks the container at `at`: no item opens it (the predicate of
/// [`super::chunk::container_lock`], in the form §15.6 tried) [SERVER §15.6: `data modify
/// block <pos> lock set value {...}` works on an existing chest].
pub fn lock_block(at: crate::world::BlockPos) -> String {
    format!(
        "data modify block {} {} {} lock set value {{predicates:{{\"minecraft:custom_data\":{{{}:1b}}}}}}",
        at.x,
        at.y,
        at.z,
        super::chunk::NO_KEY
    )
}

/// Unlocks the container at `at`: its data without `lock` (a block entity read without one has
/// none) [SERVER: the smoke test's `--expect`s on the lamplighter's chest].
pub fn unlock_block(at: crate::world::BlockPos) -> String {
    format!("data remove block {} {} {} lock", at.x, at.y, at.z)
}

/// Sets the contents of the container at `at` to `items` (slots 0, 1, ...), dropping what was
/// in it [JAR `DataCommands`: `data modify block <pos> Items set value <list>`; the block
/// entity is reloaded from its data].
pub fn set_container(at: crate::world::BlockPos, items: &[ItemStack]) -> String {
    format!(
        "data modify block {} {} {} Items set value {}",
        at.x,
        at.y,
        at.z,
        super::chunk::container_items(items).to_snbt()
    )
}

/// The `Items` path of a container's stacks of one source element (docs/SCRIPT.md,
/// "Containers"): `Items[{components:{"minecraft:custom_data":{rml:{src:"..."}}}}]` (a list
/// filter matching every such stack) [JAR `NbtPathArgument`].
pub fn source_items(src: &str) -> String {
    let filter = crate::nbt::Compound::new().with(
        "components",
        crate::nbt::Compound::new().with("minecraft:custom_data", super::chunk::source_data(src)),
    );
    format!("Items[{}]", crate::nbt::Tag::Compound(filter).to_snbt())
}

fn block_pos(at: crate::world::BlockPos) -> String {
    format!("{} {} {}", at.x, at.y, at.z)
}

/// Removes every stack of source element `src` from the container at `at` (what a player
/// took is gone already; nothing else is touched).
pub fn remove_source_items(at: crate::world::BlockPos, src: &str) -> String {
    format!("data remove block {} {}", block_pos(at), source_items(src))
}

/// Puts the loot table `table`'s items into the container at `at`, filling the first free
/// slots (and partial stacks of the same item); what doesn't fit is not inserted [JAR
/// `LootCommand`: `loot insert <pos> loot <table>`].
pub fn loot_insert(at: crate::world::BlockPos, table: &str) -> String {
    format!("loot insert {} loot {table}", block_pos(at))
}

/// Sets the components of the stacks of source element `src` in the container at `at` to
/// those of `item` (its other stacks, and their slots, stay).
pub fn set_source_components(at: crate::world::BlockPos, src: &str, item: &ItemStack) -> String {
    format!(
        "data modify block {} {}.components set value {}",
        block_pos(at),
        source_items(src),
        crate::nbt::Tag::Compound(super::chunk::item_components(item)).to_snbt()
    )
}

/// Sets the count of the stacks of source element `src` in the container at `at`.
pub fn set_source_count(at: crate::world::BlockPos, src: &str, count: u8) -> String {
    format!(
        "data modify block {} {}.count set value {count}",
        block_pos(at),
        source_items(src)
    )
}

/// The `execute store` target "the count of the stacks of source element `src` in the
/// container at `at`".
pub fn store_source_count(at: crate::world::BlockPos, src: &str) -> String {
    format!(
        "store result block {} {}.count int 1",
        block_pos(at),
        source_items(src)
    )
}

/// What a runtime count is kept within: at least one, at most a usual full stack, as the
/// compiler keeps a written one (`crate::items::MAX_STACK`; the game takes 1..99 [JAR
/// `ItemStack` codec]).
pub const STACK_COUNT_RANGE: (i32, i32) = (1, 64);

/// Writes `lines` on both sides of the sign at `at` [JAR `SignBlockEntity` save keys
/// `front_text`, `back_text`].
pub fn set_sign(at: crate::world::BlockPos, lines: &[Vec<crate::syntax::rich::Rich>]) -> String {
    format!(
        "data merge block {} {} {} {}",
        at.x,
        at.y,
        at.z,
        crate::nbt::Tag::Compound(super::chunk::sign_sides(lines)).to_snbt()
    )
}

/// Gives the executor a name shown above it.
pub fn show_name_self(name: &[crate::syntax::rich::Rich]) -> String {
    format!(
        "data merge entity @s {{CustomName:{},CustomNameVisible:1b}}",
        super::chunk::rich_text(name).to_snbt()
    )
}

/// `effect give`: `ticks` rounded up to whole seconds (`None`: `infinite`), `amplifier` 0 is
/// level I, `hide` hides the particles [JAR `EffectCommands`: `give <targets> <effect>
/// [<seconds>|infinite] [<amplifier>] [<hideParticles>]`].
pub fn effect_give(
    targets: &str,
    id: &str,
    ticks: Option<i64>,
    amplifier: i32,
    hide: bool,
) -> String {
    let time = match ticks {
        None => "infinite".to_string(),
        Some(t) => ((t.max(1) + 19) / 20).to_string(),
    };
    format!(
        "effect give {targets} {id} {time} {} {hide}",
        amplifier.clamp(0, 255)
    )
}

/// Teleports `targets` to `at`, keeping their facing.
pub fn tp(targets: &str, at: [f64; 3]) -> String {
    format!("tp {targets} {}", pos(at))
}

/// The blocks lower than a full block an entity is lifted onto, as block predicates, with how
/// high it stands on them (as [`super::block_states::stand_height`]: beds 9/16, bottom slabs
/// 1/2, wool carpets 1/16) [JAR: block tags `minecraft:beds`, `minecraft:slabs`,
/// `minecraft:wool_carpets`; SERVER: the entity probe lifts Keeper onto a slab].
pub const STAND_ON: [(&str, f64); 3] = [
    ("#minecraft:beds", 9.0 / 16.0),
    ("#minecraft:slabs[type=bottom]", 0.5),
    ("#minecraft:wool_carpets", 1.0 / 16.0),
];

/// As the executor, where it stands: up onto a low block in its own cell, or down onto one
/// under an empty cell, as realize places entities. Heights count from the bottom of the block
/// its feet are in (`align y`), so running it again changes nothing. The lines of a function
/// (it returns 1 if it moved the executor).
pub fn stand_lines() -> Vec<String> {
    let mut out = Vec::new();
    for (pred, h) in STAND_ON {
        out.push(format!(
            "execute align y if block ~ ~ ~ {pred} run return run tp @s ~ ~{} ~",
            num(h)
        ));
    }
    out.push("execute align y unless block ~ ~ ~ minecraft:air run return 0".into());
    for (pred, h) in STAND_ON {
        out.push(format!(
            "execute align y if block ~ ~-1 ~ {pred} run return run tp @s ~ ~{} ~",
            num(h - 1.0)
        ));
    }
    out.push("return 0".into());
    out
}

/// Turns the executor (where it stands) to face `at`.
pub fn face(at: [f64; 3]) -> String {
    format!("tp @s ~ ~ ~ facing {}", pos(at))
}

/// Turns the executor, where it stands, to face the middle of a body standing where the command
/// runs (which may be elsewhere: `execute as <other> at @s as <executor> run ...`).
pub const FACE_HERE: &str = "rotate @s facing ~ ~1 ~";

/// Summons `e` where the command runs (`~ ~ ~`), with its data and no UUID (see [`summon`]).
pub fn summon_here(e: &crate::world::Entity) -> String {
    format!(
        "summon {} ~ ~ ~ {}",
        e.id,
        crate::nbt::Tag::Compound(super::chunk::entity_data(e)).to_snbt()
    )
}

/// An item entity with `item` where the command runs, tagged `tag`, that can be picked up
/// after half a second [JAR `ItemEntity` save keys `Item`, `PickupDelay`].
pub fn summon_item_here(item: &ItemStack, tag: &str) -> String {
    let data = crate::nbt::Compound::new()
        .with("Item", super::chunk::item_nbt(item))
        .with("PickupDelay", crate::nbt::Tag::Short(10))
        .with("Tags", crate::nbt::Tag::strings(&[tag.to_string()]));
    format!(
        "summon minecraft:item ~ ~0.5 ~ {}",
        crate::nbt::Tag::Compound(data).to_snbt()
    )
}

/// Only the executor (a player) may pick up the item entities `items`: their `Owner` is the
/// player's UUID [JAR `ItemEntity` save key `Owner`; UNVERIFIED in a client].
pub fn item_owner_self(items: &str) -> String {
    format!("data modify entity {items} Owner set from entity @s UUID")
}

/// Particles at the executor's position, `dy` above its feet.
pub fn particle_here(id: &str, dy: f64, delta: f64, speed: f64, count: i32) -> String {
    let d = num(delta);
    format!(
        "particle {id} ~ ~{} ~ {d} {d} {d} {} {count}",
        num(dy),
        num(speed)
    )
}

/// A sound at the executor's position.
pub fn playsound_here(sound: &str, targets: &str, volume: f64, pitch: f64) -> String {
    format!(
        "playsound {sound} master {targets} ~ ~ ~ {} {}",
        num(volume),
        num(pitch)
    )
}

// --- Entity settings re-applied (docs/SCRIPT.md, "Entity settings") --------------------------

/// The attributes an entity element's settings set [JAR `Attributes`].
pub const MAX_HEALTH: &str = "minecraft:max_health";
pub const SCALE: &str = "minecraft:scale";
pub const KNOCKBACK_RESISTANCE: &str = "minecraft:knockback_resistance";
pub const MOVEMENT_SPEED: &str = "minecraft:movement_speed";

/// Sets the base of the executor's attribute `attr` (its modifiers stay) [JAR
/// `AttributeCommand`: `attribute <target> <attribute> base set <value>`].
pub fn attribute_base_set_self(attr: &str, value: f64) -> String {
    format!("attribute @s {attr} base set {}", num(value))
}

/// Puts the base of the executor's attribute `attr` back to its type's default [JAR
/// `AttributeCommand`: `base reset`].
pub fn attribute_base_reset_self(attr: &str) -> String {
    format!("attribute @s {attr} base reset")
}

/// Sets the executor's health (a mob; the game keeps it within its maximum).
pub fn set_health_self(health: f32) -> String {
    format!(
        "data merge entity @s {}",
        crate::nbt::Tag::Compound(crate::nbt::Compound::new().with("Health", health)).to_snbt()
    )
}

/// Removes the speed modifier `id` from the executor (fails harmlessly if it has none).
pub fn speed_remove_self(id: &str) -> String {
    format!("attribute @s {MOVEMENT_SPEED} modifier remove {id}")
}

/// Takes effect `id` off the executor (only that one).
pub fn effect_clear_self(id: &str) -> String {
    effect_clear("@s", id)
}

/// Takes effect `id` off `targets` (only that one) [JAR `EffectCommands`: `clear [<targets>]
/// [<effect>]`].
pub fn effect_clear(targets: &str, id: &str) -> String {
    format!("effect clear {targets} {id}")
}

/// Changes the executor's speed by a factor given in hundredths (100: unchanged): an
/// attribute modifier `id` multiplying its base speed [JAR `AttributeCommand`: `attribute
/// <target> <attribute> modifier add <id> <value> add_multiplied_base`].
pub fn speed_self(id: &str, factor_hundredths: i32) -> String {
    format!(
        "attribute @s minecraft:movement_speed modifier add {id} {} add_multiplied_base",
        num(f64::from(factor_hundredths - 100) / 100.0)
    )
}

/// The colours a boss bar can have [JAR `BossBarCommands`, `BossEvent.BossBarColor`].
pub const BOSSBAR_COLOURS: [&str; 7] =
    ["pink", "blue", "red", "green", "yellow", "purple", "white"];

/// Creates boss bar `id` showing `name` (a text component); fails (harmlessly) if it exists.
pub fn bossbar_add(id: &str, name: &str) -> String {
    format!("bossbar add {id} {name}")
}

/// `bossbar set <id> <field> <value>` (`color`, `max`, `visible`, `players`...).
pub fn bossbar_set(id: &str, field: &str, value: &str) -> String {
    format!("bossbar set {id} {field} {value}")
}

/// Shows a boss bar to nobody (until its `players` are set again): `players` without targets.
pub fn bossbar_hide(id: &str) -> String {
    format!("bossbar set {id} players")
}

/// The `execute store` target "the executor's `max_health` attribute base" (a mob: `/data`
/// can't change a player). The game loads `attributes` before `Health` [JAR
/// `LivingEntity.readAdditionalSaveData`], so set this first.
pub fn store_max_health_self() -> &'static str {
    "store result entity @s attributes[{id:\"minecraft:max_health\"}].base double 1"
}

/// The `execute store` target "the executor's health" (a mob), clamped by the game to its
/// maximum.
pub fn store_health_self() -> &'static str {
    "store result entity @s Health float 1"
}

/// Changes the executor's maximum health with `set` (`attribute @s minecraft:max_health base
/// set|reset ...`) and keeps the share of health it had (4 of 8 becomes 8 of 16), in the
/// objective `obj` with the scratch holders `t` (health before, maximum before, maximum after,
/// health after). Health in hundredths, maxima (with modifiers: `attribute ... get`) in
/// tenths, so the product stays within 32 bits (102400 * 10240). A living mob keeps at least a
/// hundredth; a dying one (no health) isn't written. `bossbar`: its boss bar's maximum follows
/// (hundredths, as the health poll sets its value).
pub fn max_health_keeping_share(
    set: &str,
    obj: &str,
    t: [&str; 4],
    bossbar: Option<&str>,
) -> Vec<String> {
    let [hp, old, new, left] = t;
    let mut out = vec![
        format!("execute store result score {hp} {obj} run data get entity @s Health 100"),
        format!("execute store result score {old} {obj} run attribute @s {MAX_HEALTH} get 10"),
        set.to_string(),
        format!("execute store result score {new} {obj} run attribute @s {MAX_HEALTH} get 10"),
        score_op(left, obj, "=", hp, obj),
        score_op(left, obj, "*=", new, obj),
        score_op(left, obj, "/=", old, obj),
        when(
            &format!("{} {}", matches(hp, obj, "1.."), matches(left, obj, "..0")),
            &score_set(left, obj, 1),
        ),
        format!(
            "execute {} store result entity @s Health float 0.01 run scoreboard players get {left} {obj}",
            matches(hp, obj, "1..")
        ),
    ];
    if let Some(id) = bossbar {
        out.push(format!(
            "execute {} run attribute @s {MAX_HEALTH} get 100",
            store_bossbar(id, "max")
        ));
    }
    out
}

/// The range of the `max_health` attribute [JAR `Attributes.MAX_HEALTH`: 1..1024].
pub const MAX_HEALTH_RANGE: (i32, i32) = (1, 1024);

/// How many entities a selector finds, as a command's result (`execute store ... run` it).
pub fn count_entities(selector: &str) -> String {
    format!("execute if entity {selector}")
}

/// The `execute store` target "boss bar `id`'s value" (or `max`).
pub fn store_bossbar(id: &str, field: &str) -> String {
    format!("store result bossbar {id} {field}")
}

// --- Text components ---------------------------------------------------------------------------

/// One piece of a chat line.
#[derive(Clone, PartialEq, Debug)]
pub enum TextPart {
    /// Plain text, optionally coloured (a named colour: `gold`, `green`, `gray`...).
    Text { text: String, color: Option<String> },
    /// The current value of a score.
    Score { holder: String, objective: String },
    /// A part with text markup's style (LANGUAGE.md §3, "Text markup"): bold, a hover text, a
    /// click action...
    Styled(Box<TextPart>, crate::syntax::rich::Style),
    /// A part with a hover text that shows runtime values (scores...): `hover_event`'s
    /// `show_text` holds a whole text component, which the game resolves with the line
    /// [JAR `ComponentUtils.resolveStyle`: a `HoverEvent$ShowText`'s value is resolved like
    /// the rest].
    Hovered(Box<TextPart>, Vec<TextPart>),
}

impl TextPart {
    pub fn plain(t: &str) -> TextPart {
        TextPart::Text {
            text: t.to_string(),
            color: None,
        }
    }

    pub fn colored(t: &str, color: &str) -> TextPart {
        TextPart::Text {
            text: t.to_string(),
            color: Some(color.to_string()),
        }
    }
}

/// A clickable chat line that runs `command` as the player who clicks it, as if they typed it
/// (`click_event: {action: "run_command", command}`) [JAR `Style$Serializer`,
/// `ClickEvent$RunCommand`]. A command a player may run without being an operator
/// (`/trigger`) runs without a confirmation screen (research rpg-runtime.md §2; UNVERIFIED in
/// a client).
pub fn link_component(text: &str, color: &str, command: &str) -> String {
    use super::text_style as ts;
    let run = crate::syntax::rich::Click::Run(command.into());
    let (action, key, command) = ts::click(&run);
    format!(
        "{{\"text\":{},\"{}\":{},\"{}\":{{\"{}\":\"{action}\",\"{key}\":{}}}}}",
        snbt_quote(text),
        ts::COLOR,
        snbt_quote(color),
        ts::CLICK_EVENT,
        ts::ACTION,
        snbt_quote(command)
    )
}

/// [`link_component`] for a styled label: `  [label]` in `color`, the label's own styles on
/// top, the whole line clickable.
pub fn rich_link_component(
    label: &[crate::syntax::rich::Rich],
    color: &str,
    command: &str,
) -> String {
    use crate::syntax::rich::{Click, Rich, Style};
    let mut inner = vec![Rich::Text("  [".into())];
    inner.extend(label.iter().cloned());
    inner.push(Rich::Text("]".into()));
    let style = Style {
        color: crate::syntax::rich::COLORS
            .iter()
            .copied()
            .find(|c| *c == color),
        click: Some(Click::Run(command.to_string())),
        ..Style::default()
    };
    rich_component(&[Rich::Span(style, inner)])
}

/// `/trigger <obj> set <value>` as a player types it (for a chat link).
pub fn trigger_set_typed(obj: &str, value: i32) -> String {
    format!("/trigger {obj} set {value}")
}

/// `trigger <obj> set <value>` as a dialog button runs it.
pub fn trigger_set(obj: &str, value: i32) -> String {
    format!("trigger {obj} set {value}")
}

/// One button of a dialog: its label (a text component) and the command it runs as the
/// player who clicks it.
#[derive(Clone, PartialEq, Debug)]
pub struct DialogButton {
    pub label: String,
    pub command: String,
}

/// Shows `targets` an inline dialog (no registry entry, so no experimental-features warning)
/// listing `buttons` one per row; `exit` is the footer button, also run when the screen is
/// closed with Escape (`ButtonListDialog.onCancel` is the exit action) [JAR `DialogCommand`,
/// `ResourceOrIdArgument` (an inline definition is decoded when the function loads),
/// `MultiActionDialog` (`actions`, `exit_action`, `columns`), `CommonDialogData` (`title`,
/// `body`, `pause`, `can_close_with_escape`, `after_action`), `PlainMessage` (`contents`),
/// `StaticAction` with a `run_command` click event (`command`)]. `pause: false`: the game
/// goes on in singleplayer too (research rpg-runtime.md §2). The screen closes after a
/// click (`after_action` defaults to `close`).
pub fn dialog_show(
    targets: &str,
    title: &str,
    body: Option<&str>,
    buttons: &[DialogButton],
    exit: Option<&DialogButton>,
) -> String {
    let button = |b: &DialogButton| {
        format!(
            "{{label:{},action:{{type:\"minecraft:run_command\",command:{}}}}}",
            b.label,
            snbt_quote(&b.command)
        )
    };
    let mut s = format!("{{type:\"minecraft:multi_action\",title:{title},");
    if let Some(b) = body {
        s.push_str(&format!(
            "body:{{type:\"minecraft:plain_message\",contents:{b}}},"
        ));
    }
    let actions: Vec<String> = buttons.iter().map(button).collect();
    s.push_str(&format!("actions:[{}],", actions.join(",")));
    if let Some(e) = exit {
        s.push_str(&format!("exit_action:{},", button(e)));
    }
    s.push_str("columns:1,pause:false,can_close_with_escape:true}");
    format!("dialog show {targets} {s}")
}

/// Closes any dialog `targets` have open [JAR `DialogCommand`].
pub fn dialog_clear(targets: &str) -> String {
    format!("dialog clear {targets}")
}

/// A text component for a command. A list's first element is the parent of the rest (they
/// inherit its style), so lists start with an empty string.
pub fn text_component(parts: &[TextPart]) -> String {
    match parts {
        [] => "\"\"".into(),
        [p @ TextPart::Text { color: None, .. }] => text_part(p),
        ps => {
            let v: Vec<String> = ps.iter().map(text_part).collect();
            format!("[\"\",{}]", v.join(","))
        }
    }
}

/// A part's keys without its braces (a plain string part: `"x"` becomes `"text":"x"`), so
/// more keys can be added.
fn part_body(p: &TextPart) -> String {
    let base = text_part(p);
    match base.strip_prefix('{').and_then(|b| b.strip_suffix('}')) {
        Some(b) => b.to_string(),
        None => format!("\"text\":{base}"),
    }
}

fn text_part(p: &TextPart) -> String {
    match p {
        TextPart::Text { text, color: None } => snbt_quote(text),
        TextPart::Text {
            text,
            color: Some(c),
        } => format!(
            "{{\"text\":{},\"color\":{}}}",
            snbt_quote(text),
            snbt_quote(c)
        ),
        TextPart::Score { holder, objective } => format!(
            "{{\"score\":{{\"name\":{},\"objective\":{}}}}}",
            snbt_quote(holder),
            snbt_quote(objective)
        ),
        TextPart::Styled(inner, style) => {
            format!("{{{}{}}}", part_body(inner), style_keys(style))
        }
        TextPart::Hovered(inner, hover) => format!(
            "{{{},\"hover_event\":{{\"action\":\"show_text\",\"value\":{}}}}}",
            part_body(inner),
            text_component(hover)
        ),
    }
}

/// Styled text known when the map is compiled, as a text component for a command: a plain
/// string when it has no style, else a list of styled runs (`["",{"text":..,"color":..},..]`).
pub fn rich_component(r: &[crate::syntax::rich::Rich]) -> String {
    use crate::syntax::rich::{Rich, Style, runs};
    if let [Rich::Text(t)] = r {
        return snbt_quote(t);
    }
    let parts: Vec<TextPart> = runs(r, &Style::default())
        .into_iter()
        .map(|(t, st)| {
            if st == Style::default() {
                TextPart::plain(&t)
            } else {
                TextPart::Styled(Box::new(TextPart::plain(&t)), st)
            }
        })
        .collect();
    text_component(&parts)
}

/// The style keys of text markup, each after a comma (the keys: [`super::text_style`]).
fn style_keys(s: &crate::syntax::rich::Style) -> String {
    use super::text_style as ts;
    let mut out = String::new();
    if let Some(c) = s.color {
        out.push_str(&format!(",\"{}\":{}", ts::COLOR, snbt_quote(c)));
    }
    for (on, key) in ts::flags(s) {
        if on {
            out.push_str(&format!(",\"{key}\":true"));
        }
    }
    if let Some(h) = &s.hover {
        out.push_str(&format!(
            ",\"{}\":{{\"{}\":\"{}\",\"{}\":{}}}",
            ts::HOVER_EVENT,
            ts::ACTION,
            ts::SHOW_TEXT,
            ts::HOVER_VALUE,
            rich_component(h)
        ));
    }
    if let Some(c) = &s.click {
        let (action, key, v) = ts::click(c);
        out.push_str(&format!(
            ",\"{}\":{{\"{}\":\"{action}\",\"{key}\":{}}}",
            ts::CLICK_EVENT,
            ts::ACTION,
            snbt_quote(v)
        ));
    }
    out
}

// --- Items -------------------------------------------------------------------------------------
//
// minecraft-tech.md §18 has the sources. In short [JAR]: an item predicate is
// `<id|#tag|*>[<component>=<value>, <component>~<sub-predicate>, !..., ...|...]`; `~` with
// `minecraft:custom_data` is a partial NBT match (extra keys are fine). `clear <players>
// <predicate> <max>` covers a player's whole inventory (36 slots, armour, off hand), the 2x2
// crafting grid and the item on the cursor; with `<max>` 0 it only counts, and its result is
// the number matched or removed, summed over the targets (a failure, e.g. no player, stores 0).
// `execute if items entity <targets> <slots> <predicate>` counts matching items in slot
// ranges (`weapon.*` = both hands; 26.3 calls the slot argument a "slot source", but plain
// ranges still parse first).

/// Which items a check, `clear` or `give` means.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum ItemMatch {
    /// The stacks of any of these item components (each tagged with its name in `custom_data`):
    /// one, and those built on it.
    Component(Vec<String>),
    /// Every stack of a vanilla item (namespaced id), item components' stacks made of it included.
    Item(String),
    /// A vanilla item (namespaced id) that is *not* an item component's stack.
    Vanilla(String),
}

/// The predicate matching `m`: `*[minecraft:custom_data~{rml:{item:"oswins_lantern"}}]` (with
/// `|` between the components' tests, for several), `minecraft:emerald` (any emerald), or
/// `minecraft:emerald[!minecraft:custom_data~{rml:{}}]` (an emerald that no item component
/// tagged). No spaces, so it is one command argument.
pub fn item_predicate(m: &ItemMatch) -> String {
    use super::chunk::{DATA_KEY, item_identity};
    match m {
        ItemMatch::Component(names) => {
            let tests: Vec<String> = names
                .iter()
                .map(|n| {
                    format!(
                        "minecraft:custom_data~{}",
                        crate::nbt::Tag::Compound(item_identity(n)).to_snbt()
                    )
                })
                .collect();
            format!("*[{}]", tests.join("|"))
        }
        ItemMatch::Item(id) => id.clone(),
        ItemMatch::Vanilla(id) => format!("{id}[!minecraft:custom_data~{{{DATA_KEY}:{{}}}}]"),
    }
}

/// How many items matching `predicate` the `targets` (players) carry, as a command whose
/// result can be stored: `clear <targets> <predicate> 0` (counts, removes nothing).
pub fn count_items(targets: &str, predicate: &str) -> String {
    format!("clear {targets} {predicate} 0")
}

/// Removes up to `n` (> 0) items matching `predicate` from each of `targets`.
pub fn clear_items(targets: &str, predicate: &str, n: i32) -> String {
    format!("clear {targets} {predicate} {n}")
}

/// The `execute` condition "the executor holds a matching item in either hand".
pub fn holds_item(predicate: &str) -> String {
    format!("if items entity @s weapon.* {predicate}")
}

/// An item stack as a command item argument: `minecraft:lantern[minecraft:item_name="..",
/// ...]` (the same components as in chunk NBT, written as SNBT).
pub fn item_argument(item: &ItemStack) -> String {
    let comps = super::chunk::item_components(item);
    if comps.is_empty() {
        return item.id.clone();
    }
    // A removed default component is written `!id`, without a value.
    let parts: Vec<String> = comps
        .iter()
        .map(|(k, v)| {
            if k.starts_with('!') {
                k.to_string()
            } else {
                format!("{k}={}", v.to_snbt())
            }
        })
        .collect();
    format!("{}[{}]", item.id, parts.join(","))
}

/// Gives each of `targets` `count` of `item` (a full inventory drops the rest at their feet).
pub fn give(targets: &str, item: &ItemStack, count: u32) -> String {
    give_argument(targets, &item_argument(item), count)
}

/// [`give`] with the item already an item argument.
pub fn give_argument(targets: &str, item: &str, count: u32) -> String {
    format!("give {targets} {item} {count}")
}

/// Runs `function` in `ticks` ticks, replacing an earlier schedule of it (so a self-renewing
/// timer started on every load runs once).
pub fn schedule_replace(function: &str, ticks: u32) -> String {
    format!("schedule function {function} {ticks}t replace")
}

/// `setblock` without block or shape updates (`strict`): both halves of a door can be
/// rewritten one after the other without the first breaking the second [JAR `SetBlockCommand`:
/// flags `2 | 816`; minecraft-tech.md, "place template"].
pub fn setblock_strict(at: crate::world::BlockPos, state: &crate::world::BlockState) -> String {
    format!("setblock {} {} {} {state} strict", at.x, at.y, at.z)
}

/// A door's locked look: an iron door in the same place (facing, half, hinge), closed and
/// unpowered, which no hand opens [minecraft-tech.md 15.7: an iron door only opens by
/// redstone or `setblock`]. `None` for anything that isn't a door.
pub fn locked_door(state: &crate::world::BlockState) -> Option<crate::world::BlockState> {
    let id = state.id().strip_prefix("minecraft:").unwrap_or(state.id());
    if !id.ends_with("_door") {
        return None;
    }
    let mut out = crate::world::BlockState::new("iron_door");
    for key in ["facing", "half", "hinge"] {
        if let Some((_, v)) = state.properties().iter().find(|(k, _)| k == key) {
            out = out.with(key, v);
        }
    }
    Some(out.with("open", "false").with("powered", "false"))
}

/// Runs `function` in `ticks` ticks, beside any earlier schedule of it.
pub fn schedule_append(function: &str, ticks: u32) -> String {
    format!("schedule function {function} {ticks}t append")
}

/// [`schedule_replace`] as a macro line: the delay is the macro argument `arg` (a whole number
/// of ticks, at least 1) [JAR `FunctionCommand` macros: `$` lines substitute `$(key)` as text].
pub fn schedule_replace_macro(function: &str, arg: &str) -> String {
    format!("$schedule function {function} $({arg})t replace")
}

// --- Using items and bound items ---------------------------------------------------------------
//
// minecraft-tech.md §22 has the sources. A usable item component (docs/SCRIPT.md, "Using
// items") is instantly consumable (`chunk::item_components`): right-clicking it consumes it at
// once (no animation, sound or particles), which fires the `minecraft:consume_item`
// advancement trigger for the player; `use_remainder` then leaves a *spent* copy in the hand
// (it has no `consumable`, so it can't be used), which is swapped back for a full one a tick
// later [JAR `Item.use` starts from `consumable`; `UseRemainder` holds an `ItemStackTemplate`
// `{id, count, components}`; `UseCooldown` `seconds`, `cooldown_group`].

/// The `custom_data` (SNBT) of an item component's stacks (of one instance, by its id,
/// when they say which), or of their spent copies only.
pub fn item_data_snbt(component: &str, instance: Option<&str>, spent_only: bool) -> String {
    use super::chunk::{DATA_KEY, INSTANCE_FIELD, ITEM_FIELD, SPENT_FIELD};
    let mut rml = crate::nbt::Compound::new().with(ITEM_FIELD, component);
    if let Some(i) = instance {
        rml.insert(INSTANCE_FIELD, i);
    }
    if spent_only {
        rml.insert(SPENT_FIELD, true);
    }
    crate::nbt::Tag::Compound(crate::nbt::Compound::new().with(DATA_KEY, rml)).to_snbt()
}

/// The item predicate matching an item component's spent copies (of one instance's, with
/// its id).
pub fn spent_predicate(component: &str, instance: Option<&str>) -> String {
    format!(
        "*[minecraft:custom_data~{}]",
        item_data_snbt(component, instance, true)
    )
}

/// The item predicate matching every bound stack (`{rml:{bound:1b}}`).
pub fn bound_predicate() -> String {
    use super::chunk::{BOUND_FIELD, DATA_KEY};
    format!("*[minecraft:custom_data~{{{DATA_KEY}:{{{BOUND_FIELD}:1b}}}}]")
}

/// An objective counting a statistic: `deathCount`, or a custom one
/// (`minecraft.custom:minecraft.leave_game`) [JAR `ObjectiveCriteria`, `Stats.LEAVE_GAME`].
pub fn objective_add_criteria(name: &str, criteria: &str) -> String {
    format!("scoreboard objectives add {name} {criteria}")
}

/// The criteria counting a player's deaths.
pub const DEATHS: &str = "deathCount";
/// The criteria counting how often a player left the game.
pub const LEAVES: &str = "minecraft.custom:minecraft.leave_game";

/// The executor of `execute ... on origin`: an item entity's thrower [JAR `EntityReference`,
/// `ItemEntity.getOwner` (`Thrower`); items dropped on death have none].
pub const ON_ORIGIN: &str = "on origin";

/// Keeps an item entity (a bound item on its way back): it never despawns (`Age` -32768) and
/// nobody picks it up until it is with its player [JAR `ItemEntity`: `Age`, `PickupDelay`
/// (32767 = never)].
pub fn keep_item_entity_self() -> String {
    "data merge entity @s {PickupDelay:32767s,Age:-32768s}".to_string()
}

/// An item entity (the executor) at its player (positioned there), for them alone: it can be
/// picked up at once, only by `owner` (`Owner` from their UUID) [JAR `ItemEntity`: `Owner`
/// restricts pickup to that player].
pub fn hand_item_to(owner: &str) -> [String; 3] {
    [
        "tp @s ~ ~ ~".to_string(),
        "data merge entity @s {PickupDelay:0s}".to_string(),
        format!("data modify entity @s Owner set from entity {owner} UUID"),
    ]
}

/// Puts one `item` (an item argument) into `slot` of `targets`, replacing what is there.
pub fn item_replace(targets: &str, slot: &str, item: &str) -> String {
    format!("item replace entity {targets} {slot} with {item} 1")
}

/// The `execute` condition "the executor's `slot` holds an item matching `predicate`" (an
/// empty slot fails: the count is the sum of the matching stacks' counts) [JAR
/// `ExecuteCommand.countItems`].
pub fn slot_holds(slot: &str, predicate: &str) -> String {
    format!("if items entity @s {slot} {predicate}")
}

/// The `execute` condition "the executor's `slot` is empty".
pub fn slot_empty(slot: &str) -> String {
    format!("unless items entity @s {slot} *")
}

/// Every dropped item entity (no position: every loaded one).
pub const ITEM_ENTITIES: &str = "@e[type=minecraft:item]";

/// The slot of an item entity's stack [JAR `SlotRanges` `contents`, `ItemEntity.getSlot`].
pub const ITEM_ENTITY_SLOT: &str = "contents";

/// The item a player holds on the mouse cursor while a container screen is open [JAR
/// `SlotRanges` `player.cursor`].
pub const CURSOR_SLOT: &str = "player.cursor";

/// How many slots a player's ender chest has [JAR `PlayerEnderChestContainer`: 27;
/// `SlotRanges` `enderchest.0`..`enderchest.26`].
pub const ENDER_SLOTS: u8 = 27;

/// How many slots the container block `block_id` has, if a player can put items into it
/// (chests, barrels, hoppers... [`super::chunk::block_entity_slots`]; furnaces and the like
/// 3, a decorated pot 1, a chiseled bookshelf 6) [JAR `AbstractFurnaceBlockEntity`,
/// `DecoratedPotBlockEntity`, `ChiseledBookShelfBlockEntity` are `Container`s]. An ender
/// chest holds each player's own items: see [`ENDER_SLOTS`].
pub fn container_slots(block_id: &str) -> Option<u8> {
    if let Some(n) = super::chunk::block_entity_slots(block_id).filter(|n| *n > 0) {
        return Some(n);
    }
    let name = block_id.strip_prefix("minecraft:").unwrap_or(block_id);
    let name = name.split('[').next().unwrap_or(name);
    match name {
        "furnace" | "smoker" | "blast_furnace" => Some(3),
        "brewing_stand" => Some(5),
        "decorated_pot" => Some(1),
        "chiseled_bookshelf" => Some(6),
        _ => None,
    }
}

/// The body of a macro function, run as a player (positioned at a container block, `from`
/// `block ~ ~ ~`, or at the player for their ender chest, `from` `entity @s`), taking slot
/// `$(slot)` (`container.` or `enderchest.`, `kind`): the stack there moves into a new item
/// entity tagged `tag`, which `claim` keeps for the player (`#sys.bound_pid` must be theirs),
/// and the slot is emptied [JAR `ItemCommands`: `item replace ... from block|entity`; macro
/// lines start with `$`].
pub fn unbox_lines(from: &str, kind: &str, tag: &str, claim: &str) -> Vec<String> {
    let me = format!("@e[type=minecraft:item,tag={tag},limit=1]");
    vec![
        format!(
            "summon minecraft:item ~0.5 ~1 ~0.5 {{Item:{{id:\"minecraft:stone\",count:1}},Tags:[\"{tag}\"],PickupDelay:32767s}}"
        ),
        format!("$item replace entity {me} contents from {from} {kind}.$(slot)"),
        format!("$item replace {from} {kind}.$(slot) with minecraft:air"),
        format!("execute as {me} run function {claim}"),
        format!("tag @e[type=minecraft:item,tag={tag}] remove {tag}"),
    ]
}

/// A macro argument where a macro line uses it: `$(name)` (the line starts with `$`) [JAR
/// `MacroFunction`; SERVER: the bound-item macro, docs/SCRIPT.md "Testing"].
pub fn macro_arg(name: &str) -> String {
    format!("$({name})")
}

/// Whether a command uses a macro argument (it must be written as a macro line).
pub fn uses_macro(line: &str) -> bool {
    line.contains("$(")
}

/// `line` as a line of a macro function: `$` before it when it uses an argument.
pub fn macro_line(line: &str) -> String {
    if uses_macro(line) && !line.starts_with('$') {
        format!("${line}")
    } else {
        line.to_string()
    }
}

/// Calls the macro function `f` with the compound at `path` in storage `storage` as its
/// arguments [JAR `FunctionCommand`: `function <f> with storage <id> <path>`].
pub fn call_with_storage(f: &str, storage: &str, path: &str) -> String {
    format!("function {f} with storage {storage} {path}")
}

/// Stores the result of `command` (a whole number) at `path` in storage `storage` [JAR
/// `ExecuteCommand`: `store result storage <id> <path> int <scale>`].
pub fn store_in_storage(storage: &str, path: &str, command: &str) -> String {
    format!("execute store result storage {storage} {path} int 1 run {command}")
}

/// Reads a score as a command's result.
pub fn score_get(holder: &str, obj: &str) -> String {
    format!("scoreboard players get {holder} {obj}")
}

/// Calls the macro function `f` with `{slot:N}`.
pub fn call_slot(f: &str, slot: u8) -> String {
    format!("function {f} {{slot:{slot}}}")
}

// --- Advancements ------------------------------------------------------------------------------

/// Takes an advancement away again from the executor, so it can fire next time.
pub fn advancement_revoke_self(id: &str) -> String {
    format!("advancement revoke @s only {id}")
}

/// A hidden advancement (no `display`: no toast, no chat line) whose reward runs `function`
/// as the player who right-clicked an entity carrying scoreboard tag `tag` (an interaction
/// entity). The function must revoke the advancement. [JAR; the JSON loads on the 26.3 server
/// (smoke test); that a real client's click fires it is UNVERIFIED.]
pub fn advancement_on_interact(tag: &str, function: &str) -> String {
    format!(
        "{{\n  \"criteria\": {{\n    \"clicked\": {{\n      \"trigger\": \"minecraft:player_interacted_with_entity\",\n      \"conditions\": {{\n        \"entity\": {{\n          \"type\": \"minecraft:entity_properties\",\n          \"entity\": \"this\",\n          \"predicate\": {{\n            \"minecraft:entity_tags\": {{\"all_of\": [{}]}}\n          }}\n        }}\n      }}\n    }}\n  }},\n  \"requirements\": [[\"clicked\"]],\n  \"rewards\": {{\"function\": {}}}\n}}\n",
        json_string(tag),
        json_string(function)
    )
}

/// A hidden advancement whose reward runs `function` as a player who used the block `id` in the
/// box from `at` (`size` blocks) with their hand, and the block answered: a lever flipped, a bell
/// rang. The block has changed by then. [JAR `ServerPlayerGameMode.useItemOn`: after
/// `BlockState.useWithoutItem` succeeded, `DEFAULT_BLOCK_USE.trigger(player, pos)`
/// (`default_block_use`), whose one condition `location` sees the block's centre and state
/// (`DefaultBlockInteractionTrigger`). A player sneaking with something in hand doesn't use the
/// block. SERVER: the JSON loads, and the condition holds at such a block's centre. That a
/// client's click fires it is UNVERIFIED.] The function must revoke the advancement.
pub fn advancement_on_block_use(
    at: crate::world::BlockPos,
    size: [i32; 3],
    id: &str,
    function: &str,
) -> String {
    format!(
        "{{\n  \"criteria\": {{\n    \"used\": {{\n      \"trigger\": \"minecraft:default_block_use\",\n      \"conditions\": {{\n        \"location\": {}\n      }}\n    }}\n  }},\n  \"requirements\": [[\"used\"]],\n  \"rewards\": {{\"function\": {}}}\n}}\n",
        block_at_predicate(at, size, id),
        json_string(function)
    )
}

/// The predicate (JSON, as `execute if predicate` takes it too) "here is block `id`, in the box
/// from `at`".
pub fn block_at_predicate(at: crate::world::BlockPos, size: [i32; 3], id: &str) -> String {
    let range = |lo: i32, n: i32| format!("{{\"min\": {lo}, \"max\": {}}}", lo + n);
    format!(
        "{{\"type\": \"minecraft:location_check\", \"predicate\": {{\"position\": {{\"x\": {}, \"y\": {}, \"z\": {}}}, \"block\": {{\"blocks\": {}}}}}}}",
        range(at.x, size[0]),
        range(at.y, size[1]),
        range(at.z, size[2]),
        json_string(&crate::world::block::namespaced(id))
    )
}

/// A hidden advancement whose reward runs `function` as a player whose inventory changed
/// (any slot: picking up, dropping, moving in a container, crafting, `give`, `clear`) [JAR
/// `InventoryChangeTrigger`, fired from `ServerPlayer`'s container listener on a changed slot
/// of the player's own inventory; with no conditions it matches every change]. The function
/// must revoke it.
pub fn advancement_on_inventory_changed(function: &str) -> String {
    format!(
        "{{\n  \"criteria\": {{\n    \"changed\": {{\n      \"trigger\": \"minecraft:inventory_changed\"\n    }}\n  }},\n  \"requirements\": [[\"changed\"]],\n  \"rewards\": {{\"function\": {}}}\n}}\n",
        json_string(function)
    )
}

/// A hidden advancement whose reward runs `function` as a player who consumed an item whose
/// `custom_data` contains `data` (SNBT, a partial match). The value is written as a string,
/// which the predicate parses as SNBT, so `1b` stays a byte [JAR
/// `ConsumeItemTrigger$TriggerInstance` (`player`, `item`), `ItemPredicate` (`items`, `count`,
/// `components`, `predicates`), `NbtPredicate.CODEC` (`TagParser.LENIENT_CODEC`)]. The
/// trigger fires only for a real player. The function must revoke the advancement.
pub fn advancement_on_consume(data: &str, function: &str) -> String {
    format!(
        "{{\n  \"criteria\": {{\n    \"used\": {{\n      \"trigger\": \"minecraft:consume_item\",\n      \"conditions\": {{\n        \"item\": {{\n          \"predicates\": {{\"minecraft:custom_data\": {}}}\n        }}\n      }}\n    }}\n  }},\n  \"requirements\": [[\"used\"]],\n  \"rewards\": {{\"function\": {}}}\n}}\n",
        json_string(data),
        json_string(function)
    )
}

/// A line spoken by the player running it, as a dialogue line shows its speaker: their name
/// (gold), `: `, then `text` [a `selector` component resolves to the entity's name when the
/// line is sent; JAR `SelectorContents`].
pub fn said_by_self(text: &str) -> String {
    format!(
        "[\"\",{{\"selector\":\"@s\",\"color\":\"gold\"}},{}]",
        snbt_quote(&format!(": {text}"))
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    /// What a removal takes along: the riders written on what it removes, not a player riding.
    #[test]
    fn removing_tagged_entities_takes_their_riders_and_clearing_names_one_effect() {
        assert_eq!(
            remove_tagged("ns.sw", "ns.rider"),
            [
                "execute as @e[tag=ns.sw] at @s run tp @s ~ ~-1000 ~",
                "execute as @e[tag=ns.sw] on passengers if entity @s[tag=ns.rider] run kill @s",
                "kill @e[tag=ns.sw]",
            ]
        );
        assert_eq!(
            effect_clear("@a[distance=..8]", "minecraft:hunger"),
            "effect clear @a[distance=..8] minecraft:hunger"
        );
        assert_eq!(
            effect_clear_self("minecraft:speed"),
            "effect clear @s minecraft:speed"
        );
    }

    #[test]
    fn stand_lines_lift_onto_low_blocks_as_realize_does() {
        assert_eq!(
            stand_lines(),
            vec![
                "execute align y if block ~ ~ ~ #minecraft:beds run return run tp @s ~ ~0.5625 ~",
                "execute align y if block ~ ~ ~ #minecraft:slabs[type=bottom] run return run tp @s ~ ~0.5 ~",
                "execute align y if block ~ ~ ~ #minecraft:wool_carpets run return run tp @s ~ ~0.0625 ~",
                "execute align y unless block ~ ~ ~ minecraft:air run return 0",
                "execute align y if block ~ ~-1 ~ #minecraft:beds run return run tp @s ~ ~-0.4375 ~",
                "execute align y if block ~ ~-1 ~ #minecraft:slabs[type=bottom] run return run tp @s ~ ~-0.5 ~",
                "execute align y if block ~ ~-1 ~ #minecraft:wool_carpets run return run tp @s ~ ~-0.9375 ~",
                "return 0",
            ]
        );
        // The same heights as realize's.
        let h = |s: &str| {
            super::super::block_states::stand_height(&crate::world::BlockState::parse(s).unwrap())
        };
        assert_eq!(h("red_bed"), Some(STAND_ON[0].1));
        assert_eq!(h("oak_slab[type=bottom]"), Some(STAND_ON[1].1));
        assert_eq!(h("white_carpet"), Some(STAND_ON[2].1));
    }

    #[test]
    fn consume_advancement_matches_a_usable_item_by_its_data() {
        let j = advancement_on_consume(&item_data_snbt("journal", None, false), "ns:item/journal");
        assert!(j.contains("\"trigger\": \"minecraft:consume_item\""));
        assert!(
            j.contains(
                "\"predicates\": {\"minecraft:custom_data\": \"{rml:{item:\\\"journal\\\"}}\"}"
            ),
            "{j}"
        );
        assert!(j.contains("\"rewards\": {\"function\": \"ns:item/journal\"}"));
        assert_eq!(
            spent_predicate("journal", None),
            "*[minecraft:custom_data~{rml:{item:\"journal\",spent:1b}}]"
        );
        assert_eq!(
            bound_predicate(),
            "*[minecraft:custom_data~{rml:{bound:1b}}]"
        );
        let inv = advancement_on_inventory_changed("ns:sys/inventory");
        assert!(
            inv.contains("\"trigger\": \"minecraft:inventory_changed\""),
            "{inv}"
        );
    }

    #[test]
    fn numbers_and_positions_print_minimally() {
        assert_eq!(num(12.0), "12");
        assert_eq!(num(12.5), "12.5");
        assert_eq!(num(-0.0), "0");
        assert_eq!(pos([1.5, 64.0, -3.25]), "1.5 64 -3.25");
        assert_eq!(
            players_near([1.5, 64.0, 2.5], 32),
            "@a[x=1.5,y=64,z=2.5,distance=..32]"
        );
    }

    #[test]
    fn score_add_uses_remove_for_negative_amounts() {
        assert_eq!(score_add("#a", "o", 3), "scoreboard players add #a o 3");
        assert_eq!(score_add("#a", "o", -3), "scoreboard players remove #a o 3");
        assert_eq!(
            score_add("#a", "o", i32::MIN),
            "scoreboard players remove #a o 2147483648"
        );
    }

    #[test]
    fn text_components_are_snbt_lists_with_an_empty_parent() {
        assert_eq!(
            text_component(&[TextPart::plain("Hi \"you\"")]),
            "\"Hi \\\"you\\\"\""
        );
        assert_eq!(
            text_component(&[
                TextPart::colored("Mira", "gold"),
                TextPart::plain(": "),
                TextPart::Score {
                    holder: "#x".into(),
                    objective: "ns.state".into()
                },
            ]),
            "[\"\",{\"text\":\"Mira\",\"color\":\"gold\"},\": \",{\"score\":{\"name\":\"#x\",\"objective\":\"ns.state\"}}]"
        );
    }

    #[test]
    fn item_predicates_match_components_by_tag_and_vanilla_items_by_id() {
        assert_eq!(
            item_predicate(&ItemMatch::Component(vec!["oswins_lantern".into()])),
            "*[minecraft:custom_data~{rml:{item:\"oswins_lantern\"}}]"
        );
        // One built on another: either tag.
        assert_eq!(
            item_predicate(&ItemMatch::Component(vec![
                "fine_oil".into(),
                "lamp_oil".into()
            ])),
            "*[minecraft:custom_data~{rml:{item:\"fine_oil\"}}|minecraft:custom_data~{rml:{item:\"lamp_oil\"}}]"
        );
        assert_eq!(
            item_predicate(&ItemMatch::Item("minecraft:honey_bottle".into())),
            "minecraft:honey_bottle"
        );
        assert_eq!(
            item_predicate(&ItemMatch::Vanilla("minecraft:emerald".into())),
            "minecraft:emerald[!minecraft:custom_data~{rml:{}}]"
        );
        assert_eq!(count_items("@a", "p"), "clear @a p 0");
        assert_eq!(clear_items("@s", "p", 5), "clear @s p 5");
        assert_eq!(holds_item("p"), "if items entity @s weapon.* p");
    }

    #[test]
    fn give_spells_the_same_components_as_chest_items() {
        let plain = ItemStack::new("emerald", 3);
        assert_eq!(give("@a", &plain, 3), "give @a minecraft:emerald 3");
        let lantern = ItemStack::new("lantern", 1)
            .named("Oswin's Lantern")
            .with_lore("Warm.")
            .of_component("oswins_lantern");
        assert_eq!(
            item_argument(&lantern),
            "minecraft:lantern[minecraft:item_name=\"Oswin's Lantern\",minecraft:lore=[\"Warm.\"],minecraft:custom_data={rml:{item:\"oswins_lantern\"}}]"
        );
    }

    #[test]
    fn interact_advancement_matches_the_tag() {
        let j = advancement_on_interact("ns.use.a", "ns:a.click");
        assert!(j.contains("\"trigger\": \"minecraft:player_interacted_with_entity\""));
        assert!(j.contains("\"minecraft:entity_tags\": {\"all_of\": [\"ns.use.a\"]}"));
        assert!(j.contains("\"rewards\": {\"function\": \"ns:a.click\"}"));
    }
}
