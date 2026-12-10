# Proposal: actors, and summons through spawners (2026-12-07)

Status: **accepted** (user, 2026-12-07) as revised below. From the reference review (`reference-review.md`, S1/S2 and L22); facts in
`reference-review-findings.md`, part 3.

## 1. `ref T` and `Actor`

**The problem.** `ref T` means two things today:
- **an element of the final tree**: a room, a door, an NPC written in the source, an item in a chest. Known when
  compiled; runtime code is compiled once per element, so no number is needed;
- **a live thing that may never have been in the tree**: a spawner's mob, `spawn_near`'s, an attacker (`by`, possibly a
  vanilla mob or a player). These have a number at runtime (the entity id score), may die or unload, and code that gets
  one can't be specialised per element.

A rule true of one is false of the other. "An element in the world" fails for items (a `ref Item` in a chest names the
place in the tree, not the stack once someone takes it), "an element of the tree" fails for a spawned zombie.

**Decided (user, 2026-12-07).**
- **`ref T` is an element of the final tree**, nothing else. Its members are what the element is: `door.open`, `room`,
  an NPC's `say`. Known when compiled.
- **`Actor` is a live thing in the world**: a mob, a villager, a player, an armour stand that a script got hold of at
  runtime: a handler's attacker (`by`), what `spawn_near` makes. A value at runtime (its number). Its members are what any
  entity has: `health`, `room`, `teleport_to`, `effect`, `kill`... `Player` fits where an `Actor` is expected.
- **A dead or unloaded actor reads as `none`.** So there is no `alive`: `Actor?` and the ordinary ways to read an
  optional (`a ?? d`, a check against `none`) say it. (`?.` is not part of the language.)
- **Elements stay elements.** A spawner's mob is a `ref Entity`: its mobs correspond one to one with the spawner's
  entity children, which are elements. So is a placed NPC. **`e.actor: Actor?`** gives the live body when there is one
  (none while the slot is empty or the mob dead). That is the common case: one or none.
- **What is live is on `Actor`, what is written is on the element** (user): `health`, `room`, where it stands, effects,
  `kill`, `teleport_to` are `Actor`'s (`npc.actor?` ... read through the optional); an entity element keeps what the
  source says of it (its name, its looks, its attributes) and what the map does with the element (its conversations,
  its handlers).
- **State may hold an `Actor?`**: it is a number already. That covers "the mob that hit me last", "the boss's target".
  State holding a `ref T` stays out (it needs dispatch over every element, S2).

**Cost.** Mostly the checker (a type, which members are on which, `.actor`); the runtime already has the numbers (`eid`)
for all sources. Placed NPCs get an eid at set-up.

## 2. Summons: a list of actors

**The problem.** `spawn_near` has no bound across calls, so the Lamplighter's boss fills its room. A `max` would silently do
nothing when full, but the boss *says* something when it summons, and shouldn't when nothing comes (user). Reusing
`<spawner>` would overload what a spawner means (user).

**Decided (user, 2026-12-07/08): `ref` on markup in scripts, and `.actors`.** No list state and no places.
- **`ref` is allowed on any markup written in a script** (`spawn_near(here, <zombie ref="spawns"/>)`,
  `player.give(<lamp_oil ref="oil"/>)`), as on markup in a component's tree: it names that element, visible in the
  whole component. It is a blueprint that may be made many times, so it has the element's members, not a live body's.
- **`x.actors: [Actor]`**, read only, on an entity element written in a script: the live mobs made from it (one
  selector over the element's tag, which its mobs carry already). `len()`, `for a in spawns.actors { ... }`. Dead or
  unloaded ones aren't in it.
- `[Actor]` is a list only ever read; general runtime lists stay a "later" (S4).

The boss:
```
pub fn summon() {
    if spawns.actors.len() < 3 {
        say "Rise, my servants!";
        spawn_near(here, <zombie ref="spawns"/>);
    }
}
```
At runtime the mobs already carry the element's tag, so `len` and `for` are one selector each.


## When it is built (note, 2026-12-10)

Replace `Entity.remove_riders()` (added as a stand-in for the murk shades' labels) with `ref` plus `.actor`: e.g.
`if label.actor != none { label.actor.kill(); }` in the mob's `on:death` (user, 2026-12-10). Handlers may then take the
firing element (`ref`) or its live body (`Actor`).
