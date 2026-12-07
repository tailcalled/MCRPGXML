# Proposal: actors, and summons through spawners (2026-12-07)

Status: **draft for the user.** From the reference review (`reference-review.md`, S1/S2 and L22); facts in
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

**Proposal.**
- **`ref T` is an element of the final tree**, nothing else. Its members are what the element is: `door.open`, `room`,
  an NPC's `say`. Known when compiled.
- **`Actor` is a live thing in the world**: a mob, a villager, a player, an armour stand. A value at runtime (its
  number), which may stop existing: `a.alive`. Its members are what any entity has: `health`, `alive`, `room`,
  `teleport_to`, `effect`, `kill`... A handler's attacker (`by`), a spawner's mob in its own handlers and what
  `spawn_near` makes are `Actor`s.
- **A placed NPC is both**: `ref villager` for what it is in the source, `npc.actor` (or a conversion where an `Actor` is
  expected) for the live body. `Player` fits where an `Actor` is expected.
- **State may hold an `Actor`** (`state target: Actor? = none`): it is a number already. Reading a dead or unloaded
  one gives `none`-like behaviour (`target?.alive` is false). That covers "the mob that hit me last", "the boss's
  current target". State holding a `ref T` stays out (it needs dispatch over every element, S2); not needed yet.

**Why the name.** `Mob` reads as an enemy; `Entity` is taken by the kind of elements (`<zombie/>` in markup);
`Living` misses armour stands. `Actor` is the usual game-engine word for "something in the world that acts or is
acted on". Open to another word.

**Cost.** Mostly the checker (a type, conversions, which members are on which); the runtime already has the numbers
(`eid`) for all three sources. Placed NPCs get an eid at set-up.

## 2. Summons through spawners

**The problem.** `spawn_near` has no bound across calls, so the Lamplighter's boss fills its room. A `max` on it would
silently do nothing when full, but the boss *says* something when it summons, and shouldn't when nothing comes (user).
Lists of mobs would let a script count, but are a semantic nightmare (user).

**Proposal.** A `<spawner>` already is a bounded group of mobs: one per slot, never more alive than its slots. Let a script
set one off:
- `trigger="script"`: it spawns nothing by itself.
- `sp.spawn()` fills its empty slots now (all of them, or `sp.spawn(n)` up to n); returns how many came.
- `sp.alive`: how many of its mobs are alive (one selector count).
- Its mobs are its own: when the spawner's reactive case hides, or `sp.clear()`, they go.

The boss:
```
<spawner ref="adds" trigger="script"><zombie/><zombie/><skeleton/></spawner>
...
if adds.alive < 2 { say "Rise, my servants!"; adds.spawn(); }
```
Bounded by construction (three slots), the script can ask before it speaks, and no list exists. `spawn_near` stays for
one-off things (a chicken from a hat), with its per-call limit; the conventions point summons to spawners.

**Cost.** Small: the spawner runtime exists (`script/spawners.rs`); a trigger value, two members and a count.

## Questions for the user
1. `Actor`, or another word?
2. A placed NPC: `npc.actor`, or does `ref villager` convert to `Actor` by itself where one is expected?
3. `sp.spawn()` filling all empty slots, or one at a time by default?
