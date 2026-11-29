# Proposal: more compositional buildings (revision 2)

Status: **implemented** (structures v2, 2026-11-29: docs/STRUCTURES.md). Revision 2 followed the user's review of revision 1,
which proposed splitting the exterior into "transformer" parts.

## Principle

The structure v1 buildings look good **because** one shell generator handles walls, windows,
eaves, foundations and per-building character together. Splitting that into independent parts
that edit the shell ("transformers") would likely make them worse, and the user doubts it
could match the current quality. So: **keep the integrated shell generator**, and add
composition only where it is *structural* (more or other volumes), not cosmetic.

## Changes

1. **Looks are attributes of `<building>`**, read by the shell generator: `walls="stone|timber|..."`,
   `windows="plain|arched|..."`, alongside the palette roles and `wear`/`moss` (which already
   cover ruins). Walls are always generated: there is no use case for a building without them.
2. **The roof is the top story of the stack** (a floor-like element): `<roof kind="steep"/>` after
   the floors. It can hold rooms (an attic). With no `<roof>`, the default roof is used.
3. **Cellars are floors below ground:** `<floor below>` (or an offset); the stack extends down.
4. **Wings:** a building can have attached buildings that share a wall and doors:
   `<wing side="front">...</wing>` holding floors, a roof and rooms of its own. A tower is a wing
   (enterable all the way up, as in a cathedral), and so are L-shapes and side halls. This is the
   shape freedom we aim for. Beyond "boxes joined at walls" is a limitation of the engine we accept.
5. **Non-default foundations are wrappers:** `<stilts><building/></stilts>`, the way landforms carry
   what sits on them. The default foundation (plinths stepping down slopes) stays built in.
6. **Templates keep their rooms and get named slots** for them: the default slot is the main room's
   extra contents, `<bed slot="bedroom"/>` reaches another room. No engine change.
7. **Placement attributes on a `contents` group become defaults for its children** (agreed), so
   `<counter>` writes `<group at="behind">{children}</group>` itself.
8. Stair/slab variants are functions (`stairs(palette.wall)`, `slab(palette.roof)`); `plaza`
   shape and colours become enums; lamplighter-specific parts (`valve_wheel`, `pipe_run`,
   `ruined_chapel`) move into the example; `std/landforms.rml` keeps only real compositions, and
   the natives get plain names.

9. **Attachments: exterior details as small components at shell marks** (more ambitious, still not
   transformers). The shell generator exposes its meaningful outside spots as marks: each window,
   each door, each wall run (`front_wall`, `side_wall`...), the eaves, the ridge, each floor's edge.
   Exterior details are ordinary components placed `at=` those marks, adding blocks only in their own
   box beside the shell, so they can't disturb its integrated look:

   ```
   <building>
       <floor>...</floor>
       <roof kind="gable"/>
       <window_sill at="window" flowers={0.5}/>   // inverted stairs under every window, pots on some
       <woodshed at="side_wall"/>                 // today's `lean_to`
       <gallery at="floor_edge"/>                 // the lighthouse balcony, on any floor
       <chimney at="ridge"/>
   </building>
   ```

   A mark that exists several times (one per window, one per door) places the attachment at
   **every** one; a single mark (`ridge`) places it once. No `each` attribute and no `{% for %}`:
   per-instance variety is the attachment's own business (`flowers={0.5}`, `chance`). What the
   generator hard-codes today (window sills,
   woodshed, gallery, chimney, door hood) moves into `std/` as attachment components, and the
   templates include them with today's odds, so the default look is unchanged. New details
   (shutters, a porch, a hanging sign, a dormer) are a few lines of RML.

A chapel is then `<building walls="stone" windows="arched">` with one tall floor, `<roof kind="steep"/>`
and a tower `<wing>`: still one coherent shell, with different structure.

## The test of success

Renders in `out/` comparing v1 and v2 houses side by side: v2 must look at least as good. If a
change makes buildings worse, it doesn't ship.

## Wings: how they attach (brainstorm, 2026-11-29)

| Building | Wing | Needs |
|---|---|---|
| Village church | bell tower at the front | `side="front" align="center"` |
| L-shaped farmhouse | kitchen wing at the back | `side="back" align="end"` |
| Inn with stable | single-story stable beside it | `side="left" align="end"` |
| Manor | two side wings | `side="left"` + `side="right"`, `align="center"` |
| Cathedral | transepts, apse, two front towers | centered sides, `side="back"`, and **corners** |
| Castle keep | four corner towers | **corners**: `corner="front_left"`... |
| Lighthouse | keeper's cottage | `side="left" align="start"` |
| Mill | storehouse opening into the miller's room | **connect to a room**: `to="miller_room"` |

So: `side` + `align="start|center|end"` (default center), `corner="..."` for towers, and
`to="<room>"` when a wing must open into a particular room. No numeric offsets.

## Open questions

1. ~~`<roof>` as the top story for every roof kind?~~ Yes (user).
2. ~~Wings: side plus an offset?~~ Answered by the brainstorm above: `side` + `align`, `corner`,
   `to="<room>"`; no offsets.
3. ~~Attachments needing more room (a porch, a wraparound gallery)?~~ Measured by layout like a
   wing: an attachment's box adds to the building's footprint, so the building gets the space (user).
