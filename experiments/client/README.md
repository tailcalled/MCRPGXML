# Client experiments: how vanilla effects look

## Results (user, 2026-12-04)

| Station | Result |
|---|---|
| 1 island flies in | A: smooth, but a lag spike when the island spawns. **D (each piece moved by itself, a keyframe every tick): smooth and no spike.** The others weren't tried |
| 2 picture into blocks | A: flickers briefly as the picture goes. **B (picture removed 2 ticks after the blocks appear): fine**, only subtle colour changes. E (night): the lantern on the picture doesn't shine, so it gets brighter on docking; acceptable |
| 3 gate | A: fine going up, a slight flicker when the bars are placed on the way down |
| 4 drawbridge | A (one 90-degree turn) and B (3 degrees a tick): fine. C (each plank by itself): wrong, as expected |
| 5 walking | **Good, the legs clearly walk.** The step looks a bit off (animate a jump), the sharp corner unnatural (a matter of the route) |
| 6 cabin lift | As poor as a teleport can be expected to be. Not worth a feature; a map can script it. Wanted: a lift that really moves |

A server can tell that a block or an entity is where it should be. It can't tell whether a moving
picture is smooth, or whether you notice being moved. This world is for looking at that in a real
Minecraft 26.3 client, before we build `<picture>` (`docs/proposals/pictures.md`; the thinking behind
it is in `docs/proposals/moving-things-audit.md`).

```sh
scripts/experiments.sh          # makes the world, runs the server; connect to localhost, "stop" ends it
experiments/client/check.sh     # for us: pushes every button on a scratch server and checks what can be checked
```

The world is made anew every time and nothing done in it is kept. Each station has a board that says
what to do and what to watch for. The server runs in `out/experiments/server`, so the play world in
`server/` isn't touched, but it uses the same port: stop a play session first.

| File | What it is |
|---|---|
| `make_world.py` | writes the world folder: a datapack that builds the stations, and the server's settings |
| `check.sh` | the test (the checks themselves are in `make_world.py`, beside what they check) |

Words: a **tick** is 1/20 second, the server's step. A **display** is a block display entity: the
look of one block, without anything solid. A **keyframe** is one move by the server; the client draws
the way from one to the next.

**Please write what you saw under "Result"**, with the letter of the variant, or tell Claude. Also
useful once: your frame rate with nothing going on, and your render distance.

Result (frame rate at rest, render distance):

## 1. An island flies in

557 displays (an island of 751 blocks, without those nobody can see) fly 120 blocks in 20 seconds
and stop in front of you.

| | moved every tick | every 5 ticks | every 20 ticks |
|---|---|---|---|
| all ride on one carrier | A | B | C |
| each moved by itself | D | E | F |

**What we want to know.** Is it smooth at all? Does a keyframe per second do, or are the joints
visible? Do riders lag behind, or do gaps open between blocks? What does it cost in frames? How bad
is it that the island pops up 150 blocks away (displays aren't sent further than 160)?

**What depends on it.** Whether `<picture>` can do islands at all; how it moves things (one carrier is
one command per keyframe, the other way over 500); how curved a path can be (a curve needs short
keyframes); how many displays we allow before the compiler warns; whether an arrival needs something
to hide it at first (a cloud, a fog bank).

**Result:**

## 2. The picture turns into blocks

The same island comes in from 40 blocks away and is replaced by real blocks.

| | picture goes with the blocks' arrival | 2 ticks later | 5 ticks later |
|---|---|---|---|
| by day | A | B | C |
| by night, with a lantern | D | E | F |

**What we want to know.** Which overlap shows neither a gap nor a flicker. How visible the jump in
light is (a display is lit as a whole by where the carrier is, and a lantern in a picture lights
nothing), and the jump in colour (grass and leaves take their colour from the biome only as blocks).
Grass and flowers stand a little off the middle of their block, each its own way; in a picture they
may not.

**What depends on it.** The overlap that `<picture>` and std's parts use. Whether pictures need a
brightness worked out for each piece, whether arrivals need a cover, and whether `<picture>` should
warn about things whose colour changes.

**Result:**

## 3. A gate

A portcullis of 5x5 iron bars slides up into the wall in 2 seconds, and down again. One keyframe: the
client draws all of it.

- A: picture and bars change places in the same tick.
- B: both are there for 2 ticks, at both ends.

**What we want to know.** Whether one can see the hand-over from close by, and which way hides it
better; whether a single long keyframe is even.

**What depends on it.** The overlap for small things seen from near, and whether std's gates and
portcullises can be pictures.

**Result:**

## 4. A drawbridge on a hinge

5x5 planks turn by 90 degrees about one edge in 1.5 seconds.

- A: all displays stand on the hinge and are turned, with one keyframe.
- B: the same with a keyframe every tick, 3 degrees each. (A turn is sent in steps of 1.4 degrees, so
  this may be uneven.)
- C: the other technique: each display's offset and tilt change by themselves. Each plank then takes
  the straight way instead of the arc, so the board should shrink in the middle.

**What we want to know.** Whether A (or B) stays one stiff board, in step, and whether the real planks
fit where it ends.

**What depends on it.** Whether `<picture>` gets a turn about a hinge, how it is done, and std's
drawbridge.

**Result:**

## 5. Someone walks

A villager without a mind of its own (`NoAI`) and a mannequin are moved a little every tick, along
7 blocks, a sharp corner, 3 blocks, a curve and 3 blocks, up one step on the way.

- A: 0.1 blocks per tick, B: 0.2, C: 0.3.

**What we want to know.** Whether their legs move, and look right at which speed; whether head and
body turn naturally at once (the corner) or bit by bit (the curve); what a step looks like (the feet
go up on the last half block before it).

**What depends on it.** `walk_to` for characters, and cutscenes: today `walk_to` teleports. Which
entity to use, which speeds to allow, and whether paths must be rounded.

**Result:**

## 6. The cabin lift

Two cabins, the same block for block, 12 blocks above each other. The button shuts the door; 2 seconds
later everyone inside is moved by exactly 12 blocks and keeps looking where they look; 2 seconds
later the door opens.

- A: with the noise of a lift, B: silent.

**What we want to know.** Whether one notices the moment.

**What depends on it.** Whether a lift can be this (real blocks, nothing that moves), instead of a ride
on something that moves, which would be much more work and looks worse. And whether
`player.teleport_to` needs a form that moves people by an exact distance.

**Result:**
