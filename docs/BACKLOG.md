# Backlog

Small play-test findings and queued work, for the next agent in that area. Each item says where
it came from. Remove items when they're done (the commit message says so).

## Runtime (script compiler)
- **Biscuit teleports to the wrong place** (play-test 2026-11-29): `cat.teleport_to(#pips_house)`
  puts him on the road outside Emberwick. Likely the position of `#pips_house` is taken from the
  2D layout before terrain settles sites, or from the footprint corner. A building target should
  resolve to a free spot inside it (or at its door).
- **The fen-glass reveal doesn't work** (play-test): `party.any(near:, within:, holding:)` is still
  unsupported in `murk_shade`'s `reveal`, so the statement is skipped.
- **Lighting the beacon** (play-test: "can't figure out how to light the beacon"; the bell ending
  works): check that `lighthouse.light_beacon()` → `beacon.light()` compiles (calls through a ref
  to another component's `pub fn`), and that the ending runs. The beacon's look needs reactive
  blocks (below).
- `lock_doors()`/`unlock_doors()` (needs door positions from structures v2), `cutscene`, fades.

## Checker + script compiler
- **Optional values** (decided 2026-11-29, see the LANGUAGE.md decision log "optional values"):
  `x?.method()`, reads giving optionals, `f(x?)` conditional calls, `??`, flow narrowing, and
  the error listing the three ways. Use it for `by` in `hurt`/`death` handlers.

## Structures
- From structures v2's report: round towers often get ladders; no dormers; the `hall` vs `hill`
  near-miss (STRUCTURES.md open question 2).
- From v2.1: the render colour table gives cobblestone, stone bricks and polished andesite
  nearly the same grey, so quoins and string courses barely show in renders (they do in game);
  stone walls have no mixed blocks beyond `wear`/`moss`; a wall run per upper floor (a jetty)
  has no mark.

## Reactive blocks
- Blocks in reactive cases keep their initial look (warned). Needed for: the beacon and wayshrine
  lamps lighting up, gloom lifting, the Underdelve hall draining. Plan: per-chunk "diff" structure
  templates placed with `/place template` when the state flips (`docs/research/rpg-runtime.md` §4).

## Terrain
- Underground areas (the Underdelve): 3D carving for tunnels and halls inside the mountain,
  `<area underground>` (TERRAIN.md "not done").

## Lamplighter example content
- **Food** (play-test): the player needs food beyond Pip's cookies: the tavern and Bram sell
  bread, a little food in chests along the road, maybe a starting kit.
- **The Foreman is too fast** (play-test: "I can't flee from him when I'm low"): lower his speed;
  keep him a boss otherwise (checkpoints soften deaths).
- **The Murk Warden is far too hard solo** (play-test: "absolutely wrecked me", the user switched
  to creative to finish testing). Tune for one player (less health and damage, fewer and slower
  summons), and **scale with party size**: on `wake()`, set health and summon counts from the
  number of players online, so 1–4 players all get a fair fight. Same for the Foreman. If scaling
  needs a language feature (setting a mob's health or max health at runtime), add it and use it.
