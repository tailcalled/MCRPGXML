# Proposal: compositional buildings

Status: **for discussion** (2026-11-29), after the user's review of structures v1.

## The problem

`<building>` is one native element with the exterior baked in as switches: `roof`, `foundation`,
`chimney`, `lean_to`, `sign`, `overhang`, `story`. Every new idea (a steeple, a porch, arched
windows, a bell tower) needs a compiler change, and buildings with a different character (the
chapel) can't get it: they all come out as the same house with different settings. And
`foundation="stilts"` is a mode where it should be a part.

## Proposal: a skeleton plus exterior parts

**1. `<building>` becomes the skeleton only**: the massing (footprint, shape, floor heights), its
floors and rooms (stack/split/stairs/doors, as now), and where it meets the ground. It draws plain
walls, floors and openings, and nothing else.

**2. Everything on the outside is a part: an element of a new kind, `Exterior`, placed inside the
building.** Parts are ordinary components written in RML (`std/exteriors.rml`), most with a
`build` script, using the native helpers (wall runs, roof shapes...):

```
<building size={9x12}>
    <stone_walls/>                    // replaces the plain walls' look
    <steep_roof overhang={1}/>
    <bell_tower side="front"/>
    <arched_windows/>
    <plinth/>                         // or <stilts/>, <cellar/>...
    <floor> <nave/> </floor>
</building>
```

- A part's `build` gets the building's **shell**: footprint and outline, floor levels and wall
  top, which side is the front, where the doors and windows are, and the ground under each wall.
  Its blocks go on or around the shell, so parts never need coordinates.
- **Foundations are parts** (`<plinth/>`, `<stilts/>`, `<cellar/>`). Ground contact stays a
  shared rule: the building chooses its floor level, and the foundation part fills the space
  between floor and ground in its own way.
- **Kinds route children, not slot names.** A building's floors (kind `Floor`) and its parts
  (kind `Exterior`) are both just written inside it. The compiler sends each to the param of
  its kind. This would be a small, general language feature: unslotted children go to the
  param whose element type fits, and it's an error only if two params fit.
- A building with no wall, roof or foundation part gets plain defaults, so tiny examples still work.

**3. Templates set up the common case.** `std/buildings.rml` keeps `house`, `cottage`,
`tavern`..., each now one composition, e.g. `house` = plinth + timber frame + gable roof +
chimney (maybe). Variety comes from bags picking among parts, not from switches. A chapel is a
template with its own parts (stone walls, steep roof, bell tower, arched windows), so it reads as
a chapel.

**4. Rooms stay inside templates, with their contents slotted** (user): the default slot is the
extra contents of the main room, and named slots reach the others:

```
<house>
    <pip at="bed"/>                   // into the living room (default slot)
    <bed slot="bedroom"/>             // into the (first) bedroom
</house>
```

Writing your own floors stays possible with `<building>` directly.

## Smaller points from the same review

- **Placement attributes on a `contents` group become defaults for its children** (also LAYOUT.md
  open question 6). So `<counter>` can write `<group at="behind">{children}</group>`, and users don't
  need `at="behind"` on everything they put behind it.
- **Stair and slab variants:** functions, not a `form:` parameter: `stairs(palette.wall)`,
  `slab(palette.roof)`, `wall_of(palette.stone)`, valid wherever a block is.
- `plaza` `shape` and colour lists become enums. Lamplighter-specific parts (`valve_wheel`,
  `pipe_run`, `ruined_chapel`) move into the example's library.
- **`std/landforms.rml`:** today most of it renames native features with defaults. Either rename
  the natives to user-facing names and drop the thin wrappers, or keep only wrappers that really
  compose several features (a sea stack = pillar + undercut + the bridge's landing). Proposed: do both.
  Natives get the plain names (`hill`, `lake`...), and std keeps only real compositions.

## Open questions

1. Is routing children by kind (rule 2) acceptable as a general language rule? It's natural for
   buildings, and it would also help elsewhere: a room's furniture versus its NPCs, an area's
   sites versus its landforms.
2. Parts that change the massing (a bell tower that's taller than the building, a lean-to that
   extends the footprint) need to be measured by layout. Proposal: a part may declare an extra
   footprint, which layout adds to the building's.
3. Interiors: should rooms also get a "skeleton + parts" treatment (wall panelling, floor
   patterns as parts), or is that overkill for now? Proposed: later, if needed.
