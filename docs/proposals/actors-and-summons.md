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
  (none while the slot is empty or the mob dead).
- **State may hold an `Actor?`**: it is a number already. That covers "the mob that hit me last", "the boss's target".
  State holding a `ref T` stays out (it needs dispatch over every element, S2).

**Cost.** Mostly the checker (a type, which members are on which, `.actor`); the runtime already has the numbers (`eid`)
for all sources. Placed NPCs get an eid at set-up.

## 2. Summons: a list of actors

**The problem.** `spawn_near` has no bound across calls, so the Lamplighter's boss fills its room. A `max` would silently do
nothing when full, but the boss *says* something when it summons, and shouldn't when nothing comes (user). Reusing
`<spawner>` would overload what a spawner means (user).

**Decided direction (user, 2026-12-07): a list of actors, built in, as a known exception.** General runtime lists stay a
"later" (S4); this one type exists now, and the inconsistency is admitted until they come.
- `state adds: Actors;` (empty at first): the actors a component made and still has. Dead or unloaded ones drop out by
  themselves.
- `adds.spawn(at, <zombie/>)` makes the mob(s) and adds them; `spawn_near` stays for one-off things nobody tracks.
- `adds.count`: how many are alive; `for a in adds { ... }`, each an `Actor`; `adds.clear()` kills them all.

The boss:
```
state adds: Actors;
...
if adds.count < 3 { say "Rise, my servants!"; adds.spawn(here, <zombie/>); }
```
At runtime it is a tag per list on the mobs (one selector for `count`, `for` and `clear`), so it costs little.

## Open
- The name of the list type (`Actors`?), and whether `for a in adds` is in from the start.
