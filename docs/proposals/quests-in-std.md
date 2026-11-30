# Proposal: the quest system in the standard library (revision 3)

Status: **implemented** (revision 3, below; `std/quests.rml`, docs/SCRIPT.md "Quests",
LANGUAGE.md decision log 2026-11-29 "quests in std, revision 3"). What stayed native: the
journal item (its item components, the `consume_item` advancement, keeping one per player) and
`/trigger quests`, behind one general built-in, the broadcast event `journal` ("a player opened
their journal"), which std's quests answer by showing the log. They are Minecraft plumbing, not
quest logic, and every map's journal works the same; a map without an `on journal` handler has
none. Also native still: the checker's `share` rule for items in a record's `children: [Item]`
(std can't inspect a child's attributes at compile time yet; BACKLOG). Added on the way, beyond
revision 3's list (reported for review): `x is T` with narrowing, `for x in list { when ... }`
members, `pub state` (readable state; `pub let` alone would have needed renamed holders).

**Follow-ups (user, 2026-11-30; applied, LANGUAGE.md decision log):** the journal moved to std
too (`quest_journal`: a usable, bound item given `on join`), so nothing about quests is native
any more; `/trigger quests` and the `journal` event are gone; `share` moved to the reward
(`<reward share="each">`), so the checker's `share` rule is gone; text markup became the
`<text>` element; inventories are watched through `inventory_changed` instead of a timer.

Revision 2's history follows.

Status (revision 2): **accepted in principle** (user, 2026-11-29). **The three general features are
implemented** (records, `when` blocks, `error(..., at:)`: LANGUAGE.md §5 and §9, SCRIPT.md
"`when` blocks" and "Records at runtime", EXPANSION.md "Errors from library code"). **The port
itself is not done**: see "Blockers found while implementing" at the end; each needs a
language decision before quests can move with every test unchanged. Revision 1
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

## Blockers found while implementing (compiler engineer, 2026-11-29)

The acceptance bar (every quest test and error test unchanged, same messages at the same spans,
no per-tick growth) can't be met by a std port on today's language. Each point needs a decision:

1. **Tests don't import `std/quests.rml`.** Every quest test is a single source without imports
   (`check_str`), so `<quest>` must resolve without an import, i.e. std's quests would have to
   be implicitly available (a "std prelude"), which contradicts "authors who want something else
   don't import it". Proposal: an implicit std prelude that a file's own declarations (and its
   imports) shadow; examples may still import it explicitly.
2. **`done` is both a param and the progress state.** A step's condition is the param `done={...}`
   (tests write it), and the tests read the progress holder `#<step path>.done`. Params and state
   share one namespace, so a std `<step>` can't have both. Proposal: rename the holder (changes
   tests and smoke `--expect`s), or let a record's state be named by the type (`step.done`
   meaning the record's own flag), which is a new rule.
3. **Reading another component's state.** Tests and examples read `#q.started`, `#q.step.done`,
   `#q.step.active` from outside; for a component that is an error ("only tests can reach it";
   expose a `pub fn`). Without parens (`#q.two.active`) it would need **computed members** (a
   `pub` read-only value, like `pub let active: bool = ...`), which the language doesn't have.
4. **Steps by key.** `#biscuit.find` finds the step whose `key` is `find`; for records that would
   be a general rule ("a child record is reached by its `key` param"), or `key` becomes `id`.
5. **The `share="one"` rule needs to know a step is polled** (its `done` reads inventories). Std
   code can't ask that of a value; it needs a compile-time built-in (`polled(done)`?) or the
   rule changes. The proposal's wording ("completes through a `done` condition") would also turn
   the passing test `a_share_one_reward_goes_to_the_player_who_completed_the_quest` (a state
   `done`, completed by a player's handler) into an error.
6. **Quest UI built-ins.** The chat lines are coloured (`[Q] ` gold, `Done: ` green...), go to
   everyone or to one player (`quests/show` runs as the asking player), and a `share="one"`
   reward without a player goes to a random one. Std would need `say` with colours, a
   per-player `tell`, and `give` to a random player; the journal and `/trigger quests` would stay
   native behind built-ins whose names tests depend on (`m:quests/journal/used`,
   `quests/journal/keep`, the `quests` trigger), and they are emitted only for maps with quests
   (`a_map_without_quests_has_no_journal`), so the built-in must know whether any quest exists.
7. **Output changes.** Std code compiles to the general function layout (`<quest>/start`, not
   `<quest>.start`; general comments), so `tests/golden/tiny_datapack.txt` (and the explain
   golden, once `tiny` imports std) change; the per-tick cost would not have to grow (a `when`
   check costs what a quest check does), but the goldens can't stay byte-identical.
8. **A record's parent.** "Nested records know their parent": a `<step>` asking its quest needs
   the parent's type; how a component says which record type it nests in is undecided (e.g.
   `component step(...) in quest`).

## Revision 3: decisions on the blockers (user, 2026-11-29)

1. **The acceptance bar** is relaxed to: the same behaviour, and the same error messages at the
   same spans. Mechanical test edits are allowed: an added `import "std/quests.rml"`, and golden
   files whose internal function names change (blockers 1 and 7). No std prelude.
2. **`done={...}` stays the condition**; the latched progress flag is **`completed`** (a step stays
   completed when its condition later turns false, and steps complete in order, so the flag is not
   the condition). Tests and smoke `--expect`s that read `.done` change to `.completed`.
3. **Read-only public values:** `pub let active: bool = ...` in a component, readable from outside
   without parens (`#q.two.active`). General, not quest-specific.
4. **`#id.name` follows the markup the author wrote, never a component's internals:**
   `#biscuit.find` is the element with `ref="find"` written inside `<quest id="biscuit">` (the
   author's own element in its slot, named in the author's scope). Elements a component builds
   itself stay hidden. Steps use `ref` instead of `key`. (User: addresses the worst encapsulation
   breaks, not all of them.)
5. **The `share="one"` lint is dropped.** Deciding whether a quest can complete without a player
   is action at a distance and can't be made robust. A `share="one"` reward with no completing
   player goes to a random party member. The error test for it is removed (the one deliberate
   change to the error tests); document the fallback.
6. **Text markup:** text values take inline markup (`say(<gold>[Q]</gold> {quest.name})`: colours,
   bold, hover, click actions) compiled to JSON text components, instead of a coloured `say`.
   **`player.tell(text)`** for one player. **`party.random()`** returns a `Player`, compiled to
   `execute as @r[...]` (tagged when kept in a `let` and used more than once).
7. **Records' types:** `<quest>` declares its children as `[step]` (a record type, like item
   types), so a non-step child is a type error at its span. No `.parent`.

The journal item's click detection and `/trigger quests` may stay native behind small general
built-ins (blocker 6); keep them minimal.

