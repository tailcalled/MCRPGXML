# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
- `lock_doors()`/`unlock_doors()` (needs door positions from structures v2), `cutscene`, fades.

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
