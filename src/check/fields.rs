//! The field model (docs/SCRIPT.md, "Fields"): one declaration per field of a native element
//! kind (or of a built-in value: the party, a player), saying in one place
//!
//! - how markup **writes** it ([`Write`]: an attribute, a slot or the children, with the
//!   [`Sink`] of that place; or not at all, the runtime keeps it);
//! - how a value that follows the state **observes** its changes ([`Observe`]: the kind of
//!   source that announces them, or why it can't, [`Unseen`]; or it can't be read);
//! - what it **starts** as in the initial world ([`Start`]).
//!
//! The sink checks (`check::places`, and expansion through it) take the write side
//! ([`attr_sink`], [`slot_sink`], [`children_sink`]); the checker's and the script compiler's
//! sources take the read side and the "can't observe" reasons ([`by_native`], [`Unseen`], one
//! wording); `reactive::Initial` takes the starting values ([`field`], [`Start`]); the script
//! compiler's re-applied entity fields are [`reapplied`].
//!
//! Some reads aren't a field of anything (whether an entity known only at runtime is there, a
//! draw at random each time): they have an [`Unseen`] of their own, worded the same way.
//!
//! A native element's settings not declared here are written once ([`Write`] defaults: an
//! entity's other settings, a block's, any other native element's layout settings).

use super::places::{Fixed, Moment, Reapply, Sink};

/// The kind of thing a field belongs to.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Owner {
    /// A vanilla entity element (`<zombie/>`).
    Entity,
    /// A vanilla block element (`<chest/>`).
    Block,
    /// A `<building>`.
    Building,
    /// An `<area>`.
    Area,
    /// Any element that takes a place in the world (a room, a floor, an area): who is in it.
    Place,
    /// `party`: every player online.
    Party,
    /// `player`: one player.
    Player,
}

/// How markup writes a field.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Write {
    /// A param written as an attribute (`max_health={20}`), with the sink of that place.
    Attr(Sink),
    /// Filled by a child with `slot="..."` (an entity's equipment).
    Slot(Sink),
    /// The element's children (a container's contents).
    Children(Sink),
    /// Markup doesn't write it: the runtime keeps it (`alive`, who is inside a place).
    Runtime,
}

/// How changes to a field are noticed, for a value that follows the state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Observe {
    /// Through this kind of source (`script::sources::Source`).
    By(SourceKind),
    /// Readable in runtime code, but its changes can't be observed: why.
    Not(Unseen),
    /// Not readable at all (there is no `x.name`).
    Unreadable,
}

/// The kinds of `script::sources::Source` (without the element each one names).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SourceKind {
    /// A score: assignments announce it, or the runtime does (`#<element>.dead`).
    Score,
    /// Players' inventories: checked after any of them changed.
    Items,
    /// The entity poll, which reads an element's only entity's health.
    Health,
    /// The region poll, which follows who is inside an element's box.
    Region,
}

/// What a readable field is in the initial world.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Start {
    /// The value markup writes, when it is known when the map is compiled.
    Written,
    /// The value markup writes to another attribute (an entity's health starts as the
    /// `max_health` written).
    Attr(&'static str),
    Bool(bool),
    Int(i32),
    /// No value: a condition reading it counts as false (the load function's update puts the
    /// right case in place at once).
    Unknown,
}

/// One field.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    pub owner: Owner,
    /// As written in markup (`health`), or the read (`any`, `inside`).
    pub name: &'static str,
    /// The prelude name it is read through (`Entity.health`, `Party.any`), if readable.
    pub native: Option<&'static str>,
    pub write: Write,
    pub observe: Observe,
    pub start: Start,
}

/// A read whose changes the runtime can't observe, with one wording for the checker and the
/// script compiler.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Unseen {
    PartyAny,
    PartyNear,
    PartySize,
    PartyRandom,
    Holds,
    Take,
    RandomEdge,
    EntityRoom,
    /// A field (`alive`, `health`) of one of an element's many entities (a spawner's mobs).
    OneOfMany(&'static str),
    /// Whether an entity known only at runtime (`by`) is there.
    EntityThere,
    /// Whether a player is there.
    PlayerThere,
    /// Whether a player is in any room.
    InAnyRoom,
    /// Two players' rooms compared.
    TwoRooms,
    /// A draw at random each time it is computed.
    DrawEachTime,
}

impl Unseen {
    /// What the value depends on, in words: "`party.any(near: ...)` (players moving)".
    pub fn what(self) -> String {
        let (shown, why): (String, &str) = match self {
            Unseen::PartyAny => ("`party.any(near: ...)`".into(), "players moving"),
            Unseen::PartyNear => ("`party.near(...)`".into(), "players moving"),
            Unseen::PartySize => ("`party.size()`".into(), "players joining and leaving"),
            Unseen::PartyRandom => ("`party.random()`".into(), "a player chosen each time"),
            Unseen::Holds => (
                "`player.holds(...)`".into(),
                "switching the selected hotbar slot",
            ),
            Unseen::Take => ("`take(...)`".into(), "it changes the inventories"),
            Unseen::RandomEdge => ("`random_edge()`".into(), "a spot chosen each time"),
            Unseen::EntityRoom => (
                "`.room` of an entity element".into(),
                "where it is now; only players' rooms are followed, with `party.inside(room)`",
            ),
            Unseen::OneOfMany(f) => (
                format!("`.{f}` of one of an element's many entities"),
                "a spawner's mobs, or several entities of one element",
            ),
            Unseen::EntityThere => (
                "whether an entity known only at runtime is there".into(),
                "",
            ),
            Unseen::PlayerThere => ("whether a player is there".into(), ""),
            Unseen::InAnyRoom => ("whether a player is in any room".into(), ""),
            Unseen::TwoRooms => ("two players' rooms".into(), ""),
            Unseen::DrawEachTime => ("a draw at random each time it is computed".into(), ""),
        };
        if why.is_empty() {
            shown
        } else {
            format!("{shown} ({why})")
        }
    }

    /// What to do instead, when there is more to say than the general note.
    pub fn note(self) -> Option<&'static str> {
        Some(match self {
            Unseen::Holds => {
                "switching the selected hotbar slot fires no event the runtime sees; check what a player holds in a handler (`on:use`, `on:talk`)"
            }
            Unseen::Take => "a value that follows the state only reads; take items in a handler",
            Unseen::DrawEachTime => {
                "in markup and `when` values, `chance(p)` and `a~b` draw once when the map is compiled (each element keeps its draw); a draw each time can't be followed"
            }
            Unseen::OneOfMany(_) => {
                "an element's only entity (an NPC, a boss) is followed; for many, count them in a handler (`on:death`)"
            }
            _ => return None,
        })
    }
}

use Observe::{By, Not, Unreadable};
use Owner::*;
use Write::{Attr, Children, Runtime, Slot};

const NAME: Sink = Sink::Reapply(Reapply::EntityName);
const DATA: Sink = Sink::Reapply(Reapply::EntityData);
const SETTING: Sink = Sink::Reapply(Reapply::EntitySetting);
const EQUIP: Sink = Sink::Reapply(Reapply::Equipment);
const ENTITY_ONCE: Sink = Sink::Fixed(Fixed::EntityAttr);

/// A field markup writes, that nothing reads.
const fn written(owner: Owner, name: &'static str, write: Write) -> Field {
    Field {
        owner,
        name,
        native: None,
        write,
        observe: Unreadable,
        start: Start::Written,
    }
}

/// A state of a block: written by markup and scripts, read through `native`.
const fn block_state(name: &'static str, native: &'static str) -> Field {
    Field {
        owner: Block,
        name,
        native: Some(native),
        write: Attr(Sink::Reapply(Reapply::BlockState)),
        observe: By(SourceKind::Score),
        start: Start::Written,
    }
}

/// Whether the prelude name `native` is a field of a block that scripts may assign, as markup
/// writes it: a block's own state (`valve.powered = false;`) or a container's lock
/// (`chest.locked = false;`).
pub fn is_block_field(native: &str) -> bool {
    by_native(native).is_some_and(|f| {
        f.owner == Block
            && f.observe == By(SourceKind::Score)
            && matches!(
                f.write,
                Attr(Sink::Reapply(Reapply::BlockState | Reapply::Lock))
            )
    })
}

/// A block with the field `field` (`locked`, `open`, `powered`), and a component name for it,
/// for examples in errors.
fn example_block(field: &str) -> (&'static str, &'static str) {
    match field {
        "locked" => ("chest", "coffer"),
        "powered" => ("lever", "handle"),
        _ => ("oak_door", "gate"),
    }
}

/// The blocks that have the field `field`, in words.
fn block_owners(field: &str) -> &'static str {
    match crate::version::moving::WHO
        .iter()
        .find(|(f, _)| *f == field)
    {
        Some((_, who)) => who,
        None => "chests, barrels, shulker boxes and other containers",
    }
}

/// The error for a block's field (`locked`, `open`, `powered`) through component `comp`: it is
/// the block's own, even when the component's root is that block (user, 2026-12-10). One
/// wording for the checker and the script compiler.
pub fn through_component(comp: &str, field: &str) -> String {
    format!(
        "`.{field}` through component `{comp}`: `{field}` (a field of {}) works only on the block itself, not through a component, even one whose root is that block",
        block_owners(field)
    )
}

/// How a component exposes a block's field: a state of its own that the block follows.
pub fn expose_note(field: &str) -> String {
    let (b, c) = example_block(field);
    format!(
        "to expose it, give the component a state the block follows: `component {c}({field}: bool) {{ <{b} {field}={{is_{field}}}/> pub state is_{field}: bool = {field}; }}`, and read `x.is_{field}`; or give the `<{b}>` itself a `ref`"
    )
}

/// The error for a block's field of `what` (`` `<room>` ``), an element that isn't a block.
pub fn not_a_block(what: &str, field: &str) -> String {
    format!(
        "{what} isn't a block: `{field}` (a field of {}) is the block's own, not that of an element holding one",
        block_owners(field)
    )
}

/// What to write instead of a block's field of something else.
pub fn name_the_block(field: &str) -> String {
    format!(
        "give the block itself a `ref` (`<{} ref=\"b\">`) and write `b.{field}`",
        example_block(field).0
    )
}

/// A field only the runtime keeps, read through `native`.
const fn kept(owner: Owner, name: &'static str, native: &'static str, observe: Observe) -> Field {
    Field {
        owner,
        name,
        native: Some(native),
        write: Runtime,
        observe,
        start: Start::Unknown,
    }
}

/// Every field, by owner. The order of an owner's fields is the order the script compiler
/// writes them in (an entity's re-applied fields: name, data, settings, equipment slots).
pub const FIELDS: &[Field] = &[
    // An entity: its params (the prelude's `entity`), then what the runtime keeps.
    written(Entity, "name", Attr(NAME)),
    written(Entity, "silent", Attr(DATA)),
    written(Entity, "baby", Attr(DATA)),
    written(Entity, "sitting", Attr(DATA)),
    written(Entity, "variant", Attr(DATA)),
    written(Entity, "ai", Attr(SETTING)),
    written(Entity, "invulnerable", Attr(SETTING)),
    written(Entity, "max_health", Attr(SETTING)),
    written(Entity, "scale", Attr(SETTING)),
    written(Entity, "knockback_resistance", Attr(SETTING)),
    written(Entity, "speed", Attr(SETTING)),
    written(Entity, "effects", Attr(SETTING)),
    // A text display's (`<text_display>`): its text as a name is, the rest as data.
    written(Entity, "text", Attr(NAME)),
    written(Entity, "billboard", Attr(DATA)),
    written(Entity, "background", Attr(DATA)),
    written(Entity, "see_through", Attr(DATA)),
    written(Entity, "shown", Attr(DATA)),
    written(Entity, "head", Slot(EQUIP)),
    written(Entity, "chest", Slot(EQUIP)),
    written(Entity, "legs", Slot(EQUIP)),
    written(Entity, "feet", Slot(EQUIP)),
    written(Entity, "mainhand", Slot(EQUIP)),
    written(Entity, "offhand", Slot(EQUIP)),
    written(Entity, "dormant", Attr(ENTITY_ONCE)),
    written(Entity, "burns_in_daylight", Attr(ENTITY_ONCE)),
    written(Entity, "tick", Attr(ENTITY_ONCE)),
    written(Entity, "profession", Attr(ENTITY_ONCE)),
    written(Entity, "bossbar", Attr(ENTITY_ONCE)),
    written(Entity, "children", Children(Sink::Decided(Moment::Death))),
    Field {
        owner: Entity,
        name: "alive",
        native: Some("Entity.alive"),
        write: Runtime,
        observe: By(SourceKind::Score),
        start: Start::Bool(true),
    },
    // Its health now: scripts damage and heal it, markup writes only the maximum (user,
    // 2026-12-01), which is also what it starts as.
    Field {
        owner: Entity,
        name: "health",
        native: Some("Entity.health"),
        write: Runtime,
        observe: By(SourceKind::Health),
        start: Start::Attr("max_health"),
    },
    kept(Entity, "room", "Entity.room", Not(Unseen::EntityRoom)),
    // A block: the prelude's `block`.
    // Its lock: markup writes how it starts (or a value it follows), scripts assign it.
    Field {
        owner: Block,
        name: "locked",
        native: Some("Prop.locked"),
        write: Attr(Sink::Reapply(Reapply::Lock)),
        observe: By(SourceKind::Score),
        start: Start::Written,
    },
    written(Block, "loot", Attr(Sink::Fixed(Fixed::Block))),
    // A block's own state (`version::moving` says which block has which): a player's hand, a
    // script or the markup changes it.
    block_state("powered", "Prop.powered"),
    block_state("open", "Prop.open"),
    written(
        Block,
        "children",
        Children(Sink::Reapply(Reapply::Container)),
    ),
    // A building: its sign (its other settings are layout: written once).
    written(Building, "sign", Attr(Sink::Reapply(Reapply::Sign))),
    // An area: its fog and darkness (its other settings are layout: written once).
    written(Area, "fog", Attr(Sink::Reapply(Reapply::Fog))),
    written(Area, "dark", Attr(Sink::Reapply(Reapply::Fog))),
    // A place: who is inside (`party.inside(x)`, its `size()`), a spot on its edge.
    Field {
        owner: Place,
        name: "inside",
        native: Some("Party.inside"),
        write: Runtime,
        observe: By(SourceKind::Region),
        start: Start::Int(0),
    },
    kept(
        Place,
        "random_edge",
        "Room.random_edge",
        Not(Unseen::RandomEdge),
    ),
    // The party.
    kept(Party, "has", "Party.has", By(SourceKind::Items)),
    kept(Party, "count", "Party.count", By(SourceKind::Items)),
    kept(Party, "any", "Party.any", Not(Unseen::PartyAny)),
    kept(Party, "near", "Party.near", Not(Unseen::PartyNear)),
    kept(Party, "size", "Party.size", Not(Unseen::PartySize)),
    kept(Party, "random", "Party.random", Not(Unseen::PartyRandom)),
    kept(Party, "take", "Party.take", Not(Unseen::Take)),
    // A player.
    kept(Player, "has", "Player.has", By(SourceKind::Items)),
    kept(Player, "count", "Player.count", By(SourceKind::Items)),
    kept(Player, "holds", "Player.holds", Not(Unseen::Holds)),
    kept(Player, "take", "Player.take", Not(Unseen::Take)),
    kept(Player, "room", "Player.room", By(SourceKind::Region)),
];

/// The field `name` of `owner`.
pub fn field(owner: Owner, name: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.owner == owner && f.name == name)
}

/// The field read through the prelude name `native` (`Entity.health`, `Party.any`).
pub fn by_native(native: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.native == Some(native))
}

/// Why a read through `native` can't be observed, if it can't.
pub fn unseen_native(native: &str) -> Option<Unseen> {
    match by_native(native)?.observe {
        Not(u) => Some(u),
        _ => None,
    }
}

/// The sink of attribute `name` of an `owner` element, if declared (else it is written once).
pub fn attr_sink(owner: Owner, name: &str) -> Option<Sink> {
    match field(owner, name)?.write {
        Attr(s) => Some(s),
        _ => None,
    }
}

/// The sink of an `owner`'s children filling a slot (an entity's equipment).
pub fn slot_sink(owner: Owner) -> Option<Sink> {
    FIELDS.iter().find_map(|f| match f.write {
        Slot(s) if f.owner == owner => Some(s),
        _ => None,
    })
}

/// The sink of an `owner`'s children (a container's contents, an entity's drops).
pub fn children_sink(owner: Owner) -> Option<Sink> {
    FIELDS.iter().find_map(|f| match f.write {
        Children(s) if f.owner == owner => Some(s),
        _ => None,
    })
}

/// The fields of `owner` markup writes as attributes or slots that are re-applied, in order.
pub fn reapplied(owner: Owner) -> impl Iterator<Item = &'static Field> {
    FIELDS.iter().filter(move |f| {
        f.owner == owner && matches!(f.write, Attr(Sink::Reapply(_)) | Slot(Sink::Reapply(_)))
    })
}

/// `` `a`, `b`, `c` `` for the attributes of `owner` re-applied (words for errors).
pub fn reapplied_attrs_words(owner: Owner) -> String {
    reapplied(owner)
        .filter(|f| matches!(f.write, Attr(_)))
        .map(|f| format!("`{}`", f.name))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::places::{Ctx, Elem};

    #[test]
    fn every_field_is_declared_once() {
        for (i, f) in FIELDS.iter().enumerate() {
            assert!(
                !FIELDS[..i]
                    .iter()
                    .any(|g| g.owner == f.owner && g.name == f.name),
                "{:?} `{}` is declared twice",
                f.owner,
                f.name
            );
            if let Some(n) = f.native {
                assert_eq!(
                    FIELDS.iter().filter(|g| g.native == Some(n)).count(),
                    1,
                    "`{n}` is read through two fields"
                );
            }
            // A field nothing reads has no starting value to speak of; one read has.
            if f.write == Runtime {
                assert!(f.native.is_some(), "{f:?}: kept by the runtime, never read");
            }
        }
    }

    /// The prelude's declarations, as text: `native vanilla entity(...)` and the `native let`
    /// and `native fn` lines.
    fn prelude() -> &'static str {
        include_str!("prelude.rml")
    }

    /// The params of `native vanilla <kind>(...)` in the prelude.
    fn params(kind: &str) -> Vec<String> {
        let p = prelude();
        let start = p
            .find(&format!("native vanilla {kind}("))
            .expect("in the prelude");
        let body = &p[start..];
        let end = body.find(") ->").expect("a signature");
        let body = &body[body.find('(').unwrap() + 1..end];
        body.lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" ")
            .split(',')
            .filter_map(|p| p.split(':').next())
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect()
    }

    #[test]
    fn the_table_covers_the_prelude() {
        // Every param of an entity and a block is declared (its write side), and nothing else
        // is written by markup for them.
        for (kind, owner) in [("entity", Owner::Entity), ("block", Owner::Block)] {
            let ps = params(kind);
            for p in &ps {
                assert!(field(owner, p).is_some(), "`{kind}`'s `{p}` isn't declared");
            }
            for f in FIELDS
                .iter()
                .filter(|f| f.owner == owner && f.write != Runtime)
            {
                assert!(
                    ps.iter().any(|p| p == f.name),
                    "`{}` isn't a param of `{kind}`",
                    f.name
                );
            }
        }
        // Every read is in the prelude.
        for f in FIELDS {
            if let Some(n) = f.native {
                assert!(
                    prelude().contains(&format!("native let {n}:"))
                        || prelude().contains(&format!("native fn {n}(")),
                    "`{n}` isn't in the prelude"
                );
            }
        }
    }

    #[test]
    fn both_sides_use_the_table() {
        let w = Ctx::World;
        // The write side: `places` gives every declared attribute its sink, and the default
        // (written once) to the rest.
        for f in FIELDS {
            let elem = match f.owner {
                Owner::Entity => Elem::Entity,
                Owner::Block => Elem::Block,
                Owner::Building => Elem::Native("building"),
                Owner::Area => Elem::Native("area"),
                _ => continue,
            };
            match f.write {
                Attr(s) => assert_eq!(w.attr(elem, f.name), Some(s), "{f:?}"),
                Slot(s) => assert_eq!(
                    w.inner(elem).presence(Elem::Item { slot: true }),
                    s,
                    "{f:?}"
                ),
                Children(s) if f.owner == Owner::Block => {
                    assert_eq!(w.inner(elem).content(), s, "{f:?}")
                }
                Children(s) => assert_eq!(w.inner(elem).presence(Elem::Native("drop")), s, "{f:?}"),
                Runtime => {}
            }
        }
        assert_eq!(
            w.attr(Elem::Entity, "not_a_field"),
            Some(Sink::Fixed(Fixed::EntityAttr))
        );
        // The script compiler re-applies the same fields, its slots the realized ones.
        let slots: Vec<&str> = reapplied(Owner::Entity)
            .filter(|f| matches!(f.write, Slot(_)))
            .map(|f| f.name)
            .collect();
        assert_eq!(slots, crate::realize::EQUIPMENT_SLOTS);
        // The read side: every readable field is observed or says why not; what is observed
        // is in the note every "can't observe" error carries.
        for f in FIELDS {
            match f.observe {
                By(_) => assert!(
                    crate::check::REACTIVE_SOURCES_NOTE.contains(f.name),
                    "the note doesn't mention `{}`",
                    f.name
                ),
                Not(u) => assert_eq!(unseen_native(f.native.unwrap()), Some(u)),
                Unreadable => assert!(f.native.is_none()),
            }
        }
    }

    #[test]
    fn unseen_reads_have_one_wording() {
        assert_eq!(
            Unseen::PartyAny.what(),
            "`party.any(near: ...)` (players moving)"
        );
        assert_eq!(
            Unseen::OneOfMany("health").what(),
            "`.health` of one of an element's many entities (a spawner's mobs, or several entities of one element)"
        );
        assert_eq!(Unseen::TwoRooms.what(), "two players' rooms");
    }
}
