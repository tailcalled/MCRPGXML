# Terrain fix, second round (terrain agent; IDs and review by the main session)

Branch `worktree-agent-a874dd6a275bce270`: `8efbcd8` (edge blur removed), `22f8812` (tunnel and doorway at the cause).

- **T.1 Edge blur removed:** the blur block and `EDGE_BLEND` are gone, with their TERRAIN.md paragraph. The doc comment of `far_terrain_kinds_blend_where_edges_change` credits `MOUNTAIN_FOOT`.
- **T.2 `RoadWidth.kerb`** (`src/layout/width.rs`): the paving plus its border, the `<road_bed>`'s width without the verges. One literal in `src/layout/cluster.rs` gained `kerb: 0` (`const PATH`).
- **T.3 The tunnel** (`src/terrain/cave.rs`) is carved by distance from the kerb (`from_kerb`), not from the bed. `DOOR_HALF`, `at_door` and the clamp are gone; the engine knows no map's frame.
- **T.4 `hall_floor`** (examples/lamplighter/lib/lamplight.rml): the doorway width comes from `road.width` and `road.border`: `kerb = road.width/2 + (1 if border)`, opening half-width `max(2, kerb)`, frame `kerb + 3`. If the hall is narrower than `2*frame+1`, the build reports an error at `size` naming the road width and border. The frame height stays 8: the tunnel's height (at most 7) doesn't depend on the road.
- **T.5 The test** `a_tunnel_meets_a_dressed_room_by_its_doorways` frames its barred room the same way, out to `kerb + 2`. Two cases: a 3-wide road with lamps (`road.thing`) and a 7-wide road with a border. It checks the grate holds and that the paving is carved across its full width from 4 points inside each mouth to the door. Against the old `cave.rs` the lamp case fails ("goes round the barred doorway"); with the new one both pass.
- **T.6 Where the verge still widens something underground** (left as is):
  - the carved gap from the road to rooms beside it (`FORECOURT + wider`, from the bed): correct, as layout places those rooms beside the bed, verge included;
  - the cutting outside each mouth and the mouth faces/wings (`cover`, `mouth_faces`, `dr`): outside the mountain, the cutting comes out one verge wider than needed;
  - things beside the road inside a mountain stand beside the bed, so one verge further out than needed, and the gap to them is carved as above;
  - the side passages' starting point (`dr`, line 364) only uses the bed distance to choose the start.
- **T.7 Checks:** `cargo test` 1045 passed; clippy, fmt clean. Seed sweep 0-19 and 42 (master + branch): 21 of 21 build with 140~160. `rmlc check` passes for all 7 examples. Lamplighter smoke on the 26.3 server: OK, 35 conditions, clean log.
- **T.8 Renders:** seed 42's north-east flank is an ordinary ridged mountainside down to the beach again (scratchpad `tf-flank/look0_ne.png`, `look0_se.png`); the south-coast spot near (500, 223) not checked separately. The hall doorway at seed 42 (`tf-hall-before/look0_top.png`, `tf-hall-after/look0_top.png`, `look0_nw.png`): the passage beyond the grate is 7 wide (z 54..60) instead of 9 (53..61); frame and grate unchanged at this road width.
- **T.9 Kept from the first round:** `MOUNTAIN_FOOT` (the mountains' rise starts 10 blocks past the seam), `walk::way_to`, Emberwick 140~160.

## Main session's review of the diff

- **T.10 (fine)** The tunnel fix is at the cause; no map-specific value is left in the engine.
- **T.11 (a margin, not a rule)** The hall's frame reaches one block further than the tunnel can, "as the hall may stand a block off the road's middle". That compensates for layout not centring the hall exactly; harmless (a block of wall), but it is a margin, not a fixed cause.
- **T.12 (fine)** The test frames tighter (`kerb + 2`, no margin): stricter, not weaker.
- **T.13 (fine)** `MOUNTAIN_FOOT = 10` is a general shape setting for every mountain, documented with its reason.
- **T.14 (open, from T.6)** The verge still widens cuttings at tunnel mouths and pushes things beside an underground road one verge out. Not wrong, slightly wasteful; left unless the user wants it changed.
