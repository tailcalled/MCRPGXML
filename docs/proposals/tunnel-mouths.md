# Proposal: a tunnel mouth is a hole in the mountain's own cliff (2026-12-08)

Status: **accepted as a trial** (user, 2026-12-08: "give it a try and see how it goes").

## What the user wanted (and v5 misread)

"A natural, unified cliff for the mountain, where the mouth was part of that cliff, as opposed to the previous scenario where
there was an extra cliff extending outwards from the mountain with the mouth embedded there" (user, 2026-12-08). v5 read the
complaint "mouths aren't pushed into the mountain face" as "push the mouth deeper", and added a rock face and wings round
each mouth (`cave::mouth_faces`); v6 gave the wings the mountain's slope. The result at the Underdelve's exit: a flat wall,
and sheer cliffs above it.

## How it works now (docs/TERRAIN.md, "Carving", "Cover")

Five mechanisms, combined by taking the highest at each column, none aware of the others:
1. **The mountain** over the underground stretch (`shape::mountain`), its foot 16 blocks before each mouth.
2. **Cover cones** (`cave::cover`): 4 blocks over every carved column, falling away at 2.2 per block (steeper than the
   mountain: sheer where they stand above it).
3. **A cutting** outside each mouth, its sides rising 1.1 per block, closing in near the mouth.
4. **A face and wings** over each mouth (`cave::mouth_faces`): 14 blocks over the road at the portal, wings forward up to 12
   blocks, fading 16-32 blocks to the sides whatever the mountain does.
5. **The portal**, a thing on the road (`tunnel_mouth` in the Lamplighter), the terrain shaped round it.

Every later fix (wings, flats, the forecourt's roof, `no_flats_at_mouths`) patches how these overlap.

## Proposal

- **One surface, the mountain's.** Where the road meets the mountain, the mountain's own shape is a **cliff**: along its foot
  line by the road it rises steeply to at least the opening plus the cover, and that cliff runs on along the flank both
  ways, easing into the ordinary slope further off.
- **Natural:** the foot line wanders (v4's straight foot was a complaint); the cliff's height varies, with ledges and some
  overhang, and scree at its foot (as the sea stacks' faces).
- **One cliff for the whole map** (user, 2026-12-08: a mouth's cliff mustn't look unlike every other cliff). The face,
  ledges, overhang, rubble and rock-where-steep come from one rule, used by the `cliffs` edge, the sea stacks and the
  underground area's mountain alike.
- **Not a feature round the mouth:** the underground area's mountain ends in that cliff along its **whole foot line**,
  from the strip's one edge to the other ("the range ends in a cliff here"); the extra steepness is that cliff's
  ordinary height.
- **Layout decides the mouth, the terrain follows it** (user: layout dependency). Layout places the portal, as now (the
  area's first thing along the road, its back in the rock); the terrain lays the cliff's foot line **through the
  portal's plane** where it crosses the road, and lets it wander elsewhere. Same order as today, where the foot is put 16
  blocks before the mouth; no terrain decision feeds back into layout. "Follows" means the noise is fitted to the layout's
  fixed points, as the terrain already does for roads and sites: the foot line's noise offset is pinned to zero at the
  portal and wanders freely further off; the cliff's height noise is held to at least the opening plus cover near the road.
  The pins blend over a wide enough stretch, and the noise's own range includes the needed height, so a pin rarely pulls
  hard (a hard pull shows as a kink: judge in the renders). Never the other way: layout doesn't place the mouth where the
  noise happens to make a cliff.
- **The road reaches the foot at the land's level**, with **little or no cutting** (user: cutting the road into the slope
  risks looking unnatural); where the land rises toward the cliff the road follows it by its ordinary slope rules.
- **Cover** (rock over every carved column) is a condition on the mountain's height, met by the mountain itself, never by
  separate shapes.
- **Removed:** the cover cones, the cutting, the face and wings, and the fixes for their overlaps.
- **To watch:** a tunnel entered just past the foot needs the cliff high right there: the cliff's height rule, not a shape
  of its own.

## Before building

Renders of both Underdelve mouths today (seed 42, several angles, close), and of the mountain's flank either side, so the
change can be judged against them.

## Revision after the trial (user, 2026-12-08)

The trial (v9, docs/reports/current/2026-12-08-tunnel-mouths.md) made a cliff with the mouth in it, but the mountain behind
became a flat grassy plateau, unlike the far terrain's mountains, and the `cliffs` edge got new crags on every map so that
it would match. "One cliff rule" rested on a wrong assumption: the far mountains have no cliffs, only steep slopes with
rock where steep. Decided instead:
- **The mountain over the tunnel is the far mountains' kind** (`shape::mountain`: crests, rock where steep), as in v8.
- **Its foot rises faster near the mouth**, like the steepest parts of the far mountains, until there is rock enough over
  the opening: the same kind of slope, steeper there; not a different shape.
- **Kept from the trial:** the foot line through the portal's plane, no cutting, the road at the land's level, no cones,
  face or wings.
- **Dropped:** the plateau, the crags on the `cliffs` edge (M.18), and the test exemptions they needed (M.19).

## Second revision (user, 2026-12-08, after walking the revision in the game; "massive progress")

O.1 The foot line is pinned 1-2 blocks in front of the portal's front face, so the portal is set 0-2 blocks into the
rock (it stood 1 block out, with a roof-shaped ridge over it). O.2 The tunnel's mountain keeps the far mountains' full
height: no easing down to the coast over the tunnel's stretch (N.7). O.3 The tunnel cuts through the edge's range: the
edge's mountains continue across the tunnel's stretch, raised where cover needs it, instead of a mountain of its own (at
the exit the range ended before the mouth, leaving a hill). O.4 The steeper foot near a mouth gets the mountain's full
detail and rock (it read too smooth). O.5 The facade over an opening shrinks to what the mountain's own slope doesn't
cover: a few ragged blocks, not a wall (N.5). O.6 The road is level only through the portal and a few blocks before it
(`MOUTH_LEVEL` was 12 since v4); beyond, the road's relief and the land meet it, and a forecourt follows the ground.
