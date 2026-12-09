//! Chunk NBT for 26.4: how the version-neutral world model is serialized.
//!
//! Sources: research doc section 5 ([JAR `SerializableChunkData`], [SERVER] loads) and chunks
//! saved by the 26.3 and 26.4 servers. Choices:
//! - every section bottom to top is written (as vanilla does), untouched ones as plain air;
//! - palette entries are `{id, properties?}` compounds (26.3 renamed `Name`/`Properties`);
//! - biomes per block (26.4): the world model's 4x4x4 cells are written out to their blocks;
//!   no `noise_biomes` (the game keeps those only for chunks still being generated) [JAR];
//! - no light data, `isLightOn:0b`: the game lights the chunk on load [SERVER];
//! - no `Heightmaps`: on load the game computes every heightmap the chunk status needs that is
//!   missing from the file (`SerializableChunkData.read` -> `Heightmap.primeHeightmaps` for
//!   `status.heightmapsAfter()` minus the saved ones) [JAR], so they are always exact;
//! - no ticks, `PostProcessing`, `structures`: optional [SERVER].

use crate::nbt::{Compound, Tag};
use crate::world::BiomeId;
use crate::world::grid::{BIOME_CELLS, Chunk, SECTION_VOLUME, Section, World};
use crate::world::things::{BlockEntity, Entity, ItemStack, Offer, SignSide};
use crate::world::{BlockPos, ChunkPos, WorldError};

use super::{DATA_VERSION, OVERWORLD_MIN_Y};

/// Root key of the chunk status (`Status` until 26.3) [JAR 26.4 `SerializableChunkData`].
const STATUS_KEY: &str = "status";
const STATUS_FULL: &str = "minecraft:full";
/// Block state palette keys (26.3; `Name`/`Properties` until 26.2).
const PALETTE_ID: &str = "id";
const PALETTE_PROPERTIES: &str = "properties";
/// Block palettes use at least 4 bits per entry; biome palettes have no minimum (1 to 4 bits
/// linear, 5 to 8 hashed, then global) [JAR 26.4 `Strategy.createForBiomes`].
const MIN_BLOCK_BITS: u32 = 4;

/// A section's biomes as the game stores them since 26.4: one per block, in the blocks' order
/// (`y * 256 + z * 16 + x`) [JAR 26.4 `Strategy.createForBiomes`: 4 bits per axis, `getIndex`].
/// The world model keeps a biome per 4x4x4 cell; each cell covers its 64 blocks. A section of
/// one biome stays a single entry (a palette without `data`).
fn block_biomes(cells: &[BiomeId; BIOME_CELLS]) -> Vec<BiomeId> {
    if cells.iter().all(|&b| b == cells[0]) {
        return vec![cells[0]];
    }
    (0..SECTION_VOLUME)
        .map(|i| {
            let (x, y, z) = (i & 15, i >> 8, (i >> 4) & 15);
            cells[((y >> 2) << 4) | ((z >> 2) << 2) | (x >> 2)]
        })
        .collect()
}

/// Bits to index a palette of `len` entries: `ceil(log2(len))`, 0 for a single entry.
fn index_bits(len: usize) -> u32 {
    if len <= 1 {
        0
    } else {
        usize::BITS - (len - 1).leading_zeros()
    }
}

/// Pack `values` low bits first, `bits` each, never spanning two longs (format since 1.16).
fn pack_bits(values: &[u16], bits: u32) -> Vec<i64> {
    let per_long = (64 / bits) as usize;
    let mut out = vec![0u64; values.len().div_ceil(per_long)];
    for (i, &v) in values.iter().enumerate() {
        out[i / per_long] |= u64::from(v) << ((i % per_long) as u32 * bits);
    }
    out.into_iter().map(|v| v as i64).collect()
}

/// A paletted container `{palette, data?}` from global ids, palette in first-seen order.
fn paletted<G: Copy + Eq>(globals: &[G], min_bits: u32, entry: impl Fn(G) -> Tag) -> Compound {
    let mut palette: Vec<G> = Vec::new();
    let mut local = Vec::with_capacity(globals.len());
    for &g in globals {
        let i = match palette.iter().position(|&p| p == g) {
            Some(i) => i,
            None => {
                palette.push(g);
                palette.len() - 1
            }
        };
        local.push(i as u16);
    }
    let mut c = Compound::new().with(
        "palette",
        Tag::List(palette.iter().map(|&g| entry(g)).collect()),
    );
    if palette.len() > 1 {
        let bits = index_bits(palette.len()).max(min_bits);
        c.insert("data", Tag::LongArray(pack_bits(&local, bits)));
    }
    c
}

fn palette_entry(world: &World, id: crate::world::BlockId) -> Tag {
    state_tag(world.block_state(id))
}

/// A block state as a palette entry (`{id, properties?}`), for chunks and structure templates.
pub(crate) fn state_tag(state: &crate::world::BlockState) -> Tag {
    let mut c = Compound::new().with(PALETTE_ID, state.id());
    if !state.properties().is_empty() {
        let mut props = Compound::new();
        for (k, v) in state.properties() {
            props.insert(k, v.as_str());
        }
        c.insert(PALETTE_PROPERTIES, props);
    }
    c.into()
}

fn section_nbt(world: &World, y: i8, section: Option<&Section>) -> Compound {
    let air = [crate::world::BlockId::AIR; 1];
    let (blocks, biomes): (&[_], Vec<BiomeId>) = match section {
        Some(s) => (s.blocks(), block_biomes(s.biomes())),
        None => (&air, vec![BiomeId(0)]),
    };
    debug_assert!(blocks.len() == 1 || blocks.len() == SECTION_VOLUME);
    debug_assert!(biomes.len() == 1 || biomes.len() == SECTION_VOLUME);
    Compound::new()
        .with("Y", y)
        .with(
            "block_states",
            paletted(blocks, MIN_BLOCK_BITS, |id| palette_entry(world, id)),
        )
        .with(
            "biomes",
            paletted(&biomes, 0, |b| Tag::from(world.biome_name(b))),
        )
}

/// A text component holding plain text. In 26.x NBT a string tag is a literal text component.
fn text(s: &str) -> Tag {
    Tag::String(s.to_string())
}

/// Styled text as an NBT text component: a string tag when it has no style, else
/// `{text:"",extra:[{text:..,color:..,bold:1b,..},..]}` (every extra a compound, since an NBT
/// list holds one tag type) [JAR `ComponentSerialization`: the same codec as JSON, with NBT
/// ops; `Style$Serializer` keys; `extra` children inherit nothing from the empty root].
pub fn rich_text(r: &[crate::syntax::rich::Rich]) -> Tag {
    use crate::syntax::rich::{Rich, Style, runs};
    if let [Rich::Text(t)] = r {
        return text(t);
    }
    if r.is_empty() {
        return text("");
    }
    let extra: Vec<Tag> = runs(r, &Style::default())
        .into_iter()
        .map(|(t, st)| Tag::Compound(styled_run(&t, &st)))
        .collect();
    Tag::Compound(
        Compound::new()
            .with("text", "")
            .with("extra", Tag::List(extra)),
    )
}

/// Several texts (a sign's lines, lore, a book's pages) as an NBT list of components. A list
/// holds one tag type: where any of them is styled (a compound), the plain ones are written
/// `{text:"..."}` too.
fn rich_list<'a>(texts: impl IntoIterator<Item = &'a Vec<crate::syntax::rich::Rich>>) -> Tag {
    let tags: Vec<Tag> = texts.into_iter().map(|r| rich_text(r)).collect();
    if tags.iter().all(|t| matches!(t, Tag::String(_))) {
        return Tag::List(tags);
    }
    Tag::List(
        tags.into_iter()
            .map(|t| match t {
                Tag::String(_) => Tag::Compound(Compound::new().with("text", t)),
                t => t,
            })
            .collect(),
    )
}

/// One run of styled text as an NBT compound.
fn styled_run(t: &str, st: &crate::syntax::rich::Style) -> Compound {
    use super::text_style as ts;
    let mut c = Compound::new().with("text", t);
    if let Some(col) = st.color {
        c.insert(ts::COLOR, col);
    }
    for (on, key) in ts::flags(st) {
        if on {
            c.insert(key, true);
        }
    }
    if let Some(h) = &st.hover {
        c.insert(
            ts::HOVER_EVENT,
            Compound::new()
                .with(ts::ACTION, ts::SHOW_TEXT)
                .with(ts::HOVER_VALUE, rich_text(h)),
        );
    }
    if let Some(k) = &st.click {
        let (action, key, v) = ts::click(k);
        c.insert(
            ts::CLICK_EVENT,
            Compound::new().with(ts::ACTION, action).with(key, v),
        );
    }
    c
}

/// The key under `minecraft:custom_data` that holds our data, and the field naming an item
/// component: an item component's stacks carry `{rml:{item:"<component>"}}`
/// (docs/SCRIPT.md, "Items").
pub const DATA_KEY: &str = "rml";
pub const ITEM_FIELD: &str = "item";

/// The `custom_data` of an item component's stacks: `{rml:{item:"<name>"}}`.
pub fn item_identity(component: &str) -> Compound {
    Compound::new().with(DATA_KEY, Compound::new().with(ITEM_FIELD, component))
}

/// The field marking a bound item's stacks (`{rml:{item:"x",bound:1b}}`) and the spent copy
/// a usable item leaves (`spent:1b`).
pub const BOUND_FIELD: &str = "bound";
pub const SPENT_FIELD: &str = "spent";
/// The field saying which instance of its item component a stack came from
/// (`{rml:{item:"x",inst:"<id>"}}`), so an item event runs that instance's handler
/// (docs/SCRIPT.md, "Which instance a stack came from").
pub const INSTANCE_FIELD: &str = "inst";
/// The field naming the element of a reactive container a stack comes from
/// (`{rml:{src:"<element path>"}}`; docs/SCRIPT.md, "Containers").
pub const SOURCE_FIELD: &str = "src";

/// The `custom_data` marking a reactive container's stacks of one element (for matching).
pub fn source_data(src: &str) -> Compound {
    Compound::new().with(DATA_KEY, Compound::new().with(SOURCE_FIELD, src))
}

/// A stack's `custom_data`: its identity, and the bound and spent marks.
fn item_data(item: &ItemStack) -> Option<Compound> {
    let mut rml = Compound::new();
    if let Some(c) = &item.component {
        rml.insert(ITEM_FIELD, c.as_str());
    }
    if let Some(i) = &item.instance {
        rml.insert(INSTANCE_FIELD, i.as_str());
    }
    if item.bound {
        rml.insert(BOUND_FIELD, true);
    }
    if item.spent {
        rml.insert(SPENT_FIELD, true);
    }
    if let Some(s) = &item.source {
        rml.insert(SOURCE_FIELD, s.as_str());
    }
    (!rml.is_empty()).then(|| Compound::new().with(DATA_KEY, rml))
}

/// How a usable item is used (minecraft-tech.md §22): consumed at once, with no animation,
/// sound or particles, which fires `minecraft:consume_item` [JAR `Consumable`:
/// `consume_seconds`, `animation`, `sound`, `has_consume_particles`]. No `sound` means none:
/// since 26.4 it is an optional field without a default [JAR 26.4 `Consumable.CODEC`,
/// `emitParticlesAndSounds`] (26.3 needed `minecraft:intentionally_empty`, which 26.4 removed).
fn instant_consumable() -> Compound {
    Compound::new()
        .with("consume_seconds", 0.0f32)
        .with("animation", "none")
        .with("has_consume_particles", false)
}

/// The cooldown group of a usable item component (its own, so a held right-click runs it at
/// most once a second) [JAR `UseCooldown` `seconds`, `cooldown_group`].
fn use_cooldown_group(component: &str) -> String {
    format!("rml:{component}")
}

/// The component carrying a usable item component's cooldown.
const USE_COOLDOWN: &str = "minecraft:use_cooldown";

/// A usable item component's cooldown: the same on every stack of the type, and on no other.
fn use_cooldown(component: &str) -> Compound {
    Compound::new()
        .with("seconds", 1.0f32)
        .with("cooldown_group", use_cooldown_group(component))
}

/// An item stack's data components (26.3 names): `item_name`, `lore`, and `custom_data`
/// carrying its identity. Shared by chunk NBT and command item arguments, so a chest's item
/// and a `give`n one are the same [SERVER: chest items; `give` loads, minecraft-tech.md §18].
pub fn item_components(item: &ItemStack) -> Compound {
    let mut components = Compound::new();
    // `item_name`, not `custom_name`: the item's own name, shown like a vanilla item's (not
    // italic) [JAR `DataComponents.ITEM_NAME`; minecraft-tech.md §22].
    if let Some(name) = &item.name {
        components.insert("minecraft:item_name", rich_text(name));
    }
    if !item.lore.is_empty() {
        components.insert("minecraft:lore", rich_list(&item.lore));
    }
    if let Some(d) = item_data(item) {
        components.insert("minecraft:custom_data", d);
    }
    if let Some(r) = &item.rarity {
        components.insert("minecraft:rarity", r.as_str());
    }
    if item.glint {
        components.insert("minecraft:enchantment_glint_override", true);
    }
    if let Some(n) = item.max_stack {
        components.insert("minecraft:max_stack_size", i32::from(n.clamp(1, 99)));
    }
    if let Some(b) = &item.book {
        components.insert("minecraft:written_book_content", book_content(b));
    }
    // A usable item component (docs/SCRIPT.md, "Using items"): instantly consumed, leaving its
    // spent copy (`use_remainder` holds an `ItemStackTemplate` `{id, count, components}`), at
    // most once a second, and never enchanted (a book would turn into an enchanted book).
    if item.usable
        && !item.spent
        && let Some(c) = &item.component
    {
        components.insert("minecraft:consumable", instant_consumable());
        components.insert(USE_COOLDOWN, use_cooldown(c));
        let mut spent = item.clone();
        spent.spent = true;
        spent.count = 1;
        components.insert(
            "minecraft:use_remainder",
            Compound::new()
                .with("id", item.id.as_str())
                .with("components", item_components(&spent)),
        );
    }
    if item.usable {
        components.insert("!minecraft:enchantable", Compound::new());
    }
    // A removed default component: `"!minecraft:consumable":{}` in NBT,
    // `[!minecraft:consumable]` in an item argument [JAR `DataComponentPatch`: the `!` prefix,
    // a unit value]. Only those the base item has.
    for c in use_components(&item.id) {
        let ours = item.usable && matches!(c, "consumable" | "use_remainder" | "use_cooldown");
        let off = !ours
            && ((item.no_consume && CONSUME_COMPONENTS.contains(&c))
                || (item.no_equip && EQUIP_COMPONENTS.contains(&c)));
        if off {
            components.insert(&format!("!minecraft:{c}"), Compound::new());
        }
    }
    components
}

/// The longest written book title the game accepts [JAR `WrittenBookContent` codec:
/// `Codec.string(0, 32)` for `title`]. Longer titles are cut (the item's name still shows the
/// whole title when it has one).
pub const BOOK_TITLE_MAX: usize = 32;

/// `minecraft:written_book_content` in 26.3 [JAR `WrittenBookContent`: `title` (a filterable
/// string, written plain), `author` (required), `generation` (0..3, default 0), `pages` (a
/// list of filterable text components; a string tag is a literal text component),
/// `resolved` (default false)].
fn book_content(b: &crate::world::Book) -> Compound {
    let title: String = b.title.chars().take(BOOK_TITLE_MAX).collect();
    Compound::new()
        .with("title", title)
        .with("author", b.author.as_str())
        .with("pages", rich_list(&b.pages))
}

/// What makes an item edible or drinkable: `consumable` (the eat/drink action: `Item.use`
/// starts from it), `food` (hunger), `use_remainder` (the empty bottle) [JAR `DataComponents`].
pub const CONSUME_COMPONENTS: [&str; 3] = ["consumable", "food", "use_remainder"];

/// What makes an item wearable by right-click or in an armour slot: `equippable`, and `glider`
/// (an elytra glides only while worn) [JAR `DataComponents`].
pub const EQUIP_COMPONENTS: [&str; 2] = ["equippable", "glider"];

/// The 26.4 items whose default components give them a use, with those components, from the
/// data generator's item component reports (`scripts/gen-registries.sh`).
const ITEM_USES: &str = version_data!("item_uses.txt");

/// The default components that make using item `id` (`minecraft:honey_bottle`) do something:
/// drink, eat, equip, glide, block, play, charge ([`ITEM_USES`]). Behaviour built into an
/// item's class (throwing a pearl, shooting a bow, emptying a bucket) isn't a component and
/// can't be removed this way.
pub fn use_components(id: &str) -> Vec<&'static str> {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    ITEM_USES
        .lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| {
            let mut w = l.split(' ');
            (w.next() == Some(name)).then(|| w.collect())
        })
        .unwrap_or_default()
}

/// An item stack in 26.3 NBT: `{id, count, components?}` (+ `Slot` in containers) [SERVER].
pub fn item_nbt(item: &ItemStack) -> Compound {
    let mut c = Compound::new()
        .with("id", item.id.as_str())
        .with("count", i32::from(item.count));
    let components = item_components(item);
    if !components.is_empty() {
        c.insert("components", components);
    }
    c
}

/// The block entity type for a block, and how many container slots it has (0 for signs).
/// Which block entity a block (namespaced id, `minecraft:chest`) carries: `Some(n)` with
/// `n > 0` item slots for a container, `Some(0)` for a sign, `None` for blocks without one
/// that the compiler fills in.
pub fn block_entity_slots(block_id: &str) -> Option<u8> {
    block_entity_type(block_id).map(|(_, slots)| slots)
}

/// The block entity type of a block that needs one but holds nothing we write (beds, bells,
/// campfires, lecterns, furnaces, banners...): [`BlockEntity::Plain`]. Type ids from the 26.4
/// `block_entity_type` registry (UNVERIFIED in-game for each block; the smoke test loads them).
///
/// Beds have no block entity in 26.3 (the registry has no `bed`; the server rejects one), so
/// they are plain blocks. Every type returned here is checked against the generated registry
/// list (`data/26.4/block_entities.txt`) by a test.
pub fn plain_block_entity(block_id: &str) -> Option<&'static str> {
    let name = block_id.strip_prefix("minecraft:").unwrap_or(block_id);
    let name = name.split('[').next().unwrap_or(name);
    Some(match name {
        "bell" => "minecraft:bell",
        "campfire" | "soul_campfire" => "minecraft:campfire",
        "lectern" => "minecraft:lectern",
        "enchanting_table" => "minecraft:enchanting_table",
        "furnace" => "minecraft:furnace",
        "smoker" => "minecraft:smoker",
        "blast_furnace" => "minecraft:blast_furnace",
        "decorated_pot" => "minecraft:decorated_pot",
        "ender_chest" => "minecraft:ender_chest",
        n if n.ends_with("_banner") => "minecraft:banner",
        _ => return None,
    })
}

/// The 26.4 `block_entity_type` registry (without the namespace), from the server jar's data
/// generator (`scripts/gen-registries.sh`).
const BLOCK_ENTITY_TYPES: &str = version_data!("block_entities.txt");

/// Whether `id` (`minecraft:bell`) is a 26.4 block entity type.
pub fn is_block_entity_type(id: &str) -> bool {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    BLOCK_ENTITY_TYPES.lines().any(|l| l == name)
}

fn block_entity_type(block_id: &str) -> Option<(&'static str, u8)> {
    let name = block_id.strip_prefix("minecraft:")?;
    Some(match name {
        "chest" => ("minecraft:chest", 27),
        "trapped_chest" => ("minecraft:trapped_chest", 27),
        "barrel" => ("minecraft:barrel", 27),
        "hopper" => ("minecraft:hopper", 5),
        "dispenser" => ("minecraft:dispenser", 9),
        "dropper" => ("minecraft:dropper", 9),
        n if n == "shulker_box" || n.ends_with("_shulker_box") => ("minecraft:shulker_box", 27),
        n if n.ends_with("_hanging_sign") => ("minecraft:hanging_sign", 0),
        n if n.ends_with("_sign") => ("minecraft:sign", 0),
        _ => return None,
    })
}

fn sign_side_nbt(side: &SignSide) -> Compound {
    let mut lines = side.lines.clone();
    lines.resize(4, Vec::new());
    Compound::new()
        .with("messages", rich_list(&lines))
        .with("color", side.color.as_deref().unwrap_or("black"))
        .with("has_glowing_text", side.glowing)
}

/// The `custom_data` key a locked container's key would need: nothing the map makes or a
/// player can get carries it, so no item opens the container (minecraft-tech.md §15.6).
pub const NO_KEY: &str = "rml_lock";

/// A locked container's `lock`: an item predicate on `custom_data` no item matches, as the game
/// stores it (`lock:{predicates:{"minecraft:custom_data":"{rml_lock:1b}"}}`) [SERVER §15.6].
pub fn container_lock() -> Compound {
    Compound::new().with(
        "predicates",
        Compound::new().with("minecraft:custom_data", format!("{{{NO_KEY}:1b}}").as_str()),
    )
}

/// A block entity in chunk NBT: `{id, x, y, z, keepPacked, ...}` with absolute coordinates.
pub fn block_entity_nbt(
    pos: BlockPos,
    block_id: &str,
    be: &BlockEntity,
) -> Result<Compound, WorldError> {
    let mismatch = || WorldError::BlockEntityMismatch {
        pos,
        block: block_id.to_string(),
        kind: be.kind(),
    };
    if let BlockEntity::Plain = be {
        let type_id = plain_block_entity(block_id).ok_or_else(mismatch)?;
        return Ok(Compound::new()
            .with("id", type_id)
            .with("x", pos.x)
            .with("y", pos.y)
            .with("z", pos.z)
            .with("keepPacked", false));
    }
    let (type_id, slots) = block_entity_type(block_id).ok_or_else(mismatch)?;
    let mut c = Compound::new()
        .with("id", type_id)
        .with("x", pos.x)
        .with("y", pos.y)
        .with("z", pos.z)
        .with("keepPacked", false);
    match be {
        BlockEntity::Container {
            items,
            custom_name,
            locked,
        } => {
            if slots == 0 {
                return Err(mismatch());
            }
            let mut list = Vec::with_capacity(items.len());
            for (slot, item) in items {
                if *slot >= slots {
                    return Err(WorldError::SlotOutOfRange {
                        pos,
                        block: block_id.to_string(),
                        slot: *slot,
                        slots,
                    });
                }
                list.push(item_nbt(item).with("Slot", *slot as i8).into());
            }
            c.insert("Items", Tag::List(list));
            if let Some(name) = custom_name {
                c.insert("CustomName", text(name));
            }
            if *locked {
                c.insert("lock", container_lock());
            }
        }
        BlockEntity::Sign { front, back, waxed } => {
            if slots != 0 {
                return Err(mismatch());
            }
            c.insert("front_text", sign_side_nbt(front));
            c.insert("back_text", sign_side_nbt(back));
            c.insert("is_waxed", *waxed);
        }
        BlockEntity::Plain => unreachable!("handled above"),
    }
    Ok(c)
}

/// A full (finished) block chunk.
pub fn chunk_nbt(world: &World, pos: ChunkPos, chunk: &Chunk) -> Result<Compound, WorldError> {
    let min_section = world.min_y() >> 4;
    let sections: Vec<Tag> = chunk
        .sections()
        .iter()
        .enumerate()
        .map(|(i, s)| section_nbt(world, (min_section + i as i32) as i8, s.as_deref()).into())
        .collect();
    let mut block_entities = Vec::new();
    for (&p, be) in chunk.block_entities() {
        let block = world.block_state(world.get_block(p));
        block_entities.push(block_entity_nbt(p, block.id(), be)?.into());
    }
    let mut c = Compound::new()
        .with("DataVersion", DATA_VERSION)
        .with("xPos", pos.x)
        .with("zPos", pos.z)
        .with("yPos", min_section)
        .with(STATUS_KEY, STATUS_FULL)
        .with("LastUpdate", 0i64)
        .with("InhabitedTime", 0i64)
        .with("isLightOn", false)
        .with("sections", Tag::List(sections));
    if !block_entities.is_empty() {
        c.insert("block_entities", Tag::List(block_entities));
    }
    Ok(c)
}

/// Java's UUID layout in NBT: four big-endian ints, most significant first.
pub fn uuid_tag(uuid: u128) -> Tag {
    Tag::IntArray(
        (0..4)
            .map(|i| (uuid >> (96 - 32 * i)) as u32 as i32)
            .collect(),
    )
}

/// An entity in 26.3 NBT. Only fields we set are written; the game fills defaults.
pub fn entity_nbt(e: &Entity) -> Compound {
    let mut c = Compound::new()
        .with("id", e.id.as_str())
        .with(
            "Pos",
            Tag::List(e.pos.iter().map(|&v| Tag::Double(v)).collect()),
        )
        .with("Motion", Tag::List(vec![Tag::Double(0.0); 3]))
        .with(
            "Rotation",
            Tag::List(vec![Tag::Float(e.yaw), Tag::Float(e.pitch)]),
        )
        .with("UUID", uuid_tag(e.uuid));
    for (k, v) in entity_data(e).iter() {
        c.insert(k, v.clone());
    }
    c
}

/// The data of an entity without its id, position, motion and UUID: what `summon` takes
/// after the position (the command sets the position and a fresh UUID; the rotation comes
/// from the data [JAR `SummonCommand.createEntity` loads the tag, then `snapTo` keeps the
/// loaded rotation]).
pub fn entity_data(e: &Entity) -> Compound {
    let mut c = Compound::new().with(
        "Rotation",
        Tag::List(vec![Tag::Float(e.yaw), Tag::Float(e.pitch)]),
    );
    if let Some(name) = &e.custom_name {
        c.insert("CustomName", rich_text(name));
    }
    let flags = [
        ("CustomNameVisible", e.name_visible),
        ("NoAI", e.no_ai),
        ("Invulnerable", e.invulnerable),
        ("PersistenceRequired", e.persistent),
        ("Silent", e.silent),
    ];
    for (key, on) in flags {
        if on {
            c.insert(key, true);
        }
    }
    if !e.tags.is_empty() {
        c.insert("Tags", Tag::strings(&e.tags));
    }
    // Interaction entities: `width`, `height`, `response` (hand swing and sound on click)
    // [JAR; minecraft-tech.md §9, §15.5].
    if let Some(h) = e.hitbox {
        c.insert("width", Tag::Float(h.width));
        c.insert("height", Tag::Float(h.height));
        c.insert("response", true);
    }
    // Worn and held items: `equipment: {mainhand: {id, count, components}, ...}` (1.21.5+;
    // `HandItems`/`ArmorItems` are gone) [JAR `LivingEntity`, `EquipmentSlot` names; SERVER:
    // the probe map's villager, minecraft-tech.md §18].
    if !e.equipment.is_empty() {
        let mut eq = Compound::new();
        // The map's items never drop when the mob dies: `drop_chances` per slot (a map of
        // `EquipmentSlot` names to floats; the default for mob equipment is 0.085) [JAR `Mob`,
        // `DropChances.CODEC`].
        let mut chances = Compound::new();
        for (slot, item) in &e.equipment {
            eq.insert(slot, item_nbt(item));
            chances.insert(slot, Tag::Float(0.0));
        }
        c.insert("equipment", eq);
        if e.mob_like() {
            c.insert("drop_chances", chances);
        }
    }
    mob_traits(&mut c, &e.mob);
    // Riders: full entity data with their id, at their vehicle's position. A summoned rider
    // needs no position (riding sets it) [SERVER: a marker riding a summoned zombie,
    // docs/research/minecraft-tech.md §20], but one loaded from the world file keeps the `Pos` it
    // is saved with until its vehicle moves it, and without one (y 0, far below its vehicle) a
    // fresh world's `@e[...]` selectors don't find it until the chunk is saved and loaded again
    // [SERVER: the lamplighter's Warden, whose `wake()` reaches him through his marker, stayed
    // dormant in fresh worlds; play-test 2026-11-29, minecraft-tech.md §26].
    if !e.passengers.is_empty() {
        let pos = Tag::List(e.pos.iter().map(|&v| Tag::Double(v)).collect());
        let list = e
            .passengers
            .iter()
            .map(|p| {
                let mut d = Compound::new()
                    .with("id", p.id.as_str())
                    .with("Pos", pos.clone());
                for (k, v) in entity_data(p).iter() {
                    d.insert(k, v.clone());
                }
                Tag::Compound(d)
            })
            .collect();
        c.insert("Passengers", Tag::List(list));
    }
    // An item display showing an item as it looks dropped on the ground, turning to face the
    // viewer like a dropped item (`item`, `item_display: "ground"`, `billboard: "vertical"`)
    // [JAR `Display$ItemDisplay`, `ItemDisplayContext`, `Display$BillboardConstraints`].
    if let Some(item) = &e.display {
        c.insert("item", item_nbt(item));
        c.insert("item_display", "ground");
        c.insert("billboard", "vertical");
    }
    if let Some(t) = &e.text {
        for (k, v) in text_display_data(t, &[]).iter() {
            c.insert(k, v.clone());
        }
    }
    if let Some(v) = &e.villager {
        c.insert(
            "VillagerData",
            Compound::new()
                .with("type", format!("minecraft:{}", v.kind).as_str())
                .with("profession", format!("minecraft:{}", v.profession).as_str())
                .with("level", 1i32),
        );
    }
    if !e.offers.is_empty() {
        c.insert("Offers", offers_nbt(&e.offers));
        // A villager with experience never loses its job (`ResetProfession` only resets a
        // novice with 0 xp), and a change of job would throw the offers away
        // (`Villager.setVillagerData` sets `offers` to null) [JAR].
        if e.villager.is_some() {
            c.insert(VILLAGER_XP, 1i32);
        }
    }
    c
}

/// A living entity's settings [JAR, 26.3 save keys]: `attributes` (a list of `{id, base}`;
/// `AttributeInstance.Packed`, where a missing `base` would mean 0, so only absolute values are
/// written), `Health` (read after the attributes, so it can be the new maximum), `active_effects`
/// (`MobEffectInstance`: `id`, `amplifier` byte, `duration` (-1: infinite), `show_particles`,
/// `show_icon`), `Sitting` (`TamableAnimal`: ordered to sit and in the sitting pose), `Age`
/// (`AgeableMob`; -24000 is a baby for 20 minutes, `AgeLocked` keeps it one) and `IsBaby`
/// (zombies), `variant` (`VariantUtils`: a registry id) and `DeathLootTable` (`Mob`).
fn mob_traits(c: &mut Compound, m: &crate::world::MobTraits) {
    let mut attrs = Vec::new();
    let mut attr = |id: &str, base: f64| {
        attrs.push(Tag::Compound(
            Compound::new()
                .with("id", id)
                .with("base", Tag::Double(base)),
        ));
    };
    if let Some(h) = m.max_health {
        attr("minecraft:max_health", f64::from(h));
    }
    if let Some(s) = m.scale {
        attr("minecraft:scale", s);
    }
    if let Some(k) = m.knockback_resistance {
        attr("minecraft:knockback_resistance", k);
    }
    if !attrs.is_empty() {
        c.insert("attributes", Tag::List(attrs));
    }
    if let Some(h) = m.max_health {
        c.insert("Health", Tag::Float(h));
    }
    if !m.effects.is_empty() {
        let list = m
            .effects
            .iter()
            .map(|fx| {
                Tag::Compound(
                    Compound::new()
                        .with("id", fx.id.as_str())
                        .with("amplifier", Tag::Byte(fx.amplifier.clamp(0, 127) as i8))
                        .with("duration", fx.ticks.unwrap_or(-1))
                        .with("show_particles", !fx.hidden)
                        .with("show_icon", !fx.hidden),
                )
            })
            .collect();
        c.insert("active_effects", Tag::List(list));
    }
    if m.sitting {
        c.insert("Sitting", true);
    }
    if m.baby {
        c.insert("Age", -24000i32);
        c.insert("AgeLocked", true);
        c.insert("IsBaby", true);
    }
    if let Some(v) = &m.variant {
        c.insert("variant", crate::world::block::namespaced(v).as_str());
    }
    if let Some(t) = &m.death_loot {
        c.insert("DeathLootTable", t.as_str());
    }
}

/// What an entity's re-applied data (docs/SCRIPT.md, "Re-applied values at runtime") writes:
/// the keys that differ between its looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReapplyKeys {
    pub silent: bool,
    pub sitting: bool,
    pub baby: bool,
    pub variant: bool,
}

/// The data `data merge entity` writes for one look of an entity: each key in `keys` with its
/// value in `e`, including the "off" values entity NBT leaves out (`Silent:0b`, a grown-up's
/// `Age:0`), so the merge sets every look from any other [JAR `Entity`/`Mob`/`AgeableMob`/
/// `TamableAnimal` save keys, as in [`entity_data`]]. The name is written separately
/// ([`entity_data`]'s `CustomName`, or removed).
pub fn reapply_data(e: &Entity, keys: ReapplyKeys) -> Compound {
    let mut c = Compound::new();
    if keys.silent {
        c.insert("Silent", e.silent);
    }
    if keys.sitting {
        c.insert("Sitting", e.mob.sitting);
    }
    if keys.baby {
        c.insert("Age", if e.mob.baby { -24000i32 } else { 0i32 });
        c.insert("AgeLocked", e.mob.baby);
        c.insert("IsBaby", e.mob.baby);
    }
    if keys.variant
        && let Some(v) = &e.mob.variant
    {
        c.insert("variant", crate::world::block::namespaced(v).as_str());
    }
    c
}

/// The game's own background of a text display, ARGB (a quarter-opaque black, as behind a name
/// tag) [CLIENT JAR 26.4 `Display$TextDisplay.INITIAL_BACKGROUND` 1073741824].
const TEXT_BACKGROUND: i32 = 0x4000_0000;

/// A text display's data [CLIENT JAR 26.4 `Display`, `Display$TextDisplay` save keys]: `text` (a
/// text component), `billboard` (`fixed vertical horizontal center`), `background` (ARGB: 0 is
/// none), `see_through`, `view_range` and `transformation` (its `scale`). Hidden is a
/// `view_range` of 0: the client draws a display only within `view_range * 64` blocks
/// (`Display.shouldRenderAtSqrDistance` compares the squared distance with `(view_range * 64 *
/// view scale)^2`, strictly), so at 0 never, while the entity, its passengers' place and its
/// text stay [UNVERIFIED in game: seen in the bytecode only].
///
/// `keys` names the fields a re-apply writes (the language's params: `text`, `billboard`,
/// `background`, `see_through`, `shown`, `scale`), each with its value even where it is the
/// game's default, so a merge turns any look into this one; empty: the data of a new display,
/// which leaves out what the game's defaults already are.
pub fn text_display_data(t: &crate::world::TextLook, keys: &[&str]) -> Compound {
    let all = keys.is_empty();
    let want = |k: &str| all || keys.contains(&k);
    let mut c = Compound::new();
    if want("text") {
        c.insert("text", rich_text(&t.text));
    }
    if want("billboard") {
        c.insert("billboard", t.billboard.as_str());
    }
    if want("background") && (!all || !t.background) {
        c.insert(
            "background",
            if t.background { TEXT_BACKGROUND } else { 0i32 },
        );
    }
    if want("see_through") && (!all || t.see_through) {
        c.insert("see_through", t.see_through);
    }
    if want("shown") && (!all || !t.shown) {
        c.insert("view_range", Tag::Float(if t.shown { 1.0 } else { 0.0 }));
    }
    if want("scale") && (!all || t.scale.is_some()) {
        let s = t.scale.unwrap_or(1.0) as f32;
        let floats = |v: &[f32]| Tag::List(v.iter().map(|&x| Tag::Float(x)).collect());
        c.insert(
            "transformation",
            Compound::new()
                .with("left_rotation", floats(&[0.0, 0.0, 0.0, 1.0]))
                .with("right_rotation", floats(&[0.0, 0.0, 0.0, 1.0]))
                .with("translation", floats(&[0.0, 0.0, 0.0]))
                .with("scale", floats(&[s, s, s])),
        );
    }
    c
}

/// `CustomName` and `CustomNameVisible` for a name (styled text).
pub fn name_data(name: &[crate::syntax::rich::Rich]) -> Compound {
    Compound::new()
        .with("CustomName", rich_text(name))
        .with("CustomNameVisible", true)
}

/// `drop_chances` 0 for these equipment slots (the map's items never drop) [JAR `Mob`,
/// `DropChances.CODEC`].
pub fn no_drop_chances(slots: &[&str]) -> Compound {
    let mut chances = Compound::new();
    for s in slots {
        chances.insert(s, Tag::Float(0.0));
    }
    Compound::new().with("drop_chances", chances)
}

/// A container's `Items` list: the stacks in slots 0, 1, ... (as in chunk NBT).
pub fn container_items(items: &[ItemStack]) -> Tag {
    Tag::List(
        items
            .iter()
            .enumerate()
            .map(|(slot, item)| item_nbt(item).with("Slot", slot as i8).into())
            .collect(),
    )
}

/// A sign's two sides with these lines (as in chunk NBT, [`sign_side_nbt`]).
pub fn sign_sides(lines: &[Vec<crate::syntax::rich::Rich>]) -> Compound {
    let side = SignSide::rich_lines(lines);
    Compound::new()
        .with("front_text", sign_side_nbt(&side))
        .with("back_text", sign_side_nbt(&side))
}

/// A villager's experience points (save key) [JAR `Villager`].
const VILLAGER_XP: &str = "Xp";

/// Every villager type (`VillagerData.type`) in 26.4 [JAR `VillagerType`, 26.3 and 26.4].
pub const VILLAGER_TYPES: [&str; 7] = [
    "desert", "jungle", "plains", "savanna", "snow", "swamp", "taiga",
];

/// Every villager profession in 26.4 [JAR `VillagerProfession`, 26.3 and 26.4].
pub const VILLAGER_PROFESSIONS: [&str; 15] = [
    "none",
    "armorer",
    "butcher",
    "cartographer",
    "cleric",
    "farmer",
    "fisherman",
    "fletcher",
    "leatherworker",
    "librarian",
    "mason",
    "nitwit",
    "shepherd",
    "toolsmith",
    "weaponsmith",
];

/// A trader's offers: `Offers: {Recipes: [{buy, buyB?, sell, uses, maxUses, rewardExp, xp,
/// priceMultiplier, specialPrice, demand}]}` [JAR `AbstractVillager` save key `Offers`,
/// `MerchantOffers.CODEC` (`Recipes`), `MerchantOffer.CODEC`]. Each offer can be used
/// `i32::MAX` times, so it never runs out and needs no restock (a villager without AI never
/// restocks: its brain doesn't run [JAR `Mob.isEffectiveAi`]). No trade experience: `xp` 0
/// (the villager never levels up, so it never gains vanilla trades) and `rewardExp` false (no
/// orbs). `priceMultiplier` 0 keeps prices fixed (demand and reputation scale with it in
/// `MerchantOffer.getModifiedCostCount` and `Villager.updateSpecialPrices`).
fn offers_nbt(offers: &[Offer]) -> Compound {
    let recipes: Vec<Tag> = offers
        .iter()
        .map(|o| {
            let mut r = Compound::new().with("buy", cost_nbt(&o.cost));
            if let Some(b) = &o.cost2 {
                r.insert("buyB", cost_nbt(b));
            }
            r.insert("sell", item_nbt(&o.result));
            r.insert("uses", 0i32);
            r.insert("maxUses", i32::MAX);
            r.insert("rewardExp", false);
            r.insert("xp", 0i32);
            r.insert("priceMultiplier", Tag::Float(0.0));
            r.insert("specialPrice", 0i32);
            r.insert("demand", 0i32);
            r.into()
        })
        .collect();
    Compound::new().with("Recipes", Tag::List(recipes))
}

/// What a trade costs: `{id, count, components?}`, an `ItemCost`: the paid stack must be that
/// item with these exact components, other components don't matter [JAR `ItemCost.CODEC`,
/// `DataComponentExactPredicate`]. Only an item component's identity is required, so a
/// renamed stack still pays. "Exact" goes for the whole `custom_data`, which also says which
/// instance a usable item's stack came from, so a usable item is recognised by its cooldown
/// group instead, which every stack of the type has; a bound item's cost is marked bound. A vanilla cost requires nothing more: any emerald pays, even an
/// item component's stack made of one (an exact predicate can't say "without `custom_data`").
pub fn cost_nbt(item: &ItemStack) -> Compound {
    let mut c = Compound::new()
        .with("id", item.id.as_str())
        .with("count", i32::from(item.count));
    if let Some(comp) = &item.component {
        let required = if item.usable {
            Compound::new().with(USE_COOLDOWN, use_cooldown(comp))
        } else {
            let mut rml = Compound::new().with(ITEM_FIELD, comp.as_str());
            if item.bound {
                rml.insert(BOUND_FIELD, true);
            }
            Compound::new().with("minecraft:custom_data", Compound::new().with(DATA_KEY, rml))
        };
        c.insert("components", required);
    }
    c
}

/// An entity chunk (`entities/r.X.Z.mca`): `{DataVersion, Position:[I;x,z], Entities}`
/// [SERVER: read from a chunk the 26.3 server saved].
pub fn entity_chunk_nbt(pos: ChunkPos, entities: &[Entity]) -> Compound {
    Compound::new()
        .with("DataVersion", DATA_VERSION)
        .with("Position", Tag::IntArray(vec![pos.x, pos.z]))
        .with(
            "Entities",
            Tag::List(entities.iter().map(|e| entity_nbt(e).into()).collect()),
        )
}

const _: () = assert!(OVERWORLD_MIN_Y % 16 == 0);

#[cfg(test)]
mod tests {
    /// A sign, lore or book with both plain and styled lines is one list: NBT lists hold one
    /// tag type, so the plain ones are written as compounds too.
    #[test]
    fn plain_and_styled_lines_share_a_list() {
        use crate::syntax::rich::{Rich, Style};
        let plain = vec![Rich::Text("Plain".into())];
        let gold = Style {
            color: Some("gold"),
            ..Style::default()
        };
        let styled = vec![Rich::Span(gold, vec![Rich::Text("Gold".into())])];
        assert_eq!(
            rich_list(&[plain.clone(), Vec::new()]).to_snbt(),
            r#"["Plain",""]"#
        );
        let mixed = rich_list(&[plain, styled, Vec::new()]);
        assert_eq!(
            mixed.to_snbt(),
            r#"[{text:"Plain"},{text:"",extra:[{text:"Gold",color:"gold"}]},{text:""}]"#
        );
        let mut c = Compound::new();
        c.insert("messages", mixed);
        crate::nbt::encode("", &c).expect("one tag type");
    }

    #[test]
    fn every_block_entity_type_we_write_exists() {
        // Plain block entities and containers/signs: every type id must be in the registry
        // (a wrong guess makes the server skip the block entity with an error, as beds did).
        let plain = [
            "bell",
            "campfire",
            "soul_campfire",
            "lectern",
            "enchanting_table",
            "furnace",
            "smoker",
            "blast_furnace",
            "decorated_pot",
            "ender_chest",
            "white_banner",
        ];
        for b in plain {
            let t = plain_block_entity(b).unwrap_or_else(|| panic!("{b} has no plain type"));
            assert!(
                is_block_entity_type(t),
                "{b} -> {t} is not a {} block entity type",
                crate::version::MC_VERSION
            );
        }
        for b in [
            "chest",
            "trapped_chest",
            "barrel",
            "hopper",
            "dispenser",
            "dropper",
            "shulker_box",
            "red_shulker_box",
            "oak_sign",
            "oak_hanging_sign",
        ] {
            let (t, _) = block_entity_type(&format!("minecraft:{b}")).unwrap();
            assert!(
                is_block_entity_type(t),
                "{b} -> {t} is not a {} block entity type",
                crate::version::MC_VERSION
            );
        }
        assert!(
            plain_block_entity("red_bed").is_none(),
            "beds have no block entity in 26.3"
        );
    }
    use super::*;
    use crate::world::{BlockBox, BlockState};

    #[test]
    fn index_bits_matches_palette_sizes() {
        let cases = [
            (1, 0),
            (2, 1),
            (3, 2),
            (4, 2),
            (5, 3),
            (16, 4),
            (17, 5),
            (64, 6),
        ];
        for (len, bits) in cases {
            assert_eq!(index_bits(len), bits, "len {len}");
        }
    }

    #[test]
    fn packing_does_not_span_longs() {
        // 5 bits: 12 values per long, the top 4 bits stay unused.
        let values: Vec<u16> = (0..13).map(|i| (i % 32) as u16).collect();
        let packed = pack_bits(&values, 5);
        assert_eq!(packed.len(), 2);
        assert_eq!(packed[1], 12);
        assert_eq!((packed[0] as u64) >> 60, 0);
        assert_eq!((packed[0] as u64 >> 5) & 31, 1);
    }

    #[test]
    fn single_entry_palettes_have_no_data() {
        let w = World::new("plains");
        let s = section_nbt(&w, -4, None);
        let bs = match s.get("block_states") {
            Some(Tag::Compound(c)) => c.clone(),
            _ => panic!(),
        };
        assert!(bs.get("data").is_none());
        assert_eq!(
            Tag::from(s).to_snbt(),
            r#"{Y:-4b,block_states:{palette:[{id:"minecraft:air"}]},biomes:{palette:["minecraft:plains"]}}"#
        );
    }

    #[test]
    fn two_block_section_uses_four_bits() {
        let mut w = World::new("plains");
        let stone = w.block(&BlockState::new("stone"));
        let base = w.min_y();
        w.set_block(BlockPos::new(1, base, 0), stone).unwrap();
        let chunk = w.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
        let s = section_nbt(&w, -4, chunk.sections()[0].as_deref());
        let Some(Tag::Compound(bs)) = s.get("block_states") else {
            panic!()
        };
        let Some(Tag::LongArray(data)) = bs.get("data") else {
            panic!()
        };
        // 4096 entries at 4 bits = 256 longs; block x=1 is the second nibble.
        assert_eq!(data.len(), 256);
        assert_eq!(data[0], 1 << 4);
        assert!(data[1..].iter().all(|&l| l == 0));
    }

    #[test]
    fn biomes_are_written_per_block() {
        // One desert cell (x 4..7, y 0..3, z 0..3 of the section) in plains: 26.4 stores a
        // biome per block, 1 bit for two entries, 64 per long, in the blocks' y-z-x order.
        let mut w = World::new("plains");
        let desert = w.biome("desert");
        let base = w.min_y();
        w.set_biome(BlockPos::new(5, base + 2, 1), desert).unwrap();
        let chunk = w.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
        let s = section_nbt(&w, -4, chunk.sections()[0].as_deref());
        let Some(Tag::Compound(b)) = s.get("biomes") else {
            panic!()
        };
        assert_eq!(
            b.get("palette"),
            Some(&Tag::List(vec![
                Tag::from("minecraft:plains"),
                Tag::from("minecraft:desert")
            ]))
        );
        let Some(Tag::LongArray(data)) = b.get("data") else {
            panic!()
        };
        assert_eq!(data.len(), 64);
        // A long holds rows z 0..3 of one layer y: bits 4..7 of every 16 are the desert.
        let row = 0x00F0_00F0_00F0_00F0_i64;
        for (i, &l) in data.iter().enumerate() {
            let want = if i % 4 == 0 && i < 16 { row } else { 0 };
            assert_eq!(l, want, "long {i}");
        }
    }

    #[test]
    fn one_biome_sections_have_no_biome_data() {
        let mut w = World::new("plains");
        let stone = w.block(&BlockState::new("stone"));
        let base = w.min_y();
        w.set_block(BlockPos::new(0, base, 0), stone).unwrap();
        let chunk = w.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
        let s = section_nbt(&w, -4, chunk.sections()[0].as_deref());
        let Some(Tag::Compound(b)) = s.get("biomes") else {
            panic!()
        };
        assert_eq!(
            Tag::from(b.clone()).to_snbt(),
            r#"{palette:["minecraft:plains"]}"#
        );
    }

    #[test]
    fn chests_need_a_chest_block() {
        let mut w = World::new("plains");
        let p = BlockPos::new(0, 64, 0);
        let stone = w.block(&BlockState::new("stone"));
        w.set_block(p, stone).unwrap();
        w.set_block_entity(p, BlockEntity::container([])).unwrap();
        let chunk = w.chunk(p.chunk()).unwrap();
        assert!(matches!(
            chunk_nbt(&w, p.chunk(), chunk),
            Err(WorldError::BlockEntityMismatch { .. })
        ));
    }

    #[test]
    fn chest_and_sign_nbt_match_the_saved_format() {
        let p = BlockPos::new(1, 2, 3);
        let chest = BlockEntity::Container {
            items: vec![(13, ItemStack::new("diamond", 3).named("Gem"))],
            custom_name: None,
            locked: false,
        };
        let nbt = block_entity_nbt(p, "minecraft:chest", &chest).unwrap();
        assert_eq!(
            Tag::from(nbt).to_snbt(),
            r#"{id:"minecraft:chest",x:1,y:2,z:3,keepPacked:0b,Items:[{id:"minecraft:diamond",count:3,components:{"minecraft:item_name":"Gem"},Slot:13b}]}"#
        );
        let sign = BlockEntity::sign(["Hi"]);
        let nbt = block_entity_nbt(p, "minecraft:oak_wall_sign", &sign).unwrap();
        let snbt = Tag::from(nbt).to_snbt();
        assert!(snbt.starts_with(r#"{id:"minecraft:sign","#), "{snbt}");
        assert!(snbt.contains(
            r#"front_text:{messages:["Hi","","",""],color:"black",has_glowing_text:0b}"#
        ));
        assert!(snbt.ends_with("is_waxed:1b}"));
        let too_far = BlockEntity::Container {
            items: vec![(27, ItemStack::new("stone", 1))],
            custom_name: None,
            locked: false,
        };
        assert!(matches!(
            block_entity_nbt(p, "minecraft:barrel", &too_far),
            Err(WorldError::SlotOutOfRange { .. })
        ));
    }

    #[test]
    fn item_components_carry_their_identity_and_entities_their_equipment() {
        let gem = ItemStack::new("emerald", 2)
            .named("Gem")
            .of_component("gem");
        assert_eq!(
            Tag::Compound(item_nbt(&gem)).to_snbt(),
            "{id:\"minecraft:emerald\",count:2,components:{\"minecraft:item_name\":\"Gem\",\"minecraft:custom_data\":{rml:{item:\"gem\"}}}}"
        );
        assert_eq!(
            Tag::Compound(item_nbt(&ItemStack::new("emerald", 1))).to_snbt(),
            "{id:\"minecraft:emerald\",count:1}"
        );
        let mut e = Entity::new("villager", [0.5, 64.0, 0.5], 7);
        e.equipment.push(("mainhand".into(), gem));
        let nbt = Tag::Compound(entity_nbt(&e)).to_snbt();
        assert!(
            nbt.contains("equipment:{mainhand:{id:\"minecraft:emerald\",count:2,"),
            "{nbt}"
        );
    }

    /// A rider is written at its vehicle's position: loaded from the world without one, a fresh
    /// world's selectors don't find it (the Warden's watch marker; play-test 2026-11-29).
    #[test]
    fn riders_are_written_at_their_vehicles_position() {
        let mut e = Entity::new("skeleton", [629.5, 99.0, 92.5], 7);
        e.passengers.push(Entity::new("marker", [0.0, 0.0, 0.0], 8));
        let nbt = Tag::Compound(entity_nbt(&e)).to_snbt();
        let rider = &nbt[nbt.find("Passengers:[").expect("a rider")..];
        assert!(rider.contains("Pos:[629.5d,99d,92.5d]"), "{rider}");
    }

    /// A text display writes what differs from the game's defaults; a re-apply writes the
    /// keys it names, defaults included, so a merge turns any look into this one.
    #[test]
    fn text_displays_write_their_look() {
        let mut t = crate::world::TextLook {
            text: crate::world::things::plain_text("Agnes"),
            billboard: "center".into(),
            background: true,
            see_through: false,
            shown: true,
            scale: None,
        };
        let snbt = |c: Compound| Tag::Compound(c).to_snbt();
        assert_eq!(
            snbt(text_display_data(&t, &[])),
            "{text:\"Agnes\",billboard:\"center\"}"
        );
        assert_eq!(
            snbt(text_display_data(
                &t,
                &["background", "shown", "see_through"]
            )),
            "{background:1073741824,see_through:0b,view_range:1f}"
        );
        t.background = false;
        t.see_through = true;
        t.shown = false;
        t.scale = Some(1.5);
        t.billboard = "vertical".into();
        assert_eq!(
            snbt(text_display_data(&t, &[])),
            "{text:\"Agnes\",billboard:\"vertical\",background:0,see_through:1b,view_range:0f,\
             transformation:{left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f],\
             translation:[0f,0f,0f],scale:[1.5f,1.5f,1.5f]}}"
        );
        let mut e = Entity::new("text_display", [0.5, 65.5, 0.5], 7);
        e.text = Some(t);
        let nbt = snbt(entity_nbt(&e));
        assert!(nbt.contains("view_range:0f"), "{nbt}");
    }

    #[test]
    fn written_books_unusable_items_and_looks_are_components() {
        let mut book = ItemStack::new("written_book", 1);
        book.book = Some(crate::world::Book {
            title: "Oswin's Journal, p. 2 (the long-winded part)".into(),
            author: "Oswin Hale".into(),
            pages: vec![
                crate::world::things::plain_text("The fen was dry."),
                crate::world::things::plain_text("A bell rang."),
            ],
        });
        assert_eq!(
            Tag::Compound(item_nbt(&book)).to_snbt(),
            "{id:\"minecraft:written_book\",count:1,components:{\"minecraft:written_book_content\":{title:\"Oswin's Journal, p. 2 (the long-\",author:\"Oswin Hale\",pages:[\"The fen was dry.\",\"A bell rang.\"]}}}"
        );
        let mut oil = ItemStack::new("honey_bottle", 1).of_component("oil");
        oil.no_consume = true;
        // Nothing to remove: a honey bottle can't be worn.
        oil.no_equip = true;
        oil.rarity = Some("rare".into());
        oil.glint = true;
        oil.max_stack = Some(8);
        assert_eq!(
            Tag::Compound(item_components(&oil)).to_snbt(),
            "{\"minecraft:custom_data\":{rml:{item:\"oil\"}},\"minecraft:rarity\":\"rare\",\"minecraft:enchantment_glint_override\":1b,\"minecraft:max_stack_size\":8,\"!minecraft:consumable\":{},\"!minecraft:food\":{},\"!minecraft:use_remainder\":{}}"
        );
        assert_eq!(
            crate::version::commands::item_argument(&oil),
            "minecraft:honey_bottle[minecraft:custom_data={rml:{item:\"oil\"}},minecraft:rarity=\"rare\",minecraft:enchantment_glint_override=1b,minecraft:max_stack_size=8,!minecraft:consumable,!minecraft:food,!minecraft:use_remainder]"
        );
        // An item without a use loses nothing.
        assert!(use_components("minecraft:amethyst_shard").is_empty());
        // `equippable={false}` on a shield keeps its blocking.
        let mut shield = ItemStack::new("shield", 1);
        shield.no_equip = true;
        assert_eq!(
            crate::version::commands::item_argument(&shield),
            "minecraft:shield[!minecraft:equippable]"
        );
        assert_eq!(
            use_components("minecraft:shield"),
            ["blocks_attacks", "equippable"]
        );
    }

    #[test]
    fn uuid_is_four_big_endian_ints() {
        let u = 0x0000_0001_ffff_fffe_8000_0000_7fff_ffffu128;
        assert_eq!(uuid_tag(u), Tag::IntArray(vec![1, -2, i32::MIN, i32::MAX]));
    }

    #[test]
    fn chunk_has_all_sections_and_full_status() {
        let mut w = World::new("plains");
        let stone = w.block(&BlockState::new("stone"));
        w.fill(
            BlockBox::new(BlockPos::new(0, 0, 0), BlockPos::new(15, 15, 15)),
            stone,
        )
        .unwrap();
        let chunk = w.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
        let c = chunk_nbt(&w, ChunkPos { x: 0, z: 0 }, chunk).unwrap();
        let Some(Tag::List(sections)) = c.get("sections") else {
            panic!()
        };
        assert_eq!(sections.len(), 24);
        assert_eq!(c.get("status"), Some(&Tag::from("minecraft:full")));
        assert!(c.get("Status").is_none());
        assert_eq!(c.get("yPos"), Some(&Tag::Int(-4)));
        assert!(c.get("Heightmaps").is_none());
    }
}
