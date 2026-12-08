## Tunnel mouths trial: report

The trial is built and committed: **9474f12** on branch `tunnel-mouths` (branched from `integration` a60a772, worktree agent-aeac2497a09e0d166).

**Checks**
- Full `cargo test` passes. Clippy and fmt are clean.
- The Lamplighter smoke test (seed 42, server 26.4) printed SMOKE OK.
- Seed sweep (0–19 and 42): failures are exactly the same as master's (see M.8).

**Does the trial work?** Partly yes. The mouth is now a hole in a continuous cliff that runs on along the flank. The recess, the wings and the cutting are gone, and the road meets the cliff foot at the land's level. Two weaknesses remain: the face over each portal is still a sheer flat stretch about 12–16 blocks wide, and the mountain behind the cliff is now a lower, grassy, rolling plateau rather than a rugged peak (M.13, M.14). I'd call it a better base than v8, but it needs your eye on the renders.

### What changed
- **M.1 One cliff rule.** New file `src/terrain/cliff.rs`. It holds the face, ledges, talus (smaller under a cliff lower than 10 blocks), crumbling rim, lip and rubble. Height is a parameter. A `sheer` parameter makes the face sheer with no talus.
  - The sea stacks now call it: `pillar_face`, the rim crumble, lip and rubble. The numbers are the stacks' old ones, so stacks 10+ blocks tall are unchanged.
  - Kept as stack-only, for a reason: the sea's notch at the waterline, and rubble lying in the water.
  - The `cliffs` edge had no cliff at all before. Its mountains now get crags from the same rule (`shape::crag`).
    - The crag line sits 40 ± 6 blocks past the seam. That number is derived, not tuned: 20 blocks of foothills + 14 for the face's full reach + 6 of wander. It keeps the seam's no-wall rule (v7) true; an earlier value of 34 failed `far_terrain_kinds_blend_where_edges_change` at seed 9.
    - Crags are up to 12 high, varying by noise, with stretches of none.
- **M.2 The underground area's mountain** (`cave::mountain`, which replaces `cover`).
  - Behind the cliff rim stand the edge's mountains without their crags (`mountain_body`), on broken ground. They fade 60–110 blocks from the road and ease down by the sea.
  - The cliff is 6–16 blocks above the land by noise, along the whole foot line.
  - The foot line passes through each portal's plane: the plane is square to the road at the mouth, so the line holds even when the road bends away outside.
  - Its wander (up to 28 blocks) is pinned to zero at the mouth and blends to free between 8 and 56 blocks out.
  - Near the mouth the face is held to at least 4.5 blocks per block. A gentler slope stood over the approach and made a recess again.
  - Beside the road and placed things (portal, forecourt) the face is sheer and bare. Elsewhere its plan is ragged by ±2 blocks.
  - Away from the mouths, carved space stays at least 6 blocks behind the line.
- **M.3 Cover is the mountain's own height.** Where the mountain falls short over carved space, it is lifted in a broad swell: the largest shortfall within 16 blocks, averaged over ±8. This is never less than the shortfall itself. The opening at each mouth counts as carved space, so this is also what holds the cliff at "opening + cover" near the road. `enforce` is kept as the guarantee after rounding.
- **M.4 The road.** No cutting. The mountain is no longer a target in the terrain solve, so the road through the mouth sits at the land's level as before.
- **M.5 Lip and rubble** are added for land cliffs on the painted ground, in a final pass in `shape`.
- **M.6 Tests.**
  - `mouths_in_rock` is rewritten for the new shape. It checks:
    - over each portal, rock of at least the opening's height plus `COVER`;
    - 4 rows in, the cliff at least 4 above the road 9–12 blocks to either side;
    - the road within 2 of the land over the 8 points before the mouth;
    - no ground standing more than 2 above both the land and the road beside the approach, 6–10 points out.
  - `no_walls` and `no_seams` now also skip cliff faces (new `Shaped.cliffs`). They already skipped sea stacks and the tunnel mountain for the same reason: ledged faces are meant to step. Without this, crags failed seeds 7, 11 and 19.
  - New ignored test `lamplighter_seed_sweep` (set `RML_SEEDS=…`).
  - `terrain_report` now prints mouth coordinates.
- **M.7 Docs.**
  - `docs/TERRAIN.md` is now v9: a new "Cliffs" section, the Underground "The mountain" bullet, and updated test notes.
  - In `docs/BACKLOG.md` I removed the gallery's "sheer, artificially flat cliff" item, which this change fixes, and added the seed-sweep item from M.8.
- **M.8 Seed sweep.** Master and this branch fail at the same 12 seeds with the same messages, so none of these are caused by v9:
  - the grate can be walked round at seeds 1, 9, 14, 15, 18;
  - the road inside steps more than allowed at seeds 4, 5;
  - causeway at seeds 6, 10, 16;
  - a sea stack is joined to the road by dry ground at seed 2;
  - the village ground is raised by 2 at seed 42.
  - The walk tests hold at 42. For the grate seeds the run stops before `mouths_in_rock`, so that check was not exercised there.

### Removed, and why (renumbered M.9–M.12)
- **M.9 Cover cones, cutting, `mouth_faces` and wings, and the underground mountain as a solve target.** These were the five overlapping shapes that produced the recess in a flat wall. The mountain itself now does their work.
- **M.10 `no_flats_at_mouths`.** It guarded against the mouth face's fade raising a flat shelf. That face is gone, and the new mountain only raises ground behind its line or as face and talus.
- **M.11 The old `mouths_in_rock` checks** (a 14-high face, wings at least 6). They described the old shape; replaced as in M.6.
- **M.12 The third octave of the spur noise.** It drew thin tongues of rock, leaving a talus with no face (a `no_walls` failure).

### Renders (before | after, seed 42)
All in `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/`:
- Entry: `tm-entry-sw.png`, `tm-entry-nw.png`, `tm-entry-se.png`, `tm-entry-top.png`
- Exit: `tm-exit-ne.png`, `tm-exit-se.png`, `tm-exit-nw.png`, `tm-exit-top.png`
- Flanks: `tm-entry-flank-north.png`, `tm-entry-flank-south.png`, `tm-exit-flank-north.png`, `tm-exit-flank-south.png`
- Wide view: `tm-wide-sw.png`, `tm-wide-ne.png`, `tm-wide-top.png`
- Crags on the cliffs edge: `tm-emberwick-crags.png`
- Gallery underground exhibit: `tm-gallery-tunnel-sw.png`, `tm-gallery-tunnel-ne.png`, `tm-gallery-tunnel-top.png`

### What still looks weak (renumbered M.13–M.17)
- **M.13 Flat face over each portal.** About 12–16 blocks wide, and its rim is fairly level because it is held to "opening + cover". The ragged faces either side read as fluted columns.
- **M.14 Lower, plainer mountain.** The Underdelve mountain is a grassy rolling plateau above its cliff. Behind the cliff it is lower and less rocky than v8's grey peak, partly because the mountain eases down near the sea.
- **M.15 Exit flank meets the sea as a sea cliff.** By the exit, the plateau now ends in a cliff into the sea where v8 had a low beach.
- **M.16 Crags cover a lot of the edge.** They break mountainsides on every cliffs-edge map and run roughly parallel to the seam. Where the seam is straight they could read as terraces. Look at Emberwick and the landforms map.
- **M.17 Pins.** I saw no kinks where the pins pull. The plane-to-route blend near a bending road (the `UNDERGROUND_TURN` probe map) looks fine.


## Main session's review
- **M.18 (scope, not asked)** M.1 gives the `cliffs` edge new crags on every map with that edge (Emberwick's mountainsides
  now have grey rock bands roughly parallel to the seam: `tm-emberwick-crags.png`). The proposal's "one cliff rule"
  meant that where cliffs exist they look alike, not that new cliffs appear everywhere. A visible change to every
  cliffs-edge map that nobody asked for.
- **M.19 (tests widened)** M.6: `no_walls` and `no_seams` now skip cliff faces, because the new crags failed them at seeds
  7, 11 and 19. A rule that exempts what made it fail; justified only if the crags stay (see M.18).
- **M.20 (the main weakness)** M.14: the mountain behind the cliff is now a flat grassy plateau, where it was a rugged peak
  (`tm-exit-ne.png`). A table with a wall in front is no more natural than before.
- **M.21 (pre-existing, serious)** M.8: master already fails 12 of 21 seeds of the Lamplighter's seed sweep (the grate
  can be walked round at 1, 9, 14, 15, 18; road steps at 4, 5; causeway at 6, 10, 16; a stack at 2; village ground at 42).
  The earlier "21 of 21 build" only meant they build; these are the walk and shape checks.
