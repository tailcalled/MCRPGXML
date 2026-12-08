# Proposal: fog (2026-12-08)

Status: **draft for the user.** From the fog experiment (`experiments/fog/README.md`, results by the user;
`docs/reports/done/2026-12-08-fog.md`). The Lamplighter's premise needs fog that follows the gloom.

## What the experiment settled

- **Biome fog works** (user: "works great"): a datapack biome sets fog start and end distance, fog colour, and sky to
  match; `/fillbiome` repaints an area between fog biomes while the server runs; clients see it without relogging; it
  blends over about 20 blocks at the edges. Driven by a score, it thickens in stages (about 4 s to repaint the Mirefen
  and its road, worst tick about 31 ms).
- **Its price:** the biomes are registry content, so opening the world in **singleplayer** shows the experimental-settings
  warning, every time; joining a **server** shows nothing. Acceptable "as long as not all maps need it" (user).
- **No resource pack** (user, 2026-12-08: the pack prompt counts against it, and textures weren't important). So no veils,
  no hidden boss bar.
- Assists: dusk or night; maybe tuned dust particles. Out: blindness, darkness, freezing, pale_garden, veils, sheets,
  rain and thunder. The boss-bar fog (no registry content) would show a visible bar without a resource pack: not a
  fallback after all.

## Proposal

- **An inherited property `fog`** on areas (and anything that is a region), a `Fog` enum:
  `none light medium heavy murk` (names and strengths from the experiment: light 16–96, medium 8–48, heavy 2–24, murk a
  green-grey 4–32). Inherited like any property, so a whole region shares it. It may follow state
  (`fog={if lit { Fog.light } else { Fog.heavy }}`), as any reactive value.
- **The compiler** writes one fog biome per (base biome, fog level) the map uses, and paints them into the chunks it
  writes; a reactive `fog` repaints the area's chunks with `/fillbiome` when its value changes (spread over ticks, as
  the experiment's gloom stages did; force-loaded or waiting for the chunks).
- **A map without `fog` gets no biome registry content and no warning.** One that uses it gets the warning in
  singleplayer; `rmlc build` says so once, as a note.
- **Not in this step:** particles and time of day as fog assists (they are scripts already), a map-wide fog by world
  clock (registry content too; per area covers the need).

## Open questions

1. A fixed set of levels (the enum), or numbers (`fog_start`, `fog_end`, `fog_colour`)? The enum is one obvious way; the
   numbers are more freedom.
2. Should the area's sky darken with the fog (the experiment set sky colour and sky fog to match)? I'd say yes, by level.
