# Proposal: the quest system in the standard library (revision 2)

Status: **accepted in principle** (user, 2026-11-29); queued after optional values. Revision 1
recommended moving only the presentation through hooks. The user found that not creative enough,
and pointed out that engine-called hooks can't be overridden by authors. This revision moves the
whole system, on top of three general language features.

## The three general features

1. **Records.** A native element `<record>` that is accepted **anywhere** (it takes no space; layout
   skips it). A component whose root is a `<record>` defines a record type named after itself, the
   way an item component defines an item type: `component quest(...) { <record ...>...</record> }`.
   - `quest.all` lists every `quest` record in the map at compile time, in source order.
   - Records nested in a record know their parent, so `<step>` is a record inside its quest.
   - Records carry their params and state like any component, and `#id`s reach them.
2. **`when` blocks: reacting to a reactive value.** A param that reads runtime state
   (`done={party.has(x)}`) is already a reactive attribute that the engine watches (on assignment to
   the state it reads, or by polling inventories). A component reacts to it with
   `when done { ... }`: the block runs each time the value turns true. It's useful beyond quests:
   a door that opens once three levers are pulled, a gate that unlocks when the party holds a key.
   A `when` block has no triggering player, so `player` is optional there (optional values).
3. **Compile-time errors from library code.** `error("message", at: value)` and
   `warning(...)`, callable in compile-time code (templates, defaults, static functions). The
   error points at **where `value` was written by the user**: expansion already records every value's
   provenance (as `rmlc explain` shows). So a library can give errors as precise as native ones.

## Quests on top of them (`std/quests.rml`)

- `<quest>`, `<step>` and `<reward>` become std components rooted in records; the sequencing (only
  the first unfinished step is active), `start/advance/complete`, the events, the rewards with
  `share`, the chat lines and the quest journal item are std code.
- The `share="one"` rule becomes a compile-time check in std: if a step completes through a
  `done` condition (no player involved) and a reward says `share="one"`, `error(..., at: share)`
  points at the user's attribute, with the same message as today.
- Authors who want something else don't import `std/quests.rml`, or they write their own component
  on the same features. No hooks, so nothing to override.

## Acceptance

No compromise on quality: every existing quest test (interpreter, smoke expects, the runtime and
lamplighter probes, Biscuit's sequential steps, the journal, rewards) and every quest error test
passes **unchanged**, with the same messages at the same spans. The generated code's cost per tick
must not grow (quests already use the same watching machinery a `when` uses).

## Other record types (later, only if a map needs them)

Waypoints (fast travel between lit wayshrines) are the likely next one. A lore codex, bestiary or
people directory would be overkill for most maps (user). Minecraft's advancements are separate:
a datapack can add its own tab without registry content, but can't hide the vanilla ones.
