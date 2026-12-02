# Investigation: attachments vs ordinary build props (2026-12-02)

Read-only investigation (an agent) of whether the build code for attachments is needlessly split
from ordinary build props. **Short answer: partly.** Timing and drawing context must stay
different; the rest is a thinner second copy of the build pipeline that has drifted. Paths under
`src/`. **Awaiting the user's decisions.**

## Lifecycle comparison

| Stage | Build prop (`Thing::Built`) | Attachment (`fn build(box, shell)`) |
|---|---|---|
| Who runs it | `build::run` (`build.rs:238-288`), once, tree order | (a) `build::run` too (filter `build: true`, `build.rs:243-245`), shell-less (`shell.marks` = `[]`, `expand/eval.rs:1088-1101`); (b) layout's `attachment_builder` (`build.rs:128-152`), from `building::attach` (`layout/building.rs:2170-2254`), twice per layout attempt: dry run (bags restored, `build.rs:141-149`) + real run (`layout/building.rs:773, 778`) |
| How often | 1 + one per variant (≤16) | 1 wasted stage run + 2 per attempt; attempts: fixed size, ladders, grow up to `MAX_GROW*(1+wings)` (`layout/building.rs:538-585`); `two_pass` can redo it (`layout/mod.rs:1004-1040`): ≥3 runs, often more |
| Params/properties | `run_build` via `initial` (`expand/interp.rs:334-385`) | same, via `Builder::run_in` (`interp.rs:278-290`) |
| Runtime reads | `read_value`: bool/enum → variants; a `when … changes` kept read → its initial value (`build.rs:117-123, 247-248`) | `variant_value` only (`build.rs:144`): kept reads **not** honoured (passes the stage, fails in layout); bool/enum reads silently frozen |
| Bags | snapshot/restore around variants; draw check (`build.rs:252-280, 434-520`) | continues from `builds.bags` (`build.rs:138`); dry run restores, real run doesn't; **failed attempts and two_pass first passes keep their draws**; the stage run also draws; no draw check |
| Own inputs | – | `ShellCx {marks, key}` per attachment, filtered by floor (`layout/building.rs:2183-2192`); `box.at(mark)` (`interp.rs:1027-1040, 1458-1490`); seeded `shell.mark` picks (`eval.rs:1104-1110`); mark extents (`eval.rs:803-826`) |
| Output | `BuildBox` in its own local box; `Builds.boxes/reserved/variants` | same type, but `Place::Own` = the building's frame; only `blocks`, `footings`, `signs` copied into `plan::Attached` (`layout/building.rs:2243-2251`, `structure/plan.rs:287-292`): **`paves`, `marks`, spans dropped**; only the dry run's `claims` used |
| Measuring | `builds.extent` (`layout/mod.rs:703-715`) | unioned into the building footprint (`layout/building.rs:812-816`) |
| Turning | `BuildFrame` (`build.rs:170-219`) | mark turn (`ShellMark::at`, `interp.rs:129-139`), then the building's in `draw_local` (`realize.rs:937-957`) |
| Drawing | `realize::built_box`: overwrites, overhead give-way via `clear`, `box.pave`, a `Drawn` per build (`realize.rs:856-935`); `finish` per box | `shell::draw` after shell and wings, **only into free cells** (roof over walls excepted); one `finish()` for shell + attachments (`structure/shell.rs:296-320`); no `Drawn`, no `clear` |
| Footings | from `surface_y + 1` (to the bed), overwrite (`realize.rs:895-906`) | `stand_y - stand` (`realize.rs:959-971`), only non-solid cells (`shell.rs:312-318`): stop at the water surface |
| Ground contact | `Paved`/`Footed`/`Level` | the building's `Contact::Building`; `drop_windows` edits attached blocks after settling (`layout/building.rs:3807-3826`) |
| Reactivity | variants → `ReactiveBuild`/`Dim::Build` (`switches.rs:307-330`), `draw_combination` (`realize.rs:645-675`) | none; stage `Variants` stored but unused |
| Runtime `box` | `Tree::add_frames` → `box_stmt` | no frame → error (`script/box_stmt.rs:57-67`), though `(min, turn, plan)` is in `Tree.shells` (`script/tree.rs:85-89`) |
| Diagnostics | `Builds.diagnostics`; compile stops on errors | stage run same; dry-run diagnostics dropped; real run via `warn_once`, truncated on retry |

Also: the comment at `layout/mod.rs:434` is stale (without `late` attachments get `BuildBox::default()`);
an attachment written outside a building is laid out as a plain `Thing::Built` with its shell-less box,
usually empty, claims ignored, no warning.

## 1. Genuinely different (keep)

Timing (inside building layout, after marks exist, before windows; marks change per attempt);
claims before windows (dry run with bags restored, then windows, then the real run; claims fixed across
states); building-frame coordinates, `box.at(mark)`, `ShellCx`; drawing into the shell (shell wins, roof
exception, one shared `finish()`); `Contact::Building` and `drop_windows`; first-wins between attachments
and the footprint union.

## 2. Accidentally duplicated or diverging

1. **Footings:** an attachment's footings on a building over water float; one higher on a slab road;
   skip solid blocks.
2. **A wasted stage run** per attachment: wasted draws and variants, shell-less warnings, and why an
   attachment outside a building half-works silently.
3. **Draws depend on retries:** failed attempts and two_pass first passes keep their draws, so an edit
   changing retry counts reshuffles that building's attachments (deterministic, but fragile).
4. **No variants, no draw check:** `<chimney lit={burning}/>` silently stays initial.
5. **Kept reads:** `when … changes` works for props but errors for attachments (then a second error:
   no runtime frame).
6. **No runtime frame**, though trivially derivable from `Tree.shells`.
7. **Lost outputs:** `box.pave` and `box.mark` silently dropped; no per-attachment `Drawn` records.
8. **Separate drawing paths:** `clear` give-way and per-block error spans only for builds; two
   local→world transforms.

## 3. A unified design

One build pipeline, two call sites:
- (a) a shared `run_build_job(builder, checked, initial, inst, shell: Option<…>) -> BuildJob {box,
  variants, reserved, claims, diags}`: kept reads, variant reads, variants and the draw check;
  `build::run` passes `None` and skips attachments; `attachment_builder` passes the shell (dry run with
  bags restored).
- (b) claims across variants: union, or an error if they differ ("windows are fixed").
- (c) keep the full `BuildBox` per attachment (paves, marks, spans survive).
- (d) `shell::draw` takes the chosen look per attachment; `draw_combination` passes it for shells.
- (e) switches treat attachment variants as reactive units (reuse the update machinery).
- (f) runtime frames for attachments from `Tree.shells`; `box.at(mark)` at runtime stays an error at first.
- (g) one `fill_footing(top, ground, overwrite)` using `surface_y`; the shell passes `overwrite = false`.
- (h) bags snapshotted per layout attempt and restored on failure (and in two_pass's discarded pass).

Size M overall (M–L with switches and realize). Risks: a variant freeing a cell may expose a join
`finish()` computed for the other look; variant caps × attachments per building push toward the
64-variant unit cap; `drop_windows` must edit every variant; claims equality; `draw_combination` assumes
builds are leaves. Behaviour changes: attachments' own random draws reshuffle once (other components'
don't); claims/windows ordering and the dry run stay; reactive reads in attachments work (or fail the
draw check) instead of freezing; `when … changes` works; footings reach the bed; `box.pave`/`box.mark` work
or error; an attachment outside a building warns.

## 4. Recommendation: unify partly, in this order

1. Footings helper (S). 2. Stop stray runs (S): skip attachments in `build::run`, warn outside a
building, fix the stale comment, restore bags around failed attempts and two_pass's discarded pass.
3. Shared `run_build_job` (S–M): kept reads, variants, draw check, same diagnostics; claims differing
across variants an error. 4. Keep the full output (S). 5. Runtime frame (S). 6. Variants in realize
and switches (M), last, or deferred behind "error for now" from step 3.

Keep separate: running inside building layout; the dry claims pass; building-frame and `box.at(mark)`
inputs; shell-first free-cell drawing and the shared `finish()`; `Contact::Building`; `drop_windows`.

**Open decisions:** reactive reads in attachments get variants (step 6) or are an error (step 3 only)?
Does an attachment's footing overwrite solid blocks like a build's, or keep "the shell wins"?

---

# Feasibility audit: one shared build job (2026-12-02)

**Verdict: feasible, with changes to the plan above.** No blockers. Four findings change it:

1. **The shell is the reactive unit, not each attachment.** Attachments have no `Placed` node of their
   own; they exist only inside `Thing::Shell(Rc<Plan>)` at `<building>/shell`
   (`layout/building.rs:2417-2433`), and realize units are keyed by node path (`realize.rs:286-293,
   380-385`). The shell gets one combined look (the union of its attachments' reads, mixed radix like
   `build::Variants`; attachments sharing a read collapse into one digit). Redrawing the whole shell per
   look also settles the `finish()` join risk (joins are recomputed per look).
2. **`two_pass` doesn't re-run attachments** (it re-places measured items; buildings are measured only
   through `items()`, `layout/mod.rs:644`). Draws are thrown away only in the building attempt loop
   (`building.rs:538-585`): bag restoring is one site.
3. **A diagnostics bug the plan would expose:** the building retry loop truncates `m.diags`
   (`building.rs:562, 572`) but doesn't restore `m.warned` (unlike `two_pass`, `layout/mod.rs:1021-1035`);
   attachment diagnostics go through `warn_once`. An error raised in a failed attempt is truncated, then
   suppressed as "already warned" in the kept attempt: once draw-check and claims errors are fatal they
   could be lost and the compile succeed. **Fix first.**
4. **Footings conflict:** the concurrent commit gives attachments `overwrite = false`; the user decided
   attachments overwrite like builds. Inside `shell::draw`, "solid" means the shell's own blocks, so
   overwriting replaces the shell's foundation (plinth, stilts, steps): the user's "punch through".

## The shared job

`build_job(builder, checked, initial, inst, shell: Option<Rc<ShellCx>>) -> BuildJob { bx, variants,
reserved, diags }`: the body of `build::run`'s loop (`build.rs:247-281`) moved unchanged (kept reads,
`read_value`, `variant_reads`, snapshot, `record_draws`, `run_variants` with `run_in(.., shell)`); with a
shell it also checks claims across variants. `build::run` skips attachments; `attachment_builder` calls it
with the shell; a dry run wraps the whole job in snapshot/restore. `LateBuild` (`layout/mod.rs:467-472`)
becomes a small trait (`run`, `save`, `restore`). Call sites: `compile.rs:549`, `layout_with`, four tests.
Each attempt builds fresh plans, so owning `BuildBox`/`Variants` per attachment needs no lifetime work.

## Variants across the pipeline

- `Attached` becomes `{ path, bx: BuildBox, variants: Option<Variants> }`; the `Plan` gets `looks`
  (the union of reads across the building, wings included). `Builds` can't hold them (layout gets `&Builds`).
- Everything reading `attached` handles variants: `Plan::shift` (`plan.rs:500-509`), `drop_windows`
  (every variant, `building.rs:3809-3826`), footprint union and shell height (every variant).
- `shell::draw` takes the chosen look; body unchanged (shell first, free cells, roof exception, one
  `finish()`); one shell draw per look (≤ 16–64), cheap.
- Realize: generalise `Unit::Build` to a "variant source" (for shells: `plan.looks`, a new
  `shell_look(p, plan, v)`); units already close right after the shell leaf; the swap diff works unchanged.
- Switches: a `Thing::Shell` arm with looks becomes a `ReactiveBuild` (or `Dim::Build` in a switch); the
  script side is unchanged.
- Caps: 16 per attachment (existing); per building the union of reads also capped.
- Claims compared in the dry run: differing claims are an error (or a union).

## Kept reads and the draw check

Kept reads come free with the shared job but are only useful with a runtime frame (ship together). The
draw check works as for builds. Restore bags per attempt: `save()` before the loop (`building.rs:538`),
`restore` (and restore `m.warned`) before each retry; the kept attempt keeps its draws. Other components
are untouched (only attachments draw from the late builder's bags; the script clones its own copy).

## Runtime frame

The building frame is an existing `BuildFrame { min: p.min, turn: p.turn, lo: (0,-1,0), w, d:
plan.size }` (matches `draw_local`); add it in `Tree::add_frames` (`script/tree.rs:98-107`) for every
attachment path, walking cases too; then `box_stmt.rs:57-67` just works. The double turn is already baked
in at build time (`ShellMark::at`, `Place::block`). Runtime `box.at(mark)` stays an error. Use
`BuildFrame` now (the planned `Frame` will subsume it).

## Full output

Whole `BuildBox` per attachment (S). `Drawn` per attachment (its top surviving block). Spans: validate
attachment blocks against their own span. `box.pave` in a building makes sense (a path to the door):
follow the ground via the concurrent commit's local surface callback. `box.mark`: report/realize only,
with a warning when markup is placed at an attachment's mark (full layout support would need attachments
to have `Placed` nodes: large).

## Risks

The `warned` bug; every reader of `attached` must learn variants; the dry run now runs variants too (≤ 16
extra runs per attachment per attempt, acceptable); an attachment outside a building gets a 1×1×1
placeholder (needs the new warning). **Seeds:** buildings that retried get different attachment draws
(intended, once); removing the stage run likely moves nothing (std attachments draw inside empty
`shell.marks` loops), but a user `fn` helper shared by an attachment and an ordinary build would move that
build's draws. Tests likely to break: the four `attachment_builder` call sites, the `Attached` literal in
`structure/tests.rs:384`, `.blocks` access in `switch_tests.rs` and `layout/structure_tests.rs`.

## Step plan

| # | Step | Size | Depends on |
|---|---|---|---|
| 0 | **Done** (2026-12-02). Fix `warned` on building retries; `LateBuild` a trait with save/restore; restore bags per attempt | S | none |
| 1 | **Done** (2026-12-02). Skip attachments in `build::run`; warn for an attachment outside a building; fix the stale comment | S | none |
| 2 | **Done** (2026-12-02). Shared `build_job`: kept reads, variants, draw check, claims check, diagnostics | S–M | 0 |
| 3 | **Done** (2026-12-02). Attachment footings overwrite; building foundations and stilts reach the bed too | XS | the footings commit merged |
| 4 | **Done** (2026-12-02). Full `BuildBox` + `path` in `Attached`; shift, `drop_windows`, footprint, height; `Drawn`, marks, spans; `box.pave` | S–M | 2; after the concurrent shell/realize commit |
| 5 | **Done** (2026-12-02). Runtime frame for attachments (with kept reads); runtime `box.at(shell.mark("name"))` with a known name | S | 4 |
| 6 | **Done** (2026-12-02). Reactive looks: each reactive attachment its own unit (no merged units, no laid-out nodes; user), `shell::draw_looks`, realize at the shell's node, switches arm, cap 16 per attachment | M | 2, 4 |

**As done (steps 0-2):** `layout::AttachBuild` (`run`, `save`, `restore`) replaces `LateBuild`;
the Measurer's field is `attach`. `Measurer::checkpoint`/`rewind` serve both `two_pass` and the
building attempt loop; the attachments' state (bags and variants, `build::AttachState`) is saved
before the loop and put back before each retry. `build::build_job` returns `BuildJob { bx,
variants, reserved, claims, diags }`. The attachment variants are kept in the
`AttachmentBuilder` by path (`variants()`), not in `Attached` (that's step 4). Narrowed: the "not
yet" error fires only when a variant's box differs from the initial one, since inherited
properties carry state the build may not use (the Lamplighter's `gloom={if cleansed ...}` reaches
every window sill in the Mirefen and the Gull's Tooth, whose looks don't change). Dry-run errors
are reported too (warnings still dropped: without windows a run may miss marks). Variant errors
are deduplicated per build, no longer against every earlier build's diagnostics. Only the jetty
probe's output changed (a building that retries to ladders: its attachments' draws).

**As done (step 4):** `Attached { path, bx }`; `Attached::boxes()`/`boxes_mut()` reach every
look (only the initial one until step 6), for `Plan::shift` (`BuildBox::shift`), `drop_windows`
(blocks, signs, paves), the footprint and the shell's height. `box.pave` now records the pave
block's position in its own box (`BuildBox::paves` holds positions, not columns), so a pave
through `box.at(mark)` lands in the right column; `shell::draw` leaves paves to realize, which
lays them on the ground unless the shell drew there. `shell::Drawn::attached` gives each
attachment's surviving cells (first attachment wins; a footing takes the cells it fills), for
its `Drawn` record. Markup `at=` a name only an attachment marks warns (`layout::marks::split`).
Worlds unchanged; the report's `BUILT` sample moved to a window sill in two maps (attachments'
`Drawn` records come before the furniture's).

**As done (step 5):** `Tree::add_frames` gives every attachment of a placed shell (cases
included) its building's frame, and `Tree::attach_shells` the `ShellCx` it was built against
(`Attached::shell`, shifted with the plan). The checker resolves the build's `Shell` param in
runtime code as `NameRef::BuildShell`; `box.at(shell.mark(<known name>))` composes the mark's
`at`/`turn` with the frame (`script::stmt::box_stmt`), and counts as a box write for kept reads.
A mark name computed at runtime is an error. Worlds unchanged.

**As done (step 6):** `Attached::looks` (the job's variants, claims stripped, `None` when every
look equals the initial one) goes through `boxes()`/`boxes_mut()` (shift, `drop_windows`,
footprint, height). `Switches::visit` turns every attachment with looks of a placed shell into
a `ReactiveBuild` keyed by its path (`switches::find` gets its instance from the building's),
outside every switch a unit of `Switches::builds`, inside one a `Dim::Build` (hidden cases
too). `shell::draw_looks(plan, .., look)` draws each attachment in the look `look` picks (shell
first, free cells, roof exception, one `finish()`); realize's `shell()` takes the looks a
switch's combination chose (`Realizer::attach_looks`, set by `finish_unit`) and, for each unit
outside every switch, redraws the shell in each of its looks (others initial): the cells that
differ from the initial shell (`realize::attachment_cells`, first unit keeps a cell) are drawn,
kept and put back (`Realizer::attachment_units`), where a look has nothing the cell before the
shell comes back. The script side needed nothing new (units by path). The "not yet" error is
gone. Not merged: touching attachments (user: each its own unit; the join limitation is
documented). Not done: an attachment's `box.pave` in other looks (initial only).

**Markup `at=` an attachment's mark (finding):** inside the building it can't work with the
current order: building layout runs floors, rooms and their furniture (where a room's markup is
placed) before the attachments, which need the marks (doors, floors) those produce and run
before the windows. Markup beside the building (a sibling in the area) could: by then the
building is measured, its shell `Item` holds the plan with every attachment's marks in the plan's
frame, and `layout::marks` could map them like a build's (`Frame::new(offset, turn, plan.size)`,
y from the shell item's `y0`), with care for settling (which shifts the building) and for the
mark's turn. About M; for now such markup warns and is placed as if it had no `at`.

About M overall (M–L with step 6). If step 6 is deferred, step 2 makes reactive reads in attachments an
error instead of freezing them.

## Decisions for the user

1. Look cap per building: the union of reads at most 16 per shell (recommended), or 16 per attachment with
   up to 64 per building?
2. Claims differing between variants: an error (recommended; windows are fixed) or a union?
3. `box.pave` in an attachment: follow the ground (recommended) or an error?
4. `box.mark` in an attachment: report/realize only with a warning for markup placed at it (recommended),
   or full layout support (large)?
5. Footings overwriting: terrain only, or also the shell's own blocks? (User, earlier: punch through.)
6. Step 6 now, or "reactive reads in attachments are an error" first?
7. Runtime `box.at(mark)` stays an error?
