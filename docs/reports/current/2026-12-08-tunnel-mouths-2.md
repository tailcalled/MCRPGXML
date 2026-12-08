# Tunnel mouths, revision (N)

Tunnel mouths revision is done: commit 3c6845f on branch tunnel-mouths-2 (from integration 0816ad3). It follows the decision, but the mountain over the tunnel still looks lower and greener than the far peaks (N.7).

Checks: full cargo test passes, clippy and fmt are clean, and the Lamplighter smoke test on 26.4 (seed 42) passed. The seed sweep matches master exactly (N.8).

**What changed**
- N.1 The mountain over the tunnel is `shape::mountain` again: crests, rock where steep, as in v8. No cliff, plateau, crags or `mountain_body`. It is still built after the solve so its foot can be pinned. At the foot it blends from the shaped land in front to the land's own level behind over 8 blocks; without that blend `no_seams` failed at seed 0.
- N.2 Kept from the trial:
  - the foot line pinned through each portal's plane (square to the road at the mouth);
  - the line's wander, pinned near the mouth and free 8 to 56 blocks out;
  - carved space kept 6 blocks behind the line;
  - no cutting, the road at the land's level, and no cones, faces or wings.
- N.3 By the road, the foot rises 4 times as fast until it has made up the 16-block head start v8 had (`MOUNTAIN_LEAD`), then continues at the normal rate. Away from the road it returns to the normal foot over 8 to 56 blocks. The 4 is derived, not picked:
  - `STEEPEST` = 3 blocks per block, measured on the far mountains (the climb over 4 blocks at 99.9%: 12, 10 and 8 at seeds 0, 7 and 42). `terrain_report` now prints these numbers.
  - `FOOT_SLOPE` = 0.75, taken from `shape::mountain`'s formula.
- N.4 At a mouth the mountain does not ease down by the sea (v4's complaint about the exit beside a low shore). Elsewhere it eases down like every other mountain.
- N.5 Cover: where the mountain is still too low over carved space, it rises from there at most `STEEPEST` per block, and never in front of a mouth's plane.
  - **Decision for the user:** the opening plus its 4 blocks of cover must stand right at the plane, so over each opening there is a sheer facade about 10 blocks wide and a few blocks tall. The only alternative is a slope starting in front of the plane, which puts rock over the forecourt and gets cut down into v8's recess.
- N.6 Dropped:
  - the crags (`crag`, `CRAG_*`);
  - `Shaped.cliffs` and the land lip and rubble pass;
  - the `no_walls`/`no_seams` exemptions. Both tests are back to their v8 text and pass with no exemptions.
  - `cliff.rs` is deleted and the sea stacks have their exact v8 code back (`pillar_face`, rim crumble, lip, rubble), so their look is unchanged.

**Functions touched**
- `src/terrain/shape.rs`:
  - in `shape()`: removed the underground mountain's solve target, added the `detailed` land grid, added the `rise`/`coast` closures and the `cave::mountain` call;
  - removed `crag` and `mountain_body`;
  - restored `stack`, `pillar_face` and the pillar arm of `raise` to v8.
  - The corridor and near-relief code is untouched.
- `src/terrain/cave.rs`: `Ground`, `Mouth` and `mountain` rewritten; new consts `STEEPEST` and `FOOT_SLOPE`.
- `src/terrain/tests.rs`:
  - `mouths_in_rock` now checks rock over the opening on its carved columns only (it used to assume a 5-block opening on the uncarved columns beside it) and asserts that an opening exists;
  - the exemptions are reverted;
  - `report` prints the far-mountain slopes.
- `src/terrain/mod.rs`: `cliff` removed.
- `docs/TERRAIN.md`: v9 summary, the Underground "The mountain" bullet and the `mouths_in_rock` note rewritten; the "Cliffs" section and crag text removed.

**Seed sweep**
- N.8 Seeds 0–19 and 42 fail exactly as on the v8 baseline, message for message (the diff of the two lists is empty):
  - grate can be walked round: seeds 1, 9, 14, 15, 18;
  - road inside steps too much: 4, 5;
  - causeway: 6, 10, 16;
  - stack joined by dry land: 2;
  - village ground raised by 2: 42.

**Renders**
All in `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/`. Each `tm2-*.png` shows three columns: v8, the v9 trial, and this revision.
- entry mouth: `tm2-entry-sw.png`, `tm2-entry-nw.png`, `tm2-entry-se.png`, `tm2-entry-top.png`
- exit mouth: `tm2-exit-ne.png`, `tm2-exit-se.png`, `tm2-exit-nw.png`, `tm2-exit-top.png`
- flanks: `tm2-entry-flank-north.png`, `tm2-entry-flank-south.png`, `tm2-exit-flank-north.png`, `tm2-exit-flank-south.png`
- wide views (radius 80, far mountains at the back): `tm2-wide-sw.png`, `tm2-wide-ne.png`, `tm2-wide-se.png`, `tm2-wide-top.png`

These two show only the revision, with the far peak and the Underdelve in one picture (radius 150): `tm2-far-mountains-sw.png`, `tm2-far-mountains-ne.png`.

**Weak points**
- N.7 It is the far mountains' shape, but much lower and mostly grassy. The underground stretch is only 115 blocks long and sits by the sea, where the coast rule holds mountains down. v8 looked craggier because its cover cones (with 4 blocks to spare) and the mouth faces stacked extra rock on top. Making it as tall as the far peaks needs a decision on the coast rule or this mountain's height; I did not tune it to seed 42.
- N.9 The facade over each portal (see N.5).

**Does it work?**
- N.10 Partly. The mountain's kind and the way the mouth sits at its foot (no recess, cutting or cliff) follow the decision, and the tests pass without exemptions. The renders suggest it does not yet read like the far mountains (N.7), and the facade over each opening stays as long as the foot is pinned to the plane.

## Main session's review
- **N.11 (merged for the user to judge in the game)** `tm2-exit-ne.png`: the revision is a low grassy hill with a small stone facade round the
  mouth, further from the far mountains than v8 or the trial. Merged anyway so the user can judge it in the game (user, 2026-12-08).
- **N.12 (fine)** The constants are derived (N.3), the test exemptions are gone, the sea stacks are back to v8 exactly.

**User (2026-12-08):** "massive progress". Observations O.1-O.6, all fixes agreed: recorded in docs/proposals/tunnel-mouths.md, "Second revision".
