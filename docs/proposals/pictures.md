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

## Platforms that carry players (user, 2026-12-04; stations 6 to 8)

The lifts tried so far were all rejected. Pushing players along on an invisible ghast (7A, 8E, 8F) was **acceptable**: the view
bobs as if one were walking, and the user wonders how robust it is, which nobody has tested. Seats are very smooth and fit cinematics.

**Solid pictures are still open, and probably worth having** (user), at least if singleplayer's "experimental settings" warning can be
avoided. It comes from the home-made enchantment that does the pushing: any datapack with registry content causes it.
A second round (stations 9 and 10) is built and **waits for the user**: there are two pushes without one, and a platform whose
passengers ride but can walk about. How they work, what fails, and how well they hold: `docs/research/rpg-runtime.md` section 6.

## Open

- Paths without coordinates: the audit suggests a path that ends at an element, described in relative distances.
- Someone standing on a leaving bridge, or under an arriving one.
- What a place keeps when it disappears and comes back: left as it is (user: low priority).
