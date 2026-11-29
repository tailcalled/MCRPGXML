# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
- `lock_doors()`/`unlock_doors()` (needs door positions from structures v2), `cutscene`, fades.

## Checker + script compiler
- **Optional values** (decided 2026-11-29, see the LANGUAGE.md decision log "optional values"):
  `x?.method()`, reads giving optionals, `f(x?)` conditional calls, `??`, flow narrowing, and
  the error listing the three ways. Use it for `by` in `hurt`/`death` handlers.
- **Quests in std** (accepted in principle, `docs/proposals/quests-in-std.md` revision 2), after
  optional values: `<record>` + record types named by their component (`quest.all`), `when`
  blocks on reactive values, compile-time `error(msg, at: value)` pointing at the user's span;
  then port quests to `std/quests.rml` with every existing quest test and error test unchanged.

## Structures
- From structures v2's report: round towers often get ladders; no dormers; the `hall` vs `hill`
  near-miss (STRUCTURES.md open question 2).
- From v2.1: the render colour table gives cobblestone, stone bricks and polished andesite
  nearly the same grey, so quoins and string courses barely show in renders (they do in game);
  stone walls have no mixed blocks beyond `wear`/`moss`; a wall run per upper floor (a jetty)
  has no mark.

## Reactive blocks
- Done (2026-11-29): per-chunk diff templates (docs/SCRIPT.md "Reactive blocks"). Left:
  - blocks of a reactive `{% if %}` nested in another, and reactive builds inside an `{% if %}`,
    change only with the outermost one (warned); needs variants per combination of switches.
  - reads that aren't true/false (an `int` state with a few values) don't make build variants.
  - play-test with a client: a chunk visible before its markers load (old blocks for up to a
    second?), and how the 705-block hall drain looks (one tick, all loaded chunks at once).

## Terrain
- Underground areas (the Underdelve): 3D carving for tunnels and halls inside the mountain,
  `<area underground>` (TERRAIN.md "not done").

## Lamplighter example content
- The tavern's own innkeeper (`std/rooms.rml` `common_room`, `keeper`) can't be given trades
  from a use of `<tavern>`, so the food seller is a second villager, Nell (play-test fix,
  2026-11-29). For the structures work: let `<tavern>` pass a keeper in (or `keeper={false}`).
