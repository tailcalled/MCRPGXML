//! Version-neutral descriptions of what sits in the world besides plain blocks: block entities
//! (chest contents, sign text), item stacks, and entities (mobs, NPCs, markers).
//!
//! These say *what* is there; `crate::version` turns them into the NBT of the target version.
//! Text shown to players (names, lore, book pages) is styled text ([`Rich`]: plain text is a
//! single [`Rich::Text`]); the version layer writes it as a text component.

use crate::syntax::rich::Rich;

/// Plain text as styled text.
pub fn plain_text(s: &str) -> Vec<Rich> {
    vec![Rich::Text(s.to_string())]
}

/// An item stack, e.g. in a chest.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemStack {
    /// Namespaced item id, e.g. `minecraft:diamond`.
    pub id: String,
    pub count: u8,
    /// Its name (`name="..."`), written as `minecraft:item_name`: the item's own name, as
    /// vanilla items have one (not italic, unlike a name given in an anvil, `name`).
    pub name: Option<Vec<Rich>>,
    /// Tooltip lines under the name.
    pub lore: Vec<Vec<Rich>>,
    /// The item component this stack is (`oswins_lantern`), if any: its identity, which
    /// `player.has(oswins_lantern)` and the like check (written as `custom_data` by the
    /// version layer; docs/SCRIPT.md, "Items"). `None` for a plain vanilla item.
    pub component: Option<String>,
    /// The name's colour class (`common`, `uncommon`, `rare`, `epic`), if not the item's own.
    pub rarity: Option<String>,
    /// Shimmers as if enchanted.
    pub glint: bool,
    /// The most that stack together (1..=99), if not the item's own.
    pub max_stack: Option<u8>,
    /// A written book's title, author and pages.
    pub book: Option<Book>,
    /// It can't be eaten or drunk (`consumable={false}`): the version layer removes what makes
    /// its base item consumable (docs/SCRIPT.md, "Items").
    pub no_consume: bool,
    /// It can't be worn (`equippable={false}`).
    pub no_equip: bool,
    /// `bound={true}`: it can't be dropped and is kept on death (docs/SCRIPT.md, "Bound
    /// items"); marked in its `custom_data`.
    pub bound: bool,
    /// An item component with a `use` handler: a right-click runs it (docs/SCRIPT.md, "Using
    /// items"); the version layer makes it instantly consumable, leaving a spent copy.
    pub usable: bool,
    /// The spent copy a use leaves in the hand (it can't be used; it is swapped back).
    pub spent: bool,
    /// Which instance of its item component this stack came from
    /// (`crate::items::instance_id`), when one of its item event handlers runs per instance.
    pub instance: Option<String>,
    /// The element of a reactive container this stack comes from, when that element comes and
    /// goes or changes with the state (docs/SCRIPT.md, "Containers"): its items are found by it
    /// (marked in its `custom_data`). `None` for everything else, so they stack as usual.
    pub source: Option<String>,
}

/// What a written book holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub title: String,
    pub author: String,
    /// One text per page.
    pub pages: Vec<Vec<Rich>>,
}

impl ItemStack {
    /// `count` items of `id` (a bare id gets the `minecraft:` namespace).
    pub fn new(id: &str, count: u8) -> Self {
        ItemStack {
            id: super::block::namespaced(id),
            count,
            name: None,
            lore: Vec::new(),
            component: None,
            rarity: None,
            glint: false,
            max_stack: None,
            book: None,
            no_consume: false,
            no_equip: false,
            bound: false,
            usable: false,
            spent: false,
            instance: None,
            source: None,
        }
    }

    /// Builder: this stack is the item component `name`.
    pub fn of_component(mut self, name: &str) -> Self {
        self.component = Some(name.to_string());
        self
    }

    pub fn named(self, name: &str) -> Self {
        self.named_rich(plain_text(name))
    }

    pub fn named_rich(mut self, name: Vec<Rich>) -> Self {
        self.name = Some(name);
        self
    }

    pub fn with_lore(self, line: &str) -> Self {
        self.with_lore_rich(plain_text(line))
    }

    pub fn with_lore_rich(mut self, line: Vec<Rich>) -> Self {
        self.lore.push(line);
        self
    }

    /// Its name without styles, if it has one.
    pub fn name_plain(&self) -> Option<String> {
        self.name.as_deref().map(crate::syntax::rich::plain)
    }
}

/// The text on one side of a sign.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SignSide {
    /// Up to four lines (styled text); missing lines are blank.
    pub lines: Vec<Vec<Rich>>,
    /// Dye colour name (`black` is the default ink).
    pub color: Option<String>,
    pub glowing: bool,
}

impl SignSide {
    pub fn lines<S: AsRef<str>>(lines: impl IntoIterator<Item = S>) -> Self {
        SignSide {
            lines: lines.into_iter().map(|s| plain_text(s.as_ref())).collect(),
            ..SignSide::default()
        }
    }

    /// Styled lines.
    pub fn rich_lines(lines: &[Vec<Rich>]) -> Self {
        SignSide {
            lines: lines.to_vec(),
            ..SignSide::default()
        }
    }
}

/// Data attached to a block. The block entity *type* follows from the block placed at the same
/// position (a `Container` on a chest is a chest), so the two cannot disagree.
#[derive(Debug, Clone, PartialEq)]
pub enum BlockEntity {
    /// A chest, trapped chest, barrel, shulker box, hopper, dispenser or dropper.
    Container {
        /// `(slot, stack)`; slots count from 0, row by row from the top left.
        items: Vec<(u8, ItemStack)>,
        /// Title of the container screen.
        custom_name: Option<String>,
        /// Locked: no item opens it (`locked`; a script assigns `x.locked`).
        locked: bool,
    },
    /// Any standing, wall or hanging sign.
    Sign {
        front: SignSide,
        back: SignSide,
        /// Waxed signs cannot be edited by players (wanted in adventure maps).
        waxed: bool,
    },
    /// A block entity with no data of its own (a bed, bell, campfire, lectern...): the game
    /// expects one for these blocks, so they get an empty one.
    Plain,
}

impl BlockEntity {
    /// A container holding `items` in slots 0, 1, 2...
    pub fn container(items: impl IntoIterator<Item = ItemStack>) -> Self {
        BlockEntity::Container {
            items: items
                .into_iter()
                .enumerate()
                .map(|(i, s)| (i as u8, s))
                .collect(),
            custom_name: None,
            locked: false,
        }
    }

    /// A waxed sign with `lines` on the front.
    pub fn sign<S: AsRef<str>>(lines: impl IntoIterator<Item = S>) -> Self {
        BlockEntity::Sign {
            front: SignSide::lines(lines),
            back: SignSide::default(),
            waxed: true,
        }
    }

    /// Short name of the kind, for error messages.
    pub fn kind(&self) -> &'static str {
        match self {
            BlockEntity::Container { .. } => "container",
            BlockEntity::Sign { .. } => "sign",
            BlockEntity::Plain => "plain",
        }
    }
}

/// An entity (mob, NPC, display, marker...) placed in the world file.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    /// Namespaced entity type, e.g. `minecraft:villager`.
    pub id: String,
    /// Position in world coordinates (block centre is `x + 0.5`).
    pub pos: [f64; 3],
    /// Facing in degrees: yaw 0 = south, 90 = west, 180 = north, -90 = east.
    pub yaw: f32,
    pub pitch: f32,
    /// Every entity needs a unique id; derive it from the element's [`crate::rng::Rng`] path.
    pub uuid: u128,
    pub custom_name: Option<Vec<Rich>>,
    /// Show the name above the head even when not looked at.
    pub name_visible: bool,
    /// No movement or AI goals (statues, shopkeepers).
    pub no_ai: bool,
    pub invulnerable: bool,
    /// Never despawns.
    pub persistent: bool,
    pub silent: bool,
    /// Scoreboard tags, for selecting the entity from functions.
    pub tags: Vec<String>,
    /// For an `interaction` entity: its click box (it swings the player's hand when clicked).
    pub hitbox: Option<Hitbox>,
    /// Worn and held items, by slot: `head`, `chest`, `legs`, `feet`, `mainhand`, `offhand`.
    pub equipment: Vec<(String, ItemStack)>,
    /// A trader's offers (`<trade>` children), in order. They never run out (docs/SCRIPT.md,
    /// "Trades").
    pub offers: Vec<Offer>,
    /// A villager's look and job (written with its offers, so the job and the offers stay).
    pub villager: Option<VillagerLook>,
    /// For an `item_display` entity: the item it shows, as an item lying on the ground (a
    /// `<pickup>`).
    pub display: Option<ItemStack>,
    /// For a `text_display` entity: what it shows and how.
    pub text: Option<TextLook>,
    /// Mob settings (health, size, effects, pose...); defaults leave the game's own.
    pub mob: MobTraits,
    /// Entities riding it (written with it; the game positions them).
    pub passengers: Vec<Entity>,
}

/// What a text display shows and how (`<text_display>`).
#[derive(Debug, Clone, PartialEq)]
pub struct TextLook {
    pub text: Vec<Rich>,
    /// Which way it turns to the viewer (a version-neutral word: `fixed`, `vertical`,
    /// `horizontal`, `center`).
    pub billboard: String,
    /// The dark plate behind the text (`false`: none).
    pub background: bool,
    /// Shown through blocks.
    pub see_through: bool,
    /// Drawn at all (`false`: the game keeps it, nobody sees it).
    pub shown: bool,
    /// Size multiplier, if not 1.
    pub scale: Option<f64>,
}

/// Settings of a living entity, each left to the game when unset.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MobTraits {
    /// Maximum (and starting) health.
    pub max_health: Option<f32>,
    /// Size multiplier.
    pub scale: Option<f64>,
    /// 0 (full knockback) to 1 (none).
    pub knockback_resistance: Option<f64>,
    /// Effects it has from the start.
    pub effects: Vec<MobEffect>,
    /// A tamable animal sitting (cats, wolves, parrots).
    pub sitting: bool,
    pub baby: bool,
    /// A variant id (`british_shorthair` for a cat), bare or namespaced.
    pub variant: Option<String>,
    /// The loot table it drops on death instead of its own (namespaced; one the datapack
    /// doesn't have drops nothing).
    pub death_loot: Option<String>,
}

/// An effect on a mob: `id` (namespaced), `amplifier` (as the game counts: 0 is level I),
/// `ticks` (`None`: for ever), `hidden` (no particles, no icon).
#[derive(Debug, Clone, PartialEq)]
pub struct MobEffect {
    pub id: String,
    pub amplifier: i32,
    pub ticks: Option<i32>,
    pub hidden: bool,
}

/// One trade a villager offers: what it costs (one or two stacks) and what it gives.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub cost: ItemStack,
    pub cost2: Option<ItemStack>,
    pub result: ItemStack,
}

/// A villager's type (its biome look) and profession, as bare registry ids (`plains`,
/// `weaponsmith`).
#[derive(Debug, Clone, PartialEq)]
pub struct VillagerLook {
    pub kind: String,
    pub profession: String,
}

/// The size of an `interaction` entity's box, centred on its position horizontally and
/// rising from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hitbox {
    pub width: f32,
    pub height: f32,
}

impl Entity {
    pub fn new(id: &str, pos: [f64; 3], uuid: u128) -> Self {
        Entity {
            id: super::block::namespaced(id),
            pos,
            yaw: 0.0,
            pitch: 0.0,
            uuid,
            custom_name: None,
            name_visible: false,
            no_ai: false,
            invulnerable: false,
            persistent: false,
            silent: false,
            tags: Vec::new(),
            hitbox: None,
            equipment: Vec::new(),
            offers: Vec::new(),
            villager: None,
            display: None,
            text: None,
            mob: MobTraits::default(),
            passengers: Vec::new(),
        }
    }

    /// Builder: a visible name.
    pub fn named(self, name: &str) -> Self {
        self.named_rich(plain_text(name))
    }

    /// Builder: a visible (styled) name.
    pub fn named_rich(mut self, name: Vec<Rich>) -> Self {
        self.custom_name = Some(name);
        self.name_visible = true;
        self
    }

    /// Its name without styles, if it has one.
    pub fn name_plain(&self) -> Option<String> {
        self.custom_name.as_deref().map(crate::syntax::rich::plain)
    }

    /// Builder: tag the entity.
    pub fn tagged(mut self, tag: &str) -> Self {
        self.tags.push(tag.to_string());
        self
    }

    /// Whether it is a mob that can wear and drop equipment (not an interaction box, marker,
    /// item or display).
    pub fn mob_like(&self) -> bool {
        !matches!(
            self.id.as_str(),
            "minecraft:interaction"
                | "minecraft:marker"
                | "minecraft:item"
                | "minecraft:armor_stand"
                | "minecraft:item_display"
                | "minecraft:block_display"
                | "minecraft:text_display"
        )
    }

    /// The block the entity's feet are in.
    pub fn block_pos(&self) -> super::BlockPos {
        super::BlockPos::new(
            self.pos[0].floor() as i32,
            self.pos[1].floor() as i32,
            self.pos[2].floor() as i32,
        )
    }
}
