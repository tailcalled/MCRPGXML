# Proposal: `<picture>`, things that move (2026-12-03)

Status: **direction accepted** (user); the experiments in a real client worked (2026-12-04). Background:
`moving-things-audit.md`. After the road styles and the Mirefen.

## The rule

**Motion is a picture; places hold things.** What moves is only looks. Real things (blocks one can stand on,
chests, mobs, state) stand at fixed places known when the map is compiled, and appear or disappear there with
`{% if %}`, as today.

## The element

`<picture>` turns its contents into display entities (user). A script moves the whole picture, imperatively:
`show()`, `hide()`, `move(vec(x, y, z), over: 2s)`, moving along a path, perhaps turning round a hinge. The calls
wait until the movement is over.

- Its contents are blocks and builds. State, handlers, mobs, fluids and usable contents inside are errors that name
  the thing. Reactive looks inside: not at first.
- It is laid out like anything else; that is its resting place. Its path reserves nothing.
- Floating text and items may fit the same element (the survey's "displays").

**Gates, portcullises and drawbridges use it too** (user), instead of the audit's separate `box.move`: the same
markup is given once as real blocks under `{% if %}` and once in a hidden picture. std offers the finished components.

**The static airship:** the ship stands still, islands are pictures that fly in, and the real island appears at the
dock on arrival.

**Lifts:** a cabin that teleports isn't worth a feature (user, after trying it): nothing seems to move, and whoever opens the
door after pressing the button looks out at the old floor until they are suddenly at the new one. Locking the doors would only hide
that; it is a limitation of the technique. Lifts and ferries
that really move are possible, and wait for the user's judgement: stations 6 to 8 of the client experiments; how they
work: `docs/research/rpg-runtime.md`, section 6.

## Known from building the experiments

`scripts/experiments.sh` (stations and what depends on each: `experiments/client/README.md`). In 26.3 a block
display's `block_state` is the plain block name or `{id, properties}`; the old `{Name, Properties}` form only logs a
warning and summons an **invisible** display, so a test that counts entities doesn't notice.

## What the client showed (user, 2026-12-04; `experiments/client/README.md`)

- Move each display by itself, a keyframe every tick: smooth, and without the lag spike that hundreds of riders on one
  carrier cause when they spawn.
- Swaps: the real blocks first, the picture removed 2 ticks later. Likewise in the other direction.
- A hinge turns rigidly in one 90-degree turn.
- Lanterns on a picture cast no light, and it gets brighter when it docks. Acceptable (user). Idea: the compiler works out
  each block's light from the picture's own light sources and sets it as the display's `brightness`.
- Walking characters (small teleports every tick) animate properly; steps want a jump, corners a gradual turn. So
  `walk_to` along a route planned at compile time is feasible.

## Platforms that carry players (user's tests, 2026-12-04; results in `experiments/client/README.md`)

Two rounds of experiments. **Carry players, don't push them.** Everything that moves a player who stands freely has a flaw that can't be
relied away: rising floors are floaty, choppy or let one through, and a fence that moves along can be walked through, because
the game doesn't check moving solid things against players.

**What works is 9E: riding and walking.** The player rides an invisible seat, the server reads their movement keys and moves the seat about
the deck. Very smooth, nobody falls off, and it climbs, turns and has walls, since the map decides where one may walk. It needs no
registry content, so singleplayer doesn't warn. Its price: the keys take a round trip to the server (fine on a local network; sluggish over the
internet), others see one sitting, and a jump must be imitated if it is wanted at all.

**Tried, and it fails: a fence that shoves** (user, 2026-12-05: one walks right off all three variants; user's idea, 2026-12-04; station 11). A happy ghast is solid for everybody while it "keeps
still" (a timer, not whether it moves; `canBeCollidedWith`), and mobs shove who overlaps with them. A closer reading of the 26.3 client jar
showed why 9B's shulkers didn't: a mob shoves a player through the player's own `push`, so `Shulker.push` being empty doesn't matter
there, but the teams' collision rules do, and 9B's shulkers were in a team whose rule is "never". So station 11 puts a mob of each
passenger's team in every piece of the fence: happy ghasts that ride (A) or are teleported each by itself (B), and shulkers (C, to check
the reading). One mob adds 0.05 per tick, less than walking does; several add up. If such railings hold, flat rides with freely standing
players (ferries, rafts, an airship that flies level) would have been possible after all. They didn't hold: so riding (9E) it is.

So: first pictures nobody stands on (islands, gates, drawbridges); then pictures one can ride and walk about on, for ferries, lifts and
decks, by this one technique. Background: `docs/research/rpg-runtime.md` section 6.

## Open

- Paths without coordinates: the audit suggests a path that ends at an element, described in relative distances.
- Someone standing on a leaving bridge, or under an arriving one.
- What a place keeps when it disappears and comes back: left as it is (user: low priority).
