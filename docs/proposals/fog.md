# Proposal: fog (2026-12-08)

Status: **accepted** (user, 2026-12-08), as revised below. From the fog experiment (`experiments/fog/README.md`, results by the user;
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

## Proposal (revised with the user, 2026-12-08)

- **Params of `<area>`, not inherited properties** (user: inherited properties are for libraries): `fog: real = 0.0` and
  `dark: real = 0.0`, each 0 (clear) to 1 (heaviest). A library may offer an inherited property of its own and pass it on.
- **Reals, rounded to steps** (user: easy to interpolate). Each step is a biome, so the compiler rounds to a few steps
  (say 8); the game's blending at the edges softens them.
- **Fog and darkness independent** (user: don't couple fog to the sky), but **linked by reading the same state**, as any
  two reactive values: `<area fog={gloom / 10.0} dark={gloom / 10.0}>`. No events and no new machinery: a reactive
  attribute value already follows its state.
- **The compiler** writes one biome per (base biome, fog step, dark step) the map uses: fog start/end distance and colour
  from `fog`, sky colour and sky fog from `dark`. It paints them into the chunks it writes; when a value changes it
  repaints the area with `/fillbiome`, spread over ticks (as the experiment's gloom stages), with the chunks loaded or
  waited for.
- **A map without `fog` or `dark` gets no biome registry content and no warning.** One that uses them gets the
  experimental-settings warning in singleplayer (not on a server); `rmlc build` says so once, as a note.
- **No resource pack.**
- Not in this step: particles and time of day as assists (scripts already can), a map-wide fog by world clock.
