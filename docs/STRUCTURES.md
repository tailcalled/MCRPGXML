# Structures: buildings, rooms, villages (v2)

How maps get real buildings instead of placeholder markers: the native `<building>` element
and its parts (`<floor>`, `<roof>`, `<wing>`, `<stilts>`), the layouts behind them (`building`,
`floor`, `room`, `cluster`), the shell generator that draws a building over the real ground,
the **attachments** that add exterior details at the shell's marks, the `Box` building helpers,
and the standard library written on top of them (`std/buildings.rml`, `std/rooms.rml`,
`std/places.rml`). `docs/LANGUAGE.md` §8 is the design; `docs/LAYOUT.md` has the layout stage as
a whole; `docs/proposals/structures.md` (revision 2) is the proposal v2 implements.

```
std/*.rml (RML)                            native (Rust)
  house, farmhouse, chapel...  ──►  <building> <floor> <roof> <wing> <stilts>
                                    layout/building.rs (building, floor: stairs, wings, marks)
  window_sill, woodshed...     ──►  attachments: builds that ask the shell for its marks
  bedroom, study, nave...      ──►  <room>      layout/room.rs      (room)
  village                      ──►  <area layout="cluster">  layout/cluster.rs
  bed, hearth, well, gate...   ──►  fn build(box)  + box.fill/wall/roof/door/sign/footing
                                    structure/  (plan, shell, brush, paving): the blocks
```

**The principle** (proposal revision 2): one shell generator draws walls, windows, eaves,
foundations and each building's character together, because that integration is what makes
them look good. Composition is added where it is *structural* (more volumes: wings, a roof
story, cellars) and for *details beside* the shell (attachments, which only fill cells the
shell left empty), never as transformers that edit the shell.

## The standard library

Imported per file like any other (`import "std/buildings.rml";`, LANGUAGE.md §2). Every piece
is written facing forward (front at -z) and reads palette roles (`palette.wall`, `.roof`,
`.stone`, `.frame`, `.floor`, `.trim`, `.post`, `.glass`, `.path`, plus the library's own
`palette.cloth` and `palette.gate`) and `wear`/`moss`, so styles reskin it.

**`std/buildings.rml`** (imports `rooms.rml`). Buildings keep their rooms: what's written inside
goes in the main room, and the other rooms are named slots (`<bed slot="bedroom"/>`).

| component | what |
|---|---|
| `house(roof, sign, size, chimney; slots kitchen, bedroom)` | a living room and a kitchen below, two bedrooms above |
| `farmhouse(size; slots kitchen, cellar, attic)` | L-shaped: the kitchen in a wing at the back, a cellar, a bedroom under a steep roof |
| `cottage(residents, size, roof)` | one room: bed (marks `bed`), table, chest, its residents; a woodshed sometimes |
| `smithy(size; slot store)` | forge room (forge, anvil marking `anvil`, grindstone) and a store; a woodshed sometimes |
| `tavern(name, residents, size; slots keeper, kitchen, bedroom)` | common room (counter with its `keeper` behind it: a plain innkeeper, your own `<nell slot="keeper"/>`, or none with `keeper={[]}`; tables), kitchen; three bedrooms above; a sign by the door |
| `tower(shape, radius, stairs, roof, floors, children: [Floor \| Prop])` | round by default, a stair winding up the walls, a cone roof; pass your own floors |
| `stilt_hut(height, size)` | one room on posts (`<stilts>`) `height` above the ground: hearth (marks `hearth`), bed |
| `chapel(size, tower)` | a stone nave (`walls="stone"`, `windows="arched"`) under a steep roof, pews facing the altar (marks `altar`); a bell tower wing in front, the way in |

Attachments (exterior details; see below; each takes its mark's name as `at`, with the default
given): `window_sill(at = "window", odds, flowers)` (an upside-down stair under `odds` of the
windows, flowers on `flowers` of those while `wear` is low), `door_hood(at = "door")` (a little
roof over a door no eave shelters), `chimney(at = "gable", height)` (at a gable end where one
fits: a stack from the ground against it, through the roof's edge to two blocks over the ridge,
with a breast and sloping shoulders, the wall behind it claimed; else, and with `at="ridge"`, a
stack `height` tall on the ridge), `woodshed(at = "side_wall", depth)` (a lean-to flush against
a side wall, open at the end towards the building's front, a woodpile at the closed end, its
wall claimed so it gets no windows), `gallery(at = "floor_edge", width)` (a balcony round a
floor, `width` deep with a rail at its edge), `balcony(at = "door", width, depth)` (outside an
upper floor's door: `<floor>...<balcony/></floor>`), `dormer(at = "slope", count, odds)`
(small gabled windows standing out of a gable or steep roof's slope, their fronts in the wall's
plane and their windows on the wall's top, `count` per slope spaced evenly; each takes the roof
blocks it stands in and opens the roof behind its window into the attic), `pentice(at =
"upper_wall", depth)` (a narrow pent roof along each upper floor's walls at its floor line, on
brackets, sheltering the windows below). The templates include them with v1's odds; houses,
farmhouses, cottages, smithies and taverns mostly put their chimney at a gable, the tavern
(60%) and the house (30%) get a balcony; farmhouses always get a dormer, houses 40%, taverns
half the time two dormers and half the time a pentice.

Sizes and roofs default to small shuffle bags (`size: Size = 8x7 | 9x7 | ...`), so a row of
cottages varies.

**`std/rooms.rml`**: furniture (`bed(color: Color)`, `table`, `chair`, `shelf`, `counter` (solid
on the customers' side; its children stand behind it), `desk`, `hearth`, `forge`, `anvil_stand`,
`candle_cluster(colors: [Color])`, `pews`, `altar`, `pedestal` (its children stand on top)) and
room kinds that wrap `<room>` and forward `door` (`bedroom`, `storeroom`, `study`,
`living_room`, `kitchen`, `workroom`, `forge_room`, `common_room`, `nave`). They read `clutter`
for optional extras.

**`std/places.rml`**: `village(walls, children)`, `square(size, surface, children)` and
`plaza(size, surface, shape: PlazaShape, children)` (paved; their children are anchored on
them), `well`, `bench`, `signpost` and `milestone` (text children on a sign), `notice_board` with
`notice`s, `gate(locked, width)`, `fence_line`, `plaque`; growing things and plots: `tree(species:
Wood, shape: TreeShape, leaves)` (any of the prelude's twelve woods) (a `gnarled` one is low and broad and differs per tree: a short
leaning trunk with roots at its foot, three to five branches spread round it, reaching out and
twisting, rising (low ones sometimes dipping) and forking, and what is left of its crown in
clumps at their tips), `thicket(size)` (bushes round a clearing where its children
stand), `patch(size, ground)`, `fenced(size, broken)` (a plot fenced round, its children inside;
`<fenced layout="overlay">` gives each child the whole plot: docs/LAYOUT.md, "Overlay").

Sign text (`box.sign`, a notice, a plaque) wraps to the sign's width in the game's font (narrow
letters take less); a wall sign whose text needs more than four lines continues on signs above
it, so it reads down to the one written.

## Writing a building component

A building is a component whose root is `<building>`. Its parts, in any order:

- `<floor>`s, bottom to top; `<floor below>` is a cellar (several stack downwards: the first
  written is just under the ground floor). A floor holds `<room>`s (or components wrapping
  them) and attachments at its own marks.
- one `<roof kind=...>`: the top of the stack. A `gable` or `steep` roof can hold rooms, an
  attic on the top plate where there is headroom (two blocks, under the slope); without a
  `<roof>`, a gable (a cone on a round building).
- `<wing>`s: buildings of their own against a wall (below).
- attachments: components whose build takes the shell (below), or a block `at` a shell mark.

```
component bakery(children: [Prop | Entity] = []) {
    <building size={10x8} walls="timber">
        <floor below><storeroom/></floor>
        <floor>
            <room door="street" weight={2}>
                <counter at="wall"><villager name="Baker" ai={false}/></counter>
                <hearth at="wall"/>
                {children}
            </room>
            <storeroom door="yard"/>
        </floor>
        <roof kind="steep"><bedroom/></roof>
        <window_sill at="window" flowers={0.6}/>
        <chimney at="ridge"/>
        {% if chance(0.5) %}<woodshed at="side_wall"/>{% endif %}
    </building>
}
```

`<building>` attributes: `size` (outside of the walls; without it the building fits its rooms,
growing up to 5 times), `radius` (round towers), `shape` (`rect`, `round`), `story`
(floor-to-floor height, 4), `stairs` (`auto`, `flight`, `spiral` (round a newel), `wall` (a spiral up
the inside of the outer wall), `ladder`, `none`: no way up, a
real volume under its own roof with nothing to reach, like the chapel's tower), `sign` (text by the
door), and the looks the shell generator reads (with the inherited `lintel`, below): `walls` (`auto`: plain, a stone ground floor or
timber framing, picked per building as in v1; `plain`, `timber`, `stone` (stone to the corners
and beams: long-and-short quoins at the corners and a string course at every floor line and
under the eaves, of a dressed partner of `palette.stone`: cobblestone gets stone bricks, stone
bricks polished andesite, sandstone cut sandstone...), `stone_base`; every stone wall gets the
odd block of its family mixed in, see "The shell") and `windows` (`plain`; `arched`: tall lancets under a pointed head,
evenly spaced; `slit`: few and narrow). `<roof>`: `kind` (`gable`, `steep`, `hip`, `shed`,
`flat` with a parapet, `cone` (a spire on a square body), `open`), `overhang` (0 to 2).
`<floor>`: `below`, `open_sides` (posts and a rail instead of walls), `jetty` (it and every floor
above oversail the walls below by a block, on every side no wing stands against, below), `stairs` (how the floor
below climbs up to it; `none`: not at all). `<room>`: `weight` (its
share of the floor), `door` (`street`/`front`, `yard`/`back`, `left`, `right`: an outside door on
that wall).

**Foundations.** The default foundation is built in: a stone plinth stepping down the slope, or
frame posts where the ground under the building varies by more than 5 blocks. Other foundations
are wrappers: `<stilts height={3}><building>...</building></stilts>` stands the building on
posts `height` above the highest ground under it, with a ladder down from the door.
Foundations, stilts, the landing's post and the stone under the front steps reach the ground's
top solid block: through water, to its bed, like a footing (at most `FOOTING_DEPTH` blocks; on
real terrain a building's site is usually levelled, so water inside the footprint is rare).

### Wings

A `<wing>` is a building against one of the main body's walls, sharing it: its own floors,
roof and stairs, the same attributes and looks as a building, and doors through the shared wall
on every level both have (at least the ground floor). Where it goes:

| attributes | example |
|---|---|
| `side="front\|back\|left\|right"` + `align="start\|center\|end"` (default center; start is the front or left end) | a church's bell tower `side="front"`; a farmhouse kitchen `side="back" align="end"` |
| `corner="front_left\|front_right\|back_left\|back_right"` | a tower at a corner, projecting past the front (or back) by half its depth |
| `to="<room>"` | a wing opening into a given ground-floor room (named by its kind, `ref` or `id`), on the wall that room touches (back first) unless `side` says |

A front wing becomes the way in (the main body then gets no forced front door). Where a wing
meets the main body it draws only the shared wall (its walls and doors) and what stands above
the main roof (a tower's roof over it), so neither carves into the other; it has no eaves,
windows or outside doors on the shared side, and a gable wing's ridge runs away from the main
body. The main body has no windows or attachments where a wing covers its wall. A centred wing
sits exactly in the middle of its wall: where its width and the wall's differ in parity (a 6-wide
tower on a 9-wide nave) it is made a block wider (a square one stays square).

### Attachments

The shell exposes its meaningful outside spots as **marks**. An **attachment** is a component
whose build takes the building's shell, `fn build(box: Box, shell: Shell)`, and asks it for
the marks it wants (user decision 2026-11-29: attachments resolve their own marks; nothing is
placed at every mark automatically). It takes the mark's name as a param, `at`, with a default,
so `<woodshed/>` and `<woodshed at="left_wall"/>` both work:

```
component window_sill(at: text = "window", odds: real = 0.5) -> Prop {
    fn build(box: Box, shell: Shell) {
        for w in shell.marks(at) {              // every window
            if chance(odds) {
                let b = box.at(w);              // a box facing out of the mark
                b.set(0, 0, 0, stairs(palette.floor, top: true), facing: "south");
            }
        }
    }
}
```

- `shell.marks(name)`: every mark of that name (`[Mark]`); `shell.mark(name)`: one, picked per
  building (seeded by the building and the attachment's path), or `none` if there is none.
- `box.at(mark)`: a box turned to face out of the mark, (0, 0, 0) the cell just outside it at
  its floor's level, the wall behind at +z; `box.at(none)` places nothing (so an attachment
  whose mark the building lacks simply isn't there). The build's own `box` is the building's
  frame.
- A mark (and a box at one) has `size` (`w` along it, `d` across), `height`, `round`, `floor`
  (0 the ground floor), `side` (`front`, `back`, `left`, `right`; `top` for the ridge) and
  `toward_front` (1 or -1: which way along it, in its x, the building's front is; 0 on the
  front or back wall), and `mark.beside(name, within)` says whether a mark of that name is on
  the same wall within `within` cells.
- **Claims** (user decision): attachments run before the shell plans its windows, and
  `shell.claim(mark, from, to, height)` keeps the wall behind the mark free of windows from
  `from` to `to` along it, `height` blocks up (all the way by default); the windows' spacing
  starts again past a claimed stretch. Layout runs every attachment twice: first without
  windows (no `window` marks yet; only its claims are kept, and its draws are put back), then
  with them, for its blocks. A build should claim before it looks at windows. When a building
  retries its layout (it grows, or a fixed size switches to ladders), the failed attempt's
  draws and diagnostics are put back too: only the kept attempt's count, so how often a
  building retries doesn't reshuffle its attachments. Claims must be the same in every state
  of runtime state the attachment reads (an error otherwise).
- **Runtime state**: an attachment's build is the same build job as any build's
  (`build::build_job`; docs/SCRIPT.md, "Reactive blocks"): kept `when ... changes` reads, the
  variants of true/false and enum reads, the draw check. An attachment whose look depends on
  runtime state (`<chimney lit={burning}/>`) is a reactive unit of its own, keyed by its path:
  realize draws the shell again in each of its looks (up to 16), with the shell winning, the
  roof exception and one shared `finish()` as always, and its swap covers the cells that
  differ: its own and the joins (fences, panes, stairs) whose shape depends on it. Inside a
  reactive `{% if %}` it is a dimension of that unit instead. **Known limitation:** each unit
  sees the other attachments in their initial looks, and a cell is the first changing unit's
  only (drawing order), so where two reactive attachments touch, a join between them follows
  the first one only (user, 2026-12-02: no obviously right answer; keep it simple). Its
  runtime `box` is the building's frame, and `box.at(shell.mark("name"))` works at runtime
  with a name known when the map is compiled (docs/SCRIPT.md, "`box` at runtime").
- A block written `at` a mark (`<lantern at="door"/>`) goes at one mark of that name.

The chimney's fallback reads `if shell.marks(at).len() > 0 { shell.mark(at) } else {
shell.mark("ridge") }`; with the `??` operator (optional values, in progress) that is
`shell.mark(at) ?? shell.mark("ridge")`.

| mark | where (the box faces out; (0, 0, 0) is the cell outside the mark at its floor's level) | `size`, `height` |
|---|---|---|
| `window` | each window, the cell outside it at the window's floor | 1 x 1; the window's panes |
| `door` | each outside door, the cell in front of it | 1 x 1; the room up to the roof above (99: open sky) |
| `front_wall`, `back_wall`, `left_wall`, `right_wall` | each free wall run, from its left end seen from outside | the wall's length x 1; up to the eaves |
| `side_wall` | one of the free side walls, picked per building | as above |
| `eaves` | under the eaves on the sides the roof comes down to | the wall's length x 1; 1 |
| `slope` | a gable or steep roof's slope over a wall it comes down to: (0, 0, 1) is the roof's block over the wall's left end, (0, 0, 0) the cell outside it (dormers) | the wall's length x the cells in to the ridge; the ridge's height above (`height / size.d` is the pitch) |
| `upper_wall` | each free wall run of each floor above the ground, from its left end, at that floor's level (a pentice) | the wall's length x 1; the story |
| `ridge` | a cell on top of the roof along its ridge, away from the ends; on a cone or spire (no ridge, only a point) a cell half way down its back slope, just over the roof round it, so a chimney there clears the slope instead of standing on the tip like a pole | 1 x 1; the roof's height |
| `gable` | outside one gable end (of a gable or steep roof) where a chimney stack fits: off the middle (the gable window), no door on or beside it, clear past the verge; the end a `side_wall` didn't take. None where none fits | 1 x the verge's depth plus one (at least 2); two over the ridge |
| `floor_edge` | each floor's outline, from the body's corner | the body (`round` for a round one); the story |

Written in the building (or a `<roof>`), an attachment sees all of that body's marks; in a
`<floor>`, only that floor's (windows, doors, its edge) and the body's own; in a `<wing>`, the
wing's. An upper floor with an attachment `at` its edge (a gallery) or `at="door"` (a balcony)
gets an outside door onto it: the ones its rooms ask for (`door="street"`...), else one at the
front. Where two attachments want the same cell the first wins, and a floor's own come before
the building's: a balcony over the front door stands in for its door hood. A `build` written at
a shell mark that doesn't take the shell is left out with a warning saying how to write it; an
attachment outside a building (or in a `<room>` of one) is left out with a warning saying it
goes in a `<building>`. Attachments run only in layout, never in the build stage.

Attachments are measured by layout like wings: the building's footprint grows to hold them.
At realize the shell is drawn first and an attachment only fills cells the shell left empty
(the shell wins): a door hood under a low eave simply isn't there. The one exception is the
roof's own blocks over the walls (not its eaves): an attachment may take them, so a ridge
chimney starts inside the roof and passes through it instead of standing on the ridge block. `box.footing(x, y, z, block)`
fills a column from `(x, y, z)` down to the ground (a woodshed's stone base, a post on a
slope); it works in any `build`. A footing reaches the ground's top solid block, through water
to its bed, in an attachment as in any build (one rule, `layout::ground::fill_footing`). Unlike
the rest of an attachment, its footing punches through the shell's own blocks, as a build's
footing overwrites whatever is there (the last write wins; user, 2026-12-02: revisit only if it
turns out to be a problem).

The plan keeps each attachment's whole output (`plan::Attached`: its path and its `BuildBox`),
so everything a build can make works in an attachment too:
- `box.pave(x, z, block)` follows the ground, as in any build: realize lays the block on the
  ground's own top block in that column (not on water, and not where the shell drew its
  foundation or steps), wherever the ground is.
- `box.mark(name, x, y, z)` marks reach realize's marks (the build report, `{pos:...}`-style
  lookups by `<attachment path>:<name>`). Layout can't place things `at=` an attachment's mark
  yet: the attachments are built in the middle of their building's layout (after the floors,
  rooms and their furniture, before the windows), so a room's markup is placed before they
  exist, and markup beside the building would have to read the laid-out shell's frame. Markup
  `at=` a name only an attachment marks gets a warning and is placed as if it had no `at`.
- Each attachment gets its own `Drawn` record (its topmost block that survived the shell and
  the attachments before it), and a block that isn't a real block is an error at the call that
  placed it.

### Functions for blocks

`stairs(block, top: false)`, `slab(block, top: false)` and `wall_of(block)` give another block of
the same material, valid wherever a block is: `box.set(0, 0, 0, stairs(palette.floor), facing:
"west")`. A material without that form gives the oak one (a cobblestone wall). `dyed(block,
color: Color)` gives a dyed block in another colour (`dyed("red_bed", c)`, `dyed("candle", c)`).
`log_of(wood: Wood)` and `leaves_of(wood: Wood)` give a wood's trunk and its (persistent) leaves:
`log_of(Wood.birch)` is `birch_log`, `log_of(Wood.crimson)` `crimson_stem`, `leaves_of(Wood.warped)`
`warped_wart_block`; bamboo has a block for a trunk and oak leaves. The prelude's `enum Wood` names
every wood the game has (`version::families::WOODS`). These replace v1's `form:` argument of `box.set`.

## The layouts

### `building` and `floor`: a building (`layout/building.rs`)

The `building` layout is `<building>`'s and `<wing>`'s, `floor` is `<floor>`'s and `<roof>`'s;
neither is valid anywhere else (a checker error), and those elements take no other layout.

A `<building>` is measured whole, since its parts depend on each other:

1. **Footprints**: each body (the building and each wing) is its `size` (or `2 * radius + 1`
   square), else a size that fits its rooms' furniture with room to walk (and a flight of stairs).
2. **Divide** each floor into its rooms (`floor`): cut across the longer side, sizes in proportion to
   `weight` (a block of seeded jitter), interior walls one block thick, recursively. Where the
   floor allows, no cut leaves a room narrower than its bulkiest piece of furniture's short side
   plus a block (a 2 x 2 bed: 3), so the jitter can't squeeze a bedroom to 2 blocks beside a
   5-wide one; a floor too small for that is cut by weight anyway. Rooms that
   want the street go towards the front, the yard towards the back. Each cut gets a door where
   it has a room on both sides, so every room of a floor is reachable. Rooms smaller than
   2 x 2 fail the attempt (and an automatic size grows).
3. **Wings** are placed against the main body and doors are cut through each shared wall,
   avoiding where an inner wall meets it, nearest the middle (in the `to` room if given).
4. **Outside doors**: rooms with `door=...` on that wall; the ground floor always gets one at the
   front (in its largest front room), except behind a front wing (which gets it instead). A
   floor with a gallery gets one onto it. A door never leads into another body.
5. **The attic**: where the roof (a gable or steep one) leaves headroom over the top plate,
   split among the `<roof>`'s rooms.
6. **Stairs** from each level to the next (cellars, floors, the attic): a flight along the walls
   of one room. **Straight onto the first step and straight off the last** (never an entry from
   the side), and where the flight turns a corner, a **landing** (a full block level with the
   step before) instead of a turning step, so no step needs a jump; at most 3 landings (6 in a
   round tower), else a ladder on an outer wall. **Round towers** (`stairs="spiral"` or
   `"auto"`) wind a **spiral round a newel** post instead (`StairKind::Spiral`, `Stair::newel`:
   the middle, `Plan::newel`, one cell or two by two on an even width): steps along the sides
   of the ring round it and landings at its corners, so every step is still entered from its
   front; it winds over itself with exactly three blocks of headroom, its steps resting on the
   newel and each other, and each floor's spiral goes on from the landing below. **Floors split
   into rooms across the middle** (the lighthouse's) keep the spiral: the floors are split round
   the newel's ring (no cut through it, no door opening into it or right beside it), the newel
   moved off the middle as little as that takes, preferring the cuts the rooms' weights ask for
   and the rooms with the least furniture (`split_floors`); only when no such split works (or
   the furniture then doesn't fit and the building is laid out again with ladders) a flight or
   a ladder as before. **Railings** (`Stair::rail`, `rails`): on the floor above each spiral,
   wherever a cell people stand on (the floor, the newel's top, the next spiral's first step)
   is beside a cell of the well open two or more blocks down, a fence (`palette.post`): in the
   open cell itself where the climber below has headroom under it, else on the floor beside it
   (never the landing, a door's inside or the next flight); fences that would shut the landing
   off from the floor's doors are left out. Where the spiral starts is chosen so its wells leave
   the fewest cells the railing can't close (the spirals above simulated from each start). A
   floor with a spiral going on up is open only where it steps one block down onto the steps
   below. **Wall spirals** (`StairKind::Wall`; `stairs="wall"`, or `"auto"` on a round body
   11 blocks or wider, radius 5 up: the std `tower` and the lighthouse) wind up the inside of
   the outer wall instead, the middle of every floor left to its rooms (`wall_spiral`): the
   ring of cells along the wall (`wall_ring`), each floor's flight going on round from the
   landing below (a cell or three past it where the wall curves just there), steps on the
   straight runs and landings where the ring turns (a round wall turns often, so a flight of
   five steps covers about half the ring and successive flights wind over each other a lap
   apart, `wall_clear` checking two blocks of headroom, three where the next cell steps up).
   Every start round the wall and both ways round is tried; the flights stay out of the middle
   of the walls where outside doors go (the front, a gallery's floor), and each floor's rooms
   are cut round the cells it uses (`wall_zone`: the flight up, the top of the flight in, the
   railings, the walk from landing to next flight; a cut that can't miss them across the
   longer side tries the other); the cheapest split wins. Its **railings**
   (`Stair::posts`, `wall_rails`): beside every step and landing two or more blocks up, on the
   room's side, two fence blocks (level with the step and the one above, so neighbours join
   into a rail climbing with the flight; never in the floor above), and round the hole on the
   floor above as for a newel spiral. Where no start works (a floor split in two leaves the
   stair too little of the wall) the tower climbs round a newel as before.
   below. The floor above is open where people's
   heads would reach it: two free blocks over every step and landing, and a third over the
   cell you step up from (stepping up lifts the head before the feet move on; user play-test:
   flights blocked by the floor above). Flights prefer outer walls, the back, few landings, and rooms with
   little furniture to fit. A building of fixed size whose furniture the flights crowd out is
   laid out again with ladders.
7. The **marks** (all but the windows'), each attachment run once for its **claims**, the
   **windows** (by the `windows` look) around them, then each attachment run against the whole
   shell (`Measurer::attach`: layout runs those
   builds through the build stage's builder, drawing on from its bags).
8. **Place** each room's furniture (`room`, below), around what must stay free.

What doesn't fit is reported per room; a body without `size` grows and tries again.

### `room`: rooms, squares, plazas (`layout/room.rs`)

`<room>`'s layout (its only one), and valid on a `<group>`.

`at="wall"`/`"edge"` against a wall (or the space's edge), turned to face in: the back wall
first (away from the entrance), then the sides, then the front, never right beside a door;
`"corner"`; `"center"` as near the middle as it fits; `"door"` beside the first door;
`"behind"` behind the thing before it, facing the same way; `"floor"` and no `at`: anywhere
free (entities face a random way). Marks of builds in the room work as everywhere
(`<pip at="bed"/>`), and `facing="door"`/`"center"` turn things to those points. Every
candidate is checked: inside, on free cells, and leaving door insides and stair ends free and
connected to each other (a breadth-first search). Order: corners, walls, middle, door, the
rest; candidates in a seeded order keyed by path, at most 600 per thing.

The same layout fills a component with a `build` whose markup is `<group layout="room">`:
its children are placed in the build's footprint (cells the build fills in its two lowest
courses are taken; a beam or a roof overhead takes nothing). `square`, `plaza`, `notice_board`,
`thicket`, `fenced` and the lamplighter's `tunnel` work this way. A `<group layout="room">`
alone gets a square space that grows until its children fit. With `<group layout="stack">`
the children stand on top of the build (`pedestal`).

Placement attributes on a `contents` group (`at`, `side`, `facing`) are defaults for
its children (LAYOUT.md, question 6): `counter` writes `<group at="behind">{children}</group>`,
so whoever it holds stands behind it.

### `cluster`: villages (`layout/cluster.rs`)

`<area layout="cluster">` (the standard `village`): the first child (the square) in the middle, everything
else gathered round it in rings, with one short **street** from the gate to the square and **lanes** from the doors.

1. **The street** leaves the middle of the square's front, bends a few blocks aside (less with `road.winding`) and
   runs straight on to the front; the outline cuts it where the village ends, so it only runs from the gate to the
   square. It comes before any building, and its **whole bed** is taken: the paving, the border, and the room what
   stands along it needs. (If the first child is a building, the street goes to its door.)
2. **The rings.** A village with more houses than about twice what fit round the square grows in rings: the first
   round the square's rim, each next one outside a ring lane. How far out the rings run is reckoned from the houses
   (three quarters of them are no deeper than a ring) and how many fit round each ring (`ring_radii`); each wavers a
   block or so in and out round the village. The rings and **ways out** (straight from the middle of the square's
   other three sides; the street is the fourth) are only **guides**, not roads: a place within a lane's bed and
   `CLEAR` of one costs 6 blocks (`OFF_GUIDE`), and a lane's step along one costs less than half of an ordinary step,
   without the cost of its turns (`GUIDED`). So the lanes the houses bring with them follow the rings and the ways out
   where houses stand, and there are no roads where none do. With lanes no wider than a path, the first ring's
   houses may stand on the ways out (so they hug the square; paths to the outer rings pass between them or go by
   the street); a wider lane needs its way out kept all along. Lanes wider than a path (`road.lanes` 3 or more) get
   the ways out in a small village too: houses gather a block or two apart, too close for such a lane to pass
   between them otherwise. The network stays a tree.
3. **The buildings**, biggest first. A place is good if the door would be near the square (as the crow flies: not
   along the street, which would line houses up along it), if its lane would be short, and by seeded jitter (0 to 3
   blocks), so it isn't a grid; so the rings fill from the inside out. A building faces the square. Every third
   house or so leaves room beside it for a lane to the houses behind.
4. **Each building's lane** is laid with it: from the door straight out, then the cheapest way to the square, the
   street or another lane (turns cost, so does running beside a wall or along another street). Its bed is taken
   too. A place no lane reaches isn't taken, so every door has one, whatever comes later.
5. **The small things** (props, animals, people) go wherever there is room near the middle.

What keeps how much distance: a block between any bed and what stands beside it (`CLEAR`; a building's footprint
has an apron of a block or two round its walls besides), 2 or 3 between buildings, 1 round small things. The last
steps from a lane to the door, inside the apron, are a path one block wide; the house's own steps stand on it.

The village's **outline** is everything grown by a margin that wavers, without notches narrower than about 12 blocks;
where the street leaves it, it is straight, so that a fence meets the gate. `walls="palisade"` (or `fence`,
`wall`) draws the enclosure on it with a gap as wide as the street, where `at="road_entry"`/`"road_exit"`
things (the gate) stand. The cluster can turn as a whole: beside a road it faces the road, and from its gate a way is
laid to it (docs/LAYOUT.md, "Landforms": an access road, also where there is no hill).

How wide street and lanes are, and what they look like: docs/LAYOUT.md, "The road's width" and "Road styles". How high
they are: docs/TERRAIN.md, "Streets and lanes".

### Ground contact (`building::settle`, `structure::shell`)

After placement, each building's floor goes to the **median** of the ground under its walls
(every body's; terrain v6: it digs in a little; v4 and v5 took the upper quartile plus a
plinth course, and on a slope a building stood several blocks above the land); on stilts, its
`height` above the highest ground. On the low side the stone foundation shows, stepping down
the slope column by column (it fills from the ground up to the slab); on the high side the
terrain cuts the ground back to the floor slab under the walls and 1 to 3 blocks round them,
rising beyond in a short bank, and cuts a path down to each outside door
(`terrain::dig`, docs/TERRAIN.md "Ground contact"). A ground-floor window whose wall faces
natural ground more than 3 blocks above the floor slab within 3 blocks (`DEEP_CUT`) is left
out after settling, with what an attachment put just outside it (a sill): the windows are
planned before the ground is known, so this is the one change made to a plan afterwards. Cellars are dug below it, their walls of stone. From each
outside door, stairs step down one block per cell to meet the ground (or a short path is dug in
where the ground is higher); on stilts, a landing and a ladder down. The village's
enclosure follows the ground column by column; its streets are laid after the buildings (docs/TERRAIN.md,
"Streets and lanes").

## The shell (`structure/shell.rs`)

Drawn at realize from the building's `Plan` (one per body, the wings in the same frame), then
turned and placed like a `build`. Per body, in order: foundation (or stilts) to the ground
(through water to its bed);
walls with frame posts at the corners, frame beams at every floor line and a top plate, infill
walls by the `walls` look; cellars of stone; interior walls and doors; slabs with holes where
stairs come up; the windows layout chose; with `lintel` (an inherited property, off by
default; user: a differently coloured block over every door nearly always looked bad), a
lintel over each outside door that reads as part of the wall: a frame beam across the door and
a block either side, or the dressed stone in a stone wall; stairs (flights with landings, a
spiral round a newel) or ladders, into the attic too; a jetty (`shell::jetty`: each outside wall of the jettied floors moved a block out, one side
after another so the corners move out both ways, on the slab's beam, the other walls, inner
walls and tie beams run on to it, an upside-down stair bracket under each post and under both
corners of each wall below); the roof with its eaves (a block further on each jettied side), gable walls up
to its underside (never into it: a steep roof's or spire's courses are two blocks deep, and
walls filling up to the top block showed through the chapels' roofs as a stripe), a small gable window, tie beams across
an empty attic (or the attic's floor and its rooms' walls); the sign by the door, steps down to
the ground, vines by `moss`. Then each wing over the main body (only at the shared wall and
above the main roof), then the attachments where the shell left nothing, and finally stair
corner shapes and fence/pane/wall joins as the game would compute them (`Blocks::finish`; it
doesn't on load). Weathering (`Style::weather`): `moss` swaps in mossy variants, `wear` cracked
ones and, past 0.5, breaks blocks away (holes in roofs and walls), more where walls meet the
ground. **Masonry mix** (`Style::mixed`, the inherited `stone_mix: real = 0.12`): however new
the place, that share of a masonry wall's blocks (foundations, stone walls, quoins, cellars,
`box.fill`/`box.wall`) is an odd block of its family (`families::masonry_mix`: stone bricks get
cracked, mossy and chiselled stone bricks; cobblestone mossy cobblestone, andesite and stone;
sandstone cut, smooth and chiselled; deepslate bricks cracked bricks, tiles and polished
deepslate...), so a stone wall isn't one flat texture; `stone_mix: 0` turns it off (wood and
`bricks` have no family and never change). Each step has its own rng fork keyed by the
building's path.

## The `Box` building helpers

Native because they'd be painful in RML; each reads the build's palette and weathers by its
`wear` and `moss` (keyed by the instance's path and each block's position):

| call | does |
|---|---|
| `box.set(x, y, z, block, facing: "west", waterlogged: true)` | `facing` turns it (`north`... `up`, `down`, or `x`/`y`/`z` for logs; ignored by blocks that don't turn); `waterlogged` fills a block that can hold water (stairs, slabs, fences, bars) with it, for blocks under a build's own water (the cistern's steps: `waterlogged: flooded`, so they're wet while flooded and dry once drained); other forms of a material come from `stairs(...)`, `slab(...)`, `wall_of(...)` |
| `box.fill(x0, y0, z0, x1, y1, z1, block)` | a weathered box |
| `box.wall(x0, z0, x1, z1, y, height, block)` | a weathered wall run |
| `box.roof(shape, x0, z0, x1, z1, y)` | a roof of `palette.roof` over the rectangle (eaves included), lowest course at `y` |
| `box.door(x, y, z, facing)` | a two-block door in the palette's wood |
| `box.window(x, y, z)` | `palette.glass` |
| `box.sign(x, y, z, text, wall: false)` | a sign (standing, or on the wall behind it) readable from the front, the text wrapped to fit (a long one on wall signs above) |
| `box.footing(x, y, z, block)` | the block from `(x, y, z)` down to the ground (through water, to its bed), at realize. A build with a footing under every column it stands on (std's `well`, the causeway) meets the ground itself: nothing is levelled under it (docs/TERRAIN.md, "Ground contact") |
| `box.pave(x, z, block)` | the ground's top block at column `(x, z)` becomes `block`, at realize, wherever the ground is: paving that follows a slope (`square`, `plaza`); a build of nothing but paving is eased into the ground, not levelled (docs/TERRAIN.md, "Ground contact") |
| `box.at(mark)` | a box at an attachment's mark (above); `box.size`, `box.height`, `box.round` read its mark (the build's own box: 1 x 1, 4, false) |

Every build's output also gets stair shapes and fence joins filled in (only properties it
left out). `Size` has `.w` and `.d` (`for x in 0..size.w`).

**At runtime** (docs/SCRIPT.md, "`box` at runtime"): the component's handlers, functions and
`when` blocks can use the same `box` with `box.set` (with `facing` and `waterlogged`),
`box.fill` and `box.clear`, in the same local coordinates: they compile to `setblock`/`fill`
where the element was placed, turned as it was turned. Coordinates may be computed at runtime;
the block must be known when the map is compiled. At runtime there is no weathering (`fill`
writes exactly its block), no stair or fence join (the game updates neighbours instead), and
none of the other helpers (an error). A component that writes its box at runtime may read
runtime numbers in its `build` (drawn at their initial value).

## Looking at it

`rmlc render <map> --out <dir>` writes, besides `top.png` and `oblique.png`, close-ups of every
building and village (up to 24): `site_NN_<name>_se.png` and `_nw.png` (oblique, from two
corners) and `_plan.png` (from above; a building cut away just above its ground floor). A
building's close-up reaches 3 blocks past it, but stops short of other buildings, so a
neighbour isn't cut through (its sills and eaves would hang in the air without their walls).
Stairs are drawn as their slab and their step.
`--ground hills` builds on rolling test ground (`layout/hills.rs`) instead of the flat
stand-in, to see foundations and steps on slopes. `examples/village/map.rml` shows the library
on its own. v1 and v2 side by side: `out/structures-v2/`; v2 and v2.1: `out/structures-v2.1/`;
v3 (attachments asking for marks, stairs, the chapel's tower, the cart, side paths, gnarled
trees): `out/structures-v3/`; v4 (no lintels, chapel roofs, a ridge chimney through the roof,
spiral stairs in round towers, gnarled trees): `out/structures-v4/`; v5 (spiral railings,
the lighthouse's spirals, cone chimneys, dormers, masonry mix, pentices, render colours):
`out/structures-v5/`; v6 (wall spirals, the lighthouse, the entrance street off the palisade,
jetties, colours from the textures): `out/structures-v6/` (their READMEs say what to look at).

## Tests

- `structure/tests.rs`: stair corner shapes (the game's rule, reference values), fence, pane
  and wall joins, roof heights (gable ridge, hip, cone), styles deriving forms, weathering by
  `wear`/`moss` (and deterministic), the shell on uneven ground (doors, foundation to the
  ground, steps, cleared interior, a roof over everything, the sign), attachments only where the
  shell left nothing (and footings to the ground, through water to its bed), stilts;
  foundations, stilts and step supports through water to the bed; lintels only where `lintel` asks,
  of the frame or the dressed stone; every block written is a real 26.3 block with valid states.
- `layout/structure_tests.rs` (with the standard library): rooms inside the walls and apart,
  inner walls between them, every room joined by doors, an entrance on the ground floor,
  stairs to every floor (starting with a step, reaching the floor above); furniture inside its
  room; `at="bed"`/`"anvil"` reach the marks; determinism and seeding; every village building
  has a street at its door and the streets are one network; on hills, no floor dug in under a
  third of its columns, no gap under a wall, and no drop of more than a block from any door.
  **Every stair of every building in the examples and the test town is walked** on its drawn
  shell: straight onto the first step, each step entered from its low front and one block up,
  landings level, two blocks of headroom all the way and a third where the next cell steps up,
  straight off onto the floor above; ladders
  reach it. **Nothing of any of them floats** (flat ground, and the test town on hills): every
  block of the shell, wings and attachments is joined, face or edge, through the building's
  own blocks to one standing on the ground. Quoins; a gable chimney outside a gable end on
  footings; a balcony with its door; a woodshed flush against its side wall, open towards the
  front on either side, with no window behind it; the chapel's tower centred and not climbable;
  a ridge chimney passing unbroken through the roof. **No wall shows through a roof**: drawn
  with a roof of its own material, every column under each body's roof is roof from its
  underside up (every example building, and a sweep of every roof kind over even and odd
  sizes, 4, 5 and 7 block stories, every overhang, wings and a round tower). Round towers of
  radius 3 to 6 climb by spirals round a newel, each going on from the landing below; towers
  of radius 5 and 6 whose upper floors are split in two across the middle (the lighthouse's)
  too, round one newel on every floor. **No well is open beside a floor**: on the floor above
  every spiral, no cell round the newel open two blocks down is beside a cell someone stands
  on (railings).
  Towers of radius 5 and 6 (and any with `stairs="wall"`) climb by wall spirals: every step
  by the wall, each flight starting by the landing below, walked, nothing floating, every
  step two or more up railed on its open side and the hole above railed (also checked on
  every example building).
- `tests/build_examples.rs`: the village example builds byte-identically with every building
  drawn and no warnings; the lamplighter map builds with its buildings.

## Limits (v2)

- Shapes are boxes joined at walls (a body and its wings); rooms are rectangles from straight
  cuts; round towers' rooms are cut from their square. Wings don't attach to wings.
- Stairs are one flight per floor along one room's walls, with landings at the turns; no
  switchbacks or railings round a flight's hole (a spiral's well has one). The climb side of a
  spiral is open to the room below (at most a story's drop). A round tower too small for its
  split floors and a spiral (radius 4 and less with two rooms a floor) climbs by ladders.
- The attic is one rectangle with headroom (gable and steep roofs only). Dormers are one size
  (three wide, the window on the wall's top) and don't make the attic any roomier.
- A wall spiral needs most of each floor's ring of wall: a round tower of radius 5 or 6 whose
  floors are split in two climbs round a newel instead (the lighthouse's floors are one room
  each). Its flights have many landings where the wall curves (steps only on straight runs).
- A jetty oversails by one block, from its floor to the top (no stepped jetties), on every
  side of the main body no wing stands against (user, 2026-12-01: free-standing houses
  almost always jetty all round). A wing never jetties, and the main body doesn't jetty on a
  wing's side (the shared wall); a corner wing takes only the side wall it stands against,
  so the front still jetties past it, the wing winning where they meet. There is no way to
  jetty one side only.
- `slit` and `arched` windows are drawn by the shell; shutters, a porch or a hanging sign are
  still to be written as attachments.
- Steps at doors run straight out into the apron; on very steep fronts the last step may stop
  short of the ground (the building then usually stands on stilts).
- `count` on a vanilla block in a room places one block.
- The cluster has one square and one street, which ends at it; lanes branch but don't loop, and run along the
  axes (only the street and the ring lanes bend). There is one way in.
- Round a landform's or a village's plot nothing is known of the ground: a village on a steep slope is laid out like
  one on a plain.
- Underground areas are laid on the surface (docs/TERRAIN.md), so the lamplighter's chambers,
  tunnels and hall stand in the open as stone buildings and timbered cuts.
- Block entities for beds, bells, campfires, lecterns, furnaces and banners are written empty
  (`BlockEntity::Plain`); verified only by the smoke test loading them.

## Open questions

1. **`walls` on `<area>`**: the enclosure of a cluster is a native `area` attribute
   (`Enclosure`: `open`, `palisade`, `fence`, `wall`), since only the layout knows the
   outline. Is an `area` attribute right, or should it be a child (`<palisade/>`) the cluster
   lays on its outline?
2. **Placeholders that are near-misses of names in the prelude** (`hall` vs `hill`): decided
   (user, 2026-12-01) and implemented: an unknown tag within the typo distance of a known
   component is an error only if everything written on it fits that component; otherwise a
   placeholder warning that keeps the "did you mean" note (CHECKER.md, "Leniency").
3. **Jetty sides**: decided (user, 2026-12-01): `<floor jetty>` oversails every outside wall
   of a free-standing building; with wings, every side of the main body but theirs. Sides to
   choose (`jetty="front"`) wait for a need.
