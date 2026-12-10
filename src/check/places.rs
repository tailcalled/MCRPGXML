//! Sinks: what happens to a value written into the world when the runtime state it reads
//! changes (LANGUAGE.md decision log, 2026-11-30 "reactivity"; docs/SCRIPT.md, "Where reactive
//! `{% if %}` works").
//!
//! `{% %}` and attribute values are evaluated when the map is compiled. One that depends on
//! runtime state (a reactive `{% if %}`, `name="Lamp {count}"`) is allowed only where the
//! place it writes to can change at runtime; elsewhere it is a compile error. Every place a
//! value is written declares its [`Sink`] (an element's own fields, an entity's `health` or a
//! block's `locked`, in the field table, [`super::fields`]):
//!
//! - [`Sink::Whole`]: the whole thing is replaced: blocks (swapped), entities (removed and
//!   summoned), a whole container, pickup or spawner.
//! - [`Sink::Reapply`]: a command rewrites the current value when what it reads changes, and
//!   when its target loads: an entity's name, data and settings, each on its own, its
//!   equipment; a building's sign; a container's contents, element by element, and its `locked`.
//! - [`Sink::Display`]: text shown at runtime (chat, titles, the action bar), decided when shown.
//! - [`Sink::Decided`]: decided at a moment at runtime: a drop when the mob dies, a pickup's
//!   items when it is clicked, a spawner's slot at each spawn.
//! - [`Sink::Fixed`]: written once (an item stack, a villager's offers, an entity's other
//!   settings, a block's state, a layout setting): a runtime value there is an error.
//!
//! A re-applied value may also show a runtime whole number (`name="Guard {hp}"`, `count={n}`)
//! where [`Sink::takes_numbers`] (written with a macro function).
//!
//! Walking markup, each element is in a [`Ctx`] (what the place around it writes); the
//! checker (a condition or value reading state directly) and expansion (one reaching the place
//! through a param, `crate::expand::places`) ask the same functions here, and report with the
//! same words ([`fixed`], [`not_yet`]). The runtime side of re-applied and decided values is in
//! `crate::script::sinks`.

use super::env::Env;
use super::fields::{self, Owner};
use super::types::Ty;
use crate::syntax::ast::Registry;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// What happens to a value written at a place when the state it reads changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sink {
    /// The whole thing is replaced (blocks swapped, entities removed and summoned).
    Whole,
    /// A command rewrites the current value when what it reads changes and when its target
    /// loads.
    Reapply(Reapply),
    /// Text decided when it is shown.
    Display,
    /// Decided at a moment at runtime.
    Decided(Moment),
    /// Written once: it can't follow the state.
    Fixed(Fixed),
}

/// The values a command rewrites at runtime.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reapply {
    /// An entity's name (`CustomName`), a text display's `text`.
    EntityName,
    /// An entity's `silent`, `baby`, `sitting`, `variant`, a text display's `billboard`,
    /// `background`, `see_through`, `shown` (`data merge`).
    EntityData,
    /// An entity's `ai`, `invulnerable`, `health`, `scale`, `knockback_resistance`, `speed`,
    /// `effects`: each written on its own (`data merge` of one key, `attribute`, `effect`).
    EntitySetting,
    /// What an entity wears and holds (`item replace entity`), the items included.
    Equipment,
    /// A building's sign (`data merge block`).
    Sign,
    /// A container's contents, the items included (element by element).
    Container,
    /// A container's `locked` (`data modify block ... lock`).
    Lock,
    /// A block's own state (`powered`, `open`: `setblock ... strict`).
    BlockState,
    /// An area's `fog` and `dark`: its biomes repainted (`fillbiome`), any number followed
    /// (rounded to steps).
    Fog,
}

/// When a decided value is decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Moment {
    /// A `<drop>`: when the mob dies.
    Death,
    /// A `<pickup>`'s items: when it is clicked.
    Click,
    /// A `<spawner>`'s slots: at each spawn.
    Spawn,
}

/// Something written once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fixed {
    /// An item stack (given by a script, or in an item component's own markup).
    Item,
    /// A villager's offers.
    Trade,
    /// An entity setting that isn't re-applied (`tick`, `bossbar`, `profession`...).
    EntityAttr,
    /// A child of an entity that isn't equipment, a drop or a trade.
    EntityPart,
    /// A block's own settings other than `locked` (`loot`).
    Block,
    /// A native element's setting (layout, `<spawner respawn>`, `<drop chance>`...).
    Native,
}

/// Where a node sits: what the place around it writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ctx {
    /// Markup that becomes blocks and entities.
    World,
    /// An entity's children.
    Entity,
    /// Inside an item an entity wears or holds.
    Equipment,
    /// Inside a container block.
    Container,
    /// Inside a `<drop>`.
    Drop,
    /// Inside a `<pickup>`.
    Pickup,
    /// Inside a `<spawner>`.
    Spawner,
    /// Inside a `<trade>`.
    Trade,
    /// Inside an item written once.
    Item,
}

/// What an element is, for the places it makes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Elem<'a> {
    /// An item (vanilla, or an item component's use); `slot`: it has `slot="..."`.
    Item {
        slot: bool,
    },
    Entity,
    Block,
    Native(&'a str),
    /// A user component's use or a placeholder: not a place itself (its values flow on).
    Other,
}

/// What an element is, as each walk reads it off its own node (the checker off the source
/// element and its resolved tag, expansion off the instance): a vanilla item, entity or block,
/// a native element, or (for a use of a user component) its component's kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Is<'a> {
    Item,
    Entity,
    Block,
    Native(&'a str),
    Other,
}

impl Is<'_> {
    /// A vanilla element of `registry`.
    pub fn vanilla(registry: Registry) -> Is<'static> {
        match registry {
            Registry::Item => Is::Item,
            Registry::Entity => Is::Entity,
            Registry::Block => Is::Block,
        }
    }

    /// A user component of kind `kind`: an item or entity component counts as its root (an
    /// item component in a chest is an item), anything else isn't a place of its own. A
    /// group-rooted component is an item (entity) component when everything its group holds
    /// is.
    pub fn component(env: &Env, kind: &Ty) -> Is<'static> {
        let is = |name: &str| env.is_kind(kind, name);
        if is("Item") {
            Is::Item
        } else if is("Entity") {
            Is::Entity
        } else {
            Is::Other
        }
    }
}

/// The one classification both walks use: what an element is for the places it makes, from
/// what it is ([`Is`]), whether it is written with `slot=`, and whether it is a use of a user
/// component or a placeholder (whose params aren't places: their values flow on).
pub fn elem(is: Is<'_>, slot: bool, is_use: bool) -> Elem<'static> {
    match is {
        Is::Item => Elem::Item { slot },
        Is::Entity => Elem::Entity,
        Is::Block if !is_use => Elem::Block,
        Is::Native(name) if !is_use => Elem::Native(native(name, slot)),
        _ => Elem::Other,
    }
}

/// A native element's name as [`Elem::Native`] takes it: the ones with places of their own,
/// else `"other"`. A `<group>` filling a slot (`slot` given) is `"slot_group"`: in an entity,
/// its equipment (`<group slot="mainhand">{% if lit %}...{% endif %}</group>`).
pub fn native(name: &str, slot: bool) -> &'static str {
    match name {
        "group" if slot => "slot_group",
        "drop" => "drop",
        "pickup" => "pickup",
        "spawner" => "spawner",
        "trade" => "trade",
        "building" => "building",
        "area" => "area",
        "lore" => "lore",
        "page" => "page",
        _ => "other",
    }
}

impl Ctx {
    /// The sink of `child`'s presence here: what a reactive `{% if %}` around it does.
    pub fn presence(self, child: Elem<'_>) -> Sink {
        match self {
            Ctx::Entity => match child {
                Elem::Item { slot: true } | Elem::Native("slot_group") => {
                    fields::slot_sink(Owner::Entity).unwrap_or(Sink::Fixed(Fixed::EntityPart))
                }
                Elem::Native("drop") => {
                    fields::children_sink(Owner::Entity).unwrap_or(Sink::Fixed(Fixed::EntityPart))
                }
                Elem::Native("trade") => Sink::Fixed(Fixed::Trade),
                _ => Sink::Fixed(Fixed::EntityPart),
            },
            c => c.content(),
        }
    }

    /// The sink of what is written here, whatever it is (for an entity's children, see
    /// [`Ctx::presence`]).
    pub fn content(self) -> Sink {
        match self {
            Ctx::World => Sink::Whole,
            Ctx::Entity => Sink::Fixed(Fixed::EntityPart),
            Ctx::Equipment => Sink::Reapply(Reapply::Equipment),
            Ctx::Container => {
                fields::children_sink(Owner::Block).unwrap_or(Sink::Fixed(Fixed::Block))
            }
            Ctx::Drop => Sink::Decided(Moment::Death),
            Ctx::Pickup => Sink::Decided(Moment::Click),
            Ctx::Spawner => Sink::Decided(Moment::Spawn),
            Ctx::Trade => Sink::Fixed(Fixed::Trade),
            Ctx::Item => Sink::Fixed(Fixed::Item),
        }
    }

    /// The context of the children of `e` sitting here, the step both walks take into an
    /// element: a use of a user component (`is_use`) passes this one on (its children go where
    /// its markup puts them, judged there), any other element gives its own ([`Ctx::inner`]).
    /// A use filling an entity's slot (`<blade slot="mainhand"/>`) is equipment, so its markup
    /// is too, whatever it is rooted in (a reactive `{% if %}` choosing the item).
    pub fn enter(self, e: Elem<'_>, is_use: bool) -> Ctx {
        match e {
            Elem::Item { slot: true } if is_use && self == Ctx::Entity => self.slot_attr(),
            _ if is_use => self,
            _ => self.inner(e),
        }
    }

    /// The context of an element written as an attribute (`head={<iron_helmet/>}`) of the
    /// element whose children are in this one: that of its `slot=` child.
    pub fn slot_attr(self) -> Ctx {
        match self {
            Ctx::Entity => Ctx::Equipment,
            c => c,
        }
    }

    /// The context of `e`'s children and parts, when `e` sits here.
    pub fn inner(self, e: Elem<'_>) -> Ctx {
        match e {
            Elem::Entity => Ctx::Entity,
            Elem::Item { slot } => match self {
                Ctx::Entity if slot => Ctx::Equipment,
                Ctx::Equipment | Ctx::Container | Ctx::Drop | Ctx::Pickup | Ctx::Trade => self,
                _ => Ctx::Item,
            },
            Elem::Block => Ctx::Container,
            Elem::Native("drop") => Ctx::Drop,
            Elem::Native("pickup") => Ctx::Pickup,
            Elem::Native("spawner") => Ctx::Spawner,
            Elem::Native("trade") => Ctx::Trade,
            Elem::Native("slot_group") if self == Ctx::Entity => Ctx::Equipment,
            Elem::Native(_) | Elem::Other => self,
        }
    }

    /// The sink of attribute `attr` of `e` sitting here; `None` where the attribute isn't a
    /// place (a user component's params: their values flow on to where they are used). An
    /// entity's, a block's or a building's are declared in the field table
    /// ([`super::fields`]); the rest are written once.
    pub fn attr(self, e: Elem<'_>, attr: &str) -> Option<Sink> {
        Some(match e {
            Elem::Entity => {
                fields::attr_sink(Owner::Entity, attr).unwrap_or(Sink::Fixed(Fixed::EntityAttr))
            }
            Elem::Item { .. } => self.inner(e).content(),
            Elem::Block => {
                fields::attr_sink(Owner::Block, attr).unwrap_or(Sink::Fixed(Fixed::Block))
            }
            Elem::Native("building") => {
                fields::attr_sink(Owner::Building, attr).unwrap_or(Sink::Fixed(Fixed::Native))
            }
            Elem::Native("area") => {
                fields::attr_sink(Owner::Area, attr).unwrap_or(Sink::Fixed(Fixed::Native))
            }
            Elem::Native(_) => Sink::Fixed(Fixed::Native),
            Elem::Other => return None,
        })
    }

    /// The sink of text children of a native text element (`<lore>`, `<page>`) sitting here.
    pub fn text(self) -> Sink {
        self.content()
    }
}

impl Sink {
    /// Whether a runtime value can be written here (it follows the state, or is decided at
    /// runtime).
    pub fn is_live(self) -> bool {
        !matches!(self, Sink::Fixed(_))
    }

    /// Whether a runtime value here follows the state (replaced or re-applied when what it
    /// reads changes), so what it reads must announce its changes (docs/SCRIPT.md, "Reactive
    /// sources").
    pub fn is_watched(self) -> bool {
        matches!(self, Sink::Whole | Sink::Reapply(_))
    }

    /// Whether a runtime whole number can be shown here as it is (a macro writes it): an
    /// entity's name, its equipment, a sign, a container's items. Elsewhere a live place only
    /// chooses between values known when compiled.
    pub fn takes_numbers(self) -> bool {
        matches!(
            self,
            Sink::Reapply(
                Reapply::EntityName | Reapply::Equipment | Reapply::Sign | Reapply::Container
            )
        )
    }

    /// Whether any runtime number is followed here as it is, whatever its kind (an area's fog,
    /// rounded to steps when it is applied): no choice between values known when compiled is
    /// needed.
    pub fn follows_any_number(self) -> bool {
        matches!(self, Sink::Reapply(Reapply::Fog))
    }

    /// How the docs table (docs/SCRIPT.md) names it.
    pub fn label(self) -> &'static str {
        match self {
            Sink::Whole => "whole: replaced",
            Sink::Reapply(_) => "re-apply: rewritten when it changes and when loaded",
            Sink::Display => "display: decided when shown",
            Sink::Decided(Moment::Death) => "decided at the death",
            Sink::Decided(Moment::Click) => "decided at the click",
            Sink::Decided(Moment::Spawn) => "decided at each spawn",
            Sink::Fixed(_) => "fixed: **error**",
        }
    }
}

/// When a fixed place is written, and what to do instead.
fn fixed_words(f: Fixed) -> (&'static str, String) {
    match f {
        Fixed::Item => (
            "its stack is made",
            "a stack in an inventory never changes; decide it when the map is compiled (a param), or make one item per case and choose which to give from a script: `if lit { player.give(<lamp lit/>); } else { player.give(<lamp/>); }` (in a container or an entity's equipment an item can follow the state: they are rewritten)".into(),
        ),
        Fixed::Trade => (
            "the villager's offers are made",
            "put the `{% if %}` around the whole entity: it is replaced when the condition changes".into(),
        ),
        Fixed::EntityAttr | Fixed::EntityPart => (
            "the entity is made",
            format!(
                "an entity's {}, its equipment and its drops follow the state; put the `{{% if %}}` around the whole entity (it is replaced when the condition changes), or decide it when the map is compiled",
                fields::reapplied_attrs_words(Owner::Entity)
            ),
        ),
        Fixed::Block => (
            "the map is built",
            "put an `{% if %}` around the block (it is swapped when the condition changes), read the state in a `build`, or change the blocks from a handler with `box.set` in a `build` component".into(),
        ),
        Fixed::Native => (
            "the map is built",
            "decide it when the map is compiled (a param), or, for blocks that follow a number, write them from a handler with `box.set` in a `build` component".into(),
        ),
    }
}

/// A value depending on `reads` (runtime state, in words) written into fixed place `f`;
/// `what` names the place (`` `<emerald>`'s `name` ``).
pub fn fixed(f: Fixed, what: &str, at: Span, reads: &str) -> Diagnostic {
    let (once, instead) = fixed_words(f);
    Diagnostic::error(
        at,
        format!("{what} can't change once {once}; this value depends on runtime state: {reads}"),
    )
    .note("`{% %}` and values are decided when the map is compiled; one that reads runtime state is allowed only where the place can change at runtime")
    .note(instead)
}

/// A value showing `read` (a real, or text read from state) in a place that follows the
/// state by choosing between values known when compiled, or by showing a whole number or an enum.
pub fn not_yet(what: &str, at: Span, read: &str) -> Diagnostic {
    Diagnostic::error(
        at,
        format!("not yet: {what} can follow runtime state by choosing between values known when the map is compiled or by showing a whole number or an enum, and this shows {read}"),
    )
    .note("choose with `{% if %}` or `if` (`name={if lit {\"Lit\"} else {\"Dark\"}}`), pass a `bool`, or show an `int` or an enum (`name=\"Guard {hp}\"`); show other values in chat or on the action bar")
}

/// A runtime whole number `read` shown in a place that follows the state only by choosing
/// between values known when compiled (an entity's settings, a drop, a pickup's items).
pub fn no_numbers(what: &str, at: Span, read: &str) -> Diagnostic {
    Diagnostic::error(
        at,
        format!("not yet: {what} can follow runtime state only by choosing between values known when the map is compiled, and this shows the number {read}"),
    )
    .note("choose with `{% if %}` or `if` (`max_health={if alarm {40} else {20}}`); a runtime number can be shown in an entity's name, its equipment, a sign or a container's items")
}

/// More looks than a re-applied or decided place may have.
pub fn too_many(what: &str, at: Span, looks: usize) -> Diagnostic {
    Diagnostic::error(
        at,
        format!(
            "{what} has {looks} combinations of runtime choices; at most {} is the budget",
            crate::reactive::MAX_COMBOS
        ),
    )
    .note("each combination is written out once; split it, or decide some of it when the map is compiled")
}

/// A place in the docs table: where it is and its sink.
pub struct Row {
    pub place: &'static str,
    pub sink: Sink,
}

/// Every kind of place, with its sink, as docs/SCRIPT.md lists them (a test keeps the two
/// equal).
pub fn table() -> Vec<Row> {
    use Elem::*;
    let w = Ctx::World;
    let row = |place, sink| Row { place, sink };
    let ent = w.inner(Entity);
    let item_in = |c: Ctx| c.attr(Item { slot: false }, "name").unwrap_or(Sink::Whole);
    vec![
        row(
            "markup that becomes blocks (areas, rooms, buildings, props)",
            w.presence(Block),
        ),
        row(
            "a whole entity, container, pickup or spawner",
            w.presence(Entity),
        ),
        row(
            "an entity's `name`",
            w.attr(Entity, "name").unwrap_or(Sink::Whole),
        ),
        row(
            "an entity's `silent`, `baby`, `sitting`, `variant`",
            w.attr(Entity, "baby").unwrap_or(Sink::Whole),
        ),
        row(
            "an entity's `ai`, `invulnerable`, `max_health`, `scale`, `knockback_resistance`, `speed`, `effects` (each on its own)",
            w.attr(Entity, "ai").unwrap_or(Sink::Whole),
        ),
        row(
            "an entity's equipment (`head={<x/>}` or `slot=` items, and everything in them)",
            ent.presence(Item { slot: true }),
        ),
        row(
            "a building's `sign`",
            w.attr(Native("building"), "sign").unwrap_or(Sink::Whole),
        ),
        row(
            "a container's contents (and everything in its items)",
            item_in(w.inner(Block)),
        ),
        row(
            "an entity's `<drop>`s and their items",
            ent.presence(Native("drop")),
        ),
        row("a `<pickup>`'s items", item_in(w.inner(Native("pickup")))),
        row(
            "a `<spawner>`'s slots (which entity each makes)",
            w.inner(Native("spawner")).presence(Entity),
        ),
        row(
            "text in runtime code (chat, titles, the action bar, dialogue)",
            Sink::Display,
        ),
        row(
            "an item given by a script, or an item component's own markup",
            w.attr(Item { slot: false }, "name").unwrap_or(Sink::Whole),
        ),
        row("a villager's `<trade>`s", ent.presence(Native("trade"))),
        row(
            "an entity's other settings (`tick`, `bossbar`, `profession`, `dormant`...)",
            w.attr(Entity, "tick").unwrap_or(Sink::Whole),
        ),
        row(
            "a container's `locked`",
            w.attr(Block, "locked").unwrap_or(Sink::Whole),
        ),
        row(
            "a lever's `powered`; a door's, trapdoor's or fence gate's `open`",
            w.attr(Block, "open").unwrap_or(Sink::Whole),
        ),
        row(
            "an area's `fog` and `dark` (any number: rounded to steps)",
            w.attr(Native("area"), "fog").unwrap_or(Sink::Whole),
        ),
        row(
            "a block's other settings (`loot`)",
            w.attr(Block, "loot").unwrap_or(Sink::Whole),
        ),
        row(
            "a native element's settings (layout, `<spawner respawn>`, `<drop chance>`...)",
            w.attr(Native("spawner"), "respawn").unwrap_or(Sink::Whole),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_declare_their_sinks() {
        let w = Ctx::World;
        let ent = w.inner(Elem::Entity);
        // An entity: name, data and settings re-applied, other settings fixed.
        assert_eq!(
            w.attr(Elem::Entity, "name"),
            Some(Sink::Reapply(Reapply::EntityName))
        );
        assert_eq!(
            w.attr(Elem::Entity, "max_health"),
            Some(Sink::Reapply(Reapply::EntitySetting))
        );
        assert_eq!(
            w.attr(Elem::Entity, "tick"),
            Some(Sink::Fixed(Fixed::EntityAttr))
        );
        // Numbers shown as they are: in a name, equipment, a sign, a container; not in an
        // entity's settings or a drop.
        assert!(w.attr(Elem::Entity, "name").unwrap().takes_numbers());
        assert!(!w.attr(Elem::Entity, "max_health").unwrap().takes_numbers());
        assert!(Ctx::Container.content().takes_numbers());
        assert!(!Ctx::Drop.content().takes_numbers());
        // Its children: equipment re-applied, drops decided at death, trades fixed.
        assert_eq!(
            ent.presence(Elem::Item { slot: true }),
            Sink::Reapply(Reapply::Equipment)
        );
        assert_eq!(
            ent.presence(Elem::Native("drop")),
            Sink::Decided(Moment::Death)
        );
        assert_eq!(
            ent.presence(Elem::Native("trade")),
            Sink::Fixed(Fixed::Trade)
        );
        // An item takes the sink of where it is: rewritten with the equipment or the
        // container, decided with the drop or pickup, fixed in a trade or on its own.
        let held = ent.inner(Elem::Item { slot: true });
        assert_eq!(held, Ctx::Equipment);
        assert_eq!(
            held.inner(Elem::Native("lore")).text(),
            Sink::Reapply(Reapply::Equipment)
        );
        let chest = w.inner(Elem::Block);
        assert_eq!(
            chest.attr(Elem::Item { slot: false }, "name"),
            Some(Sink::Reapply(Reapply::Container))
        );
        let drop = ent.inner(Elem::Native("drop"));
        assert_eq!(
            drop.attr(Elem::Item { slot: false }, "name"),
            Some(Sink::Decided(Moment::Death))
        );
        let trade = ent.inner(Elem::Native("trade"));
        assert_eq!(
            trade.attr(Elem::Item { slot: true }, "name"),
            Some(Sink::Fixed(Fixed::Trade))
        );
        assert_eq!(
            w.attr(Elem::Item { slot: false }, "name"),
            Some(Sink::Fixed(Fixed::Item))
        );
        // A spawner's slots are decided at each spawn; the mob itself is an entity.
        let sp = w.inner(Elem::Native("spawner"));
        assert_eq!(sp.presence(Elem::Entity), Sink::Decided(Moment::Spawn));
        assert_eq!(sp.inner(Elem::Entity), Ctx::Entity);
        // A building's sign is re-applied; its other settings are layout.
        assert_eq!(
            w.attr(Elem::Native("building"), "sign"),
            Some(Sink::Reapply(Reapply::Sign))
        );
        assert_eq!(
            w.attr(Elem::Native("building"), "story"),
            Some(Sink::Fixed(Fixed::Native))
        );
        // A user component's params aren't places.
        assert_eq!(w.attr(Elem::Other, "lit"), None);
    }

    #[test]
    fn the_docs_table_lists_every_sink() {
        let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/SCRIPT.md"))
            .expect("docs/SCRIPT.md");
        for r in table() {
            let line = format!("| {} | {} |", r.place, r.sink.label());
            assert!(doc.contains(&line), "docs/SCRIPT.md lacks the row\n{line}");
        }
    }

    #[test]
    fn errors_use_one_wording() {
        let at = Span::new(crate::syntax::source::FileId(0), 0, 0);
        let d = fixed(Fixed::Item, "`<emerald>`'s `name`", at, "the state `lit`");
        assert_eq!(
            d.message,
            "`<emerald>`'s `name` can't change once its stack is made; this value depends on runtime state: the state `lit`"
        );
        let d = fixed(Fixed::Trade, "`<trade>`", at, "the state `lit`");
        assert!(d.message.starts_with("`<trade>` can't change once the villager's offers are made; this value depends on runtime state"));
        // Blocks and native settings point at `box.set` from a handler (docs/SCRIPT.md, "`box`
        // at runtime").
        for f in [Fixed::Block, Fixed::Native] {
            let d = fixed(f, "`<chest>`'s `loot`", at, "the state `n`");
            assert!(
                d.notes.iter().any(|n| n.contains("`box.set`")),
                "{:?}",
                d.notes
            );
        }
    }
}
