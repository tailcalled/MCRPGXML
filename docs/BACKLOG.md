# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
- **Runtime `|` choices** (not supported yet; needed in general, e.g. a random line of dialogue
  each time).
- **A spawner's children are its slots** (decided, user 2026-11-29; replaces `count`): each child
  is one mob, re-summoned in its own slot when it dies, keeping that child's own compile-time random
  picks. Several are written with `{% for %}` inside the spawner; mixed groups are just different
  children. No implicit loop. Shades sharing a name was the semantics working as designed (a param
  default is picked once per placed `<murk_shade>`); the example moves the `true_name` pick into the
  per-slot child (e.g. a `shade_body` component) so each shade gets its own name. Update the
  examples and probes that use `count=`.
- **Region boxes are only ~3 blocks tall** (`enter`/`leave`): e.g. the lamp room wakes the Warden
  only for players standing on its floor; a player flying through above it (creative) never
  triggers it. Consider covering the room's full height.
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
- From v3: once `??` (optional values) is merged, the std `chimney` reads `box.at(shell.mark(at) ??
  shell.mark("ridge"))` instead of testing `shell.marks(at).len()` (blocked on that work).

## Terrain v4 (after the underground work; user play-test of terrain v3)
- **Emberwick still flattens:** the cut-out is softer but still there, and buildings and the plaza
  sit on seemingly random "platforms" up to 2 blocks above the ground around them, which looks
  unnatural and is bad for pathing. Rethink with the structures' ground contact: let the ground stay,
  and have buildings meet it (plinths, steps) instead of raising pads.
- **The sea stack:** its outer half looks natural, its inner half (toward the land) is still a flat
  wall. Real stacks are undercut by waves (wider above than at the waterline, `\/` rather than `/\`).
- **Mountain → beach** looks less natural than mountain → sea (neither is great yet).
- **The treeline** still reads as one contiguous hedge, not as individual trees overlapping.

## Reactive blocks
- Blocks in reactive cases keep their initial look (warned). Needed for: the beacon and wayshrine
  lamps lighting up, gloom lifting, the Underdelve hall draining. Plan: per-chunk "diff" structure
  templates placed with `/place template` when the state flips (`docs/research/rpg-runtime.md` §4).

## Terrain

## Lamplighter example content
- **The economy** (user: you can't afford food once you've bought sword and shield; Nell's
  glowcap trades need backtracking): a few emeralds in chests along the road, small emerald
  rewards (each lit wayshrine, Hesper's lens quest), Nell's bread cheap (about 3 for 1 emerald).
- The tavern's own innkeeper (`std/rooms.rml` `common_room`, `keeper`) can't be given trades
  from a use of `<tavern>`, so the food seller is a second villager, Nell (play-test fix,
  2026-11-29). For the structures work: let `<tavern>` pass a keeper in (or `keeper={false}`).
