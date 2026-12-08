# Fog experiments: which vanilla mechanics can give the Lamplighter a realistic fog?

The Last Lamplighter's premise is a living fog, the Murk. This is a copy of the play world (seed 42,
as last played) with a datapack of switchable fog options and a small resource pack, for judging in
a real 26.4 client. A server can tell whether a command worked; only the client shows what it looks
like.

## Results (for the user)

Please write good / acceptable / bad, and a word on why, or tell Claude.

| ID | Option | Result |
|---|---|---|
| G.1 | `blindness` / `blindness_amp` | |
| G.2 | `darkness` | |
| G.3 | particles: `ash`, `smoke`, `cloud`, `spore`, `dust`, `mix` | |
| G.4 | mood: `dusk`, `night`, `rain`, `thunder` | |
| G.5 | biome fog: `biome_light`, `biome_medium`, `biome_heavy`, `biome_murk` | |
| G.5b | `pale_garden` (no registry content) | |
| G.5c | gloom stages: `gloom`, `gloom/up`, `gloom/down`, `gloom_ramp` | |
| G.5d | gloom clock (map-wide): `clock`, `clock_heavy`, `clock_ramp` | |
| G.7 | veils: `veil_1` .. `veil_4`, `veil_offhand` | |
| G.8 | `pumpkin` | |
| G.9 | `freezing`, `freezing_safe` | |
| G.10 | sheets: `sheets_grid`, `sheets_follow`, `sheets_glass` | |
| G.11 | boss-bar fog: `bossbar`, `bossbar_dark` | |
| G.12 | combos: `combo_mire`, `combo_gloom`, `combo_bossbar` | |

Also useful: how the biome fog's **border** looks when walking in (`fog:go/edge`), whether a switch
of `#gloom` shows at once, and whether the gloom wipe stutters.

## How to try it

```sh
experiments/fog/run.sh start      # first time: copies server/play_world; then starts in the background
experiments/fog/run.sh stop       # stops it
experiments/fog/run.sh cmd 'say hi'   # a console command
experiments/fog/run.sh start --fresh  # throw the copy away and copy server/play_world again
```

1. Connect to **`localhost:25570`** (Multiplayer, Direct Connection). Accept the resource pack when
   asked (needed for G.7, G.8 and an invisible boss bar in G.11).
2. You are an operator (copied from the play server's `ops.json`); the options are `/function`s.
3. You get a book, "Fog". Click a name to switch it on, `[x]` to switch that group off, `ALL OFF` for
   everything. Without the book: `/function fog:help` (and `/function fog:book` gives it again).
4. Places: `/function fog:go/road` (the road, looking east into the Mirefen), `fog:go/edge` (just
   outside the fog zone), `fog:go/mirefen`, `fog:go/spawn`. `/gamemode creative` lets you fly.

The world runs in `out/fog/` (its own folder, port 25570, lock `out/fog/fog.lock`); the resource pack
is served by `python3 -m http.server` on `127.0.0.1:8765`. The play server (`scripts/play.sh`,
port 25565) can run beside it. The world copy keeps what you do in it until `start --fresh`.

Note: the Lamplighter's own functions `sys/items/restore_player` and `static/quest/on.join` fail to
load on 26.4 (`minecraft:intentionally_empty` is no longer a sound event); the map was compiled for
26.3. That is not part of the fog experiment, but the quest journal may be missing on joining.

## The options

Every option is `/function fog:option/<name>`; its group is switched off with
`/function fog:stop/<group>`; `/function fog:off` switches everything off. None needs a restart.
"Score-driven" says how a map would drive it from a gloom score.

### G.1 Blindness (`blindness`, `blindness_amp`; stop: `stop/blindness`)
Black fog about 5 blocks away (client code: `BlindnessFogEnvironment`, end 5 blocks, fades over the
last second). The amplifier is not read by the fog code; `blindness_amp` (amplifier 4) is there to
confirm it looks the same. Black, not grey, and the HUD shows the effect icon.
Server verified: the functions load. Client: everything. Score-driven: `effect give/clear` when the
score crosses a level; no in-between strengths.

### G.2 Darkness (`darkness`; stop: `stop/darkness`)
The Warden's effect: fog ends at 15 blocks and the light pulses darker. Same notes as G.1.

### G.3 Particles (`particles_ash|smoke|cloud|spore|dust|mix`; stop: `stop/particles`)
Every tick, round each player (about 10 blocks either way): white ash (60 a tick), campfire smoke
lying low (2), cloud puffs (4), spore-blossom motes (60), big grey dust (25), or ash and clouds.
Particles reach players within 32 blocks. Server verified: the commands load and run. Client:
the look, and the frame rate. Score-driven: the count (a macro, or one line per level).

### G.4 Mood (`dusk`, `night`, `rain`, `thunder`; stop: `stop/mood`)
Time of day and weather. At night the fog colour of every option darkens too (the day timeline
multiplies it). Rain pulls the client's normal fog in a little under open sky. Map-wide.
Server verified: `time set`, `weather` work; `stop/mood` puts the time back.

### G.5 Biome fog (`biome_light`, `biome_medium`, `biome_heavy`, `biome_murk`; stop: `stop/biome`)
**This is the real fog**: biomes defined in the datapack set `fog_start_distance`,
`fog_end_distance`, `fog_color`, and the sky colour and sky/cloud fog distance to match.
`/fillbiome` paints them over two zones: the Mirefen (x 240..431, z -48..127, was swamp) and the road
before it (x 176..239, z 16..111, was plains), y 40..127. Each zone only replaces its own base biome
and our fog biomes, so `stop/biome` restores exactly what was there.
Levels (start-end blocks): light 16-96, medium 8-48, heavy 2-24, murk 4-32 (green-grey).
- **Registry content, so a warning in singleplayer** (see below). Joining this server shows none.
- The client gets the change at once (the server sends the new biomes of the changed chunks).
- The fog blends at the borders: the client averages biomes over 6x6x6 cells of 4 blocks round the
  camera, so the change spreads over about 20 blocks, horizontally and vertically.
- Cost: `fillbiome` costs the server about 6 ms per chunk; the two zones (157 chunks) at once stall it
  for about 0.9 s. These four options switch at once to show that; the gloom stages (G.5c) wipe instead.
- The zones are force-loaded (fillbiome fails on unloaded chunks). `max_block_modifications` is
  raised to 4,000,000 (a zone is ~3 million positions; the default is 32,768).
Server verified: the biomes load, `fillbiome` fills and restores (`execute if biome` before and
after), timings with `/tick query`. Client: everything visual.

### G.5b Pale garden (`pale_garden`; stop: `stop/biome`)
The vanilla `pale_garden` biome over the same zones: grey sky, brownish fog colour, pale grass, no
music, but the **normal fog distance**. No registry content, no warning. For comparison with G.5.

### G.5c Gloom stages (`gloom`, `gloom/up`, `gloom/down`, `gloom_ramp`; stop: `stop/biome`)
Five fog biomes, gloom 1 (40-160 blocks) to gloom 5 (2-18), driven by the score `#gloom fog.gloom`
(0..5): `/scoreboard players set #gloom fog.gloom 4` and the zones follow. A change repaints the zones
as a **wipe**, 2 chunks a tick from west to east (about 4 seconds for both zones; the server's worst
tick stayed at ~31 ms). `gloom_ramp` goes 0 -> 5 -> 0, a stage every 3 seconds.
Score-driven: this is it. Per area: one zone (box) per area, each with its own score.

### G.5d Gloom clock (`clock`, `clock_heavy`, `clock_ramp`; stop: `stop/clock`)
Map-wide fog with no fillbiome: a world clock of our own (`fog:gloom`) and a timeline on it, added
to the overworld. The clock's time is the gloom: `time of fog:gloom set 500`. 0 changes nothing,
500 is fog ending at 56 blocks in grey, 1000 ends at 16. The client interpolates the timeline, so
any value between is possible, and `clock_ramp` eases 0 -> 1000 -> 0 (10 a tick) with no server cost.
Score-driven: `#clock_target fog.gloom` (0..1000); the pack moves the clock towards it.
Registry content too (a world clock and a timeline). Not per area by itself. It combines with the
biome fog: the timeline layer comes after the biome's and takes the nearer fog (`minimum`).
Server verified: the clock exists and follows the score (`time of fog:gloom query time`). Client:
whether the overworld really shows it.

### G.7 Veils (`veil_1` .. `veil_4`, `veil_offhand`; stop: `stop/veil`)
An item with `equippable` and a `camera_overlay` of our own: a white vignette drawn by
`make_pack.py`, light (1) to heavy (4), stretched over the screen. Needs the resource pack. It is a
screen overlay, not depth: near and far are covered alike.
- On the head (a paper item with an empty model, so nothing shows on you). **If you wear a helmet**,
  the head option does nothing and says so; the map would have to take the helmet off and keep it.
- `veil_offhand`: the client draws the overlay of *any* equipped item whose `equippable` slot
  matches where it is, so the same item works from the off hand and leaves the helmet alone (it then
  blocks the off hand).
Score-driven: swap the item for the veil of the level (`item replace`), or remove it.
Server verified: the items are valid and go into the slots. Client: the look.

### G.8 Pumpkin (`pumpkin`; stop: `stop/veil`)
A carved pumpkin on the head; the resource pack replaces the pumpkin blur with a grey haze. The same
mechanism as G.7, but others see the pumpkin on your head and every pumpkin changes.

### G.9 Freezing (`freezing`, `freezing_safe`; stop: `stop/freezing`)
The 26.4 `freezing` effect adds frozen ticks, so the powder-snow frost creeps in from the screen's rim
(full after 7 s). **It hurts** once fully frozen (tested on a villager: 20 -> 12.5 health in 13 s);
`freezing_safe` adds Resistance V, which stopped the damage. Leather armour makes you immune to
freezing (and so to the overlay). Score-driven: on/off only; the frost always grows to full.

### G.10 Fog sheets (`sheets_grid`, `sheets_follow`, `sheets_glass`; stop: `stop/sheets`)
No resource pack: text displays with an empty text and a translucent white background, scaled up.
- `sheets_grid`: 182 camera-facing sheets (15 x 6 blocks) every 14 blocks over the Mirefen.
- `sheets_follow`: three sheets kept 7, 14, 21 blocks in front of the first player. Solo only.
- `sheets_glass`: four walls of white stained glass (block displays) across the road at x 206..230.
Server verified: the entities are summoned and removed. Client: their size and look are unverified
(sizes are computed, not seen).

### G.11 Boss-bar fog (`bossbar`, `bossbar_dark`; stop: `stop/bossbar`)
Found in the client code: a boss bar with the flag `CreateWorldFog` (the Ender Dragon's) makes the
client draw fog from 10 to 96 blocks; `DarkenScreen` (the Wither's) darkens the sky. No command sets
the flag, but a custom boss bar keeps it in the world (`data/minecraft/custom_boss_events.dat`), so
`make_pack.py` writes two bars there. Then `/bossbar set fog:wall players @a` switches the fog per
player. **No registry content, no warning.** The bar would show at the top of the screen; it is
white with an empty name, and the resource pack makes white bars invisible. Fixed distances (10-96),
the normal fog colour (works with G.5b's colour).
Server verified: the bars exist with the flag and switch visible/hidden. Client: the look.

### G.12 Combinations
`combo_mire` (murk biome, spores, rain), `combo_gloom` (gloom 3, ash, veil 1), `combo_bossbar` (boss
bar, pale garden, clouds: all without registry content). Switch off with `fog:off`.

## The experimental-settings warning (G.5, G.5c, G.5d)

Found in the 26.4 jar (server `ResourceManagerRegistryLoadTask`, `LevelStorageSource`; client
`WorldOpenFlows`):
- Every registry entry (a biome, a dimension type, a world clock, a timeline...) loaded from a pack
  that is not a built-in "known pack" is marked *experimental*. Datapacks in a world folder never are
  known packs (`FolderRepositorySource` gives them none), and nothing in `pack.mcmeta` or `level.dat`
  changes that. The mark is worked out on every load, not stored.
- **Singleplayer:** opening the world shows the "experimental settings" backup question each time
  (the same screen as for worlds with customised settings). Clicking through works. Nothing avoids it
  short of removing the registry content.
- **Dedicated server:** the server only puts the mark in crash reports. A joining client gets the
  registries over the network and runs none of that check, so **no warning**. (The server log of this
  run shows none.)
- Only the biomes need to be registry content: the overworld keeps its vanilla dimension. Functions,
  tags, boss bars, and resource packs are not registry content.

## Files

| File | What it is |
|---|---|
| `run.sh` | copies the world, writes the packs, runs the servers |
| `make_pack.py` | generates the biomes, zones, wipe, clock and timeline, sheet grid, book, the boss bars in the world, and the resource pack (textures drawn here) |
| `datapack/` | the hand-written functions (`fog:option/*`, `fog:stop/*`, ...) |
| `nbt.py` | reads and writes the small NBT file for the boss bars |

## Results (user, 2026-12-08, in a 26.4 client)

| Option | Result |
|---|---|
| blindness / blindness x4 | too extreme; the amplifier makes no difference |
| darkness | its colour oscillation is probably unacceptable |
| particles | promising but not there: ash, smoke, cloud too mild; spore themed wrong; dust might work but sketchy; ash+cloud too weak |
| dusk, night | relevant as assists, not carrying the effect alone |
| rain, thunder | not fog-like |
| **biome fog** | **works great** |
| pale_garden | only recolours, no real fog |
| gloom stages / clock | dynamic biome fog (as intended) |
| veils | don't really work (maybe the texture's shape) |
| freezing | freezing, not fog; the hurt effect shows even in the safe version |
| boss-bar fog | similar to biome fog; `bossbar_dark` irrelevant |
| sheets | too weird and obvious; glass walls show nothing |

**Verdict:** biome fog (registry content: a warning in singleplayer only) driven by a gloom score; boss-bar fog as the fallback
without registry content (map-wide, fixed distances); dusk/night and maybe tuned dust particles as assists.
