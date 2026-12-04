# Proposal: `<picture>`, things that move (2026-12-03)

Status: **direction accepted** (user), waiting for the experiments in a real client. Background:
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

**Lifts:** an enclosed cabin that teleports the players in it (needs `teleport_to` for players).

## Known from building the experiments

`scripts/experiments.sh` (stations and what depends on each: `experiments/client/README.md`). In 26.3 a block
display's `block_state` is the plain block name or `{id, properties}`; the old `{Name, Properties}` form only logs a
warning and summons an **invisible** display, so a test that counts entities doesn't notice.

## Open

- Paths without coordinates: the audit suggests a path that ends at an element, described in relative distances.
- The swap between picture and blocks (a flicker, a jump in light or grass colour), how many display entities are
  fine, and how an island first comes into view (at most 160 blocks away): the experiments.
- Someone standing on a leaving bridge, or under an arriving one.
- What a place keeps when it disappears and comes back: left as it is (user: low priority).
