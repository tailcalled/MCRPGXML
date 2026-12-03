# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
- **Three bugs found by the coverage measurement** (2026-12-03, `docs/COVERAGE.md` "Suspected bugs"; being
  fixed): a shadowed optional local overwrites the outer one; `x ?? 7` on an optional local holding a
  plain number is dropped with a warning; `box.fill`/`box.wall` in a `build` collect every block before
  checking the limit.
- **A function call on the right of `&&` or `||` in a value that follows the state** (found by the
  gallery, 2026-12-03): `{% if a() > 2 && b(n) %}` with two pure functions is an error, "this value
  depends on a function call on the right of `&&`, whose changes the runtime can't observe", though
  both are observable (docs/SCRIPT.md, "Reactive sources"). The IR can't evaluate the right side only
  when needed (`lower.rs`), so either lift the calls out before the `&&` (they are pure) or give the
  real reason. Workaround: one call per condition, or a function that does the `&&`.
  Example: `component m() { <map title="M"><area length={20}>{% if a() > 2 && b(n) %}<cow ai={false}/>{% endif %}</area></map>
  state n: int = 0; fn a() -> int { return n; } fn b(k: int) -> bool { return k > 1; } }`
- **A speaker that is a param** (gallery, 2026-12-03): `component bell(witness: ref Entity) { <bell
  on:use={ring}/> fn ring() { witness: "Who did that?"; } }` passes the checker but the line is left out
  ("the speaker `witness` isn't supported at runtime yet": `say` in `stmt.rs` looks for locals and
  refs only; `elem_of` already resolves such a param). The unread-param lint also says `witness` is
  never read, because a speaker has no expression id for `check::unread` to find.
- **An entity known only at runtime as an argument** (`z.look_at(by)`, the attacker): left out with a
  warning; `look_at`/`teleport_to`/`spawn_near` take elements placed in the map and the handler's own mob.
- **Runtime references to elements** (decided as a design item, user 2026-12-01): values that pick
  one element out of a compile-time-known set at runtime (`by.room`, a non-player's room, "the
  chest this player opened", "the shrine lit last"): every referable element type gets ids (as
  rooms did), a runtime reference is a score, and a method call on one compiles to a dispatch over
  that type's instances (`by.room.lock_doors()`). Replaces the room-id special cases. Open: whether
  to add an optimization pass over the script IR (`src/script/ir.rs`) so statically known cases
  compile to direct calls without separate code paths (user: maybe; might also make the
  simulator more realistic). Design before implementing.
- Done (2026-12-01): **`box` at runtime** (docs/SCRIPT.md, "`box` at runtime"). Left: an
  attachment's box at runtime (no frame: attachments are placed at a building's marks by
  layout, outside `Builds`), blocks chosen at runtime (a macro per block or state), and the
  other helpers (`wall`, `door`, `sign`...) at runtime, if a map needs them.
- `cutscene`, fades (`party.fade_out/in`): not compiled yet (a warning).
- **Particle shapes into std** (decided, user 2026-12-01: "a library feature unless it's a
  Minecraft built-in"; the `particle` command only has a spread box). Done so far: `sin`/`cos`
  (degrees) and `vec` with `particles(..., offset:)`. **Blocked on a language decision**: RML has
  no way yet to write `ring`/`disc`/`wave` as library code. (1) There are no free functions: a
  `fn` is a member of a component (a `static fn` needs a placed instance), so `std/effects.rml`
  has nowhere to put `fn ring(at, id, radius, ...)`. (2) A runtime function's number params are
  scores and a runtime `for i in 0..n` is a scoreboard loop, while each particle command needs its
  position as a constant. Options: (a) top-level `fn`s plus specialising a call on its
  compile-time-known arguments (as units already are on element arguments) and unrolling a `for`
  over a known range; (b) an effect *component* placed in markup (`<ring ref="wave"
  particle="end_rod" radius={24}/>` under the shrine, a `<record>` root so it takes no space),
  whose compile-time `let` computes its points and whose `pub fn play()` loops over them, with a
  runtime `for` over a compile-time list unrolled (today only element lists are); `kindle()`
  then runs `fork wave.play();`. Until decided, `ring:`/`disc:`/`wave:` stay in the engine
  (`src/script/particles.rs`).

- **Looted containers** (`<block loot>` warns at each use and the param audit allows it until
  then, `check::not_yet::NOT_YET`): `loot="marsh_trinkets"` needs a design first: loot the map
  defines (a loot table per name) or a vanilla table id.

## Coverage gallery (decided, user 2026-12-02)
- **The gallery exists** (2026-12-03): `examples/gallery/` (and `tests/maps/gallery_south.rml`), one
  area per feature, each with its `// Smoke:` lines (docs/SCRIPT.md, "Testing"). It grows in the same
  commit as each feature. Separate from the planned playable showcase map.
- **The probes it makes redundant**: proposal in docs/COVERAGE.md, "The probes"; nothing removed yet.
- **What no map reaches** and the dead code found while reading: docs/COVERAGE.md.
- **RML coverage** (`rmlc coverage <maps...>`): std components never placed, params never given a
  non-default value, `{% if %}` branches never taken; builds on provenance and the unread-params lint.

## Checker + script compiler
- **`on:done` on a `<quest>` also hears each of its steps** (gallery, 2026-12-03; a design question):
  steps emit `done` too, and they are written inside the quest, so their events bubble through it
  (LANGUAGE.md §9, "Slotted children belong to their author"): `<quest on:done={f}>` with three steps
  runs `f` four times. docs/SCRIPT.md says it "runs when it completes". Options: std's events get
  names of their own (`step_done`), or a binding on a component hears only what that component emits.
- **A list of strings can't be looped over as block ids** (gallery, 2026-12-03; a design question):
  `{% for s in ["sandstone", "tuff"] %}<keep stone={s}/>{% endfor %}` is an error (`s` is `text`, not a
  `Block`), as a string literal adapts only where it is written. `let x: Block = ...` gives a type in
  scripts; a `{% for %}` has no place to write one. Enums are fine (`[Walls.stone, Walls.plain]`).
- **Markup given to a function that runs in the game** (`fn grant(x: Item) { party.give(x); }`,
  `grant(<emerald/>)`, found 2026-12-03): the statement is left out with a "not supported yet"
  warning (`party.give(<emerald/>)` directly works, as does `grant(gem)` for an item in the world).
  Needs the argument expanded at the call like `give`'s (`Expander::script_items`).
- **Self-placement** (decided, user 2026-12-02): only *unconditional* self-placement in markup (not
  under an `{% if %}`, `{% pick %}`, or a `{% for %}` that may run zero times) is a "places itself"
  error; recursion under a condition or through element values (`<road post={<road/>}/>`) is
  allowed and bounded by expansion's depth and instance caps (with a clear error when hit).
- Compile-time inspection of a child's **placement attributes** (`at`, `side`...) so a library
  can check its children itself: the `share` rule for std's `<reward>` is still the checker's
  (CHECKER.md, "`share`"). Markup only answers `x is T` (docs/proposals/blueprints-and-refs.md).
- The placement graph (2026-12-01) follows element values in markup and param multiplicity, but
  not an element value passed into a compile-time function (`post={wrap(<lamppost id="x"/>)}`:
  counted as placed once) nor what `build` scripts place; both wait for late placement
  (docs/proposals/late-placement-audit.md).

## Structures
- From structures v5: the climb side of a spiral is open to the room below (a drop of up to a
  story); radius-4 towers with two rooms a floor still climb by ladders; dormers are one size
  and only on gable/steep slopes (not hips); gnarled trees may read low and bush-like (user to judge in
  game).
- Jetties all round (2026-12-01): a chimney on a jettied gable stands outside the wall below and
  the jettied wall takes its place above (renders look fine; user to judge in game). A wing
  never jetties.
- From structures v3's report: `layout="overlay"` only works on builds with `<group layout="room">` markup
  (elsewhere packed in rows, warned); side paths on flat test ground are painted as 3-wide gravel
  (test renders only; the real map's terrain paints them properly).

## Layout
- **Something `at` a sibling's mark fails in a map that has a `<turn>`** (found by the gallery,
  2026-12-03): "the route runs into itself: `<post>` and `<cow>` overlap by 1 x 1 blocks", in any area
  of such a map, also one before the turn. `layout/crossing.rs` (`check`) compares every two things
  along the road and doesn't know that one may stand inside the build whose mark it is at (the
  ordinary overlap check does, `at_owner`). A component whose own markup stands at its own mark
  works (the gallery's `lookout`). Example, an error with the `<turn>` and fine without:
  `component post() -> Prop { fn build(box: Box) { for x in 0..3 { box.set(x, 0, 0, "stone"); box.set(x, 0, 1, "stone"); }
  box.mark("post", 1, 1, 1); } } component m() { <map title="M"><area length={20}><lantern/></area>
  <area><turn dir="left" angle={30}/><post side="left"/><cow at="post"/></area></map> }`
- **`length` written on a component that wraps an `<area>` is ignored without a word** (gallery,
  2026-12-03): `component stretch(children: [Prop] = []) { <area>{children}</area> }`,
  `<stretch length={60}/>` is as long as its contents. `length` is a placement attribute, allowed on
  any element, but only read on the `<area>` itself (`route::area`), while `side` and `weight` on the
  use do count. Design question: let it through like `side`, or warn. (The gallery's `exhibit`
  declares its own `length` param and passes it on.)
- **The first thing in the map's first area is pushed away from the road's start** (2026-12-03, side effect
  of spreading spare length): even spacing puts a gap before the first group too, so Emberwick's
  `<arrival>` plaza (which holds the spawn) no longer opens the road. The rule is being decided with the user.
- **Map layouts beyond `route`/`hub`** (user, 2026-11-30: attractive, low priority): `grid`,
  `scatter`, or dividing the map by `weight` on `<map>` need a road rule joining their areas (grid: neighbours; scatter:
  nearest). They break the 1-in-1-out assumption, as the hub does, so they come after it.
- **Village streets use the main road system** (user, 2026-11-30): the same profile, slope rules,
  half-step slabs and paving, narrower by default; a village's streets are a small road graph
  inside a node. Do it with the road graph.
  Today there are two systems: the main road is painted by the terrain (`terrain/paint.rs`: wide,
  plain `palette.path`, slabs on half steps); offshoots (village streets, side paths) are
  `Thing::Paving` from `structure/paving.rs` (1-2 wide, on the ground as it is, no slabs, and an
  18% mix of other blocks). Unify them: one road system, width by kind.
- **Hard-coded block mixes move into palettes** (user, 2026-11-30): the paving's "a little
  variety" table (`structure/paving.rs`: packed mud gets mud/moss/coarse dirt, gravel gets
  cobblestone/coarse dirt...) becomes `palette.path_mix: [Block]` (plus a share, ~18% default)
  set by std's styles, so a style says it (`marsh_trail`) or turns it off (`[]`); applies to
  the unified road system, main road included. Sweep the Rust code for other block-choice tables
  a style should control (e.g. road half-step slab choice in `terrain/paint.rs`, stone mixes)
  and move them into palette properties with std defaults.
- **`layout="hub"`** (user idea, 2026-11-30; after turns, which it builds on). **Build it as a
  general road graph** (areas with any number of exits, joined by connecting roads; terrain,
  barriers and the self-intersection check working on the graph), not a hub special case, so the
  map layouts above only add a placement and a connection rule: the first child is
  the hub (e.g. a town), placed in the centre; the others are **free spokes** (an area or a route
  of areas) leaving the hub's edge and heading outward, spread evenly over the free directions in
  source order (clockwise), or `heading="north"` / `heading={135}`; spokes too close together are a
  checker error. The hub's road layout gets an exit on its edge toward each spoke. **Fixed
  spokes:** a hub inside a route has the **entry** (the road from what comes before it; the
  layout can't move it) and the **exit** (what comes after it in the route), whose direction comes
  from the `<turn>`s inside the hub's first node (straight across without turns); the free spokes
  keep clear of both. Allowed on `<map>` too (no entry spoke unless a route precedes it).
  Terrain between spokes separates them (ridges, forest, water); barriers along each spoke's
  outer sides; spokes may use `<turn>`, and the self-intersection check (text + PNG) covers spoke
  vs spoke and spoke vs hub. Spokes are dead ends (walk back; waypoint fast travel later); gating a
  spoke is script, not layout.
  **Revised (user, 2026-11-30): a node's size never depends on its connections**, or scatter/grid
  maps would be circular (their connection directions come from positions, which come from
  sizes). For every road-graph layout, hub included: (1) measure each node with its own layout,
  knowing nothing of exits; (2) place the nodes; (3) connect: a connecting road ends at the node's
  edge and joins the node's own road network at the nearest road cell (as side paths join
  today), moving nothing inside the node; (4) a second pass resolves exits as named spots
  (`at="mirefen"`, `facing=`), whose elements must fit in space the node already reserved. So no
  side streets laid out toward exits inside the hub, and `heading=` is only a placement hint. The
  paragraph below is superseded where it conflicts.
  **Information flow (decided with the user, 2026-11-30):** spoke directions are decided from the
  markup alone before any sizes (entry fixed; exit = entry + the sum of `<turn>`s in the hub's
  route; free spokes in the gaps or by `heading=`), so layout never iterates. The hub is then laid
  out with its exits as **named spots** (the spoke's `ref`/`#id`; defaults `entry`, `exit`, the
  spoke's component name), used by existing mechanisms only (`at=`, `facing=`, two-pass facing).
  **Nothing else crosses from the spokes into the hub**: no spoke list at expansion (a std town
  can't decorate exits by itself; the author writes `<signpost at="mirefen">`). No `along=`: an
  element on the road to a spoke belongs at the start of that spoke. Route hubs join free exits by
  side streets branching off the main road at the point nearest their heading; cluster hubs by
  exits on their edge.
- **Builds that adapt to their markup** (user proposal, 2026-11-29; *superseded by the measure and layout hooks in `docs/proposals/late-placement.md` §3, 2026-12-02*): lay out a component's markup
  first, the normal way, as one block; then run `build` knowing that block's size
  (`contents.size`), so the build sizes itself around it and places the whole block where it wants
  (`box.place(contents, x, y, z)` or at a mark) instead of at the origin. The build never moves
  individual children. Example: a cart bed or fenced plot that grows with its cargo. Mostly a change
  of order (markup before build) plus one handle; reactive variants reserve the largest block.
  **Interaction with marks (2026-11-30):** today a component's markup child can stand `at` a mark of
  the component's own build (the build runs first; `wrecked_cart`'s `at="cargo"`). Once markup is
  laid out before the build, that is circular: the build should place the laid-out markup itself
  (`box.place(contents, ...)`), so `at=` on the component's own build marks goes away; siblings'
  marks stay (resolved by staging, docs/LAYOUT.md). Also settle `at` on a box group ("place me")
  vs on a `contents` group ("default for my children").

## Terrain (left from v6)
- Done (2026-11-30): terrain v6, the near/far model (docs/TERRAIN.md, v6); 2026-12-01: v8
  (small props and portals levelled under their foot only, docs/TERRAIN.md v8). Left:
  - Ground-floor windows facing a deep cut are dropped after settling (the plan was made before
    the ground was known); an attachment at such a window other than one just outside it
    (shutters beside it) would stay. Planning windows with the ground known needs layout and
    terrain interleaved.

## Reactive sinks (user 2026-11-30; LANGUAGE.md decision log "reactivity")
- Done (2026-11-30): the sinks (`check::places`, the docs table tested against it), re-applied
  entity names, data, settings (`ai`, `invulnerable`, `health`, `scale`,
  `knockback_resistance`, `speed`, `effects`; each field on its own, last writer wins),
  equipment, containers (element by element, `loot insert`), building signs, runtime whole
  numbers in names, signs, equipment and container items (macros), `slot=` inside `{% if %}`/
  `{% pick %}` (`script::sinks`; docs/SCRIPT.md "Where reactive `{% if %}` works"), drops,
  pickup items and spawner slots decided when they happen. Left, fixed (an error) until a
  completeness pass:
  - **Numbers elsewhere**: in entity settings (`max_health={hp}`: an attribute value can't be a
    text placeholder in our looks; a macro per setting would do it), drops and pickups (decided
    places would need the numbers at the moment), reals and text read from state anywhere.
  - **Other places that could be rewritten**: a villager's trades (`data merge entity`
    `Offers`), `tick`, `bossbar`, `profession`, a block's own settings (`locked`, `loot`), a
    drop's `chance`, a spawner's `respawn`/`leash`/`radius`, items given by a script (could be
    decided at the `give`, as drops are at the death), an item component's own markup (fixed
    wherever it goes, even in a chest).
  - **An item with runtime text passed to a component** (`<guard weapon={<stick name="S {n}"/>}/>`
    or `slot="weapon"`, found 2026-12-03): the checker calls it a stack made once, though the
    component may wear it (where it would be re-applied). An error, not a miscompile; the item
    should be judged after expansion, where it lands (`check::places` has no context for
    "handed to a component", so it takes the world's).
  - **A reactive `ai` on a dormant mob**: a change of its condition while the mob is still
    dormant writes `NoAI` (last writer wins), waking it in effect; a newly made one stays
    dormant. Fine for now; revisit if a map wants "dormant until woken, then follows `ai`".
  - **A container that is full** when an element appears: `loot insert` drops what doesn't fit
    (lost until it goes and comes back) [JAR, unverified]; a play-test should say whether that
    needs a fallback (an item entity on top of the chest?).
  - **A building's sign drawn from the initial look only**: a look with text where the initial
    one has none gets no sign block (the shell draws none for empty text).
  - **Wandering targets**: an entity with AI that walked out of its anchor chunk (its placed cell,
    or its spawner's) into one that isn't loaded misses a change until the next one; a
    `spawn_near` mob has no anchor (written only where loaded at the change).
  - **Needs a client**: how a re-applied name, equipment, scale or effect change looks (no
    flicker expected: one command each), and a chest open while an element appears or goes.

## Reactive sources
- Done (2026-12-01; docs/SCRIPT.md "Reactive sources"): state, inventories, entity `alive` and
  `health`, `party.inside(x)` (region poll), pure functions (dependency sets, purity check),
  `chance(level)` / `a~b` split into a compile-time draw and a runtime comparison; anything else
  an error. Left:
  - The fields of one of a spawner's many mobs (`.alive`, `.health` of a template), and
    `party.size()` (players joining and leaving: the `join` event and a leave poll would do),
    are errors in reactive values until needed.
  - `chance(...)` in a `for` member's `when` (lowered from source, not expansion) is still a
    draw each time: an error; it could take a draw per element like markup.
  - A pure function has no initial value (its case counts as false in the initial world; the
    load function corrects it at once). Running it at compile time with the initial state would
    draw the right case from the start.
  - Needs a client: a real player entering the probe's yard (the smoke server has no player).
  - Done (2026-12-01; docs/SCRIPT.md "Fields"): one field table for sinks, sources and initial
    values; one "can't observe" wording. Open (design): reading a re-applied field (`x.name`, `chest.locked`) would need
    a source kind first; a component whose root is an entity (`<guard ref="g"/>`, `g.health`)
    has no initial value for its fields (`Initial` keys fields by vanilla element).


## Reactive blocks
- Done (2026-11-29): per-chunk diff templates (docs/SCRIPT.md "Reactive blocks"). Left:
  - Done (2026-12-01): nested `{% if %}`s and builds inside an `{% if %}` (docs/SCRIPT.md,
    "Reactive blocks", "Nested"; at most 64 variants per unit).
  - **No int variants** (user, 2026-12-01: declared ranges are a can of worms; no inference from
    assignments): a few states are an enum; a varying number is updated with `box.set` from a
    handler. Done (2026-12-01; docs/SCRIPT.md "Reactive blocks", "What a build may read"): a
    build using a runtime value it can't vary on (a number, a bool derived from one) is an
    error, as are `chance`/`a~b` with runtime arguments in a build; enum reads make one variant
    per value; the draw check. Tightened (user, 2026-12-01; docs/SCRIPT.md "What a build may
    read", "`when` blocks"): the error is suppressed only for a read a `when <value> changes`
    block writing the box watches (`Checked::box_kept_reads`), no longer for any handler
    writing the box.
  - **`when ... changes` in a `for` member** compiles (one block per element) but has no
    initial value (expansion doesn't evaluate `for`-member values), so it starts from the value
    at the first load, and it doesn't keep a build's reads. Revisit if a list of builds needs it.
  - **Attachments in a reactive state**: an attachment's build is rerun by layout against its
    building's shell in the initial state only (`build::attachment_builder`), so a true/false or
    enum read there keeps its initial value without a warning. Needs a decision whether
    attachments get variants (layout runs them per shell) or such a read is an error; no
    example has one yet.
  - play-test with a client: a chunk visible before its markers load (old blocks for up to a
    second?), and how the 705-block hall drain looks (one tick, all loaded chunks at once).

## Terrain
- **Gull's Tooth, left over from the critique round** (2026-12-03, seen in renders): on some seeds (0, not
  42) a thin rock spit joins the beach to the lighthouse's sea stack, which may bypass the bridge; and the headland runs
  about 25 blocks past the end of the road as bare land.
- **Road styles** (designed with the user, 2026-12-01; the road is always `palette.path` today,
  each area's for its half). Three kinds of customization, each with its own mechanism:
  1. **material and shape: inherited properties** (style-bundled): width, a border block, the
     block mix (`path_mix`, see the road-system item), straightness/winding, slabs or not;
  2. **things along the road: a repeating child**, e.g. `<along every={12} side="both"><lamppost/>
     </along>` in an area: ordinary elements, placed, faced and grounded by the normal machinery;
  3. **structure: a road kind with its own build** (a boardwalk on posts, a plank bridge, a
     causeway): a road style names a component whose `build` is called per stretch of road
     (`road={boardwalk}`); the terrain asks it for its deck height and footprint (as `causeway`
     builds its embankment today).
  The lamplighter's `path="boardwalk"` (a placeholder property on the Mirefen) stays until 3 exists.
  **User feedback (2026-12-01), to discuss further:** 1 is fine. 2 may be the way, but it makes
  ordinary markup act as a loop (avoided elsewhere) and can't be set by a style. 3: a boardwalk
  might not need it (a log border plus log pillars repeated along the road, like lampposts going
  down), though scripting road styles in RML is attractive; the causeway is fixed to straight
  today, while real roads bend, climb and turn.
- **The Mirefen isn't wet where it matters** (user, 2026-12-01): the wetland's pools come from
  noise, the road corridor is held dry, and nothing guarantees water round an islet, so the road
  never crosses water and the wisp trail's islet is a small hill. A marsh is wet round its road
  (crossed on a boardwalk, road style kind 3, or short causeways between pools); an islet keeps a
  ring of shallow water a few blocks wide. After road styles. Maps shouldn't become boring.
- **Emeralds past Emberwick have nowhere to go** (lamplighter content, 2026-12-01): the road's
  chests, each relit shrine and Hesper's lens pay a few emeralds, but the only traders are in
  Emberwick, so spending them means walking back. A design question for the user: a trader
  further on (a peddler at the Mirefen's or the Underdelve's shrine; Hesper is a witch, which
  can't trade), or let the later emeralds go. The numbers are in
  `tests/expand_examples.rs` (`lamplighter_economy_adds_up`).

## Lamplighter example content
- **A trader beyond Emberwick** (user, 2026-12-01): every trader is in Emberwick, so emeralds
  found later can only be spent by walking back; add one further along (e.g. at the Underdelve's
  exit or in Gull's Tooth).
- **The Great Hall's shake** (2026-12-02): `underdelve.rml`'s `drain()` called
  `great_hall.shake(3s)`, which no API defines; it passed only while the group-rooted `<hall>`
  had no kind (members of a placeholder are placeholders). With `<group>` typed as the union of
  its children it is a member of a user component, which is always checked, so the line is
  commented out (it was left out of the compiled map anyway). Needs a decision: a camera-shake
  built-in (`Element.shake(d)`, e.g. a short `screen_shake`-like effect from particles and
  sound), or drop the line.
