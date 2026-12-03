# Proposal: build order and late placement (revision 4, consolidated)

Status: **tentatively accepted** (user, 2026-12-01). Revision 4 (2026-12-02) folds in the answers to
`late-placement-audit-3.md` and the interface discussion. **To be audited** on the changed parts
before implementation, with careful attention to kept blueprints (§6). Earlier material:
`build-order-and-roads.md` (revisions 1–2), its red-team, `index-audit.md`, `late-placement-audit.md`,
`late-placement-audit-3.md`. Road styles and the Mirefen are in §9–10 (still under discussion).

## 1. Pipeline

expand → initial state → **measure** → **layout** → **terrain ground** → **positioned builds and late
placement** (capped rounds, §5) → **light settle** → **splice** (once) → **terrain filler** →
switches → script compile → realize → report.

- **Terrain ground** shapes the land: heights, the road profile, water, settling and digging in
  buildings. Late elements can't change it.
- **Terrain filler** decorates: trees, ground cover, scattered rocks, sealing cave walls, the barrier
  fallback. It runs after the splice, so late elements count as occupied and nothing grows through
  them (audit 3, G).
- Attachments stay inside building layout (they feed it: claims before windows, the footprint). They
  share the build job with ordinary builds (`attachments-vs-builds.md`).

## 2. Why it is sound

1. Properties are immutable (fixed in expansion, never changed later).
2. Late placement adds to the **expanded** tree, not the source.
3. Late elements are **ignored by every measurement and layout**, including the phase that placed them:
   they take effect only in the late phase and must fit the space already reserved (§7).
4. Nothing reads layout results during expansion; nothing changes attributes or properties after it
   (audit 3 confirmed both).

## 3. Hooks, one per phase

A component may define hooks; each is called in its own phase (like CSS: intrinsic size, then layout):

- **`build`** (measure): draws blocks in its own local box; its blocks are its intrinsic size.
- **Measure hook:** sets its own footprint from the measurement of its own markup. It may be *larger*
  than the markup needs (reserving space). Pure in spirit: calling `place` from it is allowed but
  rarely sensible.
- **Layout hook:** arranges its own markup (as one unit) inside its footprint. It runs before the
  terrain ground, because the ground is levelled where children stand. Overflowing the footprint
  follows an `overflow` option: `error` (default), `visible` (unchecked), `clip` (blocks outside are
  dropped).
- **Positioned build** (late phase): runs after terrain ground, knowing its real box, its laid-out
  markup and real heights (for a road, its polyline: cells, heading, height, distance along).

Choosing your own footprint never happens late; only adding new children does (audit 3, C).

## 4. Late placement: the interface

`place(blueprint, at, facing, size?) -> ref`

- **Callable from any hook**, no restriction by phase. Every placement is a **request that takes
  effect in the late phase**, whichever hook made it.
- **`at`** is in the placer's own local frame, like the coordinates its `box` uses: meaningful before
  the placer's world position is known. **`facing`** is relative to the placer's facing.
- **`size`** (optional): by default the blueprint sizes itself (its own measurement). With `size`, it is
  laid out into that size, as a container with a declared size would be.
- **Returns a reference**, as if the placed element carried a `ref`: usable from runtime code and from
  hooks in later phases; not something to measure or move in the hook that placed it.
- **Only blueprints are placeable:** element literals, and element-valued params or properties. A
  reference to an existing instance (your own children, an entry of `T.all`) is not a blueprint, so
  nothing already in the tree can be moved.
- **The placed element** is expanded at its placement (path under the placer; inherited properties
  from the placement site; its own random draws), built, measured, and settled lightly: it stands on
  the ground or deck as it is, with footings down to the bed where needed.
- **What may be placed:** build props, entities, blocks, groups, and **buildings** (they stand on the
  ground as it is, with the foundation filled down; no settling at the median and no digging in:
  audit 3, H). Not areas or route logic (`<turn>`, route groups).
- **Blueprints:** attribute values are evaluated where written. No `ref` in a blueprint; `#id` and
  `<spawn/>` are allowed, with an error if placed more than once. A genuinely late `#id` read by code
  that runs before the late phase fails with a message saying so.
- **`T.all`** read before the late phase doesn't include late instances; runtime code (compiled after
  the splice) sees them. Accepted and documented, not an error.

**Stage 3 done (2026-12-03):** `place`, positioned builds, rounds, the splice, late buildings,
hidden cases, the placement check and the probe test: docs/LAYOUT.md "Late placement", LANGUAGE.md
§8 "Placing from a build", `src/late/`. A positioned build is `fn build(box: Box, ground: Ground)`:
`box.size` and `ground.height(x, z)` are the whole interface so far. Not done: the measure and
layout hooks (§3), road styles (§9), the Mirefen (§10). The probe test edits the example's source
instead of hooking into the phase, so the compiler holds no test code.

## 5. Rounds, reactivity and the splice

- **Rounds:** late elements may place more; rounds run until one places nothing, with a hard round cap
  (an error naming the chain) and expansion's shared caps.
- **Reactive placers:** a build reading runtime state without a listener runs once per look
  (precomputed variants), as today. A **placement check**, like the draw check: every look must make
  the same placements (same blueprints, positions, sizes), else an error naming the read that made
  them differ (audit 3, E; replaces "a reactive placer can't place").
- **Placers in hidden cases** of a reactive `{% if %}` are walked too (`Placed::cases`); their late
  elements go into that case and appear and disappear with it (audit 3, D).
- **Splice:** after all rounds, the expanded tree is cloned once and the late subtrees inserted under
  their placers; the laid-out tree is rebound by instance path. Late nodes are **ordered after all
  original nodes** for anything numbered in tree order (room ids, the static stand-in), so adding late
  elements never renumbers original ones (audit 3, I).
- **`own_box`** (regions, click boxes) leaves late descendants out.
- **A component whose root is `layout="contents"`** keeps a node of its own (always, for consistency):
  its own children still spill into the parent; the node holds only its late children and has no box
  that affects layout (audit 3, J).
- Everything after the splice (terrain filler, switches, script, realize, report) is unchanged and sees
  late elements as ordinary ones.

## 6. Kept blueprints and compile-time child reads (audit 3, B)

**Stage 1 done (2026-12-02):** kept blueprints as a handle in the value (`Value::Markup(Blueprint
{ n, id })`), `{x}` places a kept element, one expander shared by expansion, builds and
attachments, bags chained builds → attachments → script (docs/EXPANSION.md, "Element values").
`place` and late expansion are later stages.

**Stage 2 done (2026-12-02):** compile-time child reads (docs/EXPANSION.md, "Compile-time reads
of elements"). `{% for x in children %}` (any loop over markup) decides the templating where it
was written, without expanding elements, and iterates one blueprint per element; `x.tag`,
`x.param` (as written or defaulted) and `x is T` (a component, record type or kind) read a
blueprint through a shallow prototype against a restored bags snapshot; a build's markup param
that its markup placed is the placed instances (params as placed; a record's element param is the
handle). The checker types `x.param` after `x is T`, and makes params and `tag` errors in
runtime code.

Today an element value becomes `Value::Markup(count)` when an instance is recorded
(`expand/eval.rs` `val_to_value`): the instance tree is owned data, while a thunk borrows the parsed
source and its writer's scope. This was the easy choice in the first expansion commit, not a semantic
one, and it leaves a seam: runtime code can read instances, compile-time code sees only a count.

- **Keep the thunks** in a side table next to the instance tree, keyed by (instance path, param or
  property name), so builds and hooks get real element values (to place, or to read params from).
- **Compile-time reads of child instances and records**, matching what runtime code can read
  (BACKLOG "compile-time inspection of a child element"). This also unblocks dressing records.
- **One expander** shared by build runs and late expansion (static inits, counts survive); **bags
  chained** builds → attachments → late → script, not forked.

## 7. Room and overflow

Dressings go **on** the road (nothing to reserve) or **beside** it (the road style declares a strip at
measure, sized from each blueprint's prototype measured against a bags snapshot restored afterwards).
Late placements that don't fit follow the placer's overflow policy: **drop** (default), **override**,
**error**. Dropping needs an occupancy index of leaves and earlier late placements.

## 8. Checking it stays correct

No per-commit rule and no registry (the stages are heterogeneous code). A **probe test**: a test-only
hook injects a fixture late element (state, a handler, reactive looks, an `#id`) at one placer per
example map and asserts that `Initial`, the build table, the script tree (nodes, ids, boxes), switches,
realize's output and the report all contain it (tiny map in the fast tier, every example in the full
tier). One line in ARCHITECTURE.md: "a new stage before the splice must handle late elements; the late
probe test must pass".

Plumbing from audit 3 (F, J), no design change: `Initial::add(subtree)` per round (A); measure needs only
the frame and the attachment builder; the sink check re-enters at the placer's context; start late
expansion at the placer's nesting depth; late subtrees get their own lifetime, rebound at the splice;
`placeholders`/`explain` don't show late elements (note it); `find_spawn` reruns after the settle.

## 9. Road styles (superseded by `road-styles.md`, 2026-12-03)

- An inherited property `road` holds a road-style element (style-settable); road styles are
  components of kind `-> Road`. The std `road`'s positioned build gets the whole polyline, so it bends,
  climbs and turns.
- **`border` is an ordinary inherited property** (set by styles or on an area); the road style's
  `border` param defaults to it. `road={<simple_road border=.../>}` is the deeper way underneath; the
  main way being a shorthand on top of it is fine.
- The terrain reads what a road style declares (crosses water, strip width) through the kept
  blueprint (§6): the style's element is expanded once per area at a reserved, non-spatial path.
- Dressings are records holding a blueprint. The record can't be called `<along>`: `along` is a
  declared placement attribute that nothing reads any more; remove it and free the name.
- Boardwalks are a terrain mode (corridor not held dry, profile at water+1, a graded ramp where it
  meets ground); the terrain draws the deck, the style's build adds dressings. Connectors are always
  ground roads; a boardwalk ends at the area boundary with a ramp.
- One road system is not a prerequisite: the positioned build's view is over segments, so streets and
  side paths can join later.

## 10. The Mirefen (superseded by `road-styles.md`, 2026-12-03)

- A marsh stays wet round a road whose style crosses water; otherwise the road gets a dry line.
- No islet rule.

## Related decisions

- `stilts` becomes an inherited property.
- Self-placement: only unconditional self-placement is an error; the rest is bounded by caps.
- The `contents`-root click-box and `BOX_<id>` bugs: not worth fixing (user, 2026-12-02).

## Decisions after audit 4 (user, 2026-12-02; `late-placement-audit-4.md`)

- **Kept blueprints** are a handle inside the value (`Value::Markup { n, id }` into an arena of thunks
  held by the shared expander), not a side table keyed by path (B1). Placing `{x}` for a property
  holding an element places the element, not text.
- **`place` returns a reference value** usable inside the hook that placed it: kept in locals, passed
  into later placements' attributes (a lamppost pointing at its neighbour). Getting it to runtime code
  waits for a language-completeness pass (compile-time hooks can't write runtime state, and lists
  have no insertion yet) (B2).
- **Numbering:** a reserved late path segment; rooms, the static stand-in, `T.all` and the report put
  originals first; the probe test checks original numbering is unchanged (B3).
- **`contents`-root components:** hooks and `place` on them are an error; no node is kept; late nodes
  never need a boxless parent (D1, D2; replaces §5's "keeps a node").
- **Names:** `overflow` (`error`/`visible`/`clip`) is the layout hook's; late placements that don't fit
  use a `place` argument, `blocked: drop | override | error` (D3).
- **Road style:** the per-area road instance the terrain reads is also the road's placer; it draws in
  world coordinates (D4).
- **Placement check:** two looks place "the same thing" when their expanded placements are equal
  (same elements, attributes and positions), not when they came from the same source line (D5).
  Blueprints hold no paths (only unexpanded markup and the writer's values); only the placed
  copies' own paths are left out of the comparison. References inside attributes are compared.
- **Measure and layout hooks can't read runtime state** (an error), as `{% for %}` in markup can't (D6).
- **Late buildings** sit at the median ground height like other buildings, but without the digging and
  settling: inside the footprint, cells above the floor become air and the plinth fills down below it;
  outside the footprint the ground is untouched (D7).
- The BACKLOG item "builds that adapt to their markup" is superseded by §3.
