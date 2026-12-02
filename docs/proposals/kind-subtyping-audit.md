# Audit: what kind subtyping would cost (2026-12-02)

Read-only audit (an agent) for the user's decision on: kinds declaring one parent kind
(`Area: Region`, `Landform: Region`), landforms no longer transparent, `<group>`'s type the union of
its children's types, and removing the unused `Site` kind. Line numbers are on master 2026-12-02.

**Status: implemented 2026-12-02** (docs/CHECKER.md, "Kinds", "Landforms", "`<group>`").

**Verdict: moderate.** The code is cheap (~150–250 lines, ~15 files, mostly 1–5-line edits); the cost is
in meaning: non-transparent landforms break one example and change which slots accept a landform.

## Core changes
- `fits` (`check/types.rs:150-153`): "`e.kind` is `a.kind` or an ancestor". `fits`/`join` have no
  `Env`; use a precomputed ancestor bitmask per `KindId` (17 kinds, all from the prelude).
- `join` (`types.rs:172`): different kinds give `Element` today; should give a union (or the nearest
  common ancestor).
- Parser (`syntax/parser/mod.rs:614,639`): `native kind X: Parent`; kind collection (`env.rs:405-417`)
  gains parents with errors for unknown, later-declared or cyclic parents.
- `Env::receivers` (`env.rs:333-341`): member lookup walks the ancestor chain.
- `x is T` (`expr.rs:1044`) must accept either direction; narrowing (`flow.rs:154`) keeps the narrower
  type; runtime `is` (`script/lower.rs:1247`) accepts subkinds.
- Error messages could list subkinds ("`Region` (`Area`, `Landform`)").

## Comparison sites (59)
- **Must change (10):** `types.rs:152, 172-173`, `env.rs:409, 337`, `markup.rs:159, 181-188, 472`,
  `expr.rs:1044`, `flow.rs:154`, `lower.rs:1235-1247`.
- **Exact kind by name (8):** `places.rs:164`, `markup.rs:1601, 1729, 1734`, `expr.rs:996`,
  `events.rs:430-437`, `expand/markup.rs:207-215`, `script/mod.rs:789-796`: only matter if Item, Entity,
  Map or Record get subkinds; one `Env::is_kind(t, name)` helper would cover them (worth doing anyway).
- **Handled by `fits`/`join` (12)**, **unaffected lookups (~15)**, and **~35 back-end checks of native
  tags** (layout, terrain, realize, script): these never read checker kinds.

## Already wrong or lazy today (worth fixing anyway)
1. Landforms fit any element slot (`markup.rs:472-477, 159-160`): `<chest><hill/></chest>` passes,
   contradicting CHECKER.md's "goes wherever what it holds may go".
2. Group-rooted components (`square`, the lamplighter's `hall`) get kind `Unknown` and fit anywhere.
3. `x is T` is one-way (`expr.rs:1044`): `x is Prop` on a `lamp` errors "never a Prop".
4. `join` drops `comp` (`types.rs:173`): `if c {#a} else {#b}` over two lighthouses loses their `pub fn`s.
5. `join` widens different kinds to `Element`, which then fails `[A | B]` slots; should be a union.
6. Runtime `is` is exact and gives false for `Unknown`-kind components.
7. Built-in event handlers don't check their element param (`events.rs:149`), unlike custom events.
8. `Is::component` (`places.rs:164`) classifies `Unknown`-kind item/entity components as `Other`;
   `compile.rs:725` `WRAPPERS` lists 5 of 9 landforms (a fourth copy of the landform list, with
   `markup.rs:82`, `terrain/features.rs:52` and the prelude).

## Interactions
- Registry choice by slot (`markup.rs:295-353`) filters with `fits`: a parent kind behaves like today's
  union of its subkinds; `Region` covers no registry kind.
- **Non-transparent landforms break `examples/lamplighter/areas/mirefen.rml:24-25`**:
  `<wisp_trail><sunken_cache/></wisp_trail>`, where `sunken_cache` is rooted in `<islet>` and `wisp_trail`
  takes `[Prop | Entity]`. Landforms *are* used at prop level. The map's `[Area | Turn]` must become
  `[Region | Turn]` (mirefen and gulls_tooth are landform-rooted areas). One parent can't say "a landform
  holding a building fits where buildings fit".
- `-> Kind`: declaring an ancestor works; a landform-wrapped area can't declare `-> Area`.
- Group as the union of its children: group-rooted components get real types (fixes 2); an empty group
  needs an explicit type; the "records fit anywhere" rule (`markup.rs:637`) must apply per alternative.
- `Site` is unused (no `-> Site`, nothing returns it): safe to remove.

## Size
Rust ~120–180 lines plus ~60 test lines; prelude ~15; sources 5–10 (std landforms and places, the
lamplighter); docs CHECKER/LANGUAGE/TERRAIN. Unions a hierarchy would simplify: `[Prop | Entity]` (47),
`[Area | Site | Building | Prop | Entity]` (7), `[Site | Building | Prop | Entity]` (3), `[Floor | Prop]`,
`[Room | Prop]`, `[Drop | Trade]`, `[Lore | Page]`.
