# Structures: buildings, rooms, villages (v1)

How maps get real buildings instead of placeholder markers: the native `<building>` element
and the layouts behind it (`stack`, `split`, `anchor`, `cluster`), the shell builder that
draws a building over the real ground, the `Box` building helpers, and the standard library
written on top of them (`std/buildings.rml`, `std/rooms.rml`, `std/places.rml`).
`docs/LANGUAGE.md` §8 is the design; `docs/LAYOUT.md` has the layout stage as a whole.

```
std/*.rml (RML)                         native (Rust)
  house, cottage, tavern...  ──►  <building>  layout/building.rs  (stack, split, stairs)
  bedroom, study, nave...    ──►  <room>      layout/anchor.rs    (anchor)
  village                    ──►  <area layout="cluster">  layout/cluster.rs
  bed, hearth, well, gate... ──►  fn build(box)  + box.fill/wall/roof/door/sign
                                  structure/  (plan, shell, brush, paving): the blocks
```

## The standard library

Imported per file like any other (`import "std/buildings.rml";`, LANGUAGE.md §2). Every piece
is written facing forward (front at -z) and reads palette roles (`palette.wall`, `.roof`,
`.stone`, `.frame`, `.floor`, `.trim`, `.post`, `.glass`, `.path`, plus the library's own
`palette.cloth` and `palette.gate`) and `wear`/`moss`, so styles reskin it.

**`std/buildings.rml`** (imports `rooms.rml`)

| component | what |
|---|---|
| `house(roof, sign, size, chimney, children: [Floor])` | without floors: a living room and kitchen below, two bedrooms above |
| `cottage(residents, size, roof, children: [Prop \| Entity])` | one room: bed (marks `bed`), table, chest, its residents; children go in the room |
| `smithy(size, children)` | forge room (forge, anvil marking `anvil`, grindstone) and a store; a lean-to sometimes |
| `tavern(name, residents, size, children)` | common room (counter with an innkeeper behind it, tables), kitchen; three bedrooms above; a sign by the door |
| `tower(shape, radius, stairs, roof, floors, children: [Floor])` | round by default, a stair winding up the walls, a cone roof |
| `stilt_hut(height, size, children)` | one room on posts `height` above the ground: hearth (marks `hearth`), bed |
| `chapel(size, children)`, `ruined_chapel(children)` | a tall stone nave, pews facing the altar (marks `altar`); the ruin is worn and mossy |

Sizes and roofs default to small shuffle bags (`size: Size = 8x7 | 9x7 | ...`), so a row of
cottages varies.

**`std/rooms.rml`**: furniture (`bed`, `table`, `chair`, `shelf`, `counter` (its children
stand `behind` it), `desk`, `hearth`, `forge`, `anvil_stand`, `candle_cluster`, `pews`,
`altar`, `pedestal` (its children stand on top)) and room kinds that wrap `<room>` and forward
`door` (`bedroom`, `storeroom`, `study`, `living_room`, `kitchen`, `workroom`, `forge_room`,
`common_room`, `nave`). They read `clutter` for optional extras.

**`std/places.rml`**: `village(walls, children)`, `square(size, surface, children)` and
`plaza(size, surface, shape, children)` (paved; their children are anchored on them), `well`,
`bench`, `signpost` and `milestone` (text children on a sign), `notice_board` with `notice`s,
`gate(locked, width)`, `fence_line`, `plaque`, `valve_wheel`, `pipe_run`.

## Writing a building component

A building is a component whose root is `<building>`. Its children are `<floor>`s (only),
and a floor's children are `<room>`s (only), or components wrapping them:

```
component bakery(children: [Prop | Entity] = []) {
    <building size={10x8} roof="hip" chimney lean_to={chance(0.5)}>
        <floor>
            <room door="street" weight={2}>
                <counter at="wall"><villager name="Baker" ai={false} at="behind"/></counter>
                <hearth at="wall"/>
                {children}
            </room>
            <storeroom door="yard"/>
        </floor>
        <floor><bedroom/></floor>
    </building>
}
```

`<building>` attributes: `size` (outside of the walls; without it the building fits its rooms,
growing up to 5 times), `radius` (round towers), `shape` (`rect`, `round`), `roof` (`gable`,
`hip`, `shed`, `flat` with a parapet, `cone`, `open`), `story` (floor-to-floor height, 4),
`stairs` (`auto`, `flight`, `spiral`, `ladder`), `foundation` (`auto`, `plinth`, `stilts`),
`lift` (blocks above the ground, for stilts), `chimney`, `lean_to`, `sign` (text by the door),
`overhang` (0 to 2). `<floor>`: `open_sides` (posts and a rail instead of walls), `gallery` (a
balcony ring). `<room>`: `weight` (its share of the floor), `door` (`street`/`front`,
`yard`/`back`, `left`, `right`: an outside door on that wall).

Furniture is any `Prop` or `Entity`. To mark a spot people can stand at, a `build` marks it
inside its own footprint (an `air` block extends the footprint: `anvil_stand` marks the cell
in front of the anvil). Pass things in through `children` and they join the room.

## The layouts

### `stack` and `split`: a building (`layout/building.rs`)

A `<building>` is measured whole, since its parts depend on each other:

1. **Footprint**: the body is `size` (or `2 * radius + 1` square), else a size that fits the
   rooms' furniture with room to walk (and a flight of stairs). The item's footprint adds the
   eaves (`overhang`, at least 1) on every side, 3 more blocks on a lean-to's side, and an
   apron in front (2 blocks) and behind (1) for steps down to the ground.
2. **Split** each floor into its rooms: cut across the longer side, sizes in proportion to
   `weight` (a block of seeded jitter), interior walls one block thick, recursively. Rooms
   that want the street go towards the front, the yard towards the back. Each cut gets a
   door where it has a room on both sides (nearest its middle, jittered), so every room of a
   floor is reachable. Rooms smaller than 2 x 2 fail the attempt (and an automatic size grows).
3. **Outside doors**: rooms with `door=...` on that wall; the ground floor always gets one at
   the front (in its largest front room). A `gallery` floor gets one onto the balcony.
4. **Stairs** from each floor to the next: a flight of `story` steps along the walls of one
   room (turning at corners; in a round tower it winds round, a spiral), with a free cell to
   step on and one to step off, on cells that are free on both floors (not door insides, not
   the previous flight's hole). Preferred against outer walls, towards the back. Else a ladder
   on an outer wall. No room for either is an error naming the floor.
5. **Anchor** each room's furniture (below), around what must stay free.

What doesn't fit is reported per room; a building without `size` grows and tries again.

### `anchor`: rooms, squares, plazas (`layout/anchor.rs`)

`at="wall"`/`"edge"` against a wall (or the space's edge), turned to face in: the back wall
first (away from the entrance), then the sides, then the front, never right beside a door;
`"corner"`; `"center"` as near the middle as it fits; `"door"` beside the first door;
`"behind"` behind the thing before it, facing the same way; `"floor"` and no `at`: anywhere
free (entities face a random way). Marks of builds in the room work as everywhere
(`<pip at="bed"/>`), and `facing="door"`/`"center"` turn things to those points. Every
candidate is checked: inside, on free cells, and leaving door insides and stair ends free and
connected to each other (a breadth-first search). Order: corners, walls, middle, door, the
rest; candidates in a seeded order keyed by path, at most 600 per thing.

The same layout fills a component with a `build` whose markup is `<group layout="anchor">`:
its children are anchored in the build's footprint (cells the build fills above ground are
taken). `square`, `plaza` and `notice_board` work this way. A `<group layout="anchor">`
alone gets a square space that grows until its children fit. With `<group layout="stack">`
the children stand on top of the build (`pedestal`).

### `cluster`: villages (`layout/cluster.rs`)

`<area layout="cluster">` (the standard `village`): the first child (the square) in the
middle; the others biggest first, each at one of the first places that fit in order of
distance from the square (seeded jitter among the nearest ten, so it isn't a grid), turned to
face the square, with 2 or 3 free blocks around a building. Then the streets: from every
building's door (in front of its steps) a cheapest path (turns and walls cost more, existing
streets less) to the square or a street already laid, nearest buildings first, two blocks
wide; and the entrance street from the network out through the front of the village, three
wide. The village's outline is everything grown by a margin that wavers round it (a chamfer
distance field, holes filled); `walls="palisade"` (or `fence`, `wall`) draws the enclosure on
it with a gap where the entrance street crosses, where `at="road_entry"`/`"road_exit"` things
(the gate) stand, across the street. The cluster can turn as a whole: beside a road it faces
the road, so the entrance leads to it.

### Ground contact (`building::settle`, `structure::shell`)

After placement, each building's floor goes to the **upper quartile** of the ground under its
walls, plus one block (a course of plinth shows all round and there is a step at the door),
plus its `lift`; on `stilts`, above the highest ground. So the building adapts first and the
ground isn't moved: on the low side the stone foundation shows, stepping down the slope
column by column (it fills from the ground up to the slab); on the high side the walls retain
the ground and the inside is cleared. `foundation="auto"` stands a building on frame posts
when the ground under it varies by more than 5 blocks. From each outside door, stairs step down
one block per cell to meet the ground (or a short path is dug in where the ground is higher);
on stilts, a landing and a ladder down. The village's streets and enclosure follow the ground
column by column. The `Ground` trait is all this asks of the terrain (`stand_y`); a "site
floor" query from the terrain engine can replace the quartile later.

## The shell (`structure/shell.rs`)

Drawn at realize from the building's `Plan`, in its own frame, then turned and placed like a
`build`. In order: foundation (or stilts) to the ground; walls with frame posts at the
corners, frame beams at every floor line and a top plate, infill walls (each building gets a
*character* from its path: plain, a stone ground floor or base, or timber framing with posts
every 3 or 4 blocks); interior walls and doors; slabs with holes where stairs come up;
windows at irregular spacing on every outer face (never beside a door, behind stairs or where
an inner wall meets; a sill under some, flowers in some while `wear` is low; broken ones by
`wear`); stairs or ladders; the roof with its eaves, gable walls up to it, a small gable
window, tie beams across the attic; chimney (rising two above the roof), gallery, sign by the
door, door hood where no eave shelters the door, steps down to the ground, lean-to shed with a
woodpile, vines by `moss`. Finally stair corner shapes and fence/pane/wall joins are computed
as the game would (`Blocks::finish`; it doesn't on load). Weathering (`Style::weather`):
`moss` swaps in mossy variants, `wear` cracked ones and, past 0.5, breaks blocks away (holes in
roofs and walls), more where walls meet the ground. Each step has its own rng fork keyed by
the building's path.

## The `Box` building helpers

Native because they'd be painful in RML; each reads the build's palette and weathers by its
`wear` and `moss` (keyed by the instance's path and each block's position):

| call | does |
|---|---|
| `box.set(x, y, z, block, facing: "west", form: "stairs")` | the optional `form` makes another form of the block's material (`stairs`, `top_stairs`, `slab`, `top_slab`, `wall`, `log`, `fence`, `fence_gate`, `door`, `trapdoor`, `pressure_plate`, `button`, `sign`, `wall_sign`; a material without it falls back to oak); `facing` turns it (`north`... `up`, `down`, or `x`/`y`/`z` for logs; ignored by blocks that don't turn) |
| `box.fill(x0, y0, z0, x1, y1, z1, block)` | a weathered box |
| `box.wall(x0, z0, x1, z1, y, height, block)` | a weathered wall run |
| `box.roof(shape, x0, z0, x1, z1, y)` | a roof of `palette.roof` over the rectangle (eaves included), lowest course at `y` |
| `box.door(x, y, z, facing)` | a two-block door in the palette's wood |
| `box.window(x, y, z)` | `palette.glass` |
| `box.sign(x, y, z, text, wall: false)` | a sign (standing, or on the wall behind it) readable from the front, with the text |

Every build's output also gets stair shapes and fence joins filled in (only properties it
left out). `Size` has `.w` and `.d` (`for x in 0..size.w`).

## Looking at it

`rmlc render <map> --out <dir>` writes, besides `top.png` and `oblique.png`, close-ups of every
building and village (up to 24): `site_NN_<name>_se.png` and `_nw.png` (oblique, from two
corners) and `_plan.png` (from above; a building cut away just above its ground floor).
`--ground hills` builds on rolling test ground (`layout/hills.rs`) instead of the flat
stand-in, to see foundations and steps on slopes. `examples/village/map.rml` shows the library
on its own.

## Tests

- `structure/tests.rs`: stair corner shapes (the game's rule, reference values), fence, pane
  and wall joins, roof heights (gable ridge, hip, cone), styles deriving forms, weathering by
  `wear`/`moss` (and deterministic), the shell on uneven ground (doors, foundation to the
  ground, steps, cleared interior, a roof over everything, the sign), lean-to and stilts,
  `box.set` forms; every block written is a real 26.3 block with valid states.
- `layout/structure_tests.rs` (with the standard library): rooms inside the walls and apart,
  inner walls between them, every room joined by doors, an entrance on the ground floor,
  stairs to every floor (on rooms of both floors, one step per block, each next to the last);
  furniture inside its room; `at="bed"`/`"anvil"` reach the marks; determinism and seeding;
  every village building has a street at its door and the streets are one network; on hills,
  no floor dug in under a third of its columns, no gap under a wall, and no drop of more than
  a block from any door.
- `tests/build_examples.rs`: the village example builds byte-identically with every building
  drawn and no warnings; the lamplighter map builds with its buildings.

## Limits (v1)

- One footprint for every floor: no jetties, setbacks or wings (a lean-to is the only second
  mass). Rooms are rectangles from straight cuts; round towers' rooms are cut from their
  square.
- Stairs are one flight per floor along one room's walls; no landings that turn back
  (switchbacks), no railings round the holes.
- Steps at doors run straight out into the apron; on very steep fronts the last step may stop
  short of the ground (the building then usually stands on stilts).
- `count` on a vanilla block in a room places one block.
- The cluster puts everything around one square; buildings face the square, not the nearest
  street; streets don't loop.
- The `Ground` trait has no water: "wet" ground can't choose stilts by itself (`stilt_hut`
  asks for them).
- Shutters and door lanterns aren't drawn (the orientation of open trapdoors on walls isn't
  verified in-game yet).
- Block entities for beds, bells, campfires, lecterns, furnaces and banners are written empty
  (`BlockEntity::Plain`); verified only by the smoke test loading them.

## Open questions

1. **`walls` on `<area>`**: the enclosure of a cluster is a native `area` attribute
   (`Enclosure`: `open`, `palisade`, `fence`, `wall`), since only the layout knows the
   outline. Is an `area` attribute right, or should it be a child (`<palisade/>`) the cluster
   lays on its outline?
2. **`box.set`'s `form`/`facing`**: palette roles are full blocks, so furniture needs their
   stairs and slabs. The named arguments do it without more palette roles; is that the one
   obvious way, or should styles declare `palette.seat` and friends?
3. **Buildings face the square**, as LANGUAGE.md's "nearest street" would make the streets
   decide. Facing the square reads well for small villages; larger ones may want streets
   first (blocks along a main street).
4. **A building's character** (stone ground floor, timber framing) is chosen by its path, not
   by the source. Should it be an inherited property (`timbered={0.4}`) so styles can steer
   it?
5. **Placeholders that are near-misses of std names** (`beach` vs `bench`) are errors once the
   library is imported, so the lamplighter's Gull's Tooth doesn't import `std/places.rml`
   (`pedestal` moved to `rooms.rml`). Should near-miss suggestions only be warnings for names
   that are placeholders elsewhere?
