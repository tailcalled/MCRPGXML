# Review of reference.md and conventions.md (user, 2026-12-07)

Every point from the user's read-through, one item each, with what happens to it. Status: **open** (not acted on),
**check** (a fact to verify in the code first), **decide** (a language question for the user), **agreed** (to implement),
**doc** (a wording fix only), **done**. An independent agent review for contradictions and gaps runs too; its findings are
added at the end.

## Wording and teaching (doc)

| # | Point | Status |
|---|---|---|
| D1 | "Imports are **not passed on**" is standard; don't stress it | doc |
| D2 | "Run both check and build": `build` will print the checker's warnings (in progress), then drop the advice | doc |
| D3 | "Items are bare names in scripts": it is *ItemKinds* that are bare names | doc |
| D4 | "`chance()` draws at compile time": it draws a threshold at compile time and compares it with the probability | doc |
| D5 | `when changes` for reactive builds is poorly explained | doc |
| D6 | Conventions: `gloom` is not an idiom (the Lamplighter's test of inherited properties). Inherited properties are styling and configuration, like CSS, mainly for libraries to make their components configurable; things that change with state usually shouldn't be properties | doc |
| D7 | Conventions: "A village" is overfitted (no village needs a square or a hill) | doc |
| D8 | Conventions: summons must be bounded; the Lamplighter's unbounded summons must not spread (and see L22) | doc |
| D9 | Conventions: max-hp scaling uses reactive attributes now, not `wake()` | doc |
| D10 | Conventions: events. Calling up into the map is usually right; `bubble` is for components built on an inner component that cheaply mimic its API | doc |
| D11 | Conventions: many pitfalls repeat reference.md; keep only what is about conventions | doc |
| D12 | "Don't lock players in with `lock_doors()`" contradicts having `lock_doors`: say when to use it | doc |
| D13 | A key idiom with an `opened` state: isn't there `.open()`? (mainly matters when the key is consumed) | check |

## Facts to check (then fix the doc or the compiler)

| # | Point | Status |
|---|---|---|
| C1 | Reals "floored" past two decimals: Java would truncate toward zero; what does the compiler do, and what does the game? | check |
| C2 | Why `x.children` skips text and items under a reactive `{% if %}` | check |
| C3 | Why an item's name, or an item a script gives, can't change afterwards | check |
| C4 | Why `count` arguments must be known when compiled | check |
| C5 | Does the 65 536-command limit stop functions that wait, or only those that don't? | check |
| C6 | Didn't we drop `islet` as a thin wrapper round `<hill>`? | check |
| C7 | 8.4 buildings: how much is hardcoded in `<building>` against `layout="building"`? | check |
| C8 | Is an area inside an area a side path, even with `side="on"`? Areas in areas should act like areas in maps | check |
| C9 | The "Placement and layout" section gives map/area things that are really `layout="route"`'s. If the engine does so too, change the engine | check |
| C10 | Are `volume`/`pitch` on note blocks? They could be fields (runtime) rather than compile-time only | check |
| C11 | Does `wait until` use the reactive-values machinery of `when`? If that saves work it should; if not, why do `when`s require it? | check |

## Language changes (agreed or leaning)

| # | Point | Status |
|---|---|---|
| L1 | No exceptions for `on` and `changes`: rename the `on` field (e.g. `lever.powered`), make `changes` a keyword | agreed |
| L2 | `bool?` doesn't coerce to `bool`; write `== true` | agreed |
| L3 | `"bread"` coerces to an ItemKind where one is expected, as `"grass"` does to a block | agreed |
| L4 | `layout` is typed like any param (an enum), not special-cased. Events: typing too, if a good way exists | decide |
| L5 | `<turn>` with a signed angle needs no `dir` | agreed |
| L6 | Rename `layout="cluster"` to `layout="village"` | decide |
| L7 | Placement properties only on elements that are in the world | agreed |
| L8 | Tests need no `<map>`: one element, and the `<map>` is implied | agreed |
| L9 | Implement the test runner (`rmlc test`) | agreed, priority |
| L10 | Prioritise what is declared but does nothing yet (`test`, `sim`, cameras, `loot` on blocks, `quest.hint`...) | agreed, priority |
| L11 | Limits on iterations etc. overridable on the command line | decide |
| L12 | A warning when a `parallel` branch assigns the function's locals (it can't) | agreed |
| L13 | Entity attributes are type-checked | agreed |
| L14 | `command(...)`: removed at the completeness pass (decided 2026-12-04); it stays until then | done (answer) |

## Semantics to sort out (decide)

| # | Point | Status |
|---|---|---|
| S1 | What `ref T` is: "an element in the world" is wrong; "an element in the final tree" misses entities that were never in the tree (a spawned zombie as `ref Entity`). A semantic inconsistency | decide |
| S2 | Runtime state can't hold refs, though refs got numbers to be representable; entities outside the tree are the snag | decide |
| S3 | First-class text (strings) at runtime: what it would cost | decide |
| S4 | First-class lists at runtime (maybe a bad idea) | decide |
| S5 | Should `lamp_oil` (based on `honey_bottle`) be a subtype of it? | decide |
| S6 | Vanilla ids get special semantics; needed for type-directed resolution, but uncomfortable | noted |
| L22 | Features that make bounding summons trivial | decide |

## The agent review's findings

In `reference-review-findings.md` (parts 1-3, with evidence).

## Decisions (user, 2026-12-07)

Batches, each for one agent; the docs are rewritten after them, once.

**Batch A, checker and language:**
- L1: `lever.on` renamed `lever.powered`; `changes` a keyword (no exceptions to the keyword rule).
- L2: `bool?` doesn't coerce to `bool`.
- L3: a string literal coerces to an ItemKind where one is expected (`"bread"`), as to a block.
- L4: `layout` is an ordinary enum param. Events: **no declarations** (user); the events a component sends are
  inferred from its `emit`s and `bubble`s, and a handler is checked against those and against the built-in events of
  the element's kind (`on:pickup` on a zombie is an error).
- L5: `<turn>` with a signed angle needs no `dir`.
- L7: placement properties only on elements in the world.
- L8: tests need no `<map>` (check; probably so already, then only the reference says it).
- L11: command-line overrides for limits whose hitting is an error or a warning (iteration caps and the like),
  never for anything that changes a successful build's output.
- L12: a warning when a `parallel` branch assigns the function's locals.
- L13: entity attributes are type-checked.
- Silent no-ops become errors: `on use { }` as a member; built-in events on kinds that never send them.
- Errors only `build` finds move to `check` where they can (two map components; a runtime value reaching an item
  through a param; int state read in a build).

**Batch B, std and layout:**
- C6: `islet` removed (`<hill rise={2}>`).
- C7: `layout="building"` and `"floor"` choosable on other elements, if cheap; else out of the layout enum.
- L6: `layout="cluster"` renamed `layout="village"`.
- `chest.locked = false` replaces `unlock()`/`lock()` (a field, like `door.open`).
- S5: items as the game sees them: `has(honey_bottle)` counts every honey bottle, custom ones built on it included; an
  item component built on another counts as that one; `honey_bottle.vanilla` is the strict match.

**Batch C, runtime:**
- C2: `x.children` includes elements under a reactive `{% if %}`, guarded by whether they're shown.
- C3: an item a script gives is made when given (a decided sink), so its name can follow state; numbers in decided sinks
  via macros.
- C4/C10: counts, volume, pitch, effect levels and the like may be runtime numbers (macros); runtime `wait` durations.
- C11: `wait until` wakes on the sources `when` watches, polling only for what can't be watched.
- S3: runtime text: text state, text params and locals (storage strings; macros to build them).
- L9/L10: the test runner, and what is declared but does nothing (`test`, `sim`, `quest.hint`; cameras and `loot`
  after).

**Road trees** (C8/C9; decided 2026-12-03, now moved up): areas in areas act like areas in a map; what is `route`'s
belongs to `route`.

**Proposals first** (user to read): `Actor`, a type for live things that may never have been in the tree, `ref T` staying
an element of the final tree (S1/S2); summons through spawners a script sets off, with `.alive` (L22).

**Later:** S4 runtime lists. **Doc only:** D1-D13 and C1/C5, in the rewrite.
