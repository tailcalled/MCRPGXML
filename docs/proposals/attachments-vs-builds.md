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
