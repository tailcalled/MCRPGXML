# Tunnel mouths, second revision (P)

Tunnel mouths, second revision (P): done on branch tunnel-mouths-3 (6cfe942 code, d3629bc docs), but the seed sweep has one new failure at seed 8 (P.8), and the wall over the exit opening is smaller only at the sides (P.6).

Checks: the full suite passes (1052 + integration tests), clippy and fmt are clean, and the Lamplighter smoke test on 26.4 (seed 42) passed.

**What changed**
- P.1 (O.1) The foot line is now pinned 2 blocks in front of the portal's face (`FOOT_AHEAD`), so the portal is set into the rock.
- P.2 (O.2) Over the tunnel's stretch the mountain keeps its full height by the sea; it eases toward the coast only beyond the stretch, over 8 to 56 blocks.
- P.3 (O.3) Behind its foot, wherever the edge's own range stands taller (judged by its distance past the seam), the range continues across the stretch, so the tunnel cuts through it. The far-mountain views show one range now reaching the exit by the sea, not a separate hill.
- P.4 (O.4) The mountain gets the far terrain's full detail. Near the road the land gets less detail; the mountain adds back what it lacks (a `lacking` grid filled in the detail pass).
- P.5 (O.6) `MOUTH_LEVEL` is now 4 (it was 12 since v4). The portal is still level through its own footprint (`level_stretches`). Beyond that the land and the road's relief take over, so the rolling road is kept. The forecourt paving already follows the ground (`box.pave`), so no change was needed in the Lamplighter source.
- P.6 (O.5) The rock that covers the tunnel may now also slope away in front of the foot line, beside a mouth but never on the forecourt or the road, and its top is broken by up to 2 blocks.
  - **Honest limit:** directly over the opening, rock at the portal's face must stand at the opening's top plus 4 blocks of cover plus 1. Nothing can lower that. What remains over the arch is about 5 blocks of rock across the portal's width; the sides now slope away instead of standing as a wall. The exit still shows that slab (`tm3-exit-ne.png`).
- P.7 One attempt I discarded: a 3-per-block ramp from the foot line up to the needed height. It made a ledge-and-shelf band along the whole foot, i.e. the trial's cliff again.

**Functions touched**
- `src/terrain/shape.rs`: `MOUTH_LEVEL` constant and its doc; the detail loop (adds the `lacking` grid); the `Ground` construction (`edge_e`, `detail`, `placed`, `paved`). Nothing in the road-relief or fog code.
- `src/terrain/cave.rs`: `Ground`, `Mouth`, `mountain`, the new `Foot` struct and `FOOT_AHEAD`.
- `docs/TERRAIN.md`.

**Seed sweep vs master** (master's src is my branch base; same 21 seeds)
- P.8 Three seeds differ:
  - Seed 4: master fails "road inside within 2 half blocks"; now holds.
  - Seed 5: still fails the same check, now "within 3 half blocks" (the shorter level stretch changes the cave road).
  - **Seed 8 is a new failure:** `mouths_in_rock` finds the mountain beside the exit at (558, 78) only 3 above the road where it needs 4 (4 rows in, 9 to 12 blocks to the side). The probe shows the flank there at 68–69 against a road of 65–66: a low foot, partly from the added far detail dipping. I did not weaken the test or tune values to that seed. It is the same "low hill by the exit" weakness, still present at this seed.
- All other seeds fail exactly as on master (grate 1/9/14/15/18; causeway 6/10/16; sea stack 2; village 42) or hold.

**Renders**
In `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/`, each `tm3-*.png` three columns: v8 | N | P.
- Entry: `tm3-entry-sw.png`, `tm3-entry-nw.png`, `tm3-entry-se.png`, `tm3-entry-top.png`
- Exit: `tm3-exit-ne.png`, `tm3-exit-se.png`, `tm3-exit-nw.png`, `tm3-exit-top.png`
- Flanks: `tm3-entry-flank-north.png`, `tm3-entry-flank-south.png`, `tm3-exit-flank-north.png`, `tm3-exit-flank-south.png`
- Wide: `tm3-wide-sw.png`, `tm3-wide-ne.png`, `tm3-wide-top.png`
- Far mountains in one picture (radius 150), N next to P: `tm3-far-mountains-sw-N-vs-P.png`, `tm3-far-mountains-ne-N-vs-P.png`; P alone: `tm3-far-mountains-sw.png`, `tm3-far-mountains-ne.png`

**Still weak**
- P.9 The slab over the exit opening (P.6), and the low flank at some seeds (P.8).
- P.10 The entry looks right: the portal sits in a rocky slope that runs into the range.
- P.11 I have not walked it in the game. The judgement still needs the user's play-test.

## Main session's review
- **P.12 (fine)** No seed-tuned values; the new seed-8 failure (P.8) is reported, not hidden, and the test is unchanged.
- **P.13 (note)** P.6's limit: the opening plus cover plus 1 must stand at the portal's face, so about 5 blocks of rock
  stay over the arch. Whether that reads as a slab in the game is the user's call.

**User (2026-12-09):** entry: right depth, still a roof-like ridge on top; more mountainy, not maximally; mountains smaller and more terraced than those north of Emberwick (maybe variation). Exit: still a huge stone wall on top; the road on a rectangular platform on a U-shaped grass platform. Far from great, but other priorities: recorded in the backlog.
