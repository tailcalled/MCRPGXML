# Moving parts of a map at runtime: audit (2026-12-03)

Read-only audit by an agent, for the user's decision; nothing was built or run. Line numbers are on master a89f864.

Tags:
- **[JAR]**: I read it in the 26.3 client jar with `javap` today.
- **[CODE]**: read in this repo.
- **[BELIEVED]**: general Minecraft knowledge, not checked for 26.3.
- **[CLIENT?]**: only a real client can say.

## Verdict

1. **Don't build "any subtree can move" (d).** The compiler can be made to do it. The semantics stop being sensible at chest contents, blocks written by `box.set`, mobs that wandered off, and anything waiting for an unloaded chunk.
2. **The airship map doesn't need it.** The ship never moves, and each island only ever stands in one place, the dock. So `state port: Port` with `{% if port == Port.haven %}<haven/>...` already gives every chest one compile-time position. What is missing is the *picture* of it arriving, and that picture has no identity.
3. **Principle that keeps semantics sensible: motion is a picture; places hold things.** A picture moves (display entities, blocks only). Real things appear or disappear at compile-time positions, as today.
4. **Build first:** scenery that flies along a path (a), with the script doing the swap on arrival. **Then, on the same engine:** `box.move(...)` inside a build component, for gates, portcullises and drawbridges (b'). **Lifts:** only after client tests. An enclosed cabin that teleports may be better than any moving lift.
5. **If a thing with state must ever move,** generate code relative to a *carrier marker entity*, not one version per stop. Stops are still needed, but for layout (reserving room), not for code generation.

## 1. What assumes things are static

Nearly everything goes through one index: `src/script/tree.rs:26` `boxes: BTreeMap<Path, (BlockPos, Size3)>`, plus `roads` :28, `leaves` :30, `shells` :32, `frames` :41. Each path has one position and the first placement wins (`or_insert`, :87, :123). All readers below inherit that.

Treatments:
- **C**: relative to a carrier marker (`execute at <marker> ... ~dx ~dy ~dz`, or `^ ^ ^` for quarter turns).
- **V**: one version per stop.
- **N**: not allowed inside a moving thing.

C beats V almost everywhere: one copy of the code, and it also works mid-move. "Carrier not found" means "not loaded", a pattern the swap markers already use. Relative coordinates in all these commands are [BELIEVED]; check on the server.

| What bakes a position | Where | Sane treatment |
|---|---|---|
| Swap pieces: cells, chunk split, templates, marker positions | `swaps.rs:128-210`; `realize.rs:542` (drawing), `:683` (markers); `script/reactive.rs:699-866` (`place template` at `piece.min`, :823) | V: chunk cuts and the world underneath differ per stop. C only if the whole mover must be loaded. **N at first** |
| "Dry again" blocks after a template | `reactive.rs:~840`, `Swap::dry` | as above |
| Entities in a reactive case, chunk anchors | `switches.rs:49,102,402`; `reactive.rs:388,598-625` | C. Today's apply kills and re-summons, which loses identity |
| Runtime `box.set/fill/clear` | frame taken at compile time `box_stmt.rs:70`; queue holds **world** coordinates `boxes.rs:78-120` | C, and the queue must hold local coordinates, or a waiting write lands at the old stop. **N at first** |
| Door locks | `doors.rs:35,60-130,193`; door block read from the built world :213-262 | V or N. **N**: needs a building shell |
| Container locks | `locks.rs:29` (positions from `tree.leaves`), :142 | C |
| Container contents (reactive) | `sinks.rs:778,1077` | C. The contents themselves must travel (section 2) |
| Reactive signs | `sinks.rs:1400-1425`, position from realize | C |
| Re-applied entity fields: "is it loaded" anchor | `sinks.rs:559-562,925` | C (anchor = carrier) |
| Click boxes (`use`/`talk`) | `events.rs:309,396-420` | C: `tp` by the same delta; disabled in transit |
| Click boxes following mobs, mob/pickup tags | `entities.rs:1364`, tags by path | already fine (by tag) |
| Pickups | `pickup.rs:66` | C: display and click box are entities |
| Regions: `enter`/`leave`, `party.inside`, room ids | `entities.rs:1387-1445`, `tree.rs:238`, id :315 | C: box selector from the carrier; poll paused in transit. Outdoors the region is the **full column to build height** (:243), so one lift stop above another is the same region. A mover needs its own 3D box |
| Spawners: cells, centre, `near`, leash, chunk check | `spawners.rs:100-126,254,304,313` | C, paused in transit. **N at first** |
| `party.near`, `party.any(near:)` | `lower.rs:1438,1457` through `place_of`, `entities.rs:282` | C |
| `sound`, `particles`, dialogue radius | `stmt.rs:1512,1526-1594,1335` | C (good in transit too) |
| `teleport_to`, `random_edge` | `entities.rs:298-380`; `tree.rs:391` `free_spot`, `:443` `door_spot`, `:289` `road_spot` | C for spots inside. `road_spot` is the road beside it, so V, or an error |
| `look_at` target | `stmt.rs:1885` | C |
| `spawn_near(place, ...)` | `stmt.rs:1460` | C |
| `party.checkpoint` | `stmt.rs:1652`, re-placed on join `script/mod.rs:599` | **N**: a saved spawn point can be thin air later |
| `<spawn/>` | layout, `tree.spawn` | N |
| Retry for unloaded chunks | `retry.rs:76`, all callers | C. **A move must not start while the mover has pending writes** |
| Terrain: site level, digging, footings, steps, paving | `terrain/mod.rs:270-320`; `realize.rs:958-1130` | **N**: buildings, landforms, areas, `footing`, `pave` inside a mover |
| Overlap check | `layout/mod.rs:1659` | exempt two stops of one mover; check each stop against everything else |
| Report: ids, marks, sites, swaps | `compile.rs:53,107-120` | initial stop, plus a list of stops |
| Debug book teleports | `debug.rs:168,187` | initial stop, or C |
| Frames (running calls), state, quests, inventories, items in hand | by path or score | no position: fine |

### Existing gaps the airship map hits today, without any motion [CODE]

- **Regions ignore hidden cases.** *Fixed 2026-12-03* (docs/SCRIPT.md, "Entities", `enter` / `leave`): nobody is in a hidden element.
- **Runtime `box` writes to a hidden case land in the world** (documented, SCRIPT.md "`box` at runtime"), so a script on Haven can write blocks into Mistfall.
- **Coming back resets the place.** The case's template puts back initial chest contents (SCRIPT.md, "Containers"), and mobs are summoned fresh, so a dead boss is alive again (`reactive.rs:645-670`). State declared inside does *not* reset. That mix is odd for an island visited twice.
- **`lock_doors` and container locks** index only the initial case (`tree.rs:81-113` uses `walk()`, which skips cases).

Fix these first; they are independent of motion.

## 2. How far the switch machinery goes

Treat the stop as an enum, where each case is "the same subtree somewhere else".

**Works already:**
- Drawing a combination of looks in place and diffing it (`finish_unit`).
- Templates with air where something left.
- Overlapping stops, *if both stops belong to one unit*: the diff covers the union of cells, order-free. Two separate switches over shared cells would fight.
- Waiting for chunks, and scores by path.

**Breaks:**
- **Identity.** Cases are separate *instances* with separate paths. `{% if up %}<lift/>{% else %}<lift/>{% endif %}` is two lifts with two states, and an `#id` inside is an error (`events.rs:552-602`). A mover needs the opposite, one instance with several `Placed`, so every map in `Tree` changes shape.
- **`#id` and `ref`** are fine once there is one instance. What "where is `#chest`" means becomes the open question.
- **Mobs.** The swap kills and summons, so health, effects, equipment and `set_max_health` are lost. A mover must `tp` them by the delta. Only those inside the box at departure can go; one that wandered off stays behind.
- **Container contents.** Templates write the initial contents. `clone` copies the real block entity [JAR `CloneCommands`: `saveCustomOnly` plus components], and also player-opened doors, levers and `box.set` blocks. Two limits:
  - It can't rotate.
  - Both ends must be loaded.
- **Size.** Templates are results x chunks. Stops multiply looks: 3 stops x 8 looks = 24 of the 64 variants per unit (`switches.rs:78`). With chunk cuts per stop nothing is shared. With whole-mover templates it is looks + stops.
- **Rotation at a stop.** `Frame` already rotates states, but `clone` can't, so a rotated stop loses real chest contents unless each is copied by hand. **Rule: no rotation between stops.**
- **A drawbridge isn't "the same thing at another stop" at all.** Upright and lying planks are two looks of one build, and reactive builds already do that. Minecraft blocks can't be tipped over in general (stairs, slabs, doors).

Conclusion: it could be reused for the blocks of a *stateless* mover. For anything with contents, `clone` plus carrier-relative code is simpler, and it is new work.

## 3. In transit

**What vanilla offers:**
- `block_display` has no collision (`noPhysics`) [JAR].
- Teleports interpolate position *and* rotation **linearly**. `teleport_duration` is clamped to 0..59 ticks [JAR `Display`].
- **One root, many riders.** Displays riding one invisible display follow it, so a moving island is one `tp` per keyframe. `ride` forces the mount, so the one-passenger limit doesn't apply [JAR `startRiding` with force]. Smoothness [CLIENT?].
- **Swinging about a hinge.** A fixed display is turned by its entity yaw and pitch [JAR `calculateOrientation`]. Put every plank's display at the hinge, with its offset in the transformation, and rotate them all. It should turn rigidly without the shrinking you get from animating translation and rotation separately [CLIENT?]. Riders don't inherit the root's rotation [JAR `positionRider` sets position only], so turning costs one update per display per keyframe.
- **Curved paths are short straight pieces.** Seams between keyframes [CLIENT?].

**Sizes** (computed for a sample shape: cells with an exposed face):

| Thing | Blocks | Displays |
|---|---|---|
| Drawbridge 5x5x1 | 25 | 25, about 35 with chains |
| Lift 3x3 floor | 9 | 9; 17-30 with rails and posts |
| Island 20x10, rounded underside 4 / 6 / 8 deep | 496 / 708 / 920 | 316 / 372 / 420 |
| Island as a plain box 20x10x5 | 1000 | 568 |
| Hollow 7x7 house on it | 169 | +169 |
| Realistic decorated island | | **450-700**; perhaps 60 % if only ever seen from one side (estimate) |

Hundreds of displays are [BELIEVED] fine on an average machine, thousands not. Budget suggestion: warn at 600, error at 2000, after measuring. The datapack costs about 150 bytes per summon, so under 100 KB per island (estimate).

**Limits and hazards:**
- **View distance.**
  - The server sends displays only within 10 chunks (160 blocks), and never beyond the player's view distance [JAR `EntityTypes`, `TrackedEntity`].
  - The client draws them only within 64 x `view_range` blocks [JAR], so we must set `view_range` to 2.5 or more.
  - An island can't come from the horizon: it pops in at 160 blocks or less. It needs a cover (cloud, fog, a rise from below).
- **Light.** A display takes the light at its entity's own position unless `brightness` is set [JAR]. With one root, the whole thing has one light level. Lanterns on it don't light the surroundings. Expect a visible pop at each swap [CLIENT?].
- **Colours.** The display path gets no world position [JAR `BlockModelResolver`], so grass and leaves likely use a default tint and change colour on arrival [CLIENT?].
- **Fluids.** Water's block model is empty [JAR], so water and waterlogging are invisible in transit. Make fluids an error.
- **Block entities: better than assumed.** Chests, heads, banners, bells, pots and shulker boxes have display models, and signs and beds are ordinary models in 26.3 [JAR `BuiltInBlockModels`, blockstates]. Sign *text*, banner *patterns* and player-head skins have no data in a block display.
- **Chunks.** A display in an unloaded chunk can't be moved or removed. Keep paths inside simulation distance, or skip the picture when nobody is near and only run out the clock.
- **Player joining midway.** They see the root at its current keyframe. Keep segments to 1 s or less, so the worst case is one small jump.
- **Server stopping midway.** Displays are saved with the world, so ghosts could linger. Rule: after a restart an interrupted move is *finished at its end*, and ghosts are swept on load and again as chunks load, as hidden spawners do today.
- **Hand-over.** The client lags behind by `teleport_duration`. Place the real blocks first, remove displays a few ticks later, and wait out the last segment.

## 4. Players on board and in the way

**Lift:**

| Option | Quality | Known / believed |
|---|---|---|
| **A. Enclosed cabin, no motion**: an identical closed cabin at each stop; doors shut, sound, everyone shifted by the exact offset | **Best semantics**: real blocks, chests and state stay put. No view out | Needs exact relative player teleport; RML can't teleport players yet (`teleport_to` is on `Entity` only, `prelude.rml:415`) |
| B. Invisible seat (player rides a display) | Smoothest real ride [BELIEVED]. Player sits, can look, can't walk | A display accepts riders [JAR]. Sneak dismounts (server checks each tick [JAR]), so re-mount |
| C. Relative `tp` every tick | Can walk. Will stutter | [JAR] The client shifts current *and* previous position together, so there is no smoothing: 20 steps a second |
| D. Levitation up | Smooth, can walk off the edge | Client-side effect [JAR]. Speed won't match the platform exactly, and there is no equally good way down [BELIEVED] |
| E. Shulkers as an invisible floor | Poor upward | They are solid, and don't snap to the grid while riding [JAR]. Collision only stops you moving into a face, so a *rising* floor is [BELIEVED] to pass through you |
| F. Real blocks stepping one block at a time, players moved +1 | Ugly but robust; solid all the time | Nothing exotic; step rhythm [CLIENT?] |

Horizontal carrying (ferry) has only B.

**Corrected since** (`docs/research/rpg-runtime.md`, section 6): a shulker that *opens* pushes people up smoothly, people can
be made to follow a rising or a sideways moving floor, and a sinking floor carries them by itself.

**Drawbridge:**
- *Closing on a player:* displays pass through them, then real blocks appear inside them. Options: wait for the space to be clear (one player can block it for ever), lift whoever is in the landing cells on top (simple, good if there is headroom), or hurt them (game design, not ours). Suggest lifting.
- *Leaving under a player:* they fall the moment the blocks go. Options: refuse while someone stands on it, let them fall, or keep the floor solid until the last moment. The user must choose; "refuse" is griefable in multiplayer, but safest.
- *Mobs:* same rules. Don't carry them.

## 5. Versions, small to large

**(0) Fix hidden cases at one place** (section 1, gaps). Guard regions by their case, stop `box` writes to hidden cases, decide what "coming back" keeps. Small, low risk, **needed for the airship regardless**.

**(a) Scenery along a path.** A call takes an element written in place, as `spawn_near` does, draws its blocks at compile time, shows them as displays along a path, then removes them; the call waits.
- It is *nothing*: no state, ids, handlers, entities, contents or fluids inside, each an error naming it.
- The script does the rest:
  ```
  fly(<haven_look/>, along: approach, over: 20s);
  port = Port.haven;
  ```
- The hand-over should be exact: `port = ...` runs before the last frame disappears. That needs an argument such as `then_show:` or a short overlap built in.
- *Enough for the static airship?* **Yes for motion and arrival.** The map also needs:
  - (0) above.
  - Islands made as `build` props: terrain, landforms and areas aren't reactive.
  - Looping small scenery (clouds, birds, rocks) to keep the illusion up in flight.
  - Surroundings that don't betray it. TERRAIN.md has no sky or void map, so the ship would hang over static land or sea. Vanilla clouds also drift their own way.
  - A script check that nobody is left on the island when it departs.
- Cost: medium. Risk: low on semantics, medium on looks.

**(b') `box.move` in a build component** *(better than "a gate between two stops")*.
```
pub fn open() { box.move(0,0,0, 4,4,0, by: vec(0,4,0), over: 2s); }
```
- Plus a hinge form for swinging. The component's own blocks leave the world, travel as displays, and are set down in the same `box`.
- No stops, no new place concept: `box` coordinates already exist for build authors. Map authors write `#gate.open();` from std (`portcullis`, `drawbridge`, `sliding_wall`).
- Blocks only, range known at compile time; the source range may hold no containers or other elements.
- Needs one addition: the build reserves the destination (`box.reserve(...)`), and a move outside it is an error. Today's gallery drawbridge writes at z -3..-1, outside its built box, and nothing reserves that room (`examples/gallery/reactive.rml:295`).
- For a look that changes shape, keep the reactive build and use the same picture as cover.
- Cost: small after (a). Risk: low; the player rules above.

**(c0) Enclosed cabin lift.** Two real cabins and an exact group teleport. Small. Needs player teleport, already wanted (survey §2.1).

**(c) Open lift or ferry with seats.** (b') plus option B. Bounded to a flat platform with nothing but blocks and players on it. Medium; looks decide it.

**(d) Full subtree with state and mobs at stops.**
- Semantics if it must exist:
  - No rotation; a fixed set of stops; all stops near enough to be loaded.
  - Moves only when origin and destination are loaded and nothing is pending.
  - Blocks copied with `clone`.
  - Carries only what is inside the box at departure.
  - Nothing inside usable, and no region events, in transit.
  - No buildings, spawners, checkpoints or reactive blocks inside.
- Cost: large, every row of section 1. Risk: high. Each exclusion is a rule an LLM author must know. **This is the version that sacrifices sensible semantics.** Not recommended.

## 6. Declaring places and paths

| Idea | Layout reserves room | LLM gets it right? | Fit with `CLAUDE.md` |
|---|---|---|---|
| **Stop as element** (`<stop ref="top"/>`) | Yes, if the stop knows whose size to take (`<stop for={lift}/>`, a reference layout must follow). *Relation* between stops is arbitrary: flow layout won't put "top" exactly above "bottom" | Half. Easy to write; the surprise is stops ending up sideways | Good on "no coordinates"; adds cross-references and measuring by reference |
| **Offsets in the thing's frame** ("up 4") | Easily: union box, like a reactive build | Very well for lifts and gates | Local numbers, like `rise={8}` or `box.set`; fine *inside* a component, bad for "to the other village" |
| **Marks in a build** (`box.mark("top", ...)`, `lift.move_to("top")`) | Yes, inside the build's extent | Well: `at="mark"` exists | Best fit: the shaft owns its stops, and positions are exact relative to each other |
| **Thing written in each place** (`{% if port %}`) | Already works | Already known | Right for islands; wrong for one thing with one state |
| **Container owning the motion** (`<shaft>` with platform and landings, stacked by layout) | Yes; layout knows the axis | Well | Good std component on top of marks; inside `<building>` floors it needs new building-layout work |

**Recommendation:**
- Motion *inside* one thing uses offsets or marks in its own box.
- Motion *between* places isn't motion: it is `{% if %}` plus a picture.
- Skip general `<stop>` elements until someone needs (d).

**Paths without coordinates:** a path *ends at an element* and is described from there, in that element's frame, facing forward:
```
<flight ref="approach" to={dock}>
    <via ahead={140} up={25}/>   // where it appears
    <via ahead={60} right={20}/>
</flight>
```
- The compiler draws a smooth curve through the points, samples it into keyframes and turns it with the layout.
- `to=` takes a ref; points are relative distances, not world positions; departure is the same path reversed.
- Scenery in the air reserves nothing. The compiler can check the swept box against the drawn world and warn "this flight passes through `<lighthouse>`", a very useful error for an LLM.
- Named shapes (`rise`, `from="left"`) could be std presets.

## 7. Interaction with planned work

- **Late placement.** (a) fits: the flown element is a *blueprint*, drawn by the shared expander like `spawn_near`'s. Don't let `fly` take a reference to a placed element; the proposal's rule "nothing already in the tree can be moved" (§4) is worth keeping, and (d) would break its spirit. Swept-box checks must run after the splice. `box.reserve` overlaps with the measure hook ("footprint larger than the markup"): settle one mechanism.
- **Runtime references.** Unaffected by (a) and (b'). With (d), each dispatch target would also need "which stop", unless carrier-relative.
- **Resetting a place.**
  - `box.move` and `box.set` both change blocks no template remembers, so `reset()` needs the initial blocks of every runtime-written build. Design that once, for both.
  - A reset must also end running moves and sweep ghosts.
  - Reset is the same question as "what does an island keep when it comes back". **Answer them together**, or returning will be a half reset by accident.
- **Cutscenes.** `camera.fly` and `npc.walk_to` need the same path, keyframes and interpolation; build one path engine. A cutscene also hides every player problem (spectators don't collide), so "the ship arrives" as a cutscene is the cheapest polished form.

## 8. Try in a real client first (short experiments, by hand with commands)

1. **Island flight (1 h, decides a).** 500 block displays riding one root, `view_range:3`. Move it 120 blocks in 20 s with a keyframe every 1, 5 and 20 ticks and matching `teleport_duration`. Look for stutter, seams, fps, riders lagging.
2. **Arrival swap.** Place the template, remove displays 0, 2 and 5 ticks later. Look for a gap, flicker, light and grass-colour jump; by day, at night, with a lantern aboard.
3. **Pop-in.** Same, starting at 160 blocks with view distance 10 and then 6. Does fog, a cloud bank or rising from below hide it?
4. **Hinge.** 25 planks at a hinge, pitch 0 to 90 over 30 ticks by one `rotate`. Rigid? In step?
5. **Lift, four ways, 10 blocks up in 5 s:** seat, per-tick relative `tp`, levitation, stepped real blocks. Repeat with a second player, about 100 ms latency, and sneak held.
6. **Cabin teleport.** Two identical closed cabins, exact relative `tp`. Can you notice it at all?
7. **In the way.** Set blocks into a standing player, with and without lifting them first.
8. **Break it.** Leave and rejoin midway; stop the server midway; fly off so the chunks unload. Which ghosts remain?

Tests 1, 2 and 6 alone are enough to decide (a) and (c0).

## 9. Questions for the user

1. Is "motion is a picture, places hold things" acceptable as *the* rule? It rules out (d).
2. When an island comes back, does it keep opened chests and dead bosses, or start fresh? (Needed even without motion.)
3. May players walk the deck and look around while flying, or is arrival a cutscene?
4. What surrounds the ship: open sea, cloud, or nothing (a new "sky" map type)?
5. Gate rules: someone standing on a leaving bridge — refuse, or fall? Someone under an arriving one — lift onto it?
6. Is an enclosed teleporting lift good enough, or must a lift be open?
7. Are relative distances in a path (`ahead={140} up={25}`) acceptable under "no coordinates"?
8. Is `box.move` for component authors plus std gates enough, or must map authors move arbitrary things by ref (`#drawbridge.move_to(...)`)?

## Not verified

- Nothing was run on a server or client. All looks, smoothness, fps and pop-in are open.
- Jar reads cover single methods, not whole behaviours.
- Entity budgets and version costs are estimates.
- I checked the region and `box` gaps in the code, not with a test map. The gallery could confirm them with two cases at one spot and an `on:enter`.
