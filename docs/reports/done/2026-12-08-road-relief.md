The road now rises and falls with the land in areas where nothing holds it at a level. At seed 42 Emberwick's road goes from dead flat to rolling between y 63 and 67. The orchard road, the Mirefen, the Underdelve and Gull's Tooth still look the same at seed 42: the orchard's land is nearly flat there, and the other three are held on purpose. All checks pass: full `cargo test`, clippy, fmt, the seed sweep (0–19 and 42) and the Lamplighter smoke test. Committed as 9ef3ee8 on `worktree-agent-ac4e8b781be8f28c8`; nothing outside the corridor and near-relief code was touched (no mountain or cave code).

**D.1 The change** (`src/terrain/shape.rs`, `src/terrain/profile.rs`)
- `profile::held` (new) lists the route points a landform holds at a level: a crossed hill's or mountain's top, shallows, a marsh's or shore's water level, a deck over a lake and its shore.
- `shape::free_road` (new) gives each route point a value from 0 (held) to 1 (free). Tunnels plus their level stretch at each mouth (`MOUTH_LEVEL`) also count as held. The value eases to 1 over 16 points away from anything held.
- Where the road is free:
  - `near_relief` is no longer calmed at the road.
  - The detail noise keeps its full strength there.
  - The corridor target is the first pass's level plus the near land's relief, so the second pass has relief to follow.
- Where the road is held, nothing changed. Hills beside the road still set no level (v7's rule stands).

**D.2 Level where something meets the road**
- Once the road had steps, two tests failed: an access road started on a slab row (`access_roads_are_walkable`, in the Lamplighter and widths tests).
- Fix: the second pass now takes level stretches. The road is kept level through any site its centre line crosses (gate, portal, the wrecked cart) and where an access road leaves it (±3 points). The level is the ground's mean there, within what the landforms allow.
- I first also calmed the land around these stretches. That flattened Emberwick's knoll at the village junction, so I dropped it: the road is now level on top of the knoll there.

**D.3 The test:** `the_road_follows_the_relief_of_a_plain_area` in `src/terrain/tests.rs`.
- One 240-block plains area, seeds 0–2, leaving out 24 points at each end.
- The road must change height at least half as often as the land 10 blocks either side of it (smoothed along the road the same way the road's wish is).
- The road must stay within 2 blocks of the land under it.
- New code: road 3.3 changes per 100 blocks, land 4.7, so it passes. Today's code: road 0.0, land 1.2, so it fails (I checked by swapping the old `shape.rs` and `profile.rs` back in).

**D.4 Numbers, Lamplighter seed 42** (height changes per 100 blocks / range in blocks)

| area | before | after |
|---|---|---|
| Emberwick | 0.0 / 0 | 8.9 / 4 (y 63–67, longest flat run 158 → 24) |
| orchard road | 1.6 / 1 | 1.6 / 1 |
| Mirefen | 0 / 0 | 0 / 0 |
| Underdelve | 3.9 / 2 | 3.9 / 2 |
| Gull's Tooth | 1.6 / 2 | 1.6 / 2 |

- The orchard road doesn't change at this seed because the near land's relief along it is only −0.2 to −0.8 blocks, and the wrecked cart holds its end level.
- The Mirefen, Underdelve and Gull's Tooth are held: the marsh's level, the tunnel, and the shore's level.

Seed sweep (0–19 and 42): all 21 build, before and after. Changes per 100 blocks / mean range:
- Emberwick: 0.0 / 0 → 5.2 / 2.7 (largest range 4).
- Orchard road: 2.5 / 1.5 → 5.2 / 2.0 (largest range 5).
- Other areas: unchanged.

**D.5 Pictures.** Each has before/after obliques from SE and NW, then side views of the road's centre column.
- `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/rr-emberwick.png`
- `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/rr-orchard.png`
- `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/rr-gulls-tooth.png`
- Full render sets: `.../scratchpad/rd/render-base/` and `.../scratchpad/rd/render-v5/`.

**D.6 Other checks**
- The street and walk tests are included in the full suite, which passes.
- The tiny map's golden datapack (`tests/golden/tiny_datapack.txt`) changed. I checked the diff: only y coordinates moved, by one block (66→67, 70→71), where the ground moved. I updated it with `UPDATE_GOLDEN=1`.
- `docs/TERRAIN.md` has a new v9 section, and the profile module comment is updated.

**D.7 What still looks weak**
- **The shore holds Gull's Tooth flat.** Your brief listed the shore's level as a soft hold; it holds the whole area at ordinary land level. So Gull's Tooth stays as flat as before, and the user may still read it as a pancake.
- **The relief is gentle.** It comes only from `near_relief` × (0.5 + roughness), about ±3 blocks at the road. In a plain stretch where the noise happens to be calm (the orchard at seed 42) the road stays almost flat.
- **Relief fades in slowly.** It takes 16 route points after every held stretch, so the first part of an area next to a marsh or tunnel stays level.

**D.8 Honest judgement.** In Emberwick it reads as a road following the land, not a roller-coaster: changes of one block, spaced 5 to 20 points apart, a low crest at the junction and soft dips, with the shoulders meeting the land. I saw nothing sitting badly against buildings, the gate, the village street, the decks or the tunnel mouths: those stretches are held or level and their renders are unchanged. The improvement is real but modest. Inside areas the road is now rolling rather than flat wherever the land rolls, but only Emberwick shows it at seed 42.

## Main session's review
- **D.9 (fine)** No seed- or map-tuned values: one constant (`FREE_EASE`, how far relief takes to fade in after a held
  stretch), a test over three seeds whose threshold comes from the land's own relief, and the golden's diff read before
  updating it (only y coordinates moved by one block).
- **D.10 (note)** D.2 keeps the road level through anything its centre line crosses and ±3 points round access roads. A
  general rule, but it means a long row of things on the road (a market street) would flatten it again; fine for now.

**User (2026-12-08):** "the non-flat road look great".
