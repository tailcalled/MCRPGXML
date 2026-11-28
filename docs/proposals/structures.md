# Proposal: more compositional buildings (revision 2)

Status: **for discussion** (2026-11-29). Revision 2 follows the user's review of revision 1,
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

A chapel is then `<building walls="stone" windows="arched">` with one tall floor, `<roof kind="steep"/>`
and a tower `<wing>`: still one coherent shell, with different structure.

## The test of success

Renders in `out/` comparing v1 and v2 houses side by side: v2 must look at least as good. If a
change makes buildings worse, it doesn't ship.

## Open questions

1. `<roof>` as the top story: does it make sense for every roof kind (a flat roof with a parapet
   is then a walkable story, which is nice for towers)?
2. Wings: is `side="front|back|left|right"` plus an offset along the wall enough, or do wings
   need to attach to a specific room's wall?
