## Report: Emberwick's length and the terrain defects behind it

Both terrain defects are fixed, plus a third one that only showed up once the ring-village layout was in. Emberwick's range is now **140~160**. Everything is committed on branch `worktree-agent-a874dd6a275bce270` (based on 1704701) in two commits: `04eeb6f` and `91998aa`.

**Checks.** I ran them twice: on my branch, and on master 5d993be (ring villages) with my diff applied, built in the scratchpad.
- `cargo test`: 1045 passed on my branch, 1059 on master plus the fix, none failed.
- clippy and fmt: clean.
- `rmlc check`: all 7 example maps pass.
- Lamplighter seed sweep 0–19 and 42 with the ring villages: 21 of 21 build.
- Lamplighter smoke test at seed 42, under the lock: SMOKE OK, 35 script conditions, clean log.

### Causes and fixes
1. **You could walk round the shut grate** (seed 0, `src/terrain/cave.rs`).
   - The Lamplighter's road lamps give the road a wider bed. That made the Underdelve tunnel 9 wide where it meets the hall, and the hall stands a block off the road's centre line.
   - The hall's doorway frame only covers a passage 7 wide, so the tunnel ran past the frame's side.
   - Fix: within 2 blocks of a dressed room or a building, the tunnel is now at most 7 wide (`DOOR_HALF`), whatever the bed.
   - New test: `a_tunnel_meets_a_dressed_room_by_its_doorways` (a 7-wide road beside a barred vault; it fails without the fix).
   - I also added `walk::way_to`, so the grate assertion now prints the way the player walked.
2. **A rock wall where the cliffs edge meets the forest edge** (seed 42 at (127..134, −4..−11), `src/terrain/shape.rs`).
   - Away from the road, the border between two areas' edges wanders. It could cross the land 2–3 times faster than the road runs, so mountains met forest hills about 12 blocks lower within 8–10 blocks.
   - Fix: `blend_by_route` now blurs the edge weights twice with radius 10 (`EDGE_BLEND`), so the blend always spans about 20 blocks of land.
3. **A steep foot behind the village** (seed 42 at (61..71, 182..188); this is the "60..70, 182..190" wall in the backlog item).
   - It only showed once the ring villages were in, and it also appeared in a small test map at seeds 2 and 9.
   - Cause: `shape::mountain` started its rise at the seam, so under a high crest the foothills and the rise climbed together, about 9 blocks in 6.
   - Fix: the rise now starts 10 blocks past the seam (`MOUNTAIN_FOOT`). The doc already said "foothills first, then a rise".
   - New test for causes 2 and 3: `far_terrain_kinds_blend_where_edges_change` (cliffs/forest/cliffs areas, seeds 0–9). Before the fixes it found walls at seeds 2, 7 and 9.

### The new range: 140~160
With the ring villages, Emberwick needs between 109 and 130 blocks; the most is 130 at seed 3, and seed 42 needs 113. So 140~160 leaves at least 10 blocks of headroom.

`docs/TERRAIN.md` is updated for all three fixes. The backlog item is removed, and no new follow-up was needed.

### Renders (seed 42)
- Before (master as it is, 110~140): `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/tf-before/` (`terrain.png`, `top.png`, `look0_*`, `look1_*`)
- After (master plus the fix, 140~160): `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/tf-after/` (`terrain.png`, `top.png`, `area0_emberwick_se.png`, `look0_se.png` behind the village, `look1_se.png` at the cliffs/forest border)
- The look coordinates match in both folders, but the before map is shorter, so they don't show quite the same land.

### What still looks weak
- Behind the village, a small brown and grey dip remains where the hill's skirt meets the mountains.
- The cliffs/forest border north of Emberwick still has a rocky gully. It's softer and under the wall limit, but it's still bare rock.
- Mountains near the road are a bit lower and greener than before, because the rise starts later. To me that reads better, but it's a visible change to every cliffs edge.

I didn't render the grate area at seed 42. It's covered by the walker test (`the_lamplighter_map_has_no_way_out_and_still_water`), which runs at seed 0 and passes with the new range on master plus the fix.
