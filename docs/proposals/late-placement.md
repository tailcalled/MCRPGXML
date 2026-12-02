# Proposal: build order and late placement (revision 3, consolidated)

Status: **tentatively accepted** (user, 2026-12-01); to be audited before implementation.
Consolidates `build-order-and-roads.md` (revisions 1–2), the red-team
(`build-order-and-roads-redteam.md`), the audits (`index-audit.md`, `late-placement-audit.md`)
and the decisions since. Road styles and the Mirefen are in §8–9 (still under discussion).

## 1. Pipeline

expand → initial state → **measure** (intrinsic builds) → **layout** → **terrain** →
**positioned builds and late placement** (in capped rounds, §4) → **light settle** →
**splice** (once) → switches → script compile → realize → report.

- **Intrinsic builds** (a pure `build` with no layout inputs: lamppost, wagon) run at measure:
  their blocks are their size.
- **Positioned builds** run after layout and terrain, knowing their real box, their laid-out
  markup, real heights and (for roads) their polyline. A component may choose the size and
  placement of *its own markup* (as one unit) and add new children with a given size and
  placement (the user's hook; not a per-child layout of a list, which stays shelved).
- **Attachments** stay measure-phase builds local to their building (they feed layout: claims
  before windows, footprint).

## 2. Why it is sound

1. Properties are immutable (fixed in expansion, never changed later).
2. Late placement adds to the **expanded** tree, not the source (source markup is syntax for
   attribute values).
3. Late elements are **ignored by the measure and layout of their siblings and parents**: they
   exist only after those ran, and must fit in space already reserved (§5).

## 3. Late placement

A positioned build returns (blueprint, position, facing). For each, the compiler expands the
blueprint at its placement (tree path under the placer, e.g. `<placer>/late/...`; inherited
properties from the placement site; its own random draws in a fixed order), runs its intrinsic
build, measures it, places it, and settles it lightly onto the ground or deck (no terrain
reshaping: late elements can't shape the ground).

- **Blueprints:** element values (`post={<lamppost/>}`, the slot form, or a type shorthand). Attribute
  values are evaluated where written; path, properties, draws and state come from each placement.
  No `ref` (it is the writer's lexical name); `#id` and `<spawn/>` allowed, an error if placed more
  than once; placement attributes allowed (relative to where the placer puts it).
- **What may be a late blueprint:** build props, entities, blocks, groups, and buildings (given the
  attachment builder at late time). **Not areas** or anything with route logic (`<turn>`, route
  groups): they depend on headings and frames only the map's layout has.
- **A positioned build that reads runtime state can't place late elements** (late placement is a
  once-off at compile time; no reactive placers).
- **Late `#id`s:** a blueprint placed in a component's own markup is expanded like any element; only a
  genuinely late `#id` read by code that runs before late placement fails, with a message saying so.

## 4. Rounds and the splice

Late elements can themselves have positioned builds that place more. Placement runs in **rounds**
(each round's new elements may place the next round's), attached to the *new*, unborrowed subtrees,
until a round places nothing, with a **hard round cap** (an error naming the chain). There may be
**several late points** (after layout for 2D placers, after terrain for those that need heights);
all rounds complete before the splice. Then the expanded tree is **cloned once** and the late
subtrees spliced in under their placers; the laid-out tree is rebound to the new tree by path.
`Initial`, `find_spawn` and `fit_containers` run again over the spliced trees. Everything after the
splice (switches, script, realize, report) is unchanged and sees late elements as ordinary ones.

## 5. Room and overflow

Dressings go **on** the road (a lamppost on the border block, an arch over it: nothing to reserve)
or **beside** it (needs reserved room: the road style declares a dressing strip at measure, sized
from each blueprint measured once as a prototype at its largest look). Each `<along>` has an
overflow policy: **drop** (default), **override**, **error**. No global overlap check for dressings.

## 6. Shared code between the main pass and late placement

Each stage before the splice exposes **one step function** "enter this node in this context". Its
main walk is that step folded over the tree; late placement folds the same step over the ancestors
to rebuild the context at a path, then applies it to the new subtree. Stages: expansion (its
`pieces` re-entry), the sink check (`places::Walk::node` with "Ctx at path"), the build table
(append), measure (`Measurer::items` + `place`), the light settle (`settle_free`). Expansion state
(bags, `static_inits`, counts, depth, kept blueprints per `(path, param)`) survives into late
placement instead of being rebuilt.

## 7. Related decisions

- `stilts` becomes an inherited property (today a layout flag).
- Positioned builds with finite runtime inputs get precomputed looks like reactive builds; unbounded
  inputs use `box` at runtime with `when <value> changes`.
- Self-placement: only unconditional self-placement is an error; the rest is bounded by caps.
- The placement count is static and follows params to their uses.

## 8. Road styles (under discussion)

- An inherited property `road` holds a road-style element (style-settable); road styles are
  components of kind `-> Road`. The std `road` is featureful; its positioned build gets the whole
  polyline (cells, heading, height, distance along), so it bends, climbs and turns.
- Dressings are records, `<along every={12} side="both"><lamppost/></along>`, holding their child as
  a blueprint (`pub let thing: Element`); the road's code repeats them (late placement).
- A `simple_road` configures `road` from inherited properties (border, one dressing, spacing, side)
  so styles can set everything attribute-only. `border` may be a `road` attribute or a
  `default_road` property.
- The terrain asks the road style what it needs (declared data): a plain road needs ground; a
  boardwalk is a deck and crosses water.
- Connectors between areas with different styles: both draw their normal road over each other at
  first; look before designing more.
- One road system for the main road and offshoots, width by kind; block mixes in palettes.

## 9. The Mirefen (under discussion)

- A marsh stays wet round a road whose style crosses water (a boardwalk); otherwise the road gets a
  dry line.
- No islet rule (an islet is a thin `<hill>` wrapper, possibly removed).

## Open points

- The positioned build's interface (what `Laid` exposes; how a road gets its polyline and heights).
- How a road style that crosses water interacts with the terrain's profile, water stability and
  the barrier.
- How `<along>` placements are addressed (paths, `#id`s).
