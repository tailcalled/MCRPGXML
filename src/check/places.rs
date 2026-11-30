//! Where a reactive `{% if %}` can't work (docs/SCRIPT.md, "Where reactive `{% if %}` works").
//!
//! An `{% if %}` whose condition reads runtime state is reactive where the compiler can
//! change what it shows: blocks (swaps), entities (summoned and removed), text shown at
//! display time. Inside something written once (an item's stacks, a container's contents,
//! an entity's equipment and drops, a pickup's items, a spawner's mobs) or in text written
//! into the world once (an item's name, lore and pages, an entity's name, a building's sign)
//! it can't, and both the checker (a condition reading state directly) and expansion (one
//! reaching it through a param) report it with the same words, from here.

use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// Something written once that an `{% if %}` sits inside.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// An item (a vanilla item element, or inside one: its lore, pages).
    Item,
    /// A block holding items (`<chest>`).
    Container,
    /// An entity (its equipment, drops, trades, other children).
    Entity,
    Pickup,
    Spawner,
}

/// Text written into the world once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextPlace {
    ItemName,
    Lore,
    Page,
    EntityName,
    Sign,
}

impl Place {
    /// The place a native element (`pickup`, `spawner`) makes for what is inside it.
    pub fn of_native(name: &str) -> Option<Place> {
        match name {
            "pickup" => Some(Place::Pickup),
            "spawner" => Some(Place::Spawner),
            _ => None,
        }
    }
}

const SAY_IF: &str = "this `{% if %}` reads";

/// An `{% if %}` reading `reads` (runtime state, in words) inside `place`.
pub fn if_inside(place: Place, at: Span, reads: &str) -> Diagnostic {
    let (inside, why, instead) = match place {
        Place::Item => (
            "an item",
            "an item's name, lore, pages and components are written into each stack when it is made, and a stack in an inventory never changes",
            "decide it when the map is compiled (a param), or make one item per case and choose which to give or place from a script: `if lit { player.give(<lamp lit/>); } else { player.give(<lamp/>); }`",
        ),
        Place::Container => (
            "a container",
            "a container's contents are put in when the map is built, and players take them out",
            "put the `{% if %}` around the whole container (it is swapped with the blocks, with its contents, each time the case changes), or give the items from a script",
        ),
        Place::Entity => (
            "an entity",
            "an entity's equipment, drops, trades and other parts are fixed when it is made",
            "put the `{% if %}` around the whole entity: it is replaced when the condition changes (`{% if lit %}<villager ...>...</villager>{% else %}<villager ...>...</villager>{% endif %}`); a drop can also be given from its `on:death` handler",
        ),
        Place::Pickup => (
            "a `<pickup>`",
            "its items are fixed when the map is compiled",
            "put the `{% if %}` around the whole pickup, or give items from its `on:pickup` handler (`if lit { player.give(...); }`)",
        ),
        Place::Spawner => (
            "a `<spawner>`",
            "its mobs (one per slot) are fixed when the map is compiled",
            "put the `{% if %}` around the whole spawner: it runs only while its case shows, and its mobs go when the case goes",
        ),
    };
    Diagnostic::error(
        at,
        format!("{SAY_IF} {reads}, which changes at runtime, but it is inside {inside}"),
    )
    .note(format!("{why}, so it can't follow the state"))
    .note(instead.to_string())
}

/// Text choosing by runtime state (`<text>{% if lit %}...{% endif %}</text>`, an `if`)
/// written once into the world.
pub fn text_choice(place: TextPlace, at: Span, reads: &str) -> Diagnostic {
    let (what, why, instead) = match place {
        TextPlace::ItemName | TextPlace::Lore | TextPlace::Page => (
            match place {
                TextPlace::ItemName => "an item's name",
                TextPlace::Lore => "a lore line",
                _ => "a book page",
            },
            "it is written into each stack when the stack is made, and a stack in an inventory never changes",
            "decide it when the map is compiled (a param), or make one item per case and choose which to give from a script",
        ),
        TextPlace::EntityName => (
            "an entity's name",
            "it is set when the entity is made",
            "put the `{% if %}` around the whole entity (it is replaced when the condition changes), or rename it from a script: `e.show_name(<text>...</text>)`",
        ),
        TextPlace::Sign => (
            "a building's sign",
            "it is written when the map is built",
            "decide it when the map is compiled, or put the `{% if %}` around the whole building",
        ),
    };
    Diagnostic::error(
        at,
        format!("{what} can't choose by runtime state: this reads {reads}"),
    )
    .note(format!("{why}; text in chat, titles, the action bar and dialogue is decided when it is shown, this isn't"))
    .note(instead.to_string())
}
