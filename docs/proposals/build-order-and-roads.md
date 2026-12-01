# Proposal: measure → layout → build, late placement, road styles, the wet Mirefen

Status: **under discussion** (user and main session, 2026-12-01). Not decided; written down so it
can be red-teamed against the current code and docs. Related backlog items: "Builds that adapt to
their markup", "Road styles", "The Mirefen isn't wet where it matters", "Village streets use the
main road system", "Hard-coded block mixes move into palettes", `layout="hub"` (road graph).

## 1. Pipeline order: measure → layout → build (like the web)

Today: expand → initial state → build + measure → layout → terrain → script compile → realize.
Proposed, per node:

- **Measure** (bottom-up): a pure `build` with no markup (a lamppost, a wagon) runs here; its
  blocks are its intrinsic size (like an image's natural size: today's build-then-measure, a safe
  special case). A container measures its children, then derives its own size from them or from
  a declared `size`.
- **Layout** (top-down): positions and facings, from measured sizes only.
- **Build** (after layout): components whose drawing depends on layout (*positioned builds*) run
  knowing their real box, their laid-out children, and (for roads) their real polyline. Today's
  attachments are positioned builds in disguise (they run inside the building's layout).
  Distinguished by signature (e.g. `fn build(box: Box, contents: Laid)`).

## 2. Late placement

A positioned build may create elements (lampposts along a road). It returns (blueprint, position,
facing); the compiler expands each blueprint there (tree path under the placing component,
inherited properties from the placement site, its own random draws in a fixed deterministic
order), runs its intrinsic build, measures it, and inserts it into the laid-out tree before the
terrain. From then on it is an ordinary instance (settled on the ground by the terrain, state,
reactivity, `#id`s, realize).

Rules: a positioned build can't change its own size or anyone else's layout; what it places must
fit in space already reserved (overlaps are errors, as for `at=` marks). Sizes come from measure
(declared, from children, or a size rule independent of its own drawing).

**Why this is sound (user's framing):** properties are immutable (fixed in expansion, never
changed later), and late placement adds to the *expanded* tree, not the source tree (the source
markup is just syntax for attribute values: element literals are values). So nothing that runs
later can alter what expansion read; there is no cycle. Positions and sizes are never properties.
And third (user): **late-placed elements are ignored by the measurement and layout of their
siblings and parents.** They exist only after those have run and must fit in space already
reserved, so their arrival can't invalidate any size or position computed before them.

## 3. Element-valued attributes (Claude's idea; follows from elements as expressions)

`road={<road border="stone_bricks">...</road>}`, `post={<lamppost/>}`, or a type as shorthand
(`post=lamppost`, like `give(lamp_oil)`). Semantics = slot rules per placement: attribute values
are evaluated where the element is written (lexical: the writer's params and locals); tree path,
inherited properties, random draws and state come from each placement. An element value is a
blueprint; each placement is an instance (ten lampposts = ten instances, own picks, own state).

## 4. Road styles

- An inherited property `road` holds a road-style element (style-settable). Road styles are
  components of kind `-> Road`; the checker knows what fits.
- The std `road` component is featureful; its positioned build is called per area's road with the
  whole polyline (cells, heading, height, distance along), so it bends, climbs and turns (today's
  `causeway` is a fixed straight box).
- Dressings along the road are data, not a markup loop: records like
  `<along every={12} side="both"><lamppost/></along>`; the record holds its child as a blueprint
  (`pub let thing: Element`), not a placed instance. The road's code repeats them (late placement).
- A `simple_road` configures `road` from inherited properties (border, one dressing, spacing,
  side) so styles can set everything attribute-only.
- Material properties stay properties: width, border, block mix (`palette.path_mix`), winding,
  slabs.
- The terrain asks the road style what it needs: a plain road needs ground (a dry line through a
  marsh); a boardwalk is a deck and crosses water, so the marsh stays wet under it.
- Unify the main road (terrain-painted) and offshoots (village streets, side paths: `Thing::Paving`)
  into one road system, width by kind.

## 5. The Mirefen and water

- Water belongs to its container: an islet inside a marsh or lake is surrounded by water (the
  container guarantees a ring round islets it holds); an islet anywhere else is an error ("an islet
  needs water around it: put it in a `<marsh>` or `<lake>`").
- A marsh is wet round its road when the road style can cross water (a boardwalk); otherwise the
  road gets a dry line.

## 6. Hubs and road graphs (decided earlier, for context)

A node's size never depends on its connections: measure each node, place the nodes, connect
(roads end at a node's edge and join its own road network at the nearest road cell), then resolve
exits as named spots in a second pass, whose elements must fit in space already reserved.

## Open points

- The exact contract of a positioned build (what `Laid` exposes; how a road gets its polyline and
  heights, given the terrain decides heights after layout).
- How a road style that crosses water interacts with the terrain's profile and the barrier.
- Whether `<along>` placements are elements in the final tree (paths, `#id`s) and how they're
  addressed.

## Revision 2 (after the red-team, `build-order-and-roads-redteam.md`, and the user's answers, 2026-12-01)

Still under discussion. Changes to the above:

- **Pipeline:** layout → terrain (driven by data a road style *declares*: width, whether it
  crosses water, what it needs beside it) → positioned builds with real heights → late placement
  plus a light settle (stand on ground or deck, no terrain reshaping) → realize. Late elements
  can't shape the ground (red-team 1).
- **The hook (user's proposal, corrected):** not a list-of-children layout (that is the shelved
  custom layout). A component may choose the size and placement of *its own markup* (as one unit)
  and add new children with a given size and placement.
- **Attachments** are not positioned builds: they stay measure-phase builds local to their building
  (red-team 4; no change for them).
- **Dressings:** placed *on* the road (a lamppost on the border block, an arch over the road, a
  tunnel's ribs) or *beside* it. Only "beside" needs reserved room. Each `<along>` has an overflow
  policy: drop (default), override, error. No global overlap check for dressings.
- **Late instances** live under their placer's node (they move with it; removals such as
  `drop_windows` take their late descendants too) and are added to every index (state, ids, refs,
  script tree, spawners, sinks) through a store of late instances (red-team 3, 5).
- **Blueprints:** no `ref` (it is the writer's lexical name, meaningless once passed on). `#id` and
  `<spawn/>` are allowed, with an error if the blueprint is placed more than once. Placement
  attributes are allowed (relative to where the placer puts it).
- **Slots are parameters:** `post={<lamppost/>}` and `<lamppost slot="post"/>` are the same thing,
  a blueprint, which becomes an instance only where the component includes it (red-team 10 was
  mistaken). `border` may be an attribute of `road` or a `default_road` property.
- **`<along>`** stays a record (data); the loop possibility is inherent in templating (user
  accepted).
- **Randomness:** edit-locality of minor draws in positioned builds doesn't matter; determinism
  (same sources and seed, same output) holds.
- **Connectors** between areas with different styles: start with both areas drawing their normal
  road over each other, and look.
- **Islets:** no islet rule; possibly remove the `islet` component (a thin `<hill>` wrapper).
- **Reactive positioned builds:** listeners re-run the build when their parameters change (a new
  sink kind, "re-run the build"), with a lint for a reactive attribute nobody listens to.
- **Existing bug to check (red-team 6):** a `<building>` in a reactive `{% if %}` may lose its
  attachments in the switch's own layout of its cases.
- **`#id` in blueprints** (user, 2026-12-01): no rule needed. A blueprint placed in a component's
  own markup is expanded like any element; only a genuinely late `#id` fails, and then the error
  says so ("`#x` is placed after layout (by `<road>`'s build), so it can't be read here").
- **Indexes:** each index exposes one `add(instance)` and is only built through it (expansion folds
  it over the tree; late placement calls it). An audit of every index comes first, for sign-off.
- **Reactive positioned builds:** finite runtime inputs (true/false, enums, small ints) give
  precomputed looks as reactive builds do today; unbounded inputs use `box` at runtime (BACKLOG).

