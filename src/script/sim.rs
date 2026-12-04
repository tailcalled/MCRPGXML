//! A tiny mcfunction interpreter for tests: runs the commands the script compiler emits, with
//! the scoreboard semantics of the 26.3 server (docs/research/minecraft-tech.md §16: 32-bit
//! wrapping, floor division and modulo, a failed `/=`/`%=` by zero leaving the score), so
//! tests can check what compiled code *does* without a server.
//!
//! It is strict about our own conventions: a function run through `return run function` must
//! end in an explicit `return` (the compiler's invariant), and anything it doesn't understand
//! panics. Effects (`tellraw`, `title`, `playsound`...) go to [`Sim::log`]. Players are names
//! with tags (and may leave); entities are markers with tags (the frames); selectors with
//! positions match every player or entity. `execute` applies each subcommand to every context
//! before the next, as the game does (conditions are tested for all before any `run`).
//! Each tick runs the scheduled functions, then the frame dispatcher (`<ns>:sys/frames`).

use std::collections::{BTreeMap, BTreeSet};

use crate::datapack::Datapack;

#[derive(Default)]
pub struct Sim {
    pub functions: BTreeMap<String, Vec<String>>,
    pub scores: BTreeMap<(String, String), i32>,
    pub players: Vec<(String, BTreeSet<String>)>,
    /// Where players stand, for tests that place them (feet): a selector box (`x=..,dx=..`)
    /// then checks it. A player without a position matches every position, like entities.
    pub positions: BTreeMap<usize, [f64; 3]>,
    /// Players who left (indices stay valid; selectors skip them).
    pub left: BTreeSet<usize>,
    /// Each player's inventory: stacks of (item key, count); the first stack is in the main
    /// hand. A key is an item component's name or a vanilla id (see [`item_key`]).
    pub inventories: Vec<Vec<(String, i32)>>,
    /// Entities: their tags, and whether they still exist (`kill` removes them).
    pub entities: Vec<(BTreeSet<String>, bool)>,
    /// Each entity's type and the data it was summoned with (markers: no data), plus what
    /// `data merge` added (appended).
    pub kinds: Vec<(String, String)>,
    /// Each entity's health (from `Health:..f` in its data, else 20); tests hurt them.
    pub health: Vec<f64>,
    /// The entity each one rides (from `Passengers` in its vehicle's data).
    pub vehicles: Vec<Option<usize>>,
    pub log: Vec<String>,
    /// (due tick, function).
    pub scheduled: Vec<(u64, String)>,
    /// Functions run every tick after the scheduled ones (the frame dispatchers).
    pub tick_fns: Vec<String>,
    pub tick: u64,
    steps: usize,
    /// Commands run on each tick [`Sim::run_ticks`] ran (scheduled functions and the tick
    /// functions, with every function they call), oldest first.
    pub tick_cost: Vec<usize>,
    /// Triggers a player may run (`scoreboard players enable`): (player, objective).
    pub enabled: BTreeSet<(String, String)>,
    /// Who last hurt each entity (`execute on attacker`), by entity index; tests set it.
    pub attackers: BTreeMap<usize, Who>,
    /// Maximum health, by entity: from its data (`attributes`), or set at runtime
    /// (`set_max_health`, `attribute ... max_health base set`).
    pub max_health: BTreeMap<usize, f64>,
    /// What the next `random value`s give (each kept within its range); once used up, the low
    /// end of the range.
    pub rolls: std::collections::VecDeque<i32>,
    /// Chunks (x, z) that aren't loaded: `execute if loaded` there fails (every other chunk is
    /// loaded).
    pub unloaded_chunks: BTreeSet<(i32, i32)>,
    /// Entities standing in a chunk that isn't loaded: selectors don't find them.
    pub unloaded: BTreeSet<usize>,
    /// Command storage: (storage id, path as written) -> value (`execute store ... storage`).
    pub storage: BTreeMap<(String, String), i32>,
    /// Containers by position: their stacks (tests add them with [`Sim::add_container`]).
    pub containers: BTreeMap<(i32, i32, i32), Vec<Stack>>,
    /// Containers with a lock (`data modify block ... lock`); tests add the world's.
    pub locked: BTreeSet<(i32, i32, i32)>,
    /// The pack's loot tables (JSON), for `loot insert`.
    pub loot: BTreeMap<String, String>,
    /// Text fields in command storage (a compound's string field, `w.b`), beside the numbers
    /// in [`Sim::storage`].
    pub storage_text: BTreeMap<(String, String), String>,
    /// Lists of compounds in command storage (the `box` queue): each element's fields, as
    /// written (numbers as digits, text unquoted).
    pub storage_lists: BTreeMap<(String, String), Vec<Compound>>,
    /// Blocks set by `setblock` and `fill`, and those a test put there ([`Sim::add_block`]); the
    /// world isn't modelled otherwise.
    pub blocks: BTreeMap<(i32, i32, i32), String>,
    /// The pack's advancements (JSON), for [`Sim::use_block`].
    pub advancements: BTreeMap<String, String>,
}

/// Whether block `b` (`minecraft:lever[face=floor,powered=true]`) is what predicate `p` asks for: the
/// id (or a tag, taken as matching no block here), and each property given. A property `b` doesn't
/// say has the block's default.
fn block_matches(b: &str, p: &str) -> bool {
    use crate::world::BlockState;
    let (Ok(b), Ok(p)) = (BlockState::parse(b), BlockState::parse(p)) else {
        return false;
    };
    b.id() == p.id()
        && p.properties()
            .iter()
            .all(|(k, v)| match b.properties().iter().find(|(n, _)| n == k) {
                Some((_, x)) => x == v,
                None => crate::version::block_states::properties(b.id())
                    .and_then(|ps| ps.iter().find(|(n, _)| n == k))
                    .is_some_and(|(_, vs)| vs[0] == v),
            })
}

impl Sim {
    /// Takes the block at `at` over from the built world.
    pub fn add_block(&mut self, world: &crate::world::World, at: crate::world::BlockPos) {
        let b = world.block_state(world.get_block(at)).to_string();
        self.blocks.insert((at.x, at.y, at.z), b);
    }

    /// Player `who` right-clicks the block at `at` ([`Sim::add_block`]) with their hand, as the
    /// game has it: a block that answers a hand changes (a lever flips, a door opens, a gate away
    /// from the player if `away`), then the advancements about it fire (`default_block_use`).
    /// Whether it answered.
    pub fn use_block(&mut self, who: usize, at: crate::world::BlockPos, away: bool) -> bool {
        use crate::version::moving;
        use crate::world::BlockState;
        let key = (at.x, at.y, at.z);
        let b = BlockState::parse(&self.blocks[&key]).unwrap();
        if !moving::answers_a_hand(b.id()) {
            return false;
        }
        if let Some(m) = moving::moving(b.id()) {
            let on = block_matches(
                &b.to_string(),
                &BlockState::new(b.id()).with(m.property, "true").to_string(),
            );
            let mut now = b
                .clone()
                .with(m.property, if on { "false" } else { "true" });
            if m.turns && away && !on {
                now = moving::turned_round(&now).1;
            }
            self.blocks.insert(key, now.to_string());
        }
        let id = format!("\"blocks\": \"{}\"", b.id());
        let on_axis = |j: &str, axis: &str, v: i32| {
            let i = j.find(&format!("\"{axis}\": {{\"min\": ")).unwrap();
            let n = |what: &str| {
                let s = &j[i + j[i..].find(what).unwrap() + what.len()..];
                let end = s.find(|c: char| c != '-' && !c.is_ascii_digit()).unwrap();
                s[..end].parse::<i32>().unwrap()
            };
            (n("\"min\": ")..n("\"max\": ")).contains(&v)
        };
        let fired: Vec<String> = self
            .advancements
            .values()
            .filter(|j| {
                j.contains("default_block_use")
                    && j.contains(&id)
                    && on_axis(j, "x", at.x)
                    && on_axis(j, "y", at.y)
                    && on_axis(j, "z", at.z)
            })
            .map(|j| {
                let f = &j[j.find("\"rewards\": {\"function\": \"").unwrap() + 25..];
                f[..f.find('"').unwrap()].to_string()
            })
            .collect();
        for f in fired {
            self.call(&f, Some(who));
        }
        true
    }
}

/// A compound in storage: its fields in order.
pub type Compound = Vec<(String, Field)>;

/// A field of a compound in storage.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Int(i32),
    Text(String),
}

/// The fields of a flat SNBT compound (`{x:1,b:"minecraft:stone[a=b,c=d]"}`): numbers and
/// quoted text, no nesting.
fn parse_compound(v: &str) -> Vec<(String, Field)> {
    let inner = v
        .trim()
        .strip_prefix('{')
        .and_then(|x| x.strip_suffix('}'))
        .unwrap_or_else(|| panic!("not a compound: {v}"));
    let mut out = Vec::new();
    let mut rest = inner;
    while !rest.is_empty() {
        let (k, after) = rest.split_once(':').unwrap();
        let (val, next) = if let Some(q) = after.strip_prefix('"') {
            let end = q.find('"').unwrap();
            (Field::Text(q[..end].to_string()), &q[end + 1..])
        } else {
            let end = after.find(',').unwrap_or(after.len());
            (Field::Int(after[..end].parse().unwrap()), &after[end..])
        };
        out.push((k.trim().to_string(), val));
        rest = next.strip_prefix(',').unwrap_or(next);
    }
    out
}

/// A stack in a modelled container.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub slot: usize,
    /// As [`item_key`] names it.
    pub key: String,
    pub count: i32,
    /// The source element it comes from (`custom_data` `src`), if tagged.
    pub src: Option<String>,
    /// Its components as last written (SNBT, or the loot table's JSON).
    pub data: String,
}

/// Slots in a modelled container.
const CONTAINER_SLOTS: usize = 27;

/// The source tag in item data (`src:"..."`, escaped or not).
fn src_in(data: &str) -> Option<String> {
    let d = data.replace("\\\"", "\"");
    let i = d.find("src:\"")?;
    let rest = &d[i + 5..];
    Some(rest[..rest.find('"')?].to_string())
}

/// Whether a point is in a selector's box (`x=,y=,z=,dx=,dy=,dz=`, spanning `[x, x + dx + 1)`
/// on each axis); true without one.
fn in_box(args: &str, at: [f64; 3]) -> bool {
    let get = |k: &str| -> Option<f64> {
        args.split(',')
            .find_map(|a| a.strip_prefix(k).and_then(|v| v.strip_prefix('=')))
            .and_then(|v| v.parse().ok())
    };
    let (Some(x), Some(y), Some(z)) = (get("x"), get("y"), get("z")) else {
        return true;
    };
    let (Some(dx), Some(dy), Some(dz)) = (get("dx"), get("dy"), get("dz")) else {
        return true;
    };
    (x..x + dx + 1.0).contains(&at[0])
        && (y..y + dy + 1.0).contains(&at[1])
        && (z..z + dz + 1.0).contains(&at[2])
}

/// Who runs a command.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Who {
    Server,
    Player(usize),
    Entity(usize),
}

impl From<Option<usize>> for Who {
    fn from(p: Option<usize>) -> Who {
        p.map_or(Who::Server, Who::Player)
    }
}

/// What a command did to the function running it.
enum Flow {
    /// Went on; the command's result (`None`: it failed).
    Next(Option<i32>),
    /// `return`: the function ends with this value.
    Return(i32),
}

/// Most commands one top-level call may run (a hang guard for tests).
const MAX_STEPS: usize = 200_000;

impl Sim {
    /// Sets the compound at `path` in storage `st` to `fields` (replacing it).
    fn set_compound(&mut self, st: &str, path: &str, fields: Vec<(String, Field)>) {
        let prefix = format!("{path}.");
        self.storage
            .retain(|(s, p), _| !(s == st && p.starts_with(&prefix)));
        self.storage_text
            .retain(|(s, p), _| !(s == st && p.starts_with(&prefix)));
        for (k, v) in fields {
            let key = (st.to_string(), format!("{prefix}{k}"));
            match v {
                Field::Int(n) => {
                    self.storage.insert(key, n);
                }
                Field::Text(t) => {
                    self.storage_text.insert(key, t);
                }
            }
        }
    }

    /// The fields of the compound at `path` in storage `st`.
    fn compound(&self, st: &str, path: &str) -> Vec<(String, Field)> {
        let prefix = format!("{path}.");
        let mut out: Vec<(String, Field)> = self
            .storage
            .iter()
            .filter(|((s, p), _)| s == st && p.starts_with(&prefix))
            .map(|((_, p), v)| (p[prefix.len()..].to_string(), Field::Int(*v)))
            .collect();
        out.extend(
            self.storage_text
                .iter()
                .filter(|((s, p), _)| s == st && p.starts_with(&prefix))
                .map(|((_, p), v)| (p[prefix.len()..].to_string(), Field::Text(v.clone()))),
        );
        out
    }

    /// An entity's maximum health: what its data or a command set, else unlimited (the sim
    /// doesn't model each type's default).
    fn max_health(&self, e: usize) -> f64 {
        self.max_health.get(&e).copied().unwrap_or(f64::INFINITY)
    }

    /// An entity's maximum health as `attribute ... get` reads it: what its data or a command
    /// set, else the health it was made with (made at full health).
    fn max_health_got(&self, e: usize) -> f64 {
        self.max_health
            .get(&e)
            .copied()
            .unwrap_or_else(|| health_in(&self.kinds[e].1))
    }

    pub fn new(pack: &Datapack) -> Sim {
        let mut s = Sim::default();
        for (id, f) in pack.functions() {
            s.functions.insert(id.to_string(), f.lines().to_vec());
            if id.path == "sys/frames" {
                s.tick_fns.push(id.to_string());
            }
        }
        for (id, a) in pack.advancements() {
            s.advancements.insert(id.to_string(), a.clone());
        }
        for (id, t) in pack.loot_tables() {
            s.loot.insert(id.to_string(), t.clone());
        }
        s
    }

    /// A container at `at` holding `items` in slots 0, 1... (as realize filled it).
    pub fn add_container(&mut self, at: (i32, i32, i32), items: &[crate::world::ItemStack]) {
        let stacks = items
            .iter()
            .enumerate()
            .map(|(slot, it)| {
                let data = crate::nbt::Tag::Compound(crate::version::chunk::item_nbt(it)).to_snbt();
                Stack {
                    slot,
                    key: it.component.clone().unwrap_or_else(|| it.id.clone()),
                    count: i32::from(it.count),
                    src: it.source.clone(),
                    data,
                }
            })
            .collect();
        self.containers.insert(at, stacks);
    }

    /// The stacks of the container at `at`, by slot.
    pub fn container(&self, at: (i32, i32, i32)) -> Vec<Stack> {
        let mut v = self.containers.get(&at).cloned().unwrap_or_default();
        v.sort_by_key(|s| s.slot);
        v
    }

    /// A player takes the stack in `slot` of the container at `at` (it is gone from it).
    pub fn take_slot(&mut self, at: (i32, i32, i32), slot: usize) -> Option<Stack> {
        let c = self.containers.get_mut(&at)?;
        let i = c.iter().position(|s| s.slot == slot)?;
        Some(c.remove(i))
    }

    /// A player puts `count` of a plain item into the first free slot of the container.
    pub fn put(&mut self, at: (i32, i32, i32), id: &str, count: i32) {
        let c = self.containers.entry(at).or_default();
        if let Some(slot) = (0..CONTAINER_SLOTS).find(|i| !c.iter().any(|s| s.slot == *i)) {
            c.push(Stack {
                slot,
                key: id.to_string(),
                count,
                src: None,
                data: String::new(),
            });
        }
    }

    /// The stacks of container `at` matched by an `Items[{...}]` filter (by its source tag).
    fn matched(&mut self, at: (i32, i32, i32), filter: &str) -> Vec<&mut Stack> {
        let src = src_in(filter).unwrap_or_else(|| panic!("Items filter without src: {filter}"));
        self.containers
            .entry(at)
            .or_default()
            .iter_mut()
            .filter(|s| s.src.as_deref() == Some(&src))
            .collect()
    }

    pub fn join(&mut self, name: &str) -> usize {
        self.players.push((name.to_string(), BTreeSet::new()));
        self.inventories.push(Vec::new());
        self.players.len() - 1
    }

    /// A player runs `/trigger <obj> set <value>`: only if it was enabled for them, and it is
    /// disabled again (as the game does). Whether it ran.
    pub fn trigger(&mut self, player: usize, obj: &str, value: i32) -> bool {
        let h = self.players[player].0.clone();
        if !self.enabled.remove(&(h.clone(), obj.to_string())) {
            return false;
        }
        self.set(&h, obj, value);
        true
    }

    /// A player clicks the option labelled `label` in the latest dialog or chat line that
    /// offered it to them: runs its `/trigger <obj> set <v>`. Whether it ran.
    pub fn answer(&mut self, player: usize, label: &str) -> bool {
        let name = self.players[player].0.clone();
        let quoted = format!("\"{label}\"");
        let link = format!("[{label}]\"");
        let found = self.log.iter().rev().find_map(|l| {
            let rest = l.strip_prefix(&format!("{name}: "))?;
            let at = rest.find(&quoted).or_else(|| rest.find(&link))?;
            let after = &rest[at..];
            let t = after.find("trigger ")?;
            let w: Vec<&str> = after[t..].split([' ', '"']).collect();
            // trigger <obj> set <v>
            Some((w[1].to_string(), w[3].parse::<i32>().ok()?))
        });
        match found {
            Some((obj, v)) => self.trigger(player, &obj, v),
            None => false,
        }
    }

    /// A player leaves (their scores stay, as in the game).
    pub fn leave(&mut self, player: usize) {
        self.left.insert(player);
    }

    /// Adds an entity that is in the world from the start (as realize drew it).
    pub fn add_entity(&mut self, ty: &str, tags: &[String], data: &str) {
        self.push_entity(ty, tags.iter().cloned().collect(), data);
    }

    fn push_entity(&mut self, ty: &str, tags: BTreeSet<String>, data: &str) -> usize {
        let (own, riders) = match data.find("Passengers:[") {
            Some(i) => (&data[..i], &data[i + "Passengers:[".len()..]),
            None => (data, ""),
        };
        self.entities.push((tags, true));
        self.kinds.push((ty.to_string(), own.to_string()));
        self.health.push(health_in(own));
        self.vehicles.push(None);
        let v = self.entities.len() - 1;
        if let Some(m) = max_health_in(own) {
            self.max_health.insert(v, m);
        }
        // Each rider: `{id:"<type>",...,Tags:[...]}`.
        for part in riders.split("{id:\"").skip(1) {
            let id = &part[..part.find('"').unwrap_or(0)];
            let r = self.push_entity(id, tags_in(part), part);
            self.vehicles[r] = Some(v);
        }
        v
    }

    /// The first living entity carrying `tag`.
    pub fn tagged(&self, tag: &str) -> Option<usize> {
        (0..self.entities.len()).find(|&e| self.entities[e].1 && self.entities[e].0.contains(tag))
    }

    /// Every living entity carrying `tag`.
    pub fn all_tagged(&self, tag: &str) -> Vec<usize> {
        (0..self.entities.len())
            .filter(|&e| self.entities[e].1 && self.entities[e].0.contains(tag))
            .collect()
    }

    /// The data of every living entity of type `ty` (namespaced).
    pub fn living(&self, ty: &str) -> Vec<&str> {
        (0..self.entities.len())
            .filter(|&e| self.entities[e].1 && self.kinds[e].0 == ty)
            .map(|e| self.kinds[e].1.as_str())
            .collect()
    }

    fn summon(&mut self, ty: &str, data: &str) -> usize {
        let own = data.split("Passengers:[").next().unwrap_or("");
        self.push_entity(ty, tags_in(own), data)
    }

    /// Puts `n` of an item into a player's inventory (the first stack given is held).
    pub fn give(&mut self, player: usize, key: &str, n: i32) {
        self.inventories[player].push((key.to_string(), n));
        self.inventory_changed(player);
    }

    /// The game's `inventory_changed` advancement trigger: runs the datapack's
    /// `<ns>:sys/inventory` reward as the player, if it has one.
    pub fn inventory_changed(&mut self, player: usize) {
        let f = self
            .functions
            .keys()
            .find(|id| id.ends_with(":sys/inventory"))
            .cloned();
        if let Some(f) = f
            && !self.left.contains(&player)
        {
            self.run_fn(&f, Who::Player(player), false);
        }
    }

    /// How many of an item a player carries.
    pub fn count(&self, player: usize, key: &str) -> i32 {
        self.inventories[player]
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, n)| n)
            .sum()
    }

    /// `clear` on one player: removes up to `max` matching items (`0`: only counts).
    fn clear(&mut self, player: usize, key: &str, max: i32) -> i32 {
        if max == 0 {
            return self.count(player, key);
        }
        let mut taken = 0;
        for (k, n) in self.inventories[player].iter_mut() {
            if k == key && taken < max {
                let t = (*n).min(max - taken);
                *n -= t;
                taken += t;
            }
        }
        self.inventories[player].retain(|(_, n)| *n > 0);
        taken
    }

    pub fn score(&self, holder: &str, obj: &str) -> Option<i32> {
        self.scores
            .get(&(holder.to_string(), obj.to_string()))
            .copied()
    }

    /// Every score in `obj` whose holder ends with `suffix`, in holder order.
    pub fn scores_matching(&self, suffix: &str, obj: &str) -> Vec<(String, i32)> {
        self.scores
            .iter()
            .filter(|((h, o), _)| o == obj && h.ends_with(suffix))
            .map(|((h, _), v)| (h.clone(), *v))
            .collect()
    }

    pub fn set(&mut self, holder: &str, obj: &str, v: i32) {
        self.scores.insert((holder.to_string(), obj.to_string()), v);
    }

    /// Runs a function as `who` (a player index) or the server; its result.
    pub fn call(&mut self, id: &str, who: Option<usize>) -> Option<i32> {
        self.steps = 0;
        self.run_fn(id, who.into(), false)
    }

    /// Advances `n` ticks, running scheduled functions as they come due, then the tick
    /// functions.
    pub fn run_ticks(&mut self, n: u64) {
        for _ in 0..n {
            self.tick += 1;
            let due: Vec<String> = self
                .scheduled
                .iter()
                .filter(|(t, _)| *t <= self.tick)
                .map(|(_, f)| f.clone())
                .collect();
            self.scheduled.retain(|(t, _)| *t > self.tick);
            let mut cost = 0;
            for f in due {
                self.call(&f, None);
                cost += self.steps;
            }
            for f in self.tick_fns.clone() {
                self.call(&f, None);
                cost += self.steps;
            }
            self.tick_cost.push(cost);
        }
    }

    fn run_fn(&mut self, id: &str, who: Who, must_return: bool) -> Option<i32> {
        self.run_fn_with(id, who, must_return, None)
    }

    /// Runs a function; a macro function gets `args` (`$` lines use them, `$(name)`).
    fn run_fn_with(
        &mut self,
        id: &str,
        who: Who,
        must_return: bool,
        args: Option<&BTreeMap<String, String>>,
    ) -> Option<i32> {
        let lines = self
            .functions
            .get(id)
            .unwrap_or_else(|| panic!("no function {id}"))
            .clone();
        for l in &lines {
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let line = match l.strip_prefix('$') {
                Some(m) => {
                    let args =
                        args.unwrap_or_else(|| panic!("{id}: a macro line without arguments: {l}"));
                    let mut out = m.to_string();
                    while let Some(i) = out.find("$(") {
                        let j = out[i..].find(')').unwrap() + i;
                        let name = out[i + 2..j].to_string();
                        let v = args
                            .get(&name)
                            .unwrap_or_else(|| panic!("{id}: no macro argument {name}"));
                        out.replace_range(i..=j, v);
                    }
                    out
                }
                None => {
                    assert!(
                        !l.contains("$("),
                        "{id}: a macro argument outside a macro line: {l}"
                    );
                    l.clone()
                }
            };
            if let Flow::Return(v) = self.run(&line, who) {
                return Some(v);
            }
        }
        assert!(
            !must_return,
            "{id} ends without a `return` but is run by `return run function`"
        );
        None
    }

    /// What `@s` is as a score holder (none for the server).
    fn holder_of(&self, who: Who) -> Option<String> {
        match who {
            Who::Server => None,
            Who::Player(p) => Some(self.players[p].0.clone()),
            Who::Entity(e) => Some(format!("entity-{e}")),
        }
    }

    /// A score holder as written (`@s` is the executor).
    fn holder(&self, h: &str, who: Who) -> Option<String> {
        if h == "@s" {
            self.holder_of(who)
        } else {
            assert!(!h.starts_with('@'), "score holder selector {h}");
            Some(h.to_string())
        }
    }

    /// How `who` is called in the log.
    pub fn name_of(&self, who: Who) -> String {
        self.name(who)
    }

    fn name(&self, who: Who) -> String {
        match who {
            Who::Server => "server".into(),
            Who::Player(p) => self.players[p].0.clone(),
            Who::Entity(_) => "entity".into(),
        }
    }

    fn selector(&self, sel: &str, who: Who) -> Vec<Who> {
        let (base, args) = match sel.find('[') {
            Some(i) => (&sel[..i], &sel[i..]),
            None => (sel, ""),
        };
        let online = (0..self.players.len()).filter(|p| !self.left.contains(p));
        let mut v: Vec<Who> = match base {
            "@s" => vec![who],
            // "One random player": the first, so tests are repeatable.
            "@r" => online.take(1).map(Who::Player).collect(),
            "@a" => online.map(Who::Player).collect(),
            "@e" => {
                assert!(
                    args.contains("type=") || args.contains("tag="),
                    "@e without a type or tag: {sel}"
                );
                (0..self.entities.len())
                    .filter(|&e| self.entities[e].1 && !self.unloaded.contains(&e))
                    .map(Who::Entity)
                    .collect()
            }
            _ => panic!("selector {sel}"),
        };
        v.retain(|&w| w != Who::Server && self.matches_args(w, args));
        if args.contains("limit=1") {
            v.truncate(1);
        }
        v
    }

    fn tags(&self, w: Who) -> Option<&BTreeSet<String>> {
        match w {
            Who::Server => None,
            Who::Player(p) => Some(&self.players[p].1),
            Who::Entity(e) => Some(&self.entities[e].0),
        }
    }

    fn matches_args(&self, w: Who, args: &str) -> bool {
        let args = args.trim_start_matches('[').trim_end_matches(']');
        if let Who::Player(p) = w
            && let Some(at) = self.positions.get(&p)
            && !in_box(args, *at)
        {
            return false;
        }
        args.split(',').filter(|a| !a.is_empty()).all(|a| {
            let tags = self.tags(w);
            if let Some(t) = a.strip_prefix("tag=!") {
                !tags.is_some_and(|ts| ts.contains(t))
            } else if let Some(t) = a.strip_prefix("tag=") {
                tags.is_some_and(|ts| ts.contains(t))
            } else if let Some(s) = a.strip_prefix("scores={") {
                let (o, r) = s.trim_end_matches('}').split_once('=').unwrap();
                self.holder_of(w)
                    .and_then(|h| self.score(&h, o))
                    .is_some_and(|v| in_range(v, r))
            } else if let Some(t) = a.strip_prefix("type=") {
                match w {
                    Who::Player(_) => t == "minecraft:player",
                    Who::Entity(e) => self.kinds[e].0 == t,
                    Who::Server => false,
                }
            } else {
                true // positions, distance, limit
            }
        })
    }

    fn get(&self, h: &str, o: &str, who: Who) -> Option<i32> {
        self.score(&self.holder(h, who)?, o)
    }

    fn run(&mut self, line: &str, who: Who) -> Flow {
        self.steps += 1;
        assert!(
            self.steps < MAX_STEPS,
            "too many commands (a loop?), at: {line}"
        );
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["scoreboard", "objectives", "add", ..] => Flow::Next(Some(1)),
            ["scoreboard", "players", "enable", sel, o] => {
                for x in self.selector(sel, who) {
                    if let Some(h) = self.holder_of(x) {
                        self.enabled.insert((h, o.to_string()));
                    }
                }
                Flow::Next(Some(1))
            }
            ["scoreboard", "players", "set", h, o, v] => match self.holder(h, who) {
                Some(h) => {
                    self.set(&h, o, v.parse().unwrap());
                    Flow::Next(Some(1))
                }
                None => Flow::Next(None),
            },
            ["scoreboard", "players", op @ ("add" | "remove"), h, o, v] => {
                let Some(h) = self.holder(h, who) else {
                    return Flow::Next(None);
                };
                let v: i64 = v.parse().unwrap();
                let cur = i64::from(self.score(&h, o).unwrap_or(0));
                let n = if *op == "add" { cur + v } else { cur - v };
                self.set(&h, o, n as i32);
                Flow::Next(Some(n as i32))
            }
            ["scoreboard", "players", "reset", h, o] => {
                if let Some(h) = self.holder(h, who) {
                    self.scores.remove(&(h, o.to_string()));
                }
                Flow::Next(Some(1))
            }
            ["scoreboard", "players", "reset", h] => {
                if let Some(h) = self.holder(h, who) {
                    self.scores.retain(|(x, _), _| *x != h);
                }
                Flow::Next(Some(1))
            }
            ["scoreboard", "players", "operation", a, ao, op, b, bo] => {
                let (Some(a), Some(b)) = (self.holder(a, who), self.holder(b, who)) else {
                    return Flow::Next(None);
                };
                // Unset scores count as 0 [JAR: `performOperation` uses
                // `getOrCreatePlayerScore` for both].
                let y = self.score(&b, bo).unwrap_or(0);
                let x = self.score(&a, ao).unwrap_or(0);
                let r = match *op {
                    "=" => y,
                    "+=" => x.wrapping_add(y),
                    "-=" => x.wrapping_sub(y),
                    "*=" => x.wrapping_mul(y),
                    "/=" | "%=" if y == 0 => return Flow::Next(None),
                    "/=" => floor_div(x, y),
                    "%=" => floor_mod(x, y),
                    "<" => x.min(y),
                    ">" => x.max(y),
                    other => panic!("operation {other}"),
                };
                self.set(&a, ao, r);
                Flow::Next(Some(r))
            }
            ["function", id] => match self.run_fn(id, who, false) {
                Some(v) => Flow::Next(Some(v)),
                None => Flow::Next(Some(0)),
            },
            ["function", id, "with", "storage", st, path] => {
                let prefix = format!("{path}.");
                let mut args: BTreeMap<String, String> = self
                    .storage
                    .iter()
                    .filter(|((s, p), _)| s == st && p.starts_with(&prefix))
                    .map(|((_, p), v)| (p[prefix.len()..].to_string(), v.to_string()))
                    .collect();
                args.extend(
                    self.storage_text
                        .iter()
                        .filter(|((s, p), _)| s == st && p.starts_with(&prefix))
                        .map(|((_, p), v)| (p[prefix.len()..].to_string(), v.clone())),
                );
                match self.run_fn_with(id, who, false, Some(&args)) {
                    Some(v) => Flow::Next(Some(v)),
                    None => Flow::Next(Some(0)),
                }
            }
            ["loot", "insert", x, y, z, "loot", table] => {
                let at = (x.parse().unwrap(), y.parse().unwrap(), z.parse().unwrap());
                let json = self
                    .loot
                    .get(*table)
                    .unwrap_or_else(|| panic!("no loot table {table}"))
                    .replace("\\\"", "\"");
                let field = |k: &str| {
                    let i = json.find(&format!("\"{k}\":")).unwrap() + k.len() + 3;
                    json[i..]
                        .split([',', '}'])
                        .next()
                        .unwrap()
                        .trim_matches('"')
                        .to_string()
                };
                let id = field("name");
                let count: i32 = field("count").parse().unwrap();
                let c = self.containers.entry(at).or_default();
                match (0..CONTAINER_SLOTS).find(|i| !c.iter().any(|s| s.slot == *i)) {
                    Some(slot) => {
                        c.push(Stack {
                            slot,
                            key: item_key(&format!("{id}[{json}]")),
                            count,
                            src: src_in(&json),
                            data: json.clone(),
                        });
                        Flow::Next(Some(count))
                    }
                    None => Flow::Next(None),
                }
            }
            // A container's lock: noted by position.
            [
                "data",
                "modify",
                "block",
                x,
                y,
                z,
                "lock",
                "set",
                "value",
                ..,
            ] => {
                let at = (x.parse().unwrap(), y.parse().unwrap(), z.parse().unwrap());
                self.locked.insert(at);
                Flow::Next(Some(1))
            }
            ["data", "remove", "block", x, y, z, "lock"] => {
                let at = (x.parse().unwrap(), y.parse().unwrap(), z.parse().unwrap());
                let had = self.locked.remove(&at);
                Flow::Next(had.then_some(1))
            }
            ["data", "remove", "block", x, y, z, filter] if filter.starts_with("Items[") => {
                let at = (x.parse().unwrap(), y.parse().unwrap(), z.parse().unwrap());
                let src = src_in(filter).unwrap();
                let c = self.containers.entry(at).or_default();
                let before = c.len();
                c.retain(|s| s.src.as_deref() != Some(&src));
                let n = before - c.len();
                Flow::Next((n > 0).then_some(n as i32))
            }
            ["data", "modify", "block", x, y, z, path, "set", "value", ..]
                if path.starts_with("Items[") =>
            {
                let at = (x.parse().unwrap(), y.parse().unwrap(), z.parse().unwrap());
                let value = line.splitn(10, ' ').nth(9).unwrap().to_string();
                let field = path.rsplit("}].").next().unwrap().to_string();
                let hits = self.matched(at, path);
                let n = hits.len();
                for s in hits {
                    match field.as_str() {
                        "components" => s.data = value.clone(),
                        "count" => s.count = value.parse().unwrap(),
                        f => panic!("data modify block Items[...].{f}"),
                    }
                }
                Flow::Next((n > 0).then_some(n as i32))
            }
            ["return", v] => Flow::Return(v.parse().unwrap()),
            ["return", "run", ..] => {
                let rest = line.splitn(3, ' ').nth(2).unwrap();
                let must = rest.starts_with("function ") && !rest.contains(" with ");
                let r = if must {
                    let id = rest.trim_start_matches("function ");
                    self.run_fn(id, who, true)
                } else {
                    match self.run(rest, who) {
                        Flow::Next(r) => r,
                        Flow::Return(v) => Some(v),
                    }
                };
                Flow::Return(r.unwrap_or(0))
            }
            ["schedule", "function", id, t, mode @ ("append" | "replace")] => {
                let t: u64 = t.trim_end_matches('t').parse().unwrap();
                if *mode == "replace" {
                    self.scheduled.retain(|(_, f)| f != id);
                }
                self.scheduled.push((self.tick + t, id.to_string()));
                Flow::Next(Some(1))
            }
            ["time", "query", "gametime"] => Flow::Next(Some(self.tick as i32)),
            ["scoreboard", "players", "get", h, o] => Flow::Next(self.get(h, o, who)),
            ["data", "get", "entity", sel, "Health", scale @ ..] => {
                let scale: f64 = scale.first().map_or(1.0, |s| s.parse().unwrap());
                match self.selector(sel, who).first() {
                    Some(Who::Entity(e)) => {
                        Flow::Next(Some((self.health[*e] * scale).floor() as i32))
                    }
                    _ => Flow::Next(None),
                }
            }
            ["data", "merge", "entity", sel, ..] => {
                let data = line.splitn(5, ' ').nth(4).unwrap_or("").to_string();
                let hits = self.selector(sel, who);
                for x in &hits {
                    if let Who::Entity(e) = x {
                        self.kinds[*e].1.push_str(&data);
                    }
                }
                Flow::Next((!hits.is_empty()).then_some(1))
            }
            ["data", "modify", "storage", st, path, "set", "value", ..] => {
                let v = line.splitn(8, ' ').nth(7).unwrap();
                if v.trim() == "[]" {
                    self.storage_lists
                        .insert((st.to_string(), path.to_string()), Vec::new());
                } else {
                    self.set_compound(st, path, parse_compound(v));
                }
                Flow::Next(Some(1))
            }
            ["data", "modify", "storage", st, path, "append", "value", ..] => {
                let v = line.splitn(8, ' ').nth(7).unwrap();
                self.storage_lists
                    .entry((st.to_string(), path.to_string()))
                    .or_default()
                    .push(parse_compound(v));
                Flow::Next(Some(1))
            }
            [
                "data",
                "modify",
                "storage",
                st,
                path,
                op,
                "from",
                "storage",
                fs,
                from,
            ] => {
                let fields = match from.strip_suffix("[0]") {
                    Some(list) => self
                        .storage_lists
                        .get(&(fs.to_string(), list.to_string()))
                        .and_then(|l| l.first().cloned()),
                    None if *op == "set" => {
                        // A whole list.
                        let l = self
                            .storage_lists
                            .get(&(fs.to_string(), from.to_string()))
                            .cloned();
                        let ok = l.is_some();
                        if let Some(l) = l {
                            self.storage_lists
                                .insert((st.to_string(), path.to_string()), l);
                        }
                        return Flow::Next(ok.then_some(1));
                    }
                    None => Some(self.compound(fs, from)),
                };
                let Some(fields) = fields else {
                    return Flow::Next(None);
                };
                match *op {
                    "set" => self.set_compound(st, path, fields),
                    "append" => self
                        .storage_lists
                        .entry((st.to_string(), path.to_string()))
                        .or_default()
                        .push(fields),
                    o => panic!("data modify storage ... {o} from"),
                }
                Flow::Next(Some(1))
            }
            ["data", "remove", "storage", st, path] => {
                let list = path
                    .strip_suffix("[0]")
                    .unwrap_or_else(|| panic!("remove {path}"));
                match self
                    .storage_lists
                    .get_mut(&(st.to_string(), list.to_string()))
                {
                    Some(l) if !l.is_empty() => {
                        l.remove(0);
                        Flow::Next(Some(1))
                    }
                    _ => Flow::Next(None),
                }
            }
            ["setblock", x, y, z, block] | ["setblock", x, y, z, block, "strict"] => {
                let at = (x.parse().unwrap(), y.parse().unwrap(), z.parse().unwrap());
                self.blocks.insert(at, block.to_string());
                let who_name = self.name(who);
                self.log.push(format!("{who_name}: {line}"));
                Flow::Next(Some(1))
            }
            ["fill", x0, y0, z0, x1, y1, z1, block] => {
                let n = |a: &str| a.parse::<i32>().unwrap();
                let (a, b) = ((n(x0), n(y0), n(z0)), (n(x1), n(y1), n(z1)));
                for x in a.0.min(b.0)..=a.0.max(b.0) {
                    for y in a.1.min(b.1)..=a.1.max(b.1) {
                        for z in a.2.min(b.2)..=a.2.max(b.2) {
                            self.blocks.insert((x, y, z), block.to_string());
                        }
                    }
                }
                let who_name = self.name(who);
                self.log.push(format!("{who_name}: {line}"));
                Flow::Next(Some(1))
            }
            // The maximum health (the game keeps the health within it; `base reset` is 20
            // here, whatever the type's default).
            ["attribute", sel, "minecraft:max_health", rest @ ..] => {
                let who_name = self.name(who);
                self.log.push(format!("{who_name}: {line}"));
                let mut got = None;
                for x in self.selector(sel, who) {
                    let Who::Entity(e) = x else { continue };
                    match rest {
                        ["base", "set", v] => {
                            self.max_health.insert(e, v.parse().unwrap());
                        }
                        ["base", "reset"] => {
                            self.max_health.insert(e, 20.0);
                        }
                        ["get", scale] => {
                            let k: f64 = scale.parse().unwrap();
                            got = Some((self.max_health_got(e) * k).floor() as i32);
                            continue;
                        }
                        _ => panic!("sim: {line}"),
                    }
                    self.health[e] = self.health[e].min(self.max_health(e));
                }
                Flow::Next(got.or(Some(1)))
            }
            ["bossbar" | "effect" | "attribute" | "data" | "damage", ..] => {
                let who_name = self.name(who);
                self.log.push(format!("{who_name}: {line}"));
                Flow::Next(Some(1))
            }
            ["forceload", "add", _, _] => Flow::Next(Some(1)),
            ["kill", sel] if sel.starts_with("@e[") => {
                let n = self.selector(sel, who).len();
                for x in self.selector(sel, who) {
                    if let Who::Entity(e) = x {
                        self.entities[e].1 = false;
                    }
                }
                Flow::Next((n > 0).then_some(n as i32))
            }
            ["summon", ty, _, _, _, ..] => {
                let data = line.splitn(6, ' ').nth(5).unwrap_or("");
                self.summon(ty, data);
                Flow::Next(Some(1))
            }
            ["kill", "@s"] => match who {
                Who::Entity(e) => {
                    self.entities[e].1 = false;
                    Flow::Next(Some(1))
                }
                _ => panic!("kill @s as {who:?}"),
            },
            ["clear", sel, pred, max] => {
                let key = item_key(pred);
                let max: i32 = max.parse().unwrap();
                let ps = self.players_of(sel, who);
                let mut total = 0;
                for p in ps {
                    let n = self.clear(p, &key, max);
                    if max > 0 && n > 0 {
                        self.inventory_changed(p);
                    }
                    total += n;
                }
                // No player, or nothing matched: the command fails.
                Flow::Next((total > 0).then_some(total))
            }
            ["give", sel, .., count] => {
                let item = w[2..w.len() - 1].join(" ");
                let key = item_key(&item);
                let n: i32 = count.parse().unwrap();
                let ps = self.players_of(sel, who);
                let any = !ps.is_empty();
                for p in ps {
                    self.give(p, &key, n);
                }

                Flow::Next(any.then_some(1))
            }
            // On an entity (equipment): noted in its data, `item <slot>=<item>`.
            ["item", "replace", "entity", "@s", slot, "with", ..]
                if matches!(who, Who::Entity(_)) =>
            {
                let Who::Entity(e) = who else { unreachable!() };
                let item = w[6..].join(" ");
                self.kinds[e].1.push_str(&format!(" item {slot}={item}"));
                Flow::Next(Some(1))
            }
            ["item", "replace", "entity", sel, slot, "with", .., count] => {
                let item = w[6..w.len() - 1].join(" ");
                let key = item_key(&item);
                let n: i32 = count.parse().unwrap();
                let i = slot_index(slot).unwrap_or_else(|| panic!("slot {slot}"));
                let ps = self.players_of(sel, who);
                let any = !ps.is_empty();
                for p in ps {
                    let inv = &mut self.inventories[p];
                    match inv.get_mut(i) {
                        Some(st) => *st = (key.clone(), n),
                        None => inv.push((key.clone(), n)),
                    }
                }
                Flow::Next(any.then_some(1))
            }
            ["random", "value", r] => {
                let (lo, hi) = r.split_once("..").unwrap();
                let (lo, hi): (i32, i32) = (lo.parse().unwrap(), hi.parse().unwrap());
                let v = self.rolls.pop_front().map_or(lo, |v| v.clamp(lo, hi));
                Flow::Next(Some(v))
            }
            ["tag", sel, op, t] => {
                for x in self.selector(sel, who) {
                    let tags = match x {
                        Who::Player(p) => &mut self.players[p].1,
                        Who::Entity(e) => &mut self.entities[e].0,
                        Who::Server => continue,
                    };
                    if *op == "add" {
                        tags.insert(t.to_string());
                    } else {
                        tags.remove(*t);
                    }
                }
                Flow::Next(Some(1))
            }
            ["execute", ..] => self.execute(&line["execute ".len()..], who),
            [
                "tellraw" | "title" | "playsound" | "particle" | "spawnpoint" | "tp" | "rotate"
                | "dialog" | "advancement" | "place" | "setblock" | "fill",
                ..,
            ] => {
                let who_name = self.name(who);
                self.log.push(format!("{who_name}: {line}"));
                Flow::Next(Some(1))
            }
            _ => panic!("sim doesn't know: {line}"),
        }
    }

    /// The players a selector means (commands that only take players).
    fn players_of(&self, sel: &str, who: Who) -> Vec<usize> {
        self.selector(sel, who)
            .into_iter()
            .filter_map(|w| match w {
                Who::Player(p) => Some(p),
                _ => None,
            })
            .collect()
    }

    fn execute(&mut self, rest: &str, who: Who) -> Flow {
        let mut toks = rest.split(' ');
        let mut store: Option<(bool, String, String)> = None;
        // `store result entity <sel> <path> <type> <scale>`: the path (an entity's `Health`
        // sets its modelled health; any other path is noted in its data as `path=value`).
        let mut into_entity: Option<(String, String, f64)> = None;
        let mut into_storage: Option<(String, String)> = None;
        let mut into_block: Option<((i32, i32, i32), String)> = None;
        let mut whos: Vec<Who> = vec![who];
        let mut found: Option<usize> = None;
        loop {
            let Some(t) = toks.next() else {
                // No `run`: the conditions are the result (a last `if entity`: how many it
                // found, as in the game).
                let ok = !whos.is_empty();
                let n = if ok { found.unwrap_or(1) as i32 } else { 0 };
                if let Some((success, h, o)) = &store
                    && let Some(h) = self.holder(h, who)
                {
                    self.set(&h, o, if *success { i32::from(ok) } else { n });
                }
                return Flow::Next(ok.then_some(n));
            };
            found = None;
            match t {
                "if" | "unless" => {
                    let neg = t == "unless";
                    let kind = toks.next().unwrap();
                    let mut args: Vec<&str> = Vec::new();
                    match kind {
                        "score" => {
                            args.extend([toks.next().unwrap(), toks.next().unwrap()]);
                            let op = toks.next().unwrap();
                            args.push(op);
                            args.push(toks.next().unwrap());
                            if op != "matches" {
                                args.push(toks.next().unwrap());
                            }
                        }
                        "entity" => args.push(toks.next().unwrap()),
                        "loaded" => {
                            for _ in 0..3 {
                                args.push(toks.next().unwrap());
                            }
                        }
                        // Containers aren't modelled: `if items block ...` is false.
                        "items" if toks.clone().next() == Some("block") => {
                            for _ in 0..4 {
                                toks.next();
                            }
                            args.extend(["@s", "contents"]);
                            args.push(toks.next().unwrap());
                            args.push(toks.next().unwrap());
                        }
                        "items" => {
                            assert_eq!(toks.next(), Some("entity"));
                            args.push(toks.next().unwrap());
                            args.push(toks.next().unwrap());
                            args.push(toks.next().unwrap());
                        }
                        // `if block <x> <y> <z> <predicate>`: the blocks in [`Sim::blocks`].
                        "block" => {
                            for _ in 0..4 {
                                args.push(toks.next().unwrap());
                            }
                        }
                        // `if data entity <sel> <path>`: entity data isn't modelled (false).
                        "data" => {
                            for _ in 0..3 {
                                args.push(toks.next().unwrap());
                            }
                        }
                        k => panic!("execute if {k}"),
                    }
                    if kind == "entity" && !neg {
                        found = Some(whos.iter().map(|&w| self.selector(args[0], w).len()).sum());
                    }
                    whos.retain(|&w| self.condition(kind, &args, w) != neg);
                }
                "store" => {
                    let what = toks.next().unwrap();
                    match toks.next() {
                        Some("score") => {
                            let (h, o) = (toks.next().unwrap(), toks.next().unwrap());
                            store = Some((what == "success", h.to_string(), o.to_string()));
                        }
                        // A boss bar's value: not modelled.
                        Some("bossbar") => {
                            toks.next();
                            toks.next();
                        }
                        Some("entity") => {
                            let sel = toks.next().unwrap();
                            let path = toks.next().unwrap();
                            toks.next();
                            let scale: f64 = toks.next().unwrap().parse().unwrap();
                            into_entity = Some((sel.to_string(), path.to_string(), scale));
                        }
                        Some("storage") => {
                            let st = toks.next().unwrap();
                            let path = toks.next().unwrap();
                            toks.next();
                            toks.next();
                            into_storage = Some((st.to_string(), path.to_string()));
                        }
                        Some("block") => {
                            let at: (i32, i32, i32) = (
                                toks.next().unwrap().parse().unwrap(),
                                toks.next().unwrap().parse().unwrap(),
                                toks.next().unwrap().parse().unwrap(),
                            );
                            let path = toks.next().unwrap();
                            toks.next();
                            toks.next();
                            assert!(path.ends_with("}].count"), "store into block {path}");
                            into_block = Some((at, path.to_string()));
                        }
                        other => panic!("execute store {what} {other:?}"),
                    }
                }
                "as" => {
                    let sel = toks.next().unwrap();
                    whos = whos.iter().flat_map(|w| self.selector(sel, *w)).collect();
                }
                "on" => match toks.next() {
                    Some("attacker") => {
                        whos = whos
                            .iter()
                            .filter_map(|w| match w {
                                Who::Entity(e) => self.attackers.get(e).copied(),
                                _ => None,
                            })
                            .filter(|w| match w {
                                Who::Player(p) => !self.left.contains(p),
                                Who::Entity(e) => self.entities[*e].1,
                                Who::Server => false,
                            })
                            .collect();
                    }
                    Some("vehicle") => {
                        whos = whos
                            .iter()
                            .filter_map(|w| match w {
                                Who::Entity(e) => self.vehicles[*e]
                                    .filter(|&v| self.entities[v].1)
                                    .map(Who::Entity),
                                _ => None,
                            })
                            .collect();
                    }
                    Some("passengers") => {
                        whos = whos
                            .iter()
                            .flat_map(|w| {
                                (0..self.entities.len())
                                    .filter(|&r| {
                                        self.entities[r].1
                                            && matches!(w, Who::Entity(e) if self.vehicles[r] == Some(*e))
                                    })
                                    .map(Who::Entity)
                                    .collect::<Vec<_>>()
                            })
                            .collect();
                    }
                    other => panic!("execute on {other:?}"),
                },
                "at" | "in" | "align" => {
                    toks.next();
                }
                "positioned" => {
                    toks.next();
                    toks.next();
                    toks.next();
                }
                "summon" => {
                    assert_eq!(toks.next(), Some("minecraft:marker"));
                    whos = whos
                        .iter()
                        .map(|_| Who::Entity(self.summon("minecraft:marker", "")))
                        .collect();
                }
                "run" => {
                    let cmd: Vec<&str> = toks.collect();
                    let cmd = cmd.join(" ");
                    let mut last = None;
                    for w in whos.clone() {
                        let r = match self.run(&cmd, w) {
                            Flow::Return(v) => return Flow::Return(v),
                            Flow::Next(r) => r,
                        };
                        if let Some((st, path)) = &into_storage {
                            self.storage
                                .insert((st.clone(), path.clone()), r.unwrap_or(0));
                        }
                        if let Some((at, path)) = &into_block {
                            let v = r.unwrap_or(0);
                            for s in self.matched(*at, path) {
                                s.count = v;
                            }
                        }
                        if let Some((sel, path, scale)) = &into_entity {
                            let v = r.unwrap_or(0);
                            for t in self.selector(sel, w) {
                                if let Who::Entity(e) = t {
                                    if path == "Health" {
                                        self.health[e] =
                                            (f64::from(v) * scale).min(self.max_health(e));
                                    } else {
                                        self.kinds[e].1.push_str(&format!("{path}={v};"));
                                        if path.contains("max_health") {
                                            self.max_health.insert(e, f64::from(v));
                                        }
                                    }
                                }
                            }
                        }
                        if let Some((success, h, o)) = &store
                            && let Some(h) = self.holder(h, w)
                        {
                            let v = if *success {
                                i32::from(r.is_some())
                            } else {
                                r.unwrap_or(0)
                            };
                            self.set(&h, o, v);
                        }
                        last = r;
                    }
                    return Flow::Next(last);
                }
                other => panic!("execute {other}"),
            }
        }
    }

    /// One `execute if` condition for one context.
    fn condition(&self, kind: &str, args: &[&str], who: Who) -> bool {
        match kind {
            "score" => {
                let x = self.get(args[0], args[1], who);
                if args[2] == "matches" {
                    x.is_some_and(|x| in_range(x, args[3]))
                } else {
                    match (x, self.get(args[3], args[4], who)) {
                        (Some(x), Some(y)) => match args[2] {
                            "<" => x < y,
                            "<=" => x <= y,
                            "=" => x == y,
                            ">" => x > y,
                            ">=" => x >= y,
                            o => panic!("compare {o}"),
                        },
                        _ => false,
                    }
                }
            }
            "entity" => !self.selector(args[0], who).is_empty(),
            // Every chunk is loaded in tests unless one says otherwise.
            "loaded" => {
                let c = |s: &str| s.parse::<i32>().unwrap().div_euclid(16);
                !self.unloaded_chunks.contains(&(c(args[0]), c(args[2])))
            }
            // `if data storage <s> <path>`: a list's first element, or a compound's field.
            "data" if args[0] == "storage" => {
                let (st, path) = (args[1].to_string(), args[2].to_string());
                match path.strip_suffix("[0]") {
                    Some(list) => self
                        .storage_lists
                        .get(&(st, list.to_string()))
                        .is_some_and(|l| !l.is_empty()),
                    None => {
                        self.storage.contains_key(&(st.clone(), path.clone()))
                            || self.storage_text.contains_key(&(st, path))
                    }
                }
            }
            "data" => false,
            "block" => match [args[0], args[1], args[2]].map(|a| a.parse::<i32>()) {
                [Ok(x), Ok(y), Ok(z)] => self
                    .blocks
                    .get(&(x, y, z))
                    .is_some_and(|b| block_matches(b, args[3])),
                // A block at a place known only at runtime isn't modelled.
                _ => false,
            },
            "items" => {
                let key = item_key(args[2]);
                let Some(i) = slot_index(args[1]) else {
                    return false;
                };
                self.players_of(args[0], who).into_iter().any(|p| {
                    self.inventories[p]
                        .get(i)
                        .is_some_and(|(k, _)| key == "*" || *k == key)
                })
            }
            k => panic!("execute if {k}"),
        }
    }
}

/// The tags in entity data: `Tags:["a","b"]` (the first list).
fn tags_in(data: &str) -> BTreeSet<String> {
    let mut tags = BTreeSet::new();
    if let Some(i) = data.find("Tags:[") {
        let rest = &data[i + "Tags:[".len()..];
        let list = &rest[..rest.find(']').unwrap_or(rest.len())];
        for t in list.split(',') {
            let t = t.trim().trim_matches('"');
            if !t.is_empty() {
                tags.insert(t.to_string());
            }
        }
    }
    tags
}

/// `Health:<n>f` in entity data (20, a player's, if none).
fn health_in(data: &str) -> f64 {
    data.find("Health:")
        .and_then(|i| {
            let rest = &data[i + "Health:".len()..];
            let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))?;
            rest[..end].parse().ok()
        })
        .unwrap_or(20.0)
}

/// The base of `minecraft:max_health` in entity data's `attributes`, if written.
fn max_health_in(data: &str) -> Option<f64> {
    let key = "id:\"minecraft:max_health\",base:";
    let i = data.find(key)?;
    let rest = &data[i + key.len()..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))?;
    rest[..end].parse().ok()
}

/// The item an item predicate or item argument means: the component name in its
/// `custom_data` (`*[minecraft:custom_data~{rml:{item:"x"}}]`, `id[...custom_data={rml:{item:
/// "x"}}]`; `x(spent)` for a usable item's spent copy, whose data says `spent:1b` before
/// its `use_remainder`), else the id before `[` (a vanilla item).
pub fn item_key(s: &str) -> String {
    if let Some(i) = s.find("item:\"") {
        let rest = &s[i + 6..];
        let name = &rest[..rest.find('"').unwrap()];
        // A usable item's spent copy (the predicate or argument names it).
        let data = &rest[..rest.find('}').unwrap_or(rest.len())];
        return if data.contains("spent:1b") {
            format!("{name}(spent)")
        } else {
            name.to_string()
        };
    }
    s.split('[').next().unwrap().to_string()
}

/// Which stack of the modelled inventory a slot is: the first is in the main hand
/// (`weapon.*` means it too), `hotbar.<n>` the n-th. The off hand and an item entity's
/// `contents`, the cursor and the ender chest hold nothing here.
fn slot_index(slot: &str) -> Option<usize> {
    match slot {
        "weapon.*" | "weapon.mainhand" => Some(0),
        "weapon.offhand" | "contents" | "player.cursor" => None,
        s if s.starts_with("enderchest.") => None,
        s => Some(
            s.strip_prefix("hotbar.")
                .and_then(|n| n.parse().ok())
                .unwrap_or_else(|| panic!("slot {s} isn't modelled")),
        ),
    }
}

fn in_range(x: i32, r: &str) -> bool {
    match r.split_once("..") {
        None => x == r.parse::<i32>().unwrap(),
        Some((lo, hi)) => {
            (lo.is_empty() || x >= lo.parse::<i32>().unwrap())
                && (hi.is_empty() || x <= hi.parse::<i32>().unwrap())
        }
    }
}

/// Java's `Math.floorDiv` / `Math.floorMod` on ints (what scoreboard `/=` and `%=` do;
/// `MIN / -1` wraps to `MIN`).
fn floor_div(x: i32, y: i32) -> i32 {
    i64::from(x).div_euclid(i64::from(y)) as i32
        - i32::from(y < 0 && i64::from(x).rem_euclid(i64::from(y)) != 0)
}

fn floor_mod(x: i32, y: i32) -> i32 {
    (i64::from(x) - i64::from(y) * i64::from(floor_div(x, y))) as i32
}

impl Sim {
    /// The chat lines (`tellraw`) and titles logged so far, as plain text with the scores
    /// they show *now* (check right after the command ran): `who: text`.
    pub fn said(&self) -> Vec<String> {
        self.log
            .iter()
            .filter_map(|l| {
                let (who, cmd) = l.split_once(": ")?;
                let w: Vec<&str> = cmd.splitn(3, ' ').collect();
                let comp = match w.as_slice() {
                    ["tellraw", _, c] => *c,
                    ["title", _, rest] => rest.split_once(' ')?.1,
                    _ => return None,
                };
                Some(format!("{who}: {}", self.render(comp)))
            })
            .collect()
    }

    /// A text component (the subset the compiler writes) as plain text.
    pub fn render(&self, comp: &str) -> String {
        let mut p = Json {
            s: comp.as_bytes(),
            i: 0,
        };
        let v = p.value();
        let mut out = String::new();
        self.render_value(&v, &mut out);
        out
    }

    fn render_value(&self, v: &JsonV, out: &mut String) {
        match v {
            JsonV::Str(s) => out.push_str(s),
            JsonV::List(xs) => xs.iter().for_each(|x| self.render_value(x, out)),
            JsonV::Obj(kv) => {
                let get = |k: &str| kv.iter().find(|(a, _)| a == k).map(|(_, v)| v);
                if let Some(JsonV::Str(t)) = get("text") {
                    out.push_str(t);
                } else if let Some(JsonV::Obj(s)) = get("score") {
                    let f = |k: &str| match s.iter().find(|(a, _)| a == k) {
                        Some((_, JsonV::Str(x))) => x.clone(),
                        _ => String::new(),
                    };
                    let v = self.score(&f("name"), &f("objective")).unwrap_or(0);
                    out.push_str(&v.to_string());
                }
            }
        }
    }
}

enum JsonV {
    Str(String),
    List(Vec<JsonV>),
    Obj(Vec<(String, JsonV)>),
}

struct Json<'s> {
    s: &'s [u8],
    i: usize,
}

impl Json<'_> {
    fn peek(&self) -> u8 {
        self.s[self.i]
    }

    fn value(&mut self) -> JsonV {
        match self.peek() {
            b'"' => JsonV::Str(self.string()),
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                while self.peek() != b']' {
                    v.push(self.value());
                    if self.peek() == b',' {
                        self.i += 1;
                    }
                }
                self.i += 1;
                JsonV::List(v)
            }
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                while self.peek() != b'}' {
                    let k = self.string();
                    assert_eq!(self.peek(), b':');
                    self.i += 1;
                    v.push((k, self.value()));
                    if self.peek() == b',' {
                        self.i += 1;
                    }
                }
                self.i += 1;
                JsonV::Obj(v)
            }
            // `"bold":true`: a bare word, kept as text (only `text` and `score` are shown).
            c if c.is_ascii_alphabetic() => {
                let start = self.i;
                while self.peek().is_ascii_alphanumeric() {
                    self.i += 1;
                }
                JsonV::Str(String::from_utf8_lossy(&self.s[start..self.i]).into_owned())
            }
            c => panic!("text component: unexpected {}", c as char),
        }
    }

    fn string(&mut self) -> String {
        assert_eq!(self.peek(), b'"');
        self.i += 1;
        let mut out = Vec::new();
        while self.peek() != b'"' {
            if self.peek() == b'\\' {
                self.i += 1;
                out.push(match self.peek() {
                    b'n' => b'\n',
                    c => c,
                });
            } else {
                out.push(self.peek());
            }
            self.i += 1;
        }
        self.i += 1;
        String::from_utf8(out).unwrap()
    }
}
