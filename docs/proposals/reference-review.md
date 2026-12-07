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

(to be added)
