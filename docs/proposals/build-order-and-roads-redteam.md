# Red-team of `build-order-and-roads.md` (2026-12-01)

A read-only review of the proposal against the docs and the code, by a reviewer agent. Findings
as reported, most severe first; file and line references are as of master on 2026-12-01. The
user's responses are in the conversation; the proposal is revised from them.

## Blocks the design

**1. A positioned road build needs heights, but its placements are meant to come before the
terrain.** The proposal inserts late elements "before the terrain" so the terrain can ground them,
but the road's own drawing (deck, slabs, posts, bends that climb) needs the graded profile, which
only exists after `terrain::build` (`compile.rs:534`, TERRAIN.md steps 2/8/11). One
`fn build(box, contents: Laid)` can't both place before the terrain and draw with heights after
it. The terrain also needs "deck or ground", barrier, water and corridor needs before it solves,
so those must be static data on the style; reading data from an element value at compile time
doesn't exist yet (BACKLOG "Compile-time inspection of a child element"). Fix, either (a) two
entry points: a 2D placement step after layout and a draw step after terrain; or (b) layout →
terrain (driven by the style's declared fields: width, crosses water, dressing strip) →
positioned builds with real heights → late placement + a light settle (stand on ground only, no
terrain reshaping) → realize. Late elements then can't shape the ground; say so as a rule.

**2. Nothing reserves the space that dressings need.** An area's lanes start right at the 3-wide
road and sided children and scattered props take the cells beside it (LAYOUT.md "An area");
connectors (12–24 blocks between areas) and turn arcs have no lanes at all (`route.rs:1394-1446`);
hub connectors belong to no node; cluster streets are computed inside layout; underground the
tunnel is carved only for the road and what layout placed. And the proposal expands each
blueprint at placement, so its size isn't known while layout reserves room (`height={3~5}`
differs per placement). Result: every lamppost row collides (an error the author can't fix) or
needs a strip measured before layout. Decide: the road style declares a dressing strip (depth per
side) in measure; each blueprint is measured once as a prototype at its largest look (as reactive
footprints work); the strip goes into the area's width, `arc_radius`, `item_reach` and the
crossing corridor (`route::TERRAIN_GAP`).

**3. Every index after layout is built from the original tree, so late instances are invisible to
them.** `reactive::Initial::new(&root)` (`reactive.rs:47`) indexes state initial values, ids,
refs, owners and entity health once, before builds. `script::tree::Tree::new` (`tree.rs:42`)
indexes `root`; spawners, sinks and switches also walk `&Instance` (`script/spawners.rs:42`,
`script/sinks.rs:320`). Layout holds `&'t Instance` borrows of the original tree, so it can't be
extended in place. Effect: "from then on it is an ordinary instance" fails: a late lamppost's
`state lit` reads as unknown (false), and its handlers, `when` blocks, `T.all` membership and
swaps are never compiled. Fix: an owned store of late instances that every index takes along
with the original tree, or rebuild the index tree after placement; either way a real refactor of
`compile_on`.

**4. "Today's attachments are positioned builds in disguise" is false: they feed layout.**
`layout/building.rs:758-762`: a dry run collects attachments' claims and windows are planned
around them; `building.rs:796-800`: attachments' blocks grow the building's footprint. Under
"can't change its own size or anyone else's layout" they would be illegal. They are
measure-phase builds local to the building and must stay so.

**5. "Late placement only adds" is broken by `settle`.** `building::settle` → `drop_windows`
(`building.rs:2714-2756`) deletes windows and the attachment blocks outside them, after the
terrain. A positioned build placing instances at windows (a flower box with state, an entity)
would have them removed after insertion, or survive looking into a bank. And late elements
placed outside the building's `Placed` subtree don't move with `shift` (`building.rs:2758`) when
the building settles, so they float or end up buried. Rule: late instances live under the
placer's `Placed` node, and any later stage that removes things removes their late descendants
too; or forbid late placement inside buildings.

**6. Reactive `{% if %}` cases are re-laid out without late builds (already a bug today).**
`layout::switch_cases` (`layout/mod.rs:1406`) builds a fresh `Measurer::new` with `late: None`
(`mod.rs:498`); `switches.rs:181` uses it to place every case (entities, each case's blocks). So a
`<building>` inside a reactive `{% if %}` already loses its attachments in that placement, while
the main layout measured it with them (not checked whether realize draws the initial case from
this placement or from the main layout). Under the proposal, positioned builds and late elements
in non-initial cases would never run. Decide: forbid them under a Switch, or run the post-layout
stages per case. Fix the attachments bug either way.
*Fixed 2026-12-01 (attachments): confirmed (hidden cases had empty attachments and weren't
settled); `switch_cases` now hands out the cases the main layout measured and settled
(`Item::cases`/`Placed::cases`). The decision about positioned builds and late elements stands.*

## Needs a decision

**7. Shuffle bags stop being local.** Positioned builds run in tree order after layout, drawing on
map-wide bags (`build.rs:42-44`, `compile.rs:516`). Draw counts depend on polyline length and
lamppost count on layout, so adding a hut in area 1 lengthens its road and reshuffles road blocks
and lamppost heights in areas 2–5 (CLAUDE.md rule 5 allows reshuffling only "later draws of the
same expression"). Suggest: blueprint and positioned-build draws keyed by tree path, or one bag
per (expression, placing instance). Separately, the script compile clones `builds.bags`
(`compile.rs:559`), which attachments also draw from (`build.rs:71`): a third consumer would start
from the same state too (correlated draws, not a determinism break).

**8. Static checks can't see late placements.** `#id` placed once and ids per world
(CHECKER.md:226-233, which skips element values), at most one `<spawn/>`, `static` members
compiled only if used, `T.all`, the unread-param lint and the param audit are all done on the
source or the expanded tree; how often a blueprint is placed is decided by layout (maybe zero).
`tree.rs:105` and `reactive.rs:54` take the first `#id` silently (`or_insert`), and `Tree::target`
the first `ref`: ten lampposts with a `ref` resolve silently to #0. Fix: reuse the rule for
element values (CHECKER.md open question 19: no `ref`/`id` in them); also forbid `<spawn/>`,
placement attributes (`side`, `at`, `facing`, `along`) and `<area>` in blueprints; make the
ids-per-world check follow element values.

**9. It contradicts existing decisions.** `<along every={12}>` is an implicit markup loop whose
count layout decides, worse than the `count` the spawner decision removed (LANGUAGE.md:1021). A
build that chooses child positions is the shelved custom `fn layout(kids)` (LANGUAGE.md:1034-1037).
`along` is already a placement attribute (`check/prelude.rml:81`, `layout/mod.rs:470`, a wing's
position along a wall), and the hub decision says "No `along=`" (BACKLOG:109). The user's loop
concern (BACKLOG:225-229) is reframed but not answered.

**10. Two ways to pass an element, with two meanings.** `post={<lamppost/>}` is a blueprint; a
slot child `<lamppost slot="post"/>` is an instance; a record child `<along><lamppost/></along>` a
blueprint again, decided only by the param's declared type. Can `{post}` be placed in markup? Then
there are two ways to do one thing. `pub let thing: Element` is too loose for resolution (`<chest/>`
needs a Prop or Item context, LANGUAGE.md §4; `places` sinks need a context). Attribute
expressions inside the literal ("evaluated where written", "draws per placement") must be closures
over the writer's scope; a captured runtime state is judged at placement. Align with `spawn_near`'s
semantics (built under `<instance>/spawn`, no ref/id) and say so. `<road border="stone_bricks">`
puts material on an attribute while the proposal says material stays a property: `border` settable
two ways.

**11. Where the road style instance lives.** `road` is a property holding a blueprint, so the
instance running the build isn't in the tree: its path (`<area>/road`?) could clash with a child
path; its properties come from the area. Connectors between two areas with different styles have
no owner: a boardwalk deck at water+1 meets a ground road somewhere, `every={12}` restarts per
area, and today's dithered `palette.path` hand-off (TERRAIN.md:210) has no equivalent. Decide who
draws connectors and the hand-off.

**12. The islet rule doesn't fit the code.** `islet` is std (`std/landforms.rml:8`, a `<hill>`);
compile-time code can't see ancestors, so "an islet anywhere else is an error" needs an inherited
property set by `marsh`/`lake` (a new way for a native to set a property), or a native `islet`.
The lamplighter's islet is the end of a side path (`mirefen.rml:24-26,74`): a guaranteed water
ring cuts the path's paving unless the side path's style crosses water; side paths aren't in the
road-style plan. The ring's room must be in the islet's footprint (skirt); the marsh is a wrapper
and lays out nothing. Hills measure their top from the median of near land 4–14 blocks out
(TERRAIN.md:70-73): a water ring lowers it, so the islet ends up less than 2 above the water; the
rise should count from the water level.

## The third leg ("late elements are ignored by their parents' and siblings' measure and layout")

- `fit_containers` (`terrain/mod.rs:266`) refits containers to their children after settle: late
  children grow the placer's or the area's box after layout; `Tree::boxes`, `enter`/`leave`
  regions and `facing="center"` read those boxes. Exclude late children, or decide they count.
- Terrain sites (`terrain::units`, TERRAIN.md step 1): every late lamppost becomes a site whose
  footprint (≤ 36 columns) is levelled exactly; on a boardwalk over a marsh that puts ground under
  each post (an island every 12 blocks, the opposite of "stays wet"); underground the cave carving
  carves a room for each. Late elements need a "stands on the deck or ground as it is" mode.
- Self-intersection (`layout/crossing.rs`) and the final leaf-overlap check run before late
  placement, so they miss late elements; road cells aren't occupancy, so a lamppost on the road
  isn't an "overlap". Rerun both after placement, treating road and keep cells as occupied.
- Rooms' keep-free cells and clusters' streets are known only inside their layouts; `Laid` must
  expose them for a late element to be checked against them.
- Reactive footprints and swaps (see 6): a positioned build reading runtime state needs variants
  after layout, but `Builds::variants` is filled before layout; late elements differing by variant
  would need summoning like switch cases. Simplest: what a positioned build places is a "fixed" sink
  (no runtime values in the placement, `check::places`).
- The barrier and playable strip come from `reach`, computed from layout items: dressings beyond it
  end up past the barrier or in the treeline.
- `at=` on a late element, or a sibling's `at=` naming a late element's mark, can't work (layout has
  run): make it an error.

## Details

- Water stability (`terrain/mod.rs:300`) counts only `posts` and barriers as walls: boardwalk posts
  and a wet corridor must be registered there; the near/far seam and the barrier walker
  (`terrain/walk.rs`) must allow for marsh water you can wade off the road.
- Unifying the road system: profiles are per route polyline (route indices, `features::abreast`);
  a street graph needs junction grading (`profile::grade` does it for access roads); village
  streets are cluster layout output, so a street's dressings have nowhere reserved (see 2).
- `path_mix`: draw each cell's block from position-keyed noise, not a bag (else 7 applies to every
  road cell).
- `rmlc explain` stops at expansion, so late instances and their paths never show (the
  explore-by-path workflow in CLAUDE.md misses them): a post-layout explain, or a note.
- Cost: each late instance with state or handlers gets a holder, functions, an interaction entity
  per `use`; a reactive lamppost is its own swap unit with templates per (look, chunk). A few
  hundred lampposts would multiply datapack size: group reactive dressings per (placer, chunk), and
  share expansions of blueprints with no state and no draws.
- Recursion: a blueprint containing a positioned build (a nested road, an `<area>` side path) needs
  a depth cap and a kind restriction (e.g. `[Prop | Entity]`).
