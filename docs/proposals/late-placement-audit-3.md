# Audit of `late-placement.md` revision 3 (2026-12-02)

Read-only audit against master 14450cc. **Verdict: workable**; the main idea holds (splice once,
existing whole-tree passes unchanged after it), with four holes to fix before implementing (A, C, D,
B) and late elements needing to block terrain vegetation (G). Nothing reads layout results during
expansion, and nothing changes attributes or properties after it (only `expand/markup.rs` writes
them): §2 legs 1–2 hold; leg 3 holds with two exceptions (I).

## 1. Can it work?

- **A (blocks): `Initial` must be extended every round, before the splice, not rebuilt after.**
  `Initial::new` (`reactive.rs:65-97`) is built once (`compile.rs:543`) and used before the splice by
  builds (`build.rs:105-123, 292-323`), measure (`layout/mod.rs:385, 917`) and the sink check (own
  copy, `expand/places.rs:23`). A late `<lamppost>` with `state lit` read by its build would be "an
  unbounded runtime read". Late `#id` uniqueness needs a global table seeing earlier rounds. Fix:
  `Initial::add(subtree)` per round; the attachment closure borrows `&Initial` (`build.rs:128-152`,
  `compile.rs:549`): new closure per round or a `RefCell`.
- **C (decide): §1 merges two hooks.** Choosing your own markup's size and placement changes your
  footprint: after layout it breaks leg 3 (the parent packed the old size), after terrain it strands
  children (ground levelled at old positions). The backlog's `contents.size` idea is a
  **measure-time** hook. Fix: only new late children are positioned late; choosing your own size and
  placement stays at measure. `Builds::frame` takes the frame from the build's own block bounds
  (`build.rs:161-179`): a positioned build needs its frame from the laid-out box.
- **D (decide): placers inside a reactive `{% if %}`.** Hidden cases live in `Placed::cases`
  (`layout/mod.rs:279`), skipped by `walk()`, cloned by `switch_cases` (`1429-1447`): a late phase
  walking only `children` never runs a placer in a hidden case. Forbid it (an error), or splice into
  `cases[k]` and settle like `settle_hidden_cases` (realize groups by path prefix automatically).
- **E (detail):** "a positioned build that reads runtime state" must mean reads actually made during
  the run (record in `interp`), not every runtime property in effect (`build.rs:297`); else any
  reactive property on an area stops every placer in it.
- **F (detail): §6's "fold over ancestors" is mostly unnecessary.** Expansion has what it needs
  stored (writer env in the thunk, `eval.rs:113-119`; properties on the placer; one `Siblings` per
  placer; `pieces`, `markup.rs:312`). Measure needs only `frame` and the attachment builder (with
  `stilts` as a property); `items_of` mixes enter and recurse (`layout/mod.rs:545-882`): don't refactor.
  The sink check really is an ancestor fold (`places.rs:80-131`). Real plumbing:
  - **kept blueprints** (params erased at `markup.rs:1229-1235` via `eval.rs:148`; builds take params
    from values, `interp.rs:343-348`; `Run.frame.params` is a `Val`, so thunks can be put back);
  - **one expander** shared by build runs and late expansion (`Builder` makes a fresh one,
    `interp.rs:189-238`, losing `static_inits`, `markup.rs:99, 1266-1282`; `Expansion::finish` drops
    it, `expand/mod.rs:347-369`);
  - **bags chained, not forked:** builds → attachments → late → script (attachments fork and lose
    their copy, `build.rs:138`; the script clones `builds.bags`, `compile.rs:592`);
  - **depth:** start late expansion at the placer's nesting depth; rounds are bounded by the round
    cap and the shared `count` cap.
- **G (decide): late elements are invisible to terrain paint and the barrier fallback.** Trees keep
  off `occupied` only (sites and paths, `shape.rs:944-961`; `paint.rs:632, 870-877`); the 3D `seal`
  runs in paint before elements are drawn (`paint.rs:723`, `realize.rs:277`): trees grow through
  dressings; seam scatter can give a step over the treeline/barrier. Fix: mark late footprints in
  `occupied` after the splice, before realize; keep seam scatter in the playable strip, or seal again.
- **H (decide): the light settle is too light for some blueprints.** `settle_free` takes `&Terrain`
  and uses the corner column (`terrain/mod.rs:458-471`); the test path has no `Terrain`, so go
  through `&dyn Ground`; multi-column elements need stand columns; over water `stand_y` is water+1, so
  a post beside a boardwalk floats (`box.footing` to the bed, overflow policy, or an error). Late
  buildings need `building::settle` and the dig: suggest **leaving buildings out** for now.
- **I (detail): leg 3 exceptions.** `Tree::own_box` unions descendants when a node has no box
  (`script/tree.rs:180-207`): a boxless placer (contents-rooted, a group, a road-style instance) grows
  to include its late elements (feeds regions and click boxes). `fit_containers` refits y only
  (`terrain/mod.rs:474-490`; the earlier audit was wrong about x/z). Room ids and statics' stand-in
  instance change with late paths; both stay deterministic.
- **J (details):** a placer with no `Placed` node attaches its late nodes under its nearest placed
  ancestor; rebind via `inst.path`, not `Placed.path`; late subtrees need their own lifetime, rebound
  at the splice; the `late` path segment isn't reserved (use a keyword); `placeholders` and `explain`
  never show late elements; rename the attachments' existing `late` (`compile.rs:549`,
  `layout/mod.rs:435`) to `attach`; pass the spliced root to `script::compile`; re-running
  `find_spawn` after the settle is correct.

## 2. Late placement beyond roads

- **Village streets:** cell sets without a polyline (`structure/paving.rs:37-48`), buildings packed
  right up to them: "beside" needs a strip `cluster.rs` reserves, and a street-segment view.
- **A building dressing its rooms:** after terrain is right (`drop_windows`, dig done); rooms'
  keep-free cells and spots exist only in `building::measure`: `Laid` must expose them.
- **Seam scatter:** the seam exists only after terrain (`band_start`); no element owns it, so the
  placer is the area holding a blueprint in a property (as B); runs into the barrier and treeline (G).
- **One phase or several points:** several points only matter if a stage between them reads the tree;
  before terrain that would be `terrain::build`/`settle`, which late elements may not shape. **One late
  phase after the settle**, in rounds, one splice; a 2D placer ignores heights. Pre-terrain needs
  (strip widths, crosses water) are declared data read at measure/layout, not placements.

## 3. Road styles and the Mirefen

- **B: the terrain asking the road style:** not possible today: property values are erased to
  `Value::Markup(n)` (`eval.rs:148`). Expand the property's element once per area at a reserved path
  (non-spatial), so the terrain reads its params like `palette.path`; needs a thunk side table keyed by
  (where the property was set, which property) and a `Road` kind declaring the fields the terrain reads.
- **Boardwalk vs the profile:** most machinery exists (deck grid with `stand_y` = deck+1,
  `terrain/mod.rs:502-504`; water under decks, `water::fill(.., &deck)`; `posts`/barrier in the water
  check, `terrain/mod.rs:380-388`). Feasible as a terrain mode (corridor not held dry, profile at
  water+1, a graded ramp where it meets ground). Decide: the terrain draws the deck (palette data),
  the style's build adds only dressings. Check band start and seal for the wet corridor.
- **Connectors:** belong only to the map's road (`route.rs:1385-1468`), each area paints its half with
  dithering (`paint.rs:134-141`), which can't mix deck and ground. Decide: connectors are always
  ground roads; the boardwalk ends at the area boundary with a ramp.
- **One road system:** not a prerequisite; define the positioned-build API over segments (cells,
  heading, height, distance along) so streets and side paths can join later.
- **`<along>` records holding blueprints:** blocked: a build can't read child records at compile time
  (no child access in `interp.rs`; BACKLOG "compile-time inspection"), and record params are erased.
  `along` is already a placement attribute (`layout/mod.rs:475`): rename the record.
- **`simple_road`:** feasible (param defaults read placement-site properties, with the per-area style
  instance). But `border` as a `road` attribute *or* a `default_road` property is two ways: pick one
  (`road={<simple_road border=.../>}` in a style is already attribute-only).
- **Dressing strip:** "measured at its largest look" is undefined for random params (`3~5`): use the
  prototype's footprint expanded against a bags snapshot restored afterwards, with non-fitting
  placements to the overflow policy. The strip must feed `item_reach`/`reach`, `arc_radius`,
  `TERRAIN_GAP` and terrain `occupied`. "Drop" needs an occupancy index of leaves + earlier late
  placements (another pre-splice index).
- **Positioned-build box:** a road build is world-coordinate and spans more than `BOX_LIMIT` = 256
  (`interp.rs:63`): it needs a world-frame, unturned output.

## 4. A rule for every commit? No: a registry plus a probe test

Cases that can happen: (1) a new pass after the splice: automatic; (2) a new table used before the
splice by builds, measure, settle, the sink check or `Initial`: extend per round; (3) a new stage before
the splice that excludes late elements by design (terrain shaping, sibling packing, overlap check):
state it; (4) a new context threaded down a walk before the splice (like `stilts`): rebuildable at the
placer; (5) a new side store of instances outside `children` (like `script_items`): later passes must
walk it; (6) a new static checker fact late placement can falsify (counts, unique ids, one spawn):
late recheck; (7) new code walking `children` but not `Placed::cases`; (8) reading layout during
expansion or changing attributes/properties after it: forbidden (§2).

A sentence in every commit would be noise for ~95% of them. Instead: **a registry** (`late.rs` listing
every stage before the splice with its step, or "excluded because …"), and **a probe test**: a test-only
hook injects a fixture late element (state, handler, reactive attribute, a build with bool variants,
an `#id`) at one placer per example map and asserts `Initial`, `Builds`, the script `Tree` (nodes, ids,
boxes), `Switches`, realize's output and the report ids all contain it (catches A automatically; tiny
map in the fast tier, every example in the full tier). Optionally, in debug builds, each pre-splice
table records the paths it saw, asserted at the splice. The doc rule shrinks to one line in
ARCHITECTURE.md: "a new stage before the splice registers in `late.rs`; the late probe test must
pass". Cases 3, 6, 8 still need review judgement.

## 5. A component whose root is `layout="contents"`

- No `Placed` node when it has two or more items (`layout/mod.rs:796-802`, `contents_root` 886-899;
  native group 681-686); with exactly one child it's still a container (778-795).
- State, functions and handlers survive.
- **Boxes:** `Tree::own_box` falls back to the union of its descendants (`script/tree.rs:180-207`), so
  regions (`region_box` 214; `enter`/`leave`, `party.inside`) cover the scattered children's bounding
  box, which can include the road and unrelated siblings.
- **Bug today:** `on:use`/`on:talk` on such a component makes one interaction entity from that union
  (`script/events.rs:295, 384-396`), max(w, d) plus a margin, which can cover and steal clicks from
  chests or NPCs in between. Fix: a click box per spilled leaf, the union of leaves only, or a warning.
- **Bug today (tooling):** `id_boxes` walks only `Placed` (`compile.rs:106-116`), so `BOX_<id>` is
  missing for an `#id` on such a component or group; use `Tree::own_box`.
- **`facing="center"`** refers to the parent's middle (`layout/spots.rs:185-195, 353-357`): children of
  a spilled component face the area's centre. Follows from "as transparent as its root"; document it.
- For late placement such a placer has nowhere to splice (see J).

## Size, with the four holes fixed

Late placement core ~1,500–2,500 lines (rounds driver, kept blueprints, shared expander and chained
bags, `Initial::add`, `Builds` append, sink re-entry, light settle over `Ground`, splice and rebind,
occupancy marking, late errors, the probe test, goldens). Positioned-build contract ~500–1,000 (`Laid`,
polyline/segment view, world-frame box). Road styles and the wet Mirefen ~2,000–3,500 (properties
holding elements, per-area style instances, compile-time child records, the deck-over-wetland terrain
mode, the strip feeding layout and terrain).
