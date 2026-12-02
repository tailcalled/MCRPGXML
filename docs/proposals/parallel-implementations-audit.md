# Audit: parallel implementations (2026-12-01)

Read-only audit by an agent of where the compiler implements the same thing more than once.
Found by reading code (not built or run); file:line as of 2026-12-01 (paths under `src/` unless
`std/`/`docs/`). **Awaiting the user's sign-off** before any unification work.

Tags: **BUG** a divergence or likely bug today; **RISK** maintenance risk; **COS** cosmetic.

| # | Group | Tag | Recommendation | Size |
|---|---|---|---|---|
| 1 | Footings of builds vs footings of attachments | BUG | Unify | S |
| 2 | Attachment builds run 3 times; reactive builds get variants, attachments don't | BUG (partly known) | Partly unify | M |
| 3 | What a reactive value may read: builds vs sinks vs switches | BUG (visible) | Unify the model | M–L |
| 4 | Places walk in the checker vs expansion (two `elem_of`) | BUG (likely) | **Done 2026-12-02** (Partly unify) | S–M |
| 5 | Road slab/stairs and block mix: `terrain/paint.rs` vs `version::families` vs `structure::paving` | BUG (small) | Unify | S |
| 6 | Palette defaults in 3 copies | RISK (silent drift) | Unify | S |
| 7 | "Can't observe" lists: checker vs script lowering | RISK (wording differs) | Partly unify | S–M |
| 8 | `reactive::Initial` built 3 times; its id/ref index duplicates `script::Tree`'s | RISK (one possible gap) | **Done 2026-12-02** (Partly unify) | S |
| 9 | Chunk-loaded "pending + retry" pattern, 5 copies, 2 ways of registering | RISK | **Done 2026-12-02** (Unify) | S |
| 10 | Road systems (three, not two) | RISK, known | Unify (road graph) | L |
| 11 | Ground-contact walkers and two `shift`s | RISK | Unify the walkers, keep the contact kinds | M |
| 12 | Local→world transform hand-written 17 times | RISK | Unify (a `Frame` helper) | S–M |
| 13 | Variant counting (mixed radix) in 3 places, caps 16/16/64 | RISK | Unify with #3 | S |
| 14 | Styled text: NBT writer vs command writer | RISK | Partly unify | S |
| 15 | Sign line wrapping (2 algorithms); sign block entity written twice | RISK/COS | Unify | S |
| 16 | Road layout: map stretches vs area legs vs side paths vs village streets | RISK | Keep; unify with the road graph | L |
| 17 | Block-family knowledge spread over Rust, std and string checks | RISK | Partly unify | S–M |
| 18 | Two tree generators (std `tree` vs terrain trees) | COS/RISK | Keep; share the wood forms | S |
| 19 | `Paving` / `Item` struct literals repeated | COS | Constructors | S |
| 20 | Randomness entry points | COS | Keep (bags vs path keys is a CLAUDE.md rule) | XS |
| 21 | Direction types: Turn / Heading / Dir / Side / Facing | COS | Keep; 2 small helpers | XS |
| 22 | Entity stand lift: compile time vs runtime | none (tested pair) | Keep | – |
| 23 | Watch mechanisms | none (unified; the retry #9 is the outlier) | Keep | – |
| 24 | Text writers (chat, books, item names, signs) | mostly fine | See #14, #15 | – |

## Bugs or divergence today

1. **Footings.** Builds draw `box.footing` from `ground.surface_y + 1` (under any water) and overwrite
   (`realize.rs:899-909`; TERRAIN.md "through water to its bed"). Attachments use `local_ground` =
   `stand_y - stand` (`structure/shell.rs:260-266`, `realize.rs:963-975`): on water `stand_y` is
   water+1 (`terrain/mod.rs:500-505`), so an attachment's footing stops at the surface, one higher on a
   half-step slab, and skips solid blocks instead of overwriting. A porch or jetty with footings on a
   stilt building in a marsh would float. Fix: one `fill_footing(top, ground)` using `surface_y`.
   **Done (2026-12-02):** `layout::ground::fill_footing(top, surface, set)`; realize passes the
   ground's `surface_y` to the shell (`shell::draw_over`), so attachments' footings reach the bed
   too, and they overwrite like builds' (the shell's blocks included; user's decision). Every
   example and probe builds byte-identical (none has an attachment footing over water or through
   the shell). Tests: `attachment_footings_reach_through_water_to_the_bed`,
   `footings_fill_from_the_surface_down_at_most_their_depth`.
2. **Attachment builds run three times.** `build::run` (`build.rs:158-205`) runs every build component,
   attachments included, with no shell, and computes `Variants` nobody uses (`switches.rs:307` only looks
   at `Thing::Built`). Layout runs it again twice (dry run for claims + real, `layout/building.rs:2213-2222`),
   initial state only. Effects: wasted bag draws; errors probably reported twice (unverified); reactive
   reads in attachments frozen silently. Fix: skip attachments in `build::run`; then the open decision
   (variants or an error).
3. **Reactive reads differ by mechanism.** Builds: bool + enum, numbers an error, cap 16
   (`build.rs:98-106, 207-238`). Re-applied/decided values: bool + whole numbers (macros); an **enum** is
   "not yet" (`reactive.rs:435-496`, `expand/places.rs:150`), cap 16. Switches: any condition, cap 64. So
   `look={mood}` varies a build but an enum in an entity's name or a sign is an error. Fix: one decision
   model ("one of N outcomes": bool, enum, `{% if %}` cases) shared by builds, sinks and switches, one cap
   policy (touches `build.rs`, `reactive.rs`, `switches.rs`, `script/sinks.rs`, `script/reactive.rs`).
4. **Two places walks.** `check/markup.rs:933-1110` and `expand/places.rs:80-188` drive the same `Ctx`
   with the walk written twice, and two different `elem_of`s: the checker classifies by declared kind
   (`check/markup.rs:1117`), expansion by the first non-text child (`expand/places.rs:34-66`), so a
   component rooted in a `{% if %}` gets different sinks in the two. Fix: one `elem_of(kind, has_slot)`
   and one `Ctx::enter(elem, is_use)`.
   **Done (2026-12-02):** both walks kept (each its own recursion); they share `places::elem(Is, slot, is_use)`
   (a use by its component's kind, `Is::component`) and `Ctx::enter`. Test:
   `expand::tests::a_component_rooted_in_a_reactive_if_is_classified_by_its_kind`. Left (BACKLOG, reactive
   sinks): such a component worn with `slot=` is still rejected by expansion (its root doesn't see the slot).
5. **Road slab/stairs.** `terrain/paint.rs:195-225` re-implements `version/families.rs:92-117` with weaker
   rules (a `quartz_block` or log path gets `mud_brick_slab`); `structure/paving.rs:56-61` is a third
   material table. Fix: call `families::slab_of` with the hand table as fallback; mixes into palettes
   (BACKLOG `palette.path_mix`).
   **Done (2026-12-02):** `road_slab` and the bridge steps' `shaped_like` ask `families::slab_of` /
   `stairs_of` first; the look-alike table (gravel, dirt, sand) and the name guess (`bricks` ->
   `brick_slab`, which `families` doesn't know) are fallbacks. A quartz path gets `quartz_slab`, a
   log path its wood's slab (test `road_slabs_and_steps_match_their_block`). Every example and probe
   builds byte-identical (their road blocks gave the same slab before). The paving mix
   (`structure/paving.rs`) stays for `palette.path_mix`.

## Maintenance risk

6. Palette defaults: `check/prelude.rml:107-115` (the real ones), `structure/mod.rs:307-317` (`ROLES`),
   `terrain/features.rs:629-643` (inline); no test ties them. Read from the prelude, or test they match.
   **Done (2026-12-02):** `check::prelude_text_default(name)` reads the prelude's `inherit property`
   string defaults (parsed once); `structure::ROLES` is now just the role names and `Style` and the
   terrain's area blocks fall back to it (expanded elements already carry every property, defaults
   included). Test `palette_defaults_live_only_in_the_prelude` fails on any non-test Rust line that
   names a role together with its default. Byte-identical output.
7. "Can't observe": `check/sources.rs:93-102` (+292-390) vs `Seen::Not(...)` strings in
   `script/lower.rs`, `script/entities.rs`, `script/sources.rs:125-180`; the doc promises the same words,
   they differ. One table keyed by native name.
8. `Initial` built at `expand/places.rs:23`, `compile.rs:543`, `script/mod.rs:466` (harmless; pass one).
   `Initial::new` and `script::Tree` each build ids/refs and `target()`; `Tree` indexes `script_items`,
   `Initial` doesn't, so a script-spawned element's state probably looks up as `None` (false). One index.
   **Done (2026-12-02):** one `Initial`, built by expansion (`Expansion::initial`) and passed to the sink
   check, build, layout and `script::compile`; one `reactive::Index` (ids, refs, owners, `target()`) that
   `script::tree::Tree` borrows. It covers `<inst>/give` and `<inst>/spawn` elements: a spawned
   `<husk name="Shade {hp}"/>` was a "not yet" error before (`entity_tests::a_spawned_elements_state_starts_as_declared`).
9. Retry: copies in `script/doors.rs:184-220`, `script/locks.rs:119-200`, `script/sinks.rs:868-931`,
   `1405-1440`, `script/reactive.rs:341-463`; the retry job registered two ways
   (`reactive.rs:611` vs `locks.rs:191`, `doors.rs:211`), working only because of call order in
   `script/mod.rs:527, 546-547`. A `when_loaded(...)` helper and `add_retry_lines(...)`.
   **Done (2026-12-02):** `script/retry.rs`: `when_loaded`/`wait`/`retry_line`, used by doors, locks, sinks
   (entities, containers, signs), reactive switches and block units, and `box` (`arm`); lines go in by
   `Part` (`add_retry_lines`) and `retry_job` registers the timer once, before `timers()`. Every example's
   and probe's datapack is identical to before except comment lines (one comment wording unified).
10. Three road systems: the main road (`terrain/paint.rs`); access roads (`Paving { access }`, laid by the
    terrain on real ground `terrain/shape.rs:906-1001`, `realize.rs:477`, but by `structure::paving::draw`
    on flat test ground); streets and side paths (`structure/paving.rs:52`). Unify with the road graph.
11. Ground contact: keep the kinds (`Contact::{Level, Building, Paved, Footed}`, foot-only levelling,
    `settle`, `dig_in`, `box.pave`); the traversal is five recursions (`terrain/mod.rs:262-475`),
    `apply` matches `units()` by index, two `shift`s (`terrain/mod.rs:427` moves `p.road`,
    `layout/building.rs:3807` doesn't). One walker keyed by path, one `shift`.
    **Partly done (2026-12-02, minimal version the user approved):** `terrain::apply_shifts` finds
    each rigid piece's shift by its path (a `BTreeMap`), not by its index in `units()`' list, and
    returns the paths it moved (a debug assertion and `every_unit_gets_its_own_shift_by_path` check
    every piece is found once, none left over). The five walks stay separate (user's decision).
    Byte-identical output on every example and probe.
12. `p.min + turn.cell(...)` by hand 17 times (realize, terrain, layout, script/tree, doors). A
    `Frame { min, turn, size, lo }` with `world(x, y, z)`, also for the runtime `box`.
    **Done (2026-12-02):** `world::Frame` (was `build::BuildFrame`, now in the world layer with
    `Affine`): `Frame::new(min, turn, size)` / `of_extent(min, turn, lo, hi)`, `world((x, y, z))`,
    `column(x, z)`, `state(&BlockState)` (turned), `affine()`. Used by realize (builds, shells,
    pavings, signs; `local_ground`/`local_surface` take a frame), the terrain (`stand_columns`,
    `dig`, pavings and their masks), layout (`settle`, marks, landform entrances, access roads,
    side paths) and the script compiler (`script/tree.rs`, `script/doors.rs`, runtime `box`).
    Left as is: `cluster::door_target` (it steps through the turned footprint itself) and tests
    that derive positions independently. Byte-identical output on every example and probe.
13. Mixed-radix variant counting in `build.rs:84-95`, `reactive.rs:355-417`, `switches.rs:213-252`. With #3.
14. Styled text: `version/chunk.rs:120-175` (NBT) vs `version/commands.rs:974-1031` (command) list the same
    keys twice; `link_component` is hand-written JSON. Make the command form `rich_text(r).to_snbt()` if
    26.3 accepts SNBT components.
    **Partly done (2026-12-02, as the user approved):** the two writers stay separate (a command's
    text embeds runtime parts: scores, selectors), but the style keys, the flags and the click
    actions with their argument keys live once in `version::text_style` (`flags`, `click`, the key
    constants), used by `chunk::styled_run`, `commands::style_keys` and `link_component`.
    Byte-identical output.
15. Sign wrapping: `realize::wrap` (15 chars, markers) vs `shell::wrap_sign` (pixel width); sign block
    entity written twice in realize. Markers use `wrap_sign`; one `put_sign`.
    **Done (2026-12-02):** a marker's sign (`realize::sign_lines`) wraps its `<name>` and text with
    `shell::wrap_sign` (pixel width; a name wider than a line is cut where the line is full, no
    longer after `_`), at most `SIGN_LINES`; realize's own 15-character `wrap` is gone. Builds' and
    shells' sign texts go through one `Realizer::put_sign`. Intended difference: marker signs with
    long names or texts wrap differently; no example or probe has one, so all build byte-identical.
16. Road layout (`route.rs` map stretches, area legs, side paths; `cluster.rs` streets): keep until the road graph.
17. Block families: `version/families.rs`, `looks.rs` (renderer, fine), `terrain/paint.rs:214`,
    `structure/shell.rs:181, 566` (`contains("_log")`), std `log_of`/`leaves_of` (`std/places.rml:325-346`,
    copies of `families::wood_form`; std `enum Wood` lacks pale_oak, bamboo, crimson, warped). A native
    `wood_form(wood, form)` in the prelude; drop the std copies.
    **Done (2026-12-02):** natives `log_of(wood: Wood)` and `leaves_of(wood: Wood)` in the prelude
    next to `stairs`/`slab`/`wall_of` (`families::wood_forms`), with `enum Wood` moved into the
    prelude and grown to every wood `families::WOODS` has (pale_oak, bamboo, crimson, warped added;
    a test ties the two lists). std's `log_of`/`leaves_of` and its `enum Wood` are gone (std's
    `tree` keeps its call sites). `structure/shell.rs`'s `contains("_log")` / `"_wood"` / `"stem"`
    tests are `families::is_log` (a wooden pillar: log, stem, wood, hyphae, bamboo block; no longer
    a mushroom stem). Byte-identical output (no example uses the new woods).
18. Trees: keep both generators; share wood forms (#17).

## Cosmetic

19. `Item::paving(...)` constructor for 5 repeated literals. 20. Randomness: keep (CLAUDE.md rule 5);
`terrain/noise.rs` re-implements `rng.rs` hashing. 21. Directions: add `Dir::turned(Turn)`.
22. Stand lift: tested pair, keep. 23. Watch mechanisms: unified. 24. Text writers: see 14, 15.

**#19 done (2026-12-02):** `layout::Item::paving(inst, path, paving)` (a leaf three high, one into
the ground) and `structure::paving::Paving::path(size, streets, access)` (no enclosure) replace the
literals in `cluster.rs`, `landform.rs`, `canvas.rs` and `route.rs` (twice). Byte-identical output.

**#21 done (2026-12-02):** `structure::Dir::turned(Turn)` replaces `cluster::turn_dir`, and the two
copies of `front(t)` (`layout/spots.rs`, `layout/room.rs`) are `Dir::North.turned(t).step()`. Test
`a_dir_turns_like_a_turn` ties it to `Turn::cell`. Byte-identical output.

**Suggested order (agent):** #1, #5, #6 (small, real); then #9, #2 (the `build::run` skip) and #4; then #3
with #13 as one design item. #10, #11, #16 with the road graph.
