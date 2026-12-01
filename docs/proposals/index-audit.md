# Audit: indexes built from the instance tree (2026-12-01)

For the proposal `build-order-and-roads.md` (late placement): every lookup table the compiler
builds from the expanded tree, and what an `add(instance)` convention would change. Read-only
audit by an agent; file:line as of master on 2026-12-01. **Awaiting the user's sign-off.**

Pipeline today (`compile.rs:532-600`): expand → `Initial::new` → `build::run` → `layout_with`
(attachments built late inside it) → terrain + settle → `Switches::new` → `script::compile` (its
own `Tree` and its own second `Initial`) → realize.

Shapes: **PI** per-instance (the loop body needs only the instance); **FW** first-wins
(`or_insert` / early return); **ORD** order-dependent (tree order or a numbering matters);
**CTX** needs state from ancestors or other instances.

| # | Index (file:line) | Maps | Built when, from what | Shape | What `add(inst)` needs / risk | Test? |
|---|---|---|---|---|---|---|
| 1 | `Initial.states` reactive.rs:30,50-53 | (owner, state) → initial value | after expansion, one `root.walk()`; built 3 times independently (compile.rs:532, expand/places.rs:23, script `Compiler::new`) | PI | easy, but 3 copies: should be one shared `Initial` | reactive.rs:528-570 |
| 2 | `Initial.ids` reactive.rs:32,55-57 | `#id` → path | same walk | FW (checker makes ids unique) | `add` must error on a collision; misses `script_items` while `Tree` has them (existing inconsistency) | indirect |
| 3 | `Initial.refs` reactive.rs:33,58-63 | (owner, ref) → Vec<path>; `.first()` | same | ORD | fine if late items never share a key (no `ref` in blueprints) | indirect |
| 4 | `Initial.owners` reactive.rs:35,64 | path → owner | same | PI | easy | — |
| 5 | `Initial.entities` reactive.rs:38,65-78 | entity path → written health | same | PI | easy | — |
| 6 | `Expansion.placeholders` expand/mod.rs:352-361 | name → Vec<path> | end of expansion | PI+ORD | append fine (report only) | layout, unread tests |
| 7 | `places::check` expand/places.rs:22-29 | sink diagnostics | end of expansion, recursive | CTX (Ctx, owner tag, entity_if from ancestors) | needs `add(instance, ctx)` | check tests |
| 8 | `Builds.boxes/reserved/variants` build.rs:33-41,99-128 | path → BuildBox/extent/variants | build stage, pre-order | ORD + stateful (shared sequential bags; variants snapshot/restore) | late builds must run after all regular ones in a fixed order; thread `Builds.bags` on | build.rs tests |
| 9 | attachment builds build.rs:60-79 → `Measurer.late` layout/mod.rs:435 | box per attachment | during layout, continuing the bags | ORD | out of scope (attachments unchanged) | switch_tests.rs:131 |
| 10 | `Measurer` maps layout/mod.rs:411-457 | scratch state of one layout run | during layout | per run | not indexes; late items ignored by layout | turn_tests |
| 11 | `find_spawn` layout/mod.rs:1550-1575 | the single `<spawn/>` | after layout | count | a late `<spawn/>` needs a re-count/re-error and moves `Layout.spawn`, `Tree.spawn`, `frame_at`: risky | check/tests.rs:1906 |
| 12 | `check_overlaps` layout/mod.rs:1582-1630 | pairwise leaf overlaps | after layout | whole-set, CTX | stays out (no global overlap check for dressings) | layout tests |
| 13 | terrain `units()` terrain/mod.rs:208-221, `shaped.sites` shape.rs:237, paved, features | rigid pieces, sites, road cells | terrain | CTX | stays whole-tree (late items can't shape the ground); the light settle is new | terrain tests |
| 14 | `Switches.list` switches.rs:80,163-214 | switch index → Switch | after terrain | numbering + CTX (`within`) | append gives new indices; `add` needs the ancestor `within` | switch/reactive tests |
| 15 | `Switches.entities/boxes/spawners/blocks` switches.rs:82-91,214-240 | path → case entity/box/... | same | CTX | as 14 | switch_tests |
| 16 | `Switches.builds` switches.rs:93,195-210 | Vec of reactive builds ↔ `build_conds[j]` | same | ORD | append OK | reactive_tests |
| 17 | `Switches::anchor` switches.rs:243-262 | per switch: one position per chunk | after the walk | FW per chunk | recompute, or an append-only rule | indirect |
| 18 | `Tree.nodes/parent/refs/ids` script/tree.rs:20-25,92-112 | path → instance/parent; refs; ids | script compile, `index(n, parent)` | already per subtree; FW on repeated path and ids | closest to the convention; already late-adds `script_items` (tree.rs:60-73); collision caveat as 2 | none direct |
| 19 | `Tree.boxes/roads/leaves/shells` tree.rs:27-33,75-88 | path → box/road/thing/shell | from `layout.root.walk()` | PI, FW (marker child shares a path) | easy given the placed box; `own_box` unions by path range | indirect |
| 20 | `Tree.statics` tree.rs:39, script/mod.rs:427-439 | static path → first instance in path order | `Compiler::new` | FW by path order | "first" becomes "first added": semantic change, low risk, needs a test | static_tests |
| 21 | `records_of` (T.all) script/mod.rs:708-719, `elements_of` 724-735 | type → record paths sorted by source | on demand over `tree.nodes` | derived query | late records appear automatically once in `tree.nodes`; whether wanted is a language decision | script, runtime tests |
| 22 | report `records()`, `param_elements`, `entity_of`, `any_bound`, `spawners::templates`, lower.rs:1393, debug ids | various | on demand, walking `Instance.children`/`walk()` directly | walk-based | **hidden risk**: a side store of late instances is invisible to them unless they go through `Tree` (or `Tree` gets `children(path)` including late items) | partly |
| 23 | script emit passes over `tree.nodes` (states, functions, entity setup, events, sinks, spawners, spawned watch, usable items) | code keyed by path | script compile | mostly PI; `states`/`usable_items` dedup first-wins; `sinks`/`spawners` two-phase | pick up late nodes for free if they're in `tree.nodes` before `Compiler::run`; emitters, not indexes | sink, entity tests |
| 24 | `ents.regions`, region/health watchers entities.rs:100,483 | Vec in discovery order | demand-driven | ORD | not tree-built: out of scope | entity tests |
| 25 | realize: `anchored_in_builds` realize.rs:153-168, roads, unit paths, marks, lifts, signs | various | realize, walk of `Placed` | PI except anchored (siblings) and draw order | randomness/UUIDs are `fork_path`, order-free; late items drawn last win overwrites | indirect |
| 26 | report: sites compile.rs:73-100, id_boxes 103-113, records 179 | lists, id → box | after realize | walk-based, FW | as 22 if late items aren't in `Placed` | structure, entity tests |
| 27 | param-audit recorder expand/reads.rs (tests) | (element, attr) reads | on each `Instance::attr` | not tree-built | nothing to add | param_audit_tests |

## What the convention would change

- **Already in shape:** `Tree::index(n, parent)` (18), with a working precedent of late-added
  subtrees (`script_items`); the `Initial` walk body (1–5); `Tree` boxes (19); the build loop body (8).
- **`add` needs more than the instance:** `places::check` (Ctx), `Switches` (ancestor `within`),
  realize's `anchored_in_builds` (siblings): the signature is `add(instance, parent_context)`, or
  these stay whole-tree.
- **Order-dependent or first-wins, where `add` changes meaning:** build draws (late items after
  everything, fixed order); `Tree.statics`; `ids` (first-wins becomes a collision error);
  `Switches` numbering and anchors; static and usable-item dedup; `find_spawn` (moves the spawn).
- **Biggest structural risks:** many consumers walk `Instance.children` / `Placed.children` directly
  (22, 26, realize, debug), so a side store is invisible to them unless late items are also spliced
  into the `Placed` tree or every subtree walk goes through one accessor; and `Initial` is built
  three times independently, so one shared, add-able `Initial` is a prerequisite.
