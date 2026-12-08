Audit of worktree-agent-a874dd6a275bce270 (04eeb6f, 91998aa), terrain fixes + Emberwick 140~160.
Method: master (3143421) code, with each piece switched on or off (MOUNTAIN_FOOT=0, EDGE_BLEND=0, DOOR_HALF=100),
the Lamplighter at several Emberwick ranges, the change's own tests, ground-height dumps of seed 42
(steepness and height diffs), and close-up renders. The branch base 1704701 was checked the same way.

Test matrix (Lamplighter tests: seam walls at seeds 0/42, and no-way-out/grate at seed 0):
  master code, 140~160 : grate OK; wall (61..71,184..188) 37 cols       -> claim 3 only
  master code, 132~150 : grate WALKED ROUND (in at x=409, out at x=535); wall (61..66,182..188)  -> claims 1, 3
  master code, 130~160 : grate OK; wall (127..134,-4..-11) 35 cols     -> claim 2
  base 1704701, 140~160: everything passes (the defects depend on the layout the range draws)
  full change          : passes at 140~160, 132~150 and 130~160
  foot + cave, no blend: passes at 140~160, 132~150 and 130~160; full cargo test passes (1027 + the rest)
  synthetic tests: a_tunnel_meets_a_dressed_room_by_its_doorways fails without DOOR_HALF (seed 0);
                   far_terrain_kinds_blend_where_edges_change fails on master (seeds 2, 7, 9), passes with foot alone.

1. Shut grate (cave DOOR_HALF): KEEP. Real on master code at 132~150 (seed 0). v5 (f9ce610) framed the doorway out to
   7 wide; the wider road bed (lamps' verge) later carved the tunnel 9 wide, which got round that frame. At 140~160
   it doesn't happen, so the length change alone doesn't need it, but any other draw can bring it back. Side effects: at
   seed 0 it changes only a couple of columns at the hall's doorways.
2. Cliffs meet forest rock bank (EDGE_BLEND): DROP. The bank is real (master code at 130~160), but MOUNTAIN_FOOT alone
   fixes it, in that map and in the synthetic test. The blend causes the user's wall (see below). tf-before has no bank
   because it was built at 110~140, with a different layout.
3. Steep foot behind the village (MOUNTAIN_FOOT): KEEP. Real on master code at 140~160 and 132~150; fixes 2 as well.
   Ground is lower and gentler near the seam. No new steep ground found.
4. Emberwick 140~160: KEEP, with 1 and 3.

The wall: the north-east flank of the Underdelve mountain, where the cliffs edge meets the sea edge (about x 511..560,
z -83..-28; also a smaller one at the south coast, about (495..504, 212..235)). Blurring the edge weights spreads the
mountain weight out over the sea edge's land: ground is up to 27 higher, and the flank becomes one straight, even rock
ramp from the peak to the sea, about 2.3 blocks per block, where master has an inlet and broken ground. Cause: EDGE_BLEND
(the blend-only variant has it, foot-only doesn't). It's out of reach, but it's the most visible change in the oblique view.

PNGs (scratchpad/ta-pngs/): claim3-steep-foot-behind-village.png, claim2-cliffs-meet-forest.png,
wall-ne-mountain-oblique.png, wall-ne-mountain-close.png, wall-ne-mountain-se.png (each: master+length | +blend only |
+foot only | full; claim3: master+length | full), steepness-master-vs-full.png (red = steep only after, blue = steep only before).

Merge: the branch without the EDGE_BLEND block in blend_by_route (and its const and docs); keep DOOR_HALF, MOUNTAIN_FOOT,
the tests, and 140~160. Reword far_terrain_kinds_blend_where_edges_change and TERRAIN.md: foot only, no blend.
