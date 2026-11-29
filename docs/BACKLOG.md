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
- **Floating attachment pieces on the tavern** (main session, structures v2 review): in
  `out/structures-v2/side_by_side/lamplighter_tavern_se.png` a row of roof stairs and a block with
  a lantern float in mid-air to the right of the tavern; probably an attachment (door hood, sill)
  placed at a mark that wasn't turned with the building, or a mark from another floor. (A floating
  roof row was also seen on the v1 tavern.) Add a test: no block of a building or its attachments
  floats (every placed block touches the shell, another placed block, or the ground).
- From structures v2's report: steep roofs read as horizontal bands; stone walls are flat (no
  quoins or texture); round towers often get ladders; chimneys on the ridge instead of rising
  through a wall; no dormers or upper-wall marks (balconies); the `hall` vs `hill` near-miss.

## Reactive blocks
- Blocks in reactive cases keep their initial look (warned). Needed for: the beacon and wayshrine
  lamps lighting up, gloom lifting, the Underdelve hall draining. Plan: per-chunk "diff" structure
  templates placed with `/place template` when the state flips (`docs/research/rpg-runtime.md` §4).

## Terrain
- Underground areas (the Underdelve): 3D carving for tunnels and halls inside the mountain,
  `<area underground>` (TERRAIN.md "not done").

## Lamplighter example content
- The tavern's own innkeeper (`std/rooms.rml` `common_room`, `keeper`) can't be given trades
  from a use of `<tavern>`, so the food seller is a second villager, Nell (play-test fix,
  2026-11-29). For the structures work: let `<tavern>` pass a keeper in (or `keeper={false}`).
