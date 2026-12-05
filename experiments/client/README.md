# Client experiments: how vanilla effects look

## Results (user, 2026-12-04)

| Station | Result |
|---|---|
| 1 island flies in | A: smooth, but a lag spike when the island spawns. **D (each piece moved by itself, a keyframe every tick): smooth and no spike.** The others weren't tried |
| 2 picture into blocks | A: flickers briefly as the picture goes. **B (picture removed 2 ticks after the blocks appear): fine**, only subtle colour changes. E (night): the lantern on the picture doesn't shine, so it gets brighter on docking; acceptable |
| 3 gate | A: fine going up, a slight flicker when the bars are placed on the way down |
| 4 drawbridge | A (one 90-degree turn) and B (3 degrees a tick): fine. C (each plank by itself): wrong, as expected |
| 5 walking | **Good, the legs clearly walk.** The step looks a bit off (animate a jump), the sharp corner unnatural (a matter of the route) |
| cabin lift (gone) | As poor as a teleport can be expected to be. Not worth a feature; a map can script it. Wanted: a lift that really moves |
| 6 lifts that move (gone) | All rejected: floaty (levitation), claustrophobic (gravity and a ceiling), falls through (shulkers), loud and choppy (pistons) |
| 7 and 8 ferries, ghasts (gone) | Being pushed along on a ghast: **acceptable**, though the view bobs. Seats: very smooth. Ghasts by themselves: no |
| 9 ferries, 10 going up | Riding and walking (9E) works; the others have flaws. See "Results of the second round" |
| 11 a fence that shoves | Fails: one walks right off, on all three (2026-12-05) |

A server can tell that a block or an entity is where it should be. It can't tell whether a moving
picture is smooth, or whether you notice being moved. This world is for looking at that in a real
Minecraft 26.3 client, before we build `<picture>` (`docs/proposals/pictures.md`; the thinking behind
it is in `docs/proposals/moving-things-audit.md`).

```sh
scripts/experiments.sh          # makes the world, runs the server; connect to localhost, "stop" ends it
experiments/client/check.sh     # for us: pushes every button on a scratch server and checks what can be checked
```

The world is made anew every time and nothing done in it is kept. Each station has a board that says
what to do and what to watch for. The new station, 11, comes first: three variants, about five minutes. The server runs in `out/experiments/server`, so the play world in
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

## 9. Ferries without the warning

A platform of 3x3 planks, with a button at each end. The whole pack has no registry content any more, so
singleplayer opens the world without "Experimental Settings" (how to see that: below).

| | route | what moves you |
|---|---|---|
| A | 16 blocks straight, 9 s | an invisible camel shoves you, as mobs do that one bumps into. Your own game works that out |
| B | the same, with a fence that goes along | the same |
| C | a corner, 22 blocks, 4 blocks **down** on the way there and **up** on the way back | the same; on the way up also your gravity, turned round for a while |
| D | as A | explosions that push you by a chosen amount, 1000 blocks away from everything |
| E | a corner, 4 blocks **up** on the way there and down on the way back | nothing: you ride an invisible seat. The server reads your keys and moves the seat about on the platform |

**What to try.** Standing still; walking, sprinting, sneaking, jumping; getting on late and off early; leaning on
B's fence at the front, the back and a side; two people on one platform (they can't push each other); someone
on the bank while it leaves.

**What we want to know.**
- A: does the shoving feel even? Do you keep your place, and drift back to it after a jump? Can you click everything as usual?
- B: does a fence that moves shake you, or let you through?
- C: do you fall through at the start or the end of the climb? How odd is walking on the way up (it is slow there)?
- D: does your view ever flash? Is there anything to hear? It should be like A. It only works with a fast connection
  (20 ms there and back still worked in a test, 40 ms didn't); singleplayer and localhost are fine.
- E: how late does it follow your keys? Is it good enough to walk by? Does it bother you that others see you sit?
- Is the bobbing in A to D bearable, and gone in E?

**What depends on it.** Which technique a solid picture uses, if there is one: A's (real walking, limits on
going up) or E's (any way it likes, but the walking is made up).

**Result:**

| | Result |
|---|---|
| A | walked right off |
| B | walked right off |
| C | walked right off |

(user, 2026-12-05) No railing of mobs holds a player who walks, whatever the mob: rides with players standing freely are out,
and 9E (riding a seat) is the way.
| D | |
| E | |

## 10. Going up

12 blocks up and down again.

| | up | down |
|---|---|---|
| A | in each tick, first you and then the ghast are teleported up by the same 0.1 blocks | the same, downwards |
| B | first the ghast, then you | the same, downwards |
| C | your gravity is turned round just so far that you rise at a chosen speed (3 blocks a second), with a gentle start and stop; the floor keeps 2 ticks behind | the floor sinks, and you stay on it |

In A and B you can see the ghast, at its full size.

**What we want to know.** A, B: the server can make it exact, but your game shows each teleport as a jump of
0.1 blocks, 20 a second: is that what it looks like? Is there any difference between A and B? We expect none, as your
game hears of your own teleport first either way. C: does it still float like the first round's levitation? Is walking on it
better, now that the air slows you down twice as fast?

**What depends on it.** Whether a lift can have people who stand on it, or must be ridden as in 9E.

**Result:**

| | Result |
|---|---|
| A | |
| B | |
| C | |

## 11. A fence that shoves

Three ferries like 9B: a platform of 3x3 planks, shoved along 16 blocks by a mob nobody sees, with a fence
round it that goes along. In 9B you could walk right through the fence.

| | the fence's solid part | how it goes along |
|---|---|---|
| A | invisible happy ghasts, a block in size | they ride a carrier, as 9B's shulkers did |
| B | the same | each is teleported along every tick, by itself |
| C | invisible shulkers, as in 9B | they ride a carrier |

**Why 9B let you through, and what is new.** Two things in the game's code (26.3, read in the client jar):
- A solid thing that moves into you doesn't push you. Once you are inside it, you walk about in it freely.
- Mobs shove who overlaps with them: your own game adds 0.05 blocks a tick to your speed, away from the mob's
  middle. But only if the teams' collision rules allow it. 9B's shulkers were in a team whose rule is "never",
  and a passenger's team lets only its own members shove them (that is how the camel shoves only you). So in 9B
  nothing could push you back out, whatever the mob.

So here each piece of the fence has a mob in every passenger's team (4 of them; most of the time only yours
matters). It is solid, and if you get into it after all, it shoves you back out. A happy ghast is solid for
everyone while it "keeps still" (a timer that the station sets far ahead, moved or not), and always for
someone whose feet are above its top. The shulkers of C are there to check the reading: `Shulker.push` is
empty, but that only matters when a shulker is the one pushed; shoving you goes through your own `push`.
So C should feel like A. If it doesn't, the reading is wrong somewhere.

**What to try.** Ride and walk into the fence at the front (the way it goes), the back and the sides; sprint into
it; stand at the edge and lean on it; jump against it. Then ride 9B again to compare.

**What we want to know.**
- Can you get through, or into it? If you get into it, does it push you back on board?
- Does leaning on it shake you, or your view?
- B against A: does the fence lag behind the planks, or shove you about?
- C against A: any difference?

**What depends on it.** Whether flat rides with freely standing players (ferries, rafts, an airship that flies
level) can have railings that hold, or must be ridden as in 9E.

**Result:**

| | Result |
|---|---|
| A | |
| B | |
| C | |

## Seeing that singleplayer doesn't warn

1. Run `scripts/experiments.sh`, wait for "The stations are ready", type `stop`.
2. `cp -r out/experiments/server/play_world ~/.minecraft/saves/experiments`
3. In Minecraft 26.3: Singleplayer, play "play_world" (or whatever the list calls it). It should open at once. The screen that must
   **not** come says "Worlds using Experimental Settings are not supported".

The stations work there too. Delete the folder in `saves` afterwards. (A backup question because of another game version
would be something else: the world is made by 26.3 itself.)

**Result:**

## Results of the second round (user, 2026-12-04)

| | Result |
|---|---|
| 9A shoved along, straight | works. The camel was visible, see-through: it is in the passenger's team, and teams show their invisible members (now switched off with `seeFriendlyInvisibles false`; not looked at again). Worries: multiplayer, and the speed |
| 9B with a fence | one can walk right through the fence |
| 9C corner, down, up | slightly choppy downhill; uphill one can hardly move except along with the platform (floaty, slow) |
| 9D blasts | one slides a bit, and it is a bit choppy |
| 9E ride and walk | **works fine, very smooth** (on the same computer as the server). No jumping, which may be fine. The game's message about dismounting shows in the action bar |
| 10A, 10B teleported up with the ghast | one gets kind of stuck, choppy and stuttery, but doesn't fall through |
| 10C reversed gravity | floaty, and one fell through the floor at the end |

# The first round of platforms (stations 6 to 8; removed)

The techniques, and what was learnt from them: `docs/research/rpg-runtime.md`, section 6. The stations are
in the repository's history, before the commit that added 9 and 10.

## 6. Lifts that really move

Four glass towers. A platform of 3x3 planks goes up 12 blocks and down again; the button at each end
starts and calls it. While it moves, the planks are a picture. In A to C an invisible, solid mob is
the floor under it.

| | up | down |
|---|---|---|
| A | levitation lifts the passengers (7 s), the floor (a happy ghast) keeps 2 ticks behind | the floor sinks, gravity keeps the passengers on it (7 s) |
| B | gravity is reversed, and the passengers hang under an invisible ceiling that rises (7 s) | as A, with a shulker as the floor |
| C | the lids of five shulkers push the passengers up, one after the other (4 s) | as B |
| D | pistons push the real planks up, a block every 8 ticks (5 s) | the planks are put lower block by block |

**Result:**

| | Result |
|---|---|
| A | very floaty going up, very slightly choppy going down: no good |
| B | claustrophobic going up, and too specialised |
| C | one falls through the floor |
| D | too loud and choppy |

## 7. Ferries

A platform of 3x3 planks goes 16 blocks sideways in 7 seconds, and back.

- A: one stands on an invisible happy ghast and is pushed along a little every tick. After each ride
  the chat says by how much one's place on the planks has changed (stand still for that).
- B: one sits on an invisible seat.

**Result:**

| | Result |
|---|---|
| A | acceptable, though the view bobs as if walking; doubts about its robustness |
| B | very smooth, but one has to sit: for cinematics. One can get off (put back at once?) |

## 8. Happy ghasts that go sideways

The ghast can be seen here. It goes 12 blocks away and comes back, while one stands on its back.

| | moved by | size | we expect |
|---|---|---|---|
| A | teleports, every tick | full (4 blocks) | it slides away under one's feet |
| B | teleports, every tick | a block | the same, at once |
| C | a speed (`Motion`), every tick | full | it stops when one steps on it |
| D | its own will (with a snowball as bait) | full | it stops when one steps on it |
| E | teleports on a carrier, and one is pushed along | full | it takes one along |
| F | the same | a block | it takes one along, if one can stand on it at all |

**Result:**

| | Result |
|---|---|
| A | kind of hard to stay on |
| B | extremely hard to stay on |
| C | no movement |
| D | no movement |
| E | like 7A |
| F | like 7A |
