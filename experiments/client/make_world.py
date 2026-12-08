#!/usr/bin/env python3
"""Make the world folder of the client experiments (see README.md; scripts/experiments.sh runs this).

    make_world.py OUT_DIR [--port PORT]     OUT_DIR/datapacks/xp/... and OUT_DIR/server.properties.example

There is no level.dat: the server makes a new flat world round the datapack, and the pack's load
function builds the stations with commands. Everything is computed here, with the standard library
only, and comes out the same every time.

Directions: the stations stand in a row along x on a terrace; players stand south of them and look
north (-z). Each station has a clock, a score that counts ticks from 0 while something moves and is
-1 otherwise. "Picture" means block displays: looks without anything solid.
"""

import json
import math
import re
import sys
from pathlib import Path

LAND = 35  # top block of the flat land the server generates
G = 63  # top block of the terrace: people stand at G + 1
DESK = 12  # z of the desks with the buttons, and of the boards
SOUTH = 24  # the terrace reaches from z 0 to here
NOON, MIDNIGHT = "time set 6000", "time set 18000"


# ---- The datapack's files ------------------------------------------------------------------

FUNCTIONS = {}


def fn(name, *lines):
    """Add lines to the function xp:NAME."""
    FUNCTIONS.setdefault(name, []).extend(lines)


def at(clock, tick, command):
    """`command` when that clock shows `tick`."""
    rest = command[len("execute "):] if command.startswith("execute ") else "run " + command
    return f"execute if score #{clock} xp matches {tick} {rest}"


def text(s):
    return json.dumps(s, ensure_ascii=True)


def num(v):
    """A short decimal number without an exponent."""
    s = f"{v:.5f}".rstrip("0").rstrip(".")
    return "0" if s in ("", "-0") else s


def pos(p):
    """An exact position. Always with a decimal point: `5` would mean the middle of the block, 5.5."""
    return " ".join(s if "." in s else s + ".0" for s in map(num, p))


def floats(values):
    return "[" + ",".join(num(v) + "f" for v in values) + "]"


def state(block):
    """`oak_log[axis=x]` as a block state in NBT (26.3+ reads a name, or `id` and `properties`)."""
    name, _, props = block.partition("[")
    if not props:
        return f'"minecraft:{name}"'
    pairs = (p.split("=") for p in props.rstrip("]").split(","))
    return f'{{id:"minecraft:{name}",properties:{{' + ",".join(f'{k}:"{v}"' for k, v in pairs) + "}}"


def display(block, tags, offset=(0, 0, 0), extra="", rotation=(0, 0, 0, 1)):
    """The NBT (without braces) of a block display that draws `block` with its low corner at `offset`."""
    return (
        f"Tags:[{','.join(map(text, tags))}],block_state:{state(block)},view_range:3f,{extra}"
        f"transformation:{{left_rotation:{floats(rotation)},right_rotation:[0f,0f,0f,1f],"
        f"scale:[1f,1f,1f],translation:{floats(offset)}}}"
    )


# ---- Boards, desks and buttons ---------------------------------------------------------------

# Widths of the game's letters in pixels, with the gap after them; all others are 6 wide.
WIDTHS = {
    **dict.fromkeys("i!.,:;|'", 2),
    **dict.fromkeys("l`", 3),
    **dict.fromkeys('It[]" ', 4),
    **dict.fromkeys("fk<>(){}*", 5),
}
LINE = 0.25  # height of a line of a text display, in blocks


def width(s):
    return sum(WIDTHS.get(c, 6) for c in s)


def wrap(paragraph, limit):
    indent = "   " if paragraph.startswith("- ") else ""
    lines, line = [], ""
    for word in paragraph.split():
        if line and width(line + " " + word) > limit:
            lines.append(line)
            line = indent + word
        else:
            line = f"{line} {word}" if line else word
    return lines + [line]


def board(x, title, parts):
    """A black wall with text, 9 blocks wide, its left end at x. parts: [(heading, [paragraph])]."""
    runs = [("gold", [title])]
    for heading, paragraphs in parts:
        runs.append(("aqua", ["", heading]))
        for p in paragraphs:
            runs.append(("white", wrap(p, 335)))
    n = sum(len(lines) for _, lines in runs)
    high = math.ceil(n * LINE + 0.5)
    spans = [
        f"{{text:{text(chr(10).join(lines) + (chr(10) if i + 1 < len(runs) else ''))},color:{color}}}"
        for i, (color, lines) in enumerate(runs)
    ]
    where = pos((x + 4.5, G + 1 + (high - n * LINE) / 2, DESK + 1.05))
    fn(
        "setup/build",
        f"fill {x} {G + 1} {DESK} {x + 8} {G + high} {DESK} black_concrete",
        f"summon text_display {where} {{Tags:[\"xp_board\"],text:[{','.join(spans)}],alignment:\"left\","
        "line_width:1000,background:0,view_range:2f,brightness:{sky:15,block:15}}",
    )


BUTTONS = {}  # name -> (x, y, z)


def sign_text(lines):
    lines = (list(lines) + ["", "", ""])[:4]
    for line in lines:
        assert width(line) <= 90, f"too long for a sign: {line}"
    messages = ",".join(map(text, lines))
    return f'front_text:{{has_glowing_text:1b,color:"white",messages:[{messages}]}},is_waxed:1b'


def desk(x, name, lines, command, reset=False, base=G, z=DESK):
    """A button on a block. The command block is in the ground under it, the sign on its south side."""
    block, button = ("red_concrete", "crimson_button") if reset else ("polished_andesite", "oak_button")
    fn(
        "setup/build",
        f"setblock {x} {base} {z} command_block{{Command:{text(command)}}}",
        f"setblock {x} {base + 1} {z} {block}",
        f"setblock {x} {base + 2} {z} {button}[face=floor,facing=north]",
        f"setblock {x} {base + 1} {z + 1} dark_oak_wall_sign[facing=south]{{{sign_text(lines)}}}",
    )
    BUTTONS[name] = (x, base + 2, z)


def desks(x, station, variants):
    """A button per variant [(letter, sign lines)] and a reset button, from x on, every second block."""
    for i, (letter, lines) in enumerate(variants):
        desk(x + 2 * i, f"{station}{letter}", [letter, *lines], f"function xp:s{station}/{letter.lower()}")
    x += 2 * len(variants)
    desk(x, f"{station}R", ["RESET", "clears up", "this station"], f"function xp:s{station}/reset", reset=True)


def start(station, letter, note, *lines, night=False):
    """The function a variant's button runs: clear up, do `lines`, start the clock."""
    fn(
        f"s{station}/{letter.lower()}",
        f"function xp:s{station}/reset",
        *([MIDNIGHT] if night else []),
        *lines,
        f"title @a actionbar {text(f'{station}{letter}: {note}')}",
        f"scoreboard players set #{station} xp 0",
    )


CLOCKS = []


def clock(station):
    CLOCKS.append(station)
    fn("tick", f"execute if score #{station} xp matches 0.. run function xp:s{station}/tick")


def stop(station):
    return f"scoreboard players set #{station} xp -1"


# ---- The test (check.sh runs xp:test/start) ------------------------------------------------------

# The buttons are pushed by arrows, as a player's click can't be had without a player. Everything
# is timed in game ticks. `NOW` is the tick of each station's test; tests() puts them in a row.
TESTS, NOW, CHECKS, PRESSES = {}, {}, [], []
PUSHED = 2  # ticks from summoning the arrow until the station's clock runs


def test(station, tick, *lines):
    TESTS.setdefault(station, []).extend((tick, line) for line in lines)


def now(station):
    return NOW.setdefault(station, 5)


def idle(station, ticks):
    NOW[station] = now(station) + ticks


def press(station, name):
    """Push a button now. At the tick returned + N, the station has just done tick N of its clock."""
    t = now(station)
    PRESSES.append((station, t, f"{station}{name}"))
    return t + PUSHED


def check(station, tick, name, condition):
    """Say `xp ok NAME` or `xp FAILED NAME`, depending on an `execute` condition."""
    name = f"{station}.{name}"
    assert name not in CHECKS, name
    CHECKS.append(name)
    test(
        station,
        tick,
        "scoreboard players set #ok xp 0",
        f"execute {condition} run scoreboard players set #ok xp 1",
        f"execute if score #ok xp matches 1 run say xp ok {name}",
        f"execute if score #ok xp matches 0 run say xp FAILED {name}",
    )


def check_count(station, tick, name, selector, n):
    test(station, tick, f"execute store result score #n xp if entity {selector}")
    check(station, tick, name, f"if score #n xp matches {n}")


def check_looks(station, tick, label, tag, blocks):
    """The displays with that tag show as many of each of these blocks as there should be.

    The game writes a block in its default state as its name alone, so `blocks` must do so too.
    """
    for block in sorted(set(blocks)):
        name = re.sub("[^a-z0-9]+", "_", block).strip("_")
        shown_as = f"@e[tag={tag},nbt={{block_state:{state(block)}}}]"
        check_count(station, tick, f"{label}_shows_{name}", shown_as, blocks.count(block))


def near(p, tag, within=0.001):
    return f"positioned {pos(p)} if entity @e[tag={tag},distance=..{num(within)}]"


def all_blocks(cells, block):
    return " ".join(f"if block {x} {y} {z} {block}" for x, y, z in cells)


def tests():
    for n, (station, t, name) in enumerate(PRESSES):
        x, y, z = BUTTONS[name]
        test(station, t, f'summon arrow {pos((x + 0.5, y + 0.9, z + 0.5))} {{Tags:["xp_arrow_{n}"],Motion:[0d,-0.8d,0d],Silent:1b}}')
        test(station, t + 4, f"kill @e[tag=xp_arrow_{n}]")
    # One station after the other, as station 2 changes the time of day.
    offset = 0
    fn("tick", "execute if score #test xp matches 0.. run function xp:test/tick")
    fn("test/start", "scoreboard players set #test xp 0")
    for station, lines in sorted(TESTS.items()):
        ticks = max(t for t, _ in lines) + 10
        fn("test/tick", f"execute if score #test xp matches {offset}..{offset + ticks - 1} run function xp:test/s{station}")
        for t, line in sorted(lines, key=lambda tl: tl[0]):
            fn(f"test/s{station}", at("test", offset + t, line))
        offset += ticks
    # Every station has been reset: only the boards' texts may be left.
    boards = 1 + sum(line.startswith("summon text_display") for line in FUNCTIONS["setup/build"])  # (and the compass of 9E)
    CHECKS.append("only_boards_left")
    fn(
        "test/tick",
        "scoreboard players add #test xp 1",
        f"execute if score #test xp matches {offset + 30} run function xp:test/end",
    )
    fn(
        "test/end",
        "scoreboard players set #test xp -1",
        "execute store result score #n xp if entity @e[type=!player]",
        f"execute if score #n xp matches {boards} run say xp ok only_boards_left",
        f"execute unless score #n xp matches {boards} run say xp FAILED only_boards_left",
        f"say xp test done: {len(CHECKS)} checks",
    )


# ---- The island of stations 1 and 2 ------------------------------------------------------------

CARRIER_Y = 12  # the carrier's height over the grass: in the air, as riders are lit by the light there
SEE_THROUGH = ("leaves", "glass", "door", "stairs", "slab", "fence", "lantern", "short_grass", "poppy", "dandelion", "path")


def island():
    """{(x, y, z): block}. y 0 is the grass people walk on; the side that docks is south."""
    b, top = {}, set()
    for x in range(-11, 12):
        for z in range(-9, 10):
            a = math.atan2(z, x)
            edge = 1 + 0.07 * math.sin(3 * a + 1) + 0.05 * math.sin(5 * a + 2)
            r = math.hypot(x / 8.3, z / 6.4) / edge
            if r > 1:
                continue
            top.add((x, z))
            depth = max(1, 1 + round(4.6 * (1 - r**1.6) + 0.6 * math.sin(2.1 * x + 1.3 * z)))
            for d in range(depth):
                rock = ("stone", "andesite", "stone")[(x * 7 + z * 3 + d) % 3]
                b[x, -d, z] = "grass_block" if d == 0 else "dirt" if d == 1 else rock

    # The hut: 5 x 5, its door to the south, the ridge of its roof along z.
    hx, hz = -4, -2
    for x in range(-2, 3):
        for z in range(-2, 3):
            b[hx + x, 0, hz + z] = "cobblestone"
            if max(abs(x), abs(z)) == 2:
                for y in range(1, 4):
                    b[hx + x, y, hz + z] = "oak_log" if abs(x) == abs(z) else "oak_planks"
    for y, half in ((1, "lower"), (2, "upper")):
        b[hx, y, hz + 2] = f"spruce_door[facing=south,half={half},hinge=left,open=false]"
    for x in (-2, 2):
        b[hx + x, 2, hz] = "glass_pane[north=true,south=true]"
    for z in (-2, 2):
        for x in range(-1, 2):
            for y in range(4, 6 - abs(x)):
                b[hx + x, y, hz + z] = "oak_planks"
    for z in range(-3, 4):
        for i in range(3):
            b[hx - 3 + i, 3 + i, hz + z] = "spruce_stairs[facing=east]"
            b[hx + 3 - i, 3 + i, hz + z] = "spruce_stairs[facing=west]"
        b[hx, 6, hz + z] = "spruce_slab"

    for tx, tz, high in ((4, -3, 5), (5, 3, 4)):
        b[tx, 0, tz] = "dirt"
        for y in range(high - 2, high + 2):
            wide = 2 if y < high else 1
            for x in range(-wide, wide + 1):
                for z in range(-wide, wide + 1):
                    if abs(x) == abs(z) == wide and (y in (high - 1, high + 1) or (x + z + y) % 3 == 0):
                        continue
                    b[tx + x, y, tz + z] = "oak_leaves[persistent=true,distance=1]"
        for y in range(1, high + 1):
            b[tx, y, tz] = "oak_log"

    for z in range(hz + 3, 10):
        if (hx, z) in top:
            b[hx, 0, z] = "dirt_path"
    b[hx + 2, 1, hz + 5] = "oak_fence"
    b[hx + 2, 2, hz + 5] = "lantern"
    plants = {"short_grass": ((1, 4), (0, -5), (-7, 3), (0, 1)), "poppy": ((2, 0),), "dandelion": ((2, 5),)}
    for plant, spots in plants.items():
        for x, z in spots:
            assert (x, 1, z) not in b and b[x, 0, z] == "grass_block", (x, z)
            b[x, 1, z] = plant
    assert (0, CARRIER_Y, 0) not in b
    return b


def shown(blocks):
    """The blocks that can be seen, at least from inside the hut: these need a display."""
    solid = {p for p, b in blocks.items() if not any(s in b for s in SEE_THROUGH)}
    sides = ((1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1))
    return {p: b for p, b in blocks.items() if any(tuple(map(sum, zip(p, s))) not in solid for s in sides)}


ISLAND = island()
PIECES = shown(ISLAND)
BOX = [(min(p[i] for p in ISLAND), max(p[i] for p in ISLAND)) for i in range(3)]


def summon_on_carrier(function, station, x, z, every):
    """A carrier (a block display that shows nothing) with all pieces riding on it.

    The island's middle block is at x, z. The carrier is moved every `every` ticks, and the client
    takes as long for each move.
    """
    riders = [
        '{id:"minecraft:block_display",'
        + display(b, [f"xp{station}", f"xp{station}_piece"], (px - 0.5, py - CARRIER_Y, pz - 0.5))
        + "}"
        for (px, py, pz), b in PIECES.items()
    ]
    fn(
        function,
        f"summon block_display {pos((x + 0.5, G + CARRIER_Y, z + 0.5))} {{Tags:[\"xp{station}\",\"xp{station}_carrier\"],"
        f'view_range:3f,teleport_duration:{every},Passengers:[{",".join(riders)}]}}',
    )


# ---- Station 1: an island flies in ---------------------------------------------------------------


def station1(x0):
    board(
        x0,
        "1. An island flies in",
        [
            (
                "DO",
                [
                    "Press A, stand here and look north, over the edge. The island shows up about 150 blocks away, "
                    "waits 2 seconds and flies to you in 20 seconds. Then B to F. Try some again while you fly beside it.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- Does it glide, or does it stutter or change its speed?",
                    "- Gaps between blocks while it moves? Pieces that lag behind?",
                    "- Frame rate: press F3, the top left shows fps. Compare with RESET.",
                    "- How does it look when it shows up?",
                ],
            ),
            (
                "VARIANTS",
                [
                    "A, B, C: all pieces ride on one carrier. The server moves it every tick (A), every 5 ticks (B) "
                    "or every 20 ticks (C); your game draws the way in between.",
                    "D, E, F: the same, but the server moves each piece by itself.",
                ],
            ),
        ],
    )
    cx = x0 + 18
    far, ticks, wait = -134, 400, 40  # the island's middle starts at this z; 120 blocks in 20 s
    variants = []
    for i, letter in enumerate("ABCDEF"):
        every, carried = (1, 5, 20)[i % 3], i < 3
        what = "one carrier" if carried else "each piece"
        rate = "every tick" if every == 1 else f"every {every} ticks"
        variants.append((letter, [what, "moved", rate]))
        pieces = f"s1/{'carrier' if carried else 'pieces'}_{every}"
        start(1, letter, f"{what}, moved {rate}", f"function xp:{pieces}", f"scoreboard players set #every xp {every}")
        if carried:
            tag, first = "xp1_carrier", (cx + 0.5, G + CARRIER_Y, far + 0.5)
            summon_on_carrier(pieces, 1, cx, far, every)
        else:
            tag, (px, py, pz) = "xp1_single", next(iter(PIECES))
            first = (cx + px, G + py, far + pz)
            for (x, y, z), b in PIECES.items():
                nbt = display(b, ["xp1", "xp1_single"], extra=f"teleport_duration:{every},")
                fn(pieces, f"summon block_display {pos((cx + x, G + y, far + z))} {{{nbt}}}")
        fn(
            "s1/move",
            f"execute if score #every xp matches {every} as @e[type=block_display,tag={tag}] at @s run tp @s ~ ~ ~{num(120 / ticks * every)}",
        )

        t = press(1, letter)
        check(1, t + 5, f"{letter}_clock", "if score #1 xp matches 6")
        check_count(1, t + 5, f"{letter}_entities", "@e[type=block_display,tag=xp1]", len(PIECES) + carried)
        if carried:
            test(1, t + 5, "scoreboard players set #riders xp 0")
            test(1, t + 5, "execute as @e[tag=xp1_carrier] on passengers run scoreboard players add #riders xp 1")
            check(1, t + 5, f"{letter}_riders", f"if score #riders xp matches {len(PIECES)}")
        if letter in "AD":
            check_looks(1, t + 5, letter, "xp1_piece" if carried else "xp1_single", list(PIECES.values()))
        check(1, t + wait - 1, f"{letter}_start", near(first, tag))
        # (each move is made ahead of the time it takes)
        there = (first[0], first[1], first[2] + 120 / ticks * (200 + every))
        check(1, t + wait + 200, f"{letter}_halfway", near(there, tag))
        check(1, t + wait + ticks, f"{letter}_end", near((first[0], first[1], first[2] + 120), tag))
        if carried:
            check_count(
                1, t + wait + ticks, f"{letter}_riders_came_along",
                f"@e[tag=xp1_piece,x={num(first[0])},y={first[1]},z={num(first[2] + 120)},distance=..0.01]", len(PIECES),
            )
        idle(1, wait + ticks + 10)
    desks(x0 + 11, 1, variants)
    clock(1)
    fn(
        "s1/tick",
        "scoreboard players operation #phase xp = #1 xp",
        "scoreboard players operation #phase xp %= #every xp",
        f"execute if score #1 xp matches {wait}..{wait + ticks - 1} if score #phase xp matches 0 run function xp:s1/move",
        at(1, wait + ticks, 'title @a actionbar "It has arrived."'),
        "scoreboard players add #1 xp 1",
        at(1, wait + ticks + 1, stop(1)),
    )
    fn("s1/reset", "kill @e[type=block_display,tag=xp1]", stop(1), NOON)
    t = press(1, "R")
    check(1, t + 5, "reset_no_entities", "unless entity @e[tag=xp1]")
    return 33


# ---- Station 2: the picture turns into blocks ------------------------------------------------------


def station2(x0):
    board(
        x0,
        "2. The picture turns into blocks",
        [
            (
                "DO",
                [
                    "Press A. The island comes from close by and docks at the edge after 8 seconds. There the moving "
                    "picture is swapped for real blocks, and you can walk onto it. Keep your eyes on it while it docks. "
                    "Then the others, some of them from the air or from close by.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- Is there a moment with nothing, or a flicker?",
                    "- Does the light jump? By night: does the lantern light the grass only after the swap?",
                    "- Does the colour of grass and leaves jump? Do the plants jump aside?",
                ],
            ),
            (
                "VARIANTS",
                [
                    "A, B, C by day: the picture goes 0 (A), 2 (B) or 5 ticks (C) after the blocks come. A tick is 1/20 second.",
                    "D, E, F: the same by night. RESET makes it day again.",
                ],
            ),
        ],
    )
    cx, cz = x0 + 18, -1 - BOX[2][1]  # the island's south tip touches the terrace
    every, moves, wait = 5, 27, 20  # 40.5 blocks at 0.3 blocks per tick
    swap = wait + every * moves + 1  # the client has finished the last move by then
    summon_on_carrier("s2/carrier", 2, cx, cz - 0.3 * every * moves, every)
    variants = []
    for i, letter in enumerate("ABCDEF"):
        keep, night = (0, 2, 5)[i % 3], i >= 3
        when = "by night" if night else "by day"
        variants.append((letter, [when, "picture goes", f"{keep} ticks later"]))
        start(
            2, letter, f"{when}, the picture goes {keep} ticks after the blocks come",
            "function xp:s2/carrier", f"scoreboard players set #gone xp {swap + keep}", night=night,
        )
    desks(x0 + 11, 2, variants)
    clock(2)
    for k in range(moves):
        fn("s2/tick", at(2, wait + every * k, f"execute as @e[type=block_display,tag=xp2_carrier] at @s run tp @s ~ ~ ~{num(0.3 * every)}"))
    fn(
        "s2/tick",
        at(2, swap, "function xp:s2/blocks"),
        "execute if score #2 xp = #gone xp run kill @e[type=block_display,tag=xp2]",
        "scoreboard players add #2 xp 1",
        at(2, swap + 20, stop(2)),
    )
    low = [c + m[0] for c, m in zip((cx, G, cz), BOX)]
    high = [c + m[1] for c, m in zip((cx, G, cz), BOX)]
    box = " ".join(map(str, low + high))
    for (x, y, z), b in ISLAND.items():
        fn("s2/blocks", f"setblock {cx + x} {G + y} {cz + z} {b} strict")
        fn("test/island", f"execute unless block {cx + x} {G + y} {cz + z} {b} run scoreboard players add #bad xp 1")
    fn("s2/reset", "kill @e[type=block_display,tag=xp2]", f"fill {box} air strict", stop(2), NOON)

    empty = f"if blocks {box} {low[0]} {low[1]} {low[2] - 40} all"  # the same as the air further out
    for i, letter in enumerate("ABCDEF"):
        keep = (0, 2, 5)[i % 3]
        t = press(2, letter)
        if i == 0:
            check_looks(2, t + 5, letter, "xp2_piece", list(PIECES.values()))
        check(2, t + 5, f"{letter}_clock", "if score #2 xp matches 6")
        check_count(2, t + 5, f"{letter}_entities", "@e[type=block_display,tag=xp2]", len(PIECES) + 1)
        check(2, t + swap - 1, f"{letter}_docked", near((cx + 0.5, G + CARRIER_Y, cz + 0.5), "xp2_carrier"))
        check(2, t + swap - 1, f"{letter}_no_blocks_yet", empty)
        test(2, t + swap, "scoreboard players set #bad xp 0", "function xp:test/island")
        check(2, t + swap, f"{letter}_blocks", "if score #bad xp matches 0")
        if keep:
            check_count(2, t + swap + keep - 1, f"{letter}_picture_still_there", "@e[type=block_display,tag=xp2]", len(PIECES) + 1)
        check(2, t + swap + keep, f"{letter}_picture_gone", "unless entity @e[tag=xp2]")
        test(2, t + swap + 10, "execute store result score #n xp run time query time")
        check(2, t + swap + 10, f"{letter}_time", f"if score #n xp matches {18000 if i >= 3 else 6000}")
        idle(2, swap + 30)
    t = press(2, "R")
    check(2, t + 5, "reset_no_entities", "unless entity @e[tag=xp2]")
    check(2, t + 5, "reset_no_blocks", empty)
    test(2, t + 5, "execute store result score #n xp run time query time")
    check(2, t + 5, "reset_day", "if score #n xp matches 6000")
    return 33


# ---- Stations 3 and 4: things that go between two resting places -------------------------------------


def two_ways(station, going, block, variants, shut, opened, shut_cells, opened_cells):
    """A thing that stands in one of two ways as blocks, and goes between them as a picture.

    A button takes it to the other way; while it moves, buttons do nothing. The order of things:
    the picture comes, `overlap` ticks later the blocks go, after 2 ticks the move begins, after
    `going` more the blocks come at the other place, `overlap` ticks later the picture goes.

    block: what its 25 pieces are, for the test.
    variants: {letter: (note, overlap, show, move)}, where show[to] are the commands that make the
      picture and move[to] its moves [(tick, command)], to the open (1) or the shut way (0).
    shut, opened: (the command that puts the blocks there, the one that takes them away); or None.
    shut_cells, opened_cells: conditions for (the blocks are there, they aren't), for the test.
    """
    s = station
    end = 2 + going + max(v[1] for v in variants.values()) + 1
    ways = (shut, opened)
    for letter, (note, overlap, show, move) in variants.items():
        name = f"s{s}/{letter.lower()}"
        fn(name, *(f"execute if score #{s} xp matches -1 if score #{s}open xp matches {1 - to} run function xp:{name}_go_{to}" for to in (1, 0)))
        # (the second line must not see what the first one changes: #open changes at the end only)
        for to in (0, 1):
            tick = f"{name}_tick_{to}"
            fn(f"{name}_go_{to}", f"title @a actionbar {text(f'{s}{letter}: {note}')}", f"scoreboard players set #{s} xp 0")
            fn(f"{name}_go_{to}", f"scoreboard players set #{s}to xp {to}", f"scoreboard players set #{s}how xp {ord(letter) - 65}")
            fn(f"s{s}/tick", f"execute if score #{s}how xp matches {ord(letter) - 65} if score #{s}to xp matches {to} run function xp:{tick}")
            fn(f"{name}_show_{to}", *show[to])
            fn(tick, at(s, 0, f"function xp:{name}_show_{to}"))
            if ways[1 - to]:
                fn(tick, at(s, overlap, ways[1 - to][1]))
            fn(tick, *(at(s, 2 + t, command) for t, command in move[to]))
            if ways[to]:
                fn(tick, at(s, 2 + going, ways[to][0]))
            fn(tick, at(s, 2 + going + overlap, f"kill @e[type=block_display,tag=xp{s}]"))
    clock(s)
    fn(
        f"s{s}/tick",
        f"scoreboard players add #{s} xp 1",
        at(s, end, f"scoreboard players operation #{s}open xp = #{s}to xp"),
        at(s, end, stop(s)),
    )
    fn(
        f"s{s}/reset",
        f"kill @e[type=block_display,tag=xp{s}]",
        *([opened[1]] if opened else []),
        shut[0],
        f"scoreboard players set #{s}open xp 0",
        stop(s),
        NOON,
    )

    for letter, (_, overlap, _, _) in variants.items():
        for to in (1, 0):
            t = press(s, letter)
            here, left = (opened_cells, shut_cells) if to else (shut_cells, opened_cells)
            label = f"{letter}_{'open' if to else 'shut'}"
            check(s, t + 5, f"{label}_clock", f"if score #{s} xp matches 6")
            check_looks(s, t + 5, label, f"xp{s}", [block] * 25)
            check(s, t + overlap, f"{label}_blocks_gone", left[1])
            check(s, t + 2 + going, f"{label}_blocks", here[0])
            check(s, t + 2 + going + overlap, f"{label}_picture_gone", f"unless entity @e[tag=xp{s}]")
            check(s, t + end + 2, f"{label}_old_place_empty", left[1])
            idle(s, end + 40)
    press(s, "A")
    idle(s, 20)
    t = press(s, "R")  # in the middle of a move
    check(s, t + 5, "reset_no_entities", f"unless entity @e[tag=xp{s}]")
    check(s, t + 5, "reset_blocks", shut_cells[0])
    check(s, t + 5, "reset_other_place_empty", opened_cells[1])


def station3(x0):
    board(
        x0,
        "3. A gate",
        [
            ("DO", ["Press A: the gate slides up in 2 seconds. Press A again: it comes down. The same with B. Stand close and look at the bars."]),
            (
                "WATCH FOR",
                [
                    "- The start: do the bars blink or jump when the moving picture takes the place of the real bars?",
                    "- The end, when it is down again: the same the other way round?",
                    "- Is the movement smooth?",
                    "- Does the brightness of the bars change?",
                ],
            ),
            ("VARIANTS", ["A: picture and real bars change places in the same tick.", "B: both are there for 2 ticks (1/10 second), at each end."]),
        ],
    )
    cx, z, going = x0 + 13, 4, 40
    bars = "iron_bars[east=true,west=true]"
    cells = [(cx + i, G + 1 + j, z) for j in range(5) for i in range(-2, 3)]
    fn(
        "setup/build",
        f"fill {cx - 5} {G + 1} {z} {cx + 5} {G + 11} {z} stone_bricks",
        f"fill {cx - 5} {G + 1} {z - 1} {cx - 4} {G + 12} {z + 1} polished_andesite",
        f"fill {cx + 4} {G + 1} {z - 1} {cx + 5} {G + 12} {z + 1} polished_andesite",
    )
    opening = f"{cx - 2} {G + 1} {z} {cx + 2} {G + 5} {z}"
    # Open, the picture is inside the wall over the opening, where it can't be seen, and then goes.
    show = [
        [f"summon block_display {pos((x, y + up, z))} {{{display(bars, ['xp3'], extra=f'teleport_duration:{going},')}}}" for x, y, z in cells]
        for up in (5, 0)
    ]
    move = [[(0, f"execute as @e[type=block_display,tag=xp3] at @s run tp @s ~ ~{up} ~")] for up in (-5, 5)]
    wall = all_blocks([(x, y + 5, z) for x, y, z in cells], "stone_bricks")
    two_ways(
        3,
        going,
        bars,
        {
            "A": ("picture and bars change places at once", 0, show, move),
            "B": ("picture and bars are both there for 2 ticks", 2, show, move),
        },
        (f"fill {opening} {bars} strict", f"fill {opening} air strict"),
        None,
        (all_blocks(cells, bars), all_blocks(cells, "air")),
        (wall, wall),
    )
    desks(x0 + 11, 3, [("A", ["up / down", "change places", "at once"]), ("B", ["up / down", "both there", "for 2 ticks"])])
    return 24


def station4(x0):
    board(
        x0,
        "4. A drawbridge on a hinge",
        [
            ("DO", ["Press A: the bridge comes down in 1.5 seconds. Press A again: it goes up. The same with B and C. Look from here and from the side."]),
            (
                "WATCH FOR",
                [
                    "- Does it stay one stiff board, or do the planks shrink, part or overlap while it turns?",
                    "- Is the turn smooth and even?",
                    "- Does anything jump when the real planks come, at the top and at the bottom?",
                ],
            ),
            (
                "VARIANTS",
                [
                    "A: one turn of 90 degrees; your game draws the way in between.",
                    "B: the server turns it 3 degrees every tick.",
                    "C: another technique, to compare: each plank slides and tilts by itself. We expect it to shrink in the middle of the turn.",
                ],
            ),
        ],
    )
    cx, z, going = x0 + 14, 2, 30
    # It lies over z 2 to 6, level with the ground, and stands upright on its first row. So the
    # hinge is the top edge of its north side, and one turn takes it from one to the other exactly.
    hinge = (cx, G + 1, z)
    planks = [(i, k) for k in range(5) for i in range(-2, 3)]
    lying = [(cx + i, G, z + k) for i, k in planks]
    upright = [(cx + i, G + 1 + k, z) for i, k in planks]
    fn(
        "setup/build",
        f"fill {cx - 5} {G - 4} {z} {cx + 5} {G} {z + 4} air",
        f"fill {cx - 5} {G - 4} {z} {cx + 5} {G - 4} {z + 4} water",
        f"fill {cx - 5} {G + 1} {z - 1} {cx + 5} {G + 7} {z - 1} stone_bricks",
        f"fill {cx - 1} {G + 1} {z - 1} {cx + 1} {G + 4} {z - 1} air",
    )
    # The displays stand on the hinge, which is inside a plank when it is upright: without a
    # brightness of their own they would turn dark there.
    daylight = "brightness:{sky:15,block:0},"

    def turned_whole(duration):
        """Each display draws its plank away from itself and is turned: by pitch, -90 is upright."""
        return [
            [
                f"summon block_display {pos(hinge)} "
                f"{{{display('oak_planks', ['xp4'], (i, -1, k), f'{daylight}teleport_duration:{duration},Rotation:[0f,{pitch}f],')}}}"
                for i, k in planks
            ]
            for pitch in (0, -90)
        ]

    def turn(pitch):
        return f"execute as @e[type=block_display,tag=xp4] run rotate @s 0 {pitch}"

    def plank(i, k, up):
        """Offset and rotation of a plank that is moved by its transformation instead."""
        half = math.sqrt(0.5)
        return ((i, k, 1), (-half, 0, 0, half)) if up else ((i, -1, k), (0, 0, 0, 1))

    slide_show, slide_move = [], []
    for to in (0, 1):
        slide_show.append([])
        slide_move.append([])
        for n, (i, k) in enumerate(planks):
            offset, rotation = plank(i, k, to == 1)
            nbt = display("oak_planks", ["xp4", f"xp4_{n}"], offset, f"{daylight}interpolation_duration:{going},", rotation)
            slide_show[to].append(f"summon block_display {pos(hinge)} {{{nbt}}}")
            offset, rotation = plank(i, k, to == 0)
            change = f"{{start_interpolation:0,transformation:{{left_rotation:{floats(rotation)},translation:{floats(offset)}}}}}"
            slide_move[to].append((0, f"execute as @e[type=block_display,tag=xp4_{n}] run data merge entity @s {change}"))

    two_ways(
        4,
        going,
        "oak_planks",
        {
            "A": ("one turn of 90 degrees", 2, turned_whole(going), [[(0, turn(-90))], [(0, turn(0))]]),
            "B": (
                "3 degrees every tick", 2, turned_whole(1),
                [[(t, turn(-3 * (t + 1))) for t in range(going)], [(t, turn(-90 + 3 * (t + 1))) for t in range(going)]],
            ),
            "C": ("each plank slides and tilts by itself", 2, slide_show, slide_move),
        },
        tuple(f"fill {cx - 2} {G + 1} {z} {cx + 2} {G + 5} {z} {b} strict" for b in ("oak_planks", "air")),
        tuple(f"fill {cx - 2} {G} {z} {cx + 2} {G} {z + 4} {b} strict" for b in ("oak_planks", "air")),
        (all_blocks(upright, "oak_planks"), all_blocks(upright, "air")),
        (all_blocks(lying, "oak_planks"), all_blocks(lying, "air")),
    )
    desks(
        x0 + 11, 4,
        [("A", ["down / up", "one turn"]), ("B", ["down / up", "3 degrees", "every tick"]), ("C", ["down / up", "planks slide", "and tilt"])],
    )
    return 27


# ---- Station 5: someone walks ------------------------------------------------------------------------

EDGE = 3.5  # where the step is, along the first leg


def route(step):
    """Places [(x, y, z, yaw)] `step` blocks apart: 7 east, a sharp corner, 3 south, a curve, 3 east.

    The feet go up one block on the last half block before the step.
    """
    curve = 1.5
    quarter = curve * math.pi / 2
    total = 7 + 3 + quarter + 3
    n, out = round(total / step), []
    for i in range(n + 1):
        s = total * i / n
        y = min(max((s - EDGE + 0.5) / 0.6, 0), 1)
        if s <= 7:
            out.append((s, y, 0, -90))
        elif s <= 10:
            out.append((7, y, s - 7, 0))
        elif s <= 10 + quarter:
            a = (s - 10) / curve
            out.append((7 + curve * (1 - math.cos(a)), y, 3 + curve * math.sin(a), -math.degrees(a)))
        else:
            out.append((7 + curve + s - 10 - quarter, y, 3 + curve, -90))
    return out


def station5(x0):
    board(
        x0,
        "5. Someone walks",
        [
            (
                "DO",
                [
                    "Press A. A villager (far) and a mannequin (near; a doll that looks like a player) walk a short way: "
                    "up a step, round a sharp corner, round a soft bend. Then they turn to you. B and C are faster.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- Do the legs move, and do they fit the speed? For both?",
                    "- The sharp corner: they turn at once. The soft bend: little by little. Which looks natural? Do head and body turn together?",
                    "- The step: does it look like a step or like a lift?",
                    "- Is it smooth?",
                ],
            ),
            (
                "VARIANTS",
                [
                    "A: 0.1 blocks per tick (2 per second, a stroll).",
                    "B: 0.2 (4 per second, about your walking speed).",
                    "C: 0.3 (6 per second, a bit more than your sprint).",
                ],
            ),
        ],
    )
    cx, wait = x0 + 14, 20
    lanes = {"villager": (cx - 1.5, 1.5), "mannequin": (cx - 4.5, 4.5)}
    around = [(dx, dz) for dx in (-0.999, 0, 0.999) for dz in (-0.999, 0, 0.999)]
    for ox, oz in lanes.values():
        fn("setup/build", f"fill {math.floor(ox) - 1} {G} {math.floor(oz) - 1} {math.floor(ox) + 3} {G} {math.floor(oz) + 1} smooth_stone")
        upper = {(math.floor(ox + x + dx), math.floor(oz + z + dz)) for x, _, z, _ in route(0.05) for dx, dz in around if min(x, x + dx) >= EDGE}
        fn("setup/build", *(f"setblock {x} {G + 1} {z} smooth_stone" for x, z in sorted(upper)))
    common = "NoGravity:1b,Silent:1b,Invulnerable:1b,Rotation:[-90f,0f],CustomNameVisible:1b"
    fn(
        "s5/people",
        f"summon villager {pos((lanes['villager'][0], G + 1, lanes['villager'][1]))} "
        f'{{Tags:["xp5","xp5_villager"],NoAI:1b,PersistenceRequired:1b,CustomName:"Villager",{common},'
        'VillagerData:{type:"minecraft:plains",profession:"minecraft:farmer",level:1}}',
        f"summon mannequin {pos((lanes['mannequin'][0], G + 1, lanes['mannequin'][1]))} "
        f'{{Tags:["xp5","xp5_mannequin"],immovable:1b,hide_description:1b,CustomName:"Mannequin",{common}}}',
    )
    variants = []
    for i, (letter, speed) in enumerate((("A", 0.1), ("B", 0.2), ("C", 0.3))):
        variants.append((letter, [f"{speed} blocks", "per tick"]))
        start(5, letter, f"{speed} blocks per tick", "function xp:s5/people", f"scoreboard players set #speed xp {i}")
        walk = f"s5/walk_{letter.lower()}"
        fn("s5/tick", f"execute if score #speed xp matches {i} run function xp:{walk}")
        places = [(*(round(v, 4) for v in p[:3]), p[3]) for p in route(speed)]
        for t, (a, b) in enumerate(zip(places, places[1:])):
            by = " ".join("~" + num(v - u) for u, v in zip(a[:3], b[:3]))
            fn(walk, at(5, wait + t, f"execute as @e[tag=xp5] at @s run tp @s {by} {num(b[3])} 0"))
        arrived = wait + len(places) - 2
        end = arrived + 10
        # (-2, as the clock's last step for this tick is still to come)
        fn(walk, at(5, end, "execute as @e[tag=xp5] run rotate @s 0 0"), at(5, end, "scoreboard players set #5 xp -2"))

        t = press(5, letter)
        check(5, t + 5, f"{letter}_clock", "if score #5 xp matches 6")
        check_count(5, t + 5, f"{letter}_people", "@e[tag=xp5]", 2)
        for who, (ox, oz) in lanes.items():
            check(5, t + wait - 1, f"{letter}_{who}_start", near((ox, G + 1, oz), f"xp5_{who}"))
            mid = len(places) // 2
            for label, n in (("halfway", mid), ("end", len(places) - 1)):
                x, y, z, _ = places[n]
                check(5, t + wait + n - 1, f"{letter}_{who}_{label}", near((ox + x, G + 1 + y, oz + z), f"xp5_{who}", 0.002))
            x, y, z, _ = places[-1]
            check(5, t + end, f"{letter}_{who}_stands_on_the_step", f"positioned {pos((ox + x, G + 1.5, oz + z))} if block ~ ~ ~ smooth_stone if block ~ ~1 ~ air")
            check(5, t + end, f"{letter}_{who}_faces_you", f"if entity @e[tag=xp5_{who},y_rotation=-1..1]")
        idle(5, end + 10)
    fn("s5/tick", "scoreboard players add #5 xp 1")
    clock(5)
    desks(x0 + 11, 5, variants)
    # (a killed mob falls over and turns to smoke: do that out of sight)
    fn("s5/reset", "execute as @e[tag=xp5] at @s run tp @s ~ -100 ~", "kill @e[tag=xp5]", stop(5), NOON)
    t = press(5, "R")
    check(5, t + 5, "reset_no_entities", "unless entity @e[tag=xp5]")
    return 27


# ---- Stations 9 and 10: platforms that carry people ---------------------------------------------------------
#
# The second round (what came out of the first, 6 to 8: README.md). A platform at rest is real blocks.
# For a ride it becomes a picture on an invisible carrier (a display); mostly, an invisible happy ghast
# rides along and is the solid floor. A solid thing that moves does nothing to whoever stands on it, so
# each variant has its own way to move the passengers. How all this works in the game's code:
# docs/research/rpg-runtime.md, "Carrying players".
#
# The platform's place in this tick is in scores (#x, #y, #z: the middle of its top), in thousandths of
# a block; `ride/pose` sets them. So are the passengers' places on it.

PLATFORM = "spruce_planks"
STEP_ON = 30  # ticks from the button until the platform becomes a picture
MOVE = STEP_ON + 6  # and until it moves
ABYSS = G - 12  # whoever falls this far beside the platforms is put back
UNDER = 0.02  # feet that are inside something solid, however little, sink through it: so keep a little under them
# Not air, but nothing to see or bump into. With nothing but air round them, the server thinks that
# people who don't fall are flying, and throws them out.
FILLER = "light[level=0]"
RIDERS = "tag=xp_can_ride"  # players, and the mannequins of the test
GHAST = 0.75  # the scale at which a happy ghast is a cube of 3 blocks
FLOOR_UP = 4.5 * GHAST  # from its carrier to its back: it sits half a block (at scale 1) over what it rides

KEPT = 0.6 * 0.91  # what is left of one's speed after a tick on the ground (on most blocks)
# Mobs that overlap with a player shove them: this much is added to the player's speed in each tick,
# along the longer of the distances in x and z between the two middles, and in proportion along the
# other. The player's own game does that. With one such mob, one ends up going CRUISE per tick.
SHOVE = 0.05
CRUISE = round(SHOVE / (1 - KEPT), 5)
# The mob that shoves: an enormous camel, with its middle behind the passenger. It is in the ground, and
# so high because the game looks for mobs only by where their feet are, and no more than 4 blocks down:
# so nobody ever points at this one instead of what is behind it, or pushes back at it.
CAMEL = 10.5  # its scale
WIDE, HIGH = 1.7 * CAMEL, 2.375 * CAMEL
BEHIND = 5.9
assert WIDE / 2 - BEHIND > 3 and HIGH > 16 + 8
# It reaches this far over the floor. Someone who jumps is shoved for one more tick (their feet are at
# 0.42 then), as the ground still takes as much of their speed, and then not until they land.
REACH = 0.45
POSE = {"x": 1000, "y": 1000, "z": 1000, "ax": 1000, "az": 1000, "f": 1000, "d": 1000, "g": 100000}


def cumulative(speeds):
    out, p = [], 0
    for v in speeds:
        p += v
        out.append(p)
    return out


def eased(total, fastest, ramp):
    """Speeds per tick that go up, stay even, go down, and add up to `total`."""
    up = [fastest * (i + 1) / (ramp + 1) for i in range(ramp)]  # (the game takes less than 0.003 for nothing)
    even = round((abs(total) - 2 * sum(up)) / fastest)
    speeds = up + [fastest] * even + up[::-1]
    return [v * total / sum(speeds) for v in speeds]


def pose(ride, where, along=(0, 0), friction=1.0, drag=1.0, gravity=0.08):
    """Tell a ride's functions where the platform is in this tick (the middle of its top), which way it
    goes, and the passengers' friction, air drag and gravity (attributes that players' games obey)."""
    values = dict(zip(POSE, (*where, *along, friction, drag, gravity)))
    return f'function xp:ride/pose {{r:"{ride}",' + ",".join(f"{k}:{round(v * POSE[k])}" for k, v in values.items()) + "}"


def mob(kind, tags, scale, seen=False, team="xp_solid", extra=()):
    """The NBT of a mob without a will of its own that carries, stops or shoves people.

    team: whom it may shove (station 11). Nobody in "xp_solid"; in a passenger's team, only that
    passenger; with no team, everybody whose team allows it.
    """
    parts = [f'id:"minecraft:{kind}"', f"Tags:[{','.join(map(text, tags))}]", "Silent:1b,Invulnerable:1b,PersistenceRequired:1b,NoAI:1b", *extra]
    if kind == "happy_ghast":
        parts.append("still_timeout:1000000000")  # it is solid for everybody only while it "keeps still"
    if not seen:
        parts.append('active_effects:[{id:"minecraft:invisibility",duration:-1,amplifier:0,show_particles:0b}]')
    if team:
        parts.append(f'Team:"{team}"')
    return "{" + ",".join([*parts, 'DeathLootTable:"minecraft:empty"', f'attributes:[{{id:"minecraft:scale",base:{num(scale)}d}}]']) + "}"


def carry(ride, name, where, riders, smooth=1):
    """Summon a carrier at `where` (or 24 blocks down), with these entities riding on it."""
    return (
        f"summon block_display {pos(where) if where else '~ ~-24 ~'} {{Tags:[\"xp{ride}\",\"xp{ride}_{name}\"],view_range:3f,teleport_duration:{smooth},"
        f"Passengers:[{','.join(riders)}]}}"
    )


def riding(ride, block, offset):
    """The NBT of a block's picture that rides on a carrier."""
    return f'{{id:"minecraft:block_display",{display(block, [f"xp{ride}"], offset, "brightness:{sky:15,block:0},")}}}'


def floor_picture(ride, up):
    """Displays of a floor of 3 x 3 blocks, riding on a carrier `up` blocks under the floor's top."""
    return [riding(ride, PLATFORM, (x - 1.5, up - 1, z - 1.5)) for x in range(3) for z in range(3)]


def ghast_floor(ride, where, scale=GHAST, seen=False, smooth=1):
    """Summon a happy ghast whose back is at `where`, with a picture of planks on it."""
    up = 4.5 * scale
    riders = [mob("happy_ghast", [f"xp{ride}_solid"], scale, seen), *floor_picture(ride, up)]
    return carry(ride, "floor", (where[0], where[1] - up, where[2]), riders, smooth)


def top(place):
    """The middle of the top of a platform whose low corner is at `place`."""
    return place[0] + 1.5, place[1] + 1, place[2] + 1.5


def plus(p, *offset):
    return tuple(a + b for a, b in zip(p, offset))


def platform(station, letter, places, ways):
    """A platform that goes between two resting places. Any of its buttons sends it to the other one.

    places: the low corner of its 9 blocks at each.
    ways[to]: a dict for the way to place `to`: note, show (commands that make the picture), moves
      ([(tick, command)], tick 0 being MOVE), length (ticks of the move).
    The function s<ride>/off lets a passenger go: call this after adding to it what they need first.
    Returns the tick of the clock at which a move is over, per way.
    """
    ride = f"{station}{letter.lower()}"
    rider = f"xp{ride}_rider"
    boxes = [f"{x} {y} {z} {x + 2} {y} {z + 2}" for x, y, z in places]
    clean_up = [
        f"execute as @e[tag=xp{ride}_solid] run tp @s ~ -100 ~",  # a killed mob turns to smoke: out of sight
        f"kill @e[tag=xp{ride}_solid]",
        f"kill @e[tag=xp{ride}]",
    ]
    fn(f"s{ride}/button", f"execute if score #{ride} xp matches -1 run function xp:s{ride}/go")
    fn(
        f"s{ride}/go",
        f"execute store success score #{ride}to xp if score #{ride}at xp matches 0",
        f"scoreboard players set #{ride} xp 0",
        *(f'execute if score #{ride}to xp matches {to} run title @a actionbar {text(f"{station}{letter}: " + ways[to]["note"])}' for to in (0, 1)),
    )
    clock(ride)
    # (a passenger who left the game on the way comes back as one)
    fn("tick", f"execute if score #{ride} xp matches -1 as @e[tag={rider}] run function xp:s{ride}/off")
    fn(f"s{ride}/off", "function xp:ride/release", f"tag @s remove {rider}", "gamemode creative @s[type=player]")
    ends = {}
    for to in (0, 1):
        way, high = ways[to], places[to][1] + 1
        tick = f"s{ride}/to_{to}"
        end = ends[to] = MOVE + way["length"]
        fn(f"s{ride}/tick", f"execute if score #{ride}to xp matches {to} run function xp:{tick}")
        fn(f"{tick}_show", *way["show"])
        fn(tick, at(ride, STEP_ON, f"function xp:{tick}_show"), at(ride, STEP_ON + 2, f"fill {boxes[1 - to]} {FILLER} strict"))
        fn(tick, *(at(ride, MOVE + t, command) for t, command in way["moves"]))
        fn(
            tick,
            at(ride, end, f"fill {boxes[to]} {PLATFORM} strict"),
            at(ride, end, f"tag @e[tag={rider}] add xp{ride}_landed"),
            at(ride, end, f"execute as @e[tag={rider}] run function xp:s{ride}/off"),
            *(at(ride, end + 2, c) for c in clean_up),
            at(ride, end + 10, f"execute as @e[tag=xp{ride}_landed] run function xp:{tick}_landed"),
            at(ride, end + 10, f"scoreboard players set #{ride}at xp {to}"),
        )
        fn(
            f"{tick}_landed",
            f"tag @s remove xp{ride}_landed",
            "execute store result score @s xp run data get entity @s Pos[1] 100",
            f"execute if score @s xp matches ..{high * 100 - 30} run tellraw @a {text(f'{station}{letter}: someone was no longer on the platform at the end, and was put back.')}",
            f"execute if score @s xp matches ..{high * 100 - 30} run tp @s {pos(plus(top(places[to]), 0, 0.1, 0))}",
        )
    fn(f"s{ride}/tick", f"scoreboard players add #{ride} xp 1")
    for to in (0, 1):
        fn(f"s{ride}/tick", f"execute if score #{ride}to xp matches {to} if score #{ride} xp matches {ends[to] + 11}.. run {stop(ride)}")
    fn(
        f"s{ride}/reset",
        f"execute as @e[tag={rider}] run function xp:s{ride}/off",
        f"tag @e[tag=xp{ride}_landed] remove xp{ride}_landed",
        *clean_up,
        f"fill {boxes[1]} {FILLER} strict",
        f"fill {boxes[0]} {PLATFORM} strict",
        f"scoreboard players set #{ride}at xp 0",
        stop(ride),
    )
    return ends


def boarding(ride, up, *rider, begin=()):
    """The function s<ride>/step, to be run in each tick of a ride, after its `pose`.

    Whoever is on the platform becomes a passenger, and who has left it isn't one any more.
    up: from the carrier to the platform's top. rider: commands for each passenger in each tick.
    begin: commands for a new one, before those.
    """
    tag = f"xp{ride}_rider"
    fn(
        f"s{ride}/step",
        *(f"scoreboard players operation #{v} xp = #{ride}{v} xp" for v in POSE),
        f"execute as @e[tag={tag}] run function xp:s{ride}/rider",
        f"execute at @e[tag=xp{ride}_floor] positioned ~-1.5 ~{num(up)} ~-1.5 as @e[{RIDERS},tag=!{tag},dx=2,dy=1,dz=2] run function xp:s{ride}/board",
    )
    # The box in the last line touches people beside the platform too. So look at where their middle is.
    fn(f"s{ride}/board", "function xp:ride/measure", f"execute if score #on xp matches 1 if score @s xp_oy matches -500.. run function xp:s{ride}/begin")
    fn(f"s{ride}/rider", "function xp:ride/measure", f"execute if score #on xp matches 0 run return run function xp:s{ride}/off", "execute if score @s xp_oy matches ..-700 run function xp:ride/catch", *rider)
    fn(f"s{ride}/begin", f"tag @s add {tag}", "gamemode adventure @s[type=player]", "function xp:ride/begin", *begin, f"function xp:s{ride}/rider")


def pressed(key):
    return f'predicate {{type:"minecraft:entity_properties",entity:"this",predicate:{{"minecraft:type_specific/player":{{input:{{{key}:true}}}}}}}}'


def dot(out, x, z):
    """#out = the part of (x, z) that is along the way the platform goes."""
    return [
        f"scoreboard players operation {out} xp = {x} xp",
        f"scoreboard players operation {out} xp *= #ax xp",
        f"scoreboard players operation #t xp = {z} xp",
        "scoreboard players operation #t xp *= #az xp",
        f"scoreboard players operation {out} xp += #t xp",
        f"scoreboard players operation {out} xp /= #c1000 xp",
    ]


def clamp(score, most):
    return [f"execute if score {score} matches {most}.. run scoreboard players set {score} {most}", f"execute if score {score} matches ..-{most} run scoreboard players set {score} -{most}"]


def ride_functions():
    """What the rides share."""
    fn("ride/pose", *(f"$scoreboard players set #$(r){v} xp $({v})" for v in POSE))
    fn(
        "ride/measure",  # where on the platform someone is, and whether that is on it at all (#on)
        *(f"execute store result score @s xp_o{v} run data get entity @s Pos[{i}] 1000" for i, v in enumerate("xyz")),
        *(f"scoreboard players operation @s xp_o{v} -= #{v} xp" for v in "xyz"),
        "scoreboard players set #on xp 0",
        "execute if score @s xp_ox matches -1600..1600 if score @s xp_oz matches -1600..1600 if score @s xp_oy matches -2500..2200 run scoreboard players set #on xp 1",
    )
    # The safety net: who has sunk into the floor after all is put back on it. (Less than 0.7 blocks may be
    # what a slow connection makes of someone who is rising.)
    fn(
        "ride/catch",
        "scoreboard players operation #t xp = #y xp",
        "execute store result storage xp:ride y double 0.001 run scoreboard players add #t xp 200",
        "function xp:ride/catch_at with storage xp:ride",
        "scoreboard players add #caught xp 1",
    )
    fn("ride/catch_at", "$execute at @s run tp @s ~ $(y) ~")
    fn(
        "ride/begin",
        "scoreboard players operation @s xp_rx = @s xp_ox",
        "scoreboard players operation @s xp_rz = @s xp_oz",
        *(f"scoreboard players set @s xp_{v} 0" for v in ("age", "free", "lag")),
    )
    # Keeping one's place: xp_rx, xp_rz is where on the platform a passenger was when they got on, or
    # last walked to. #ex, #ez is how far they are from it, and #ahead how much of that is the way the
    # platform goes. The server sees players late, so they always seem to be behind, the more so the
    # slower their connection is. What they seem to be when they have got going (tick 25) is taken for
    # that (xp_lag) and left alone.
    fn(
        "ride/error",
        "scoreboard players add @s xp_age 1",
        "execute if score @s xp_free matches 1.. run scoreboard players remove @s xp_free 1",
        *(f"execute if entity @s[type=player] if {pressed(key)} run scoreboard players set @s xp_free 10" for key in ("forward", "backward", "left", "right")),
        "execute if score @s xp_free matches 1.. run scoreboard players operation @s xp_rx = @s xp_ox",
        "execute if score @s xp_free matches 1.. run scoreboard players operation @s xp_rz = @s xp_oz",
        "execute if score @s xp_free matches 1.. if score @s xp_age matches 25.. run scoreboard players set @s xp_lag 0",
        *(line for v in "xz" for line in (f"scoreboard players operation #e{v} xp = @s xp_o{v}", f"scoreboard players operation #e{v} xp -= @s xp_r{v}")),
        *dot("#ahead", "#ex", "#ez"),
        "execute if score @s xp_age matches 25 unless score @s xp_free matches 1.. run scoreboard players operation @s xp_lag = #ahead xp",
        "scoreboard players operation #ahead xp -= @s xp_lag",
        "execute if score @s xp_age matches ..24 run scoreboard players set #ahead xp 0",
        *clamp("#ahead xp", 700),
    )
    fn("ride/attributes", *(f"$attribute @s {a} base set $({v})" for v, a in (("f", "friction_modifier"), ("d", "air_drag_modifier"), ("g", "gravity"))))
    fn(
        "ride/set_attributes",
        *(f"execute store result storage xp:ride {v} double {num(1 / POSE[v])} run scoreboard players get #{score} xp" for v, score in (("f", "own"), ("d", "d"), ("g", "g"))),
        "function xp:ride/attributes with storage xp:ride",
    )
    fn(
        "ride/release",
        *(f"attribute @s {a} base reset" for a in ("friction_modifier", "air_drag_modifier", "gravity", "explosion_knockback_resistance")),
        "team leave @s",
        "scoreboard players reset @s xp_slot",
    )


# ---- Passengers who are shoved ------------------------------------------------------------------------------

SLOTS = 4  # passengers at a time: each has a camel and a team of their own


def shoves(ride):
    """The functions for passengers who are shoved along by a camel that nobody sees.

    Each camel is in a team with its passenger, with the rule that members only bump into each other:
    so it leaves everybody else alone, and passengers don't push each other aside. It is BEHIND blocks
    behind the middle of the platform, and sideways where its passenger should be, or a bit further on
    the side they have strayed to, which shoves them back. If they are ahead or behind, the ground gets
    less or more slippery for them.
    """
    tag = f"xp{ride}_rider"
    places = [f"execute if score @s xp_slot matches {s} as @e[tag=xp{ride}_push{s}] run function xp:ride/place" for s in range(1, SLOTS + 1)]
    slots = [
        f"execute unless score @s xp_slot matches 1.. unless entity @e[tag={tag},scores={{xp_slot={s}}}] run function xp:s{ride}/begin_{s}"
        for s in range(1, SLOTS + 1)
    ]
    boarding(ride, FLOOR_UP, "function xp:ride/steer", *places, "function xp:ride/set_attributes", begin=slots)
    for s in range(1, SLOTS + 1):
        # The rule is called "pushOtherTeams", but what it means is: members push only members.
        fn("setup/teams", f"team add xp_{ride}_{s}", f"team modify xp_{ride}_{s} collisionRule pushOtherTeams", f"team modify xp_{ride}_{s} friendlyFire false", f"team modify xp_{ride}_{s} seeFriendlyInvisibles false")
        camel = mob("camel", [f"xp{ride}_solid", f"xp{ride}_camel", f"xp{ride}_camel{s}"], CAMEL, team=None)
        fn(
            f"s{ride}/begin_{s}",
            f"scoreboard players set @s xp_slot {s}",
            f"team join xp_{ride}_{s} @s",
            "execute at @s run " + carry(ride, f"push{s}", None, [camel]),  # (`place` puts it in its place at once)
            f"team join xp_{ride}_{s} @e[tag=xp{ride}_camel{s}]",
        )
        fn(f"s{ride}/off", f"execute if score @s xp_slot matches {s} run function xp:s{ride}/end_{s}")
        fn(
            f"s{ride}/end_{s}",
            f"team join xp_solid @e[tag=xp{ride}_camel{s}]",
            f"execute as @e[tag=xp{ride}_camel{s}] run tp @s ~ -100 ~",
            f"kill @e[tag=xp{ride}_camel{s}]",
            f"kill @e[tag=xp{ride}_push{s}]",
        )


def shove_functions():
    fn(
        "ride/steer",
        "function xp:ride/error",
        "scoreboard players operation #own xp = #f xp",  # the friction for this one
        # A block ahead: 0.34 more friction, which makes them about 0.03 blocks per tick slower.
        # (While they are lifted, #f is 0, and they aren't on the ground.)
        "scoreboard players operation #ahead xp *= #c340 xp",
        "scoreboard players operation #ahead xp /= #c1000 xp",
        "execute unless score #f xp matches 0 run scoreboard players operation #own xp += #ahead xp",
        # The camel's place: the passenger's, plus 3 times what they are off, without what is along the way.
        *(line for v in "xz" for line in (f"scoreboard players operation #e{v} xp *= #c3 xp", f"scoreboard players operation #e{v} xp += @s xp_r{v}", *clamp(f"#e{v} xp", 2500))),
        *dot("#along", "#ex", "#ez"),
        f"scoreboard players add #along xp {round(BEHIND * 1000)}",
        *(
            line
            for v in "xz"
            for line in (
                f"scoreboard players operation #t xp = #a{v} xp",
                "scoreboard players operation #t xp *= #along xp",
                "scoreboard players operation #t xp /= #c1000 xp",
                f"scoreboard players operation #e{v} xp -= #t xp",
                f"scoreboard players operation #e{v} xp += #{v} xp",
            )
        ),
        "scoreboard players operation #ey xp = #y xp",
        f"scoreboard players remove #ey xp {round((HIGH - REACH) * 1000)}",
    )
    fn("ride/place", *(f"execute store result entity @s Pos[{i}] double 0.001 run scoreboard players get #e{v} xp" for i, v in enumerate("xyz")))


def straight(distance, way):
    return [way] * round(distance / CRUISE)


def bent(first, radius, second):
    """Ways for `first` blocks north, a quarter turn to the east and `second` blocks east."""
    quarter = round(radius * math.pi / 2 / CRUISE)
    angles = [(i + 0.5) * math.pi / 2 / quarter for i in range(quarter)]
    return straight(first, (0, -1)) + [(math.sin(a), -math.cos(a)) for a in angles] + straight(second, (1, 0))


COAST = 14  # ticks until someone stands still who isn't shoved any more


def shoved(ways):
    """How someone goes who is shoved these ways, a unit vector per tick, and then coasts to a stop.

    Returns (where they are after each tick, the share of their speed that ground or air must take in
    each tick). With that share they go CRUISE per tick whichever way (a shove is stronger askew).
    """
    x = z = vx = vz = 0
    places, shares = [], []
    for ax, az in [*ways, *[(0, 0)] * COAST]:
        most = max(abs(ax), abs(az)) or 1
        share = SHOVE / most / CRUISE
        x, z = x + vx, z + vz
        vx, vz = vx * (1 - share) + SHOVE * ax / most, vz * (1 - share) + SHOVE * az / most
        places.append((x, z))
        shares.append(share)
    return places, shares


def friction(share):
    """The value of `friction_modifier` with which the ground takes that share of one's speed per tick."""
    return (1 - (1 - share) / 0.91) / 0.4


def drag(share):
    """The value of `air_drag_modifier` with which the air does."""
    return share / 0.09


def lifted(speeds, drags):
    """Gravity per tick with which someone who stands rises at these speeds, and then hovers."""
    out, before = [], 0
    for v, d in zip([*speeds, 0], drags):
        out.append(before - v / (1 - 0.02 * d))
        before = v
    return out


def floor_behind(speeds):
    """Heights of a floor, per tick, under someone who is `lifted` like this.

    It keeps two ticks behind, as it must never get into their feet. In the end they drop on it, and
    it settles 3 * UNDER lower than they have been lifted."""
    end = sum(speeds)
    return [0, 0, *(max(h - UNDER, 0) for h in cumulative([0, *speeds, 0])), end - 2 * UNDER, end - 3 * UNDER]


# ---- The test of a ride --------------------------------------------------------------------------------------

# A mannequin moves as a player does, but the server moves it.
DOLL = 'CustomName:"Passenger",Silent:1b,hide_description:1b'


def doll(where, tag="xp_test"):
    return f'summon mannequin {pos(where)} {{Tags:["xp_dolls","{tag}","xp_can_ride"],{DOLL}}}'


SPOTS = {"xp_test": (0, 0, 0), "xp_test2": (-0.9, 0, 0.8)}


def test_ride(station, letter, ends, places, names, under_way, within, extra=None):
    """Two mannequins stand on the platform and ride there and back.

    names: of the buttons, at place 0 and at place 1. under_way[to](tick): where the middle of the floor
    is `tick` ticks into the move. within: how far from their place the dolls may be.
    extra(to, t): more checks; t is when the ride to `to` begins to move.
    """
    ride = f"{station}{letter.lower()}"
    cells = [[(x + i, y, z + j) for i in range(3) for j in range(3)] for x, y, z in places]
    for tag, spot in SPOTS.items():
        test(station, now(station), doll(plus(top(places[0]), *spot), tag))
    idle(station, 20)
    for to in (1, 0):
        t, name, end = press(station, f"{letter}_{names[1 - to]}"), f"{letter}_{names[1 - to]}", ends[to]
        check(station, t + 5, f"{name}_clock", f"if score #{ride} xp matches 6")
        for tag, spot in SPOTS.items():
            for part in (1, 2, 3):
                tick = (end - MOVE) * part // 4
                # (functions run before mobs move: what they see of those is a tick old)
                check(station, t + MOVE + tick, f"{name}_{tag}_on_board_{part}", near(plus(under_way[to](tick - 1), *spot), tag, within))
            check(station, t + end + 9, f"{name}_{tag}_arrived", near(plus(top(places[to]), *spot), tag, within))
            check(station, t + end + 14, f"{name}_{tag}_free", f"if entity @e[tag={tag},tag=!xp{ride}_rider,team=]")
        if extra:
            extra(to, t + MOVE)
        else:  # nobody needs the safety net when all is well
            test(station, t, "scoreboard players set #caught xp 0")
            check(station, t + end, f"{name}_nobody_caught", "if score #caught xp matches 0")
        check(station, t + end, f"{name}_platform_there", all_blocks(cells[to], PLATFORM))
        check(station, t + end, f"{name}_other_place_free", all_blocks(cells[1 - to], FILLER))
        check(station, t + end + 4, f"{name}_no_entities", f"unless entity @e[tag=xp{ride}] unless entity @e[tag=xp{ride}_solid]")
        idle(station, end + 40)
    press(station, f"{letter}_{names[0]}")
    idle(station, MOVE + 30)  # in the middle of a move
    t = press(station, f"{letter}R")
    check(station, t + 5, f"{letter}_reset_no_entities", f"unless entity @e[tag=xp{ride}] unless entity @e[tag=xp{ride}_rider]")
    check(station, t + 5, f"{letter}_reset_platform", all_blocks(cells[0], PLATFORM))
    check(station, t + 5, f"{letter}_reset_other_place", all_blocks(cells[1], FILLER))
    test(station, t + 6, "kill @e[tag=xp_dolls]")
    idle(station, 40)


# ---- Station 9: ferries ----------------------------------------------------------------------------------------

AWAY = 16  # how far the straight ones go
BEND = (8, 5, 6)  # the others: north, a quarter turn of this radius, east
BEND_BY = (BEND[1] + BEND[2], -BEND[0] - BEND[1])


def station9(x0):
    board(
        x0,
        "9. Ferries without the warning",
        [
            (
                "DO",
                [
                    "Five ferries, A to E. Step on the planks, press the button on the post beside them. The button over there "
                    "sends it back; each button also calls it. First stand still. Then walk, sprint, sneak and jump on the way. "
                    "Get on late, or off again. If you fall, you are put back here.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- A, standing: do you keep your place? Jumping: do you come down where you were, or drift back there?",
                    "- A: do you feel anything that isn't there, or can you not click something?",
                    "- B: lean on the fence, at the front, the back and a side, while it goes. Does it shake, stop you, or let you through?",
                    "- C: goes round a corner and down, and on the way back up. Do you fall through? Is it odd to walk on the way up?",
                    "- D: does your view ever flash, for the blink of an eye? Anything to hear or to see overhead?",
                    "- E: walk about. How late does it follow your keys? (Jumping does nothing, and sneaking only shakes you.)",
                    "- The view bobs in A to D (Options, Video Settings, View Bobbing). Not in E?",
                ],
            ),
            (
                "HOW",
                [
                    "A, B, C: an invisible mob shoves you along. D: the same by blasts far away that nobody sees. "
                    "E: you ride an invisible seat that follows your keys. You look as if you sat, to others.",
                ],
            ),
        ],
    )
    for letter, left, notes in (
        ("A", 13, ["shoved along"]),
        ("B", 22, ["shoved along,", "with a fence"]),
        ("C", 31, ["shoved round", "a corner, down", "and up again"]),
        ("D", 49, ["pushed by", "hidden blasts"]),
        ("E", 58, ["you ride,", "but you can", "walk about"]),
    ):
        ride, places = ferry_site(9, letter, x0 + left, {"C": -4, "E": 4}.get(letter, 0), notes)
        if letter in "ABC":
            shove_ferry(letter, ride, places, railing="shulker" if letter == "B" else None)
        else:
            {"D": blast_ferry, "E": seat_ferry}[letter](letter, ride, places)
    put_back(9, x0 + 10, x0 + 78, -AWAY - 12, f"{x0 + 24}.5 {G + 1} 3.5")
    return 80


def ferry_site(station, letter, x, rise, notes):
    """The banks, docks and buttons of a ferry whose resting place here has its low corner at (x, G, -3).

    It goes AWAY blocks north, or with a `rise` round the corner BEND. Returns its ride and resting places.
    """
    ride = f"{station}{letter.lower()}"
    here = (x, G, -3)
    if rise:
        there = plus(here, BEND_BY[0], rise, BEND_BY[1])
        fx, fy, fz = there
        dock, over_there = (fx + 3, fz - 2, fx + 7, fz + 4), (fx + 4, fz - 1)
    else:
        there = plus(here, 0, 0, -AWAY)
        dock, over_there = (x - 1, -AWAY - 8, x + 5, -AWAY - 4), (x + 4, -AWAY - 4)
    fn(
        "setup/build",
        f"fill {dock[0]} {there[1] - 1} {dock[1]} {dock[2]} {there[1] - 1} {dock[3]} stone",
        f"fill {dock[0]} {there[1]} {dock[1]} {dock[2]} {there[1]} {dock[3]} grass_block",
    )
    desk(x + 4, f"{station}{letter}_there", [letter, *notes], f"function xp:s{ride}/button", z=1)
    desk(over_there[0], f"{station}{letter}_back", [letter, *notes], f"function xp:s{ride}/button", base=there[1], z=over_there[1])
    desk(x + 2, f"{station}{letter}R", ["RESET", f"ferry {letter}"], f"function xp:s{ride}/reset", reset=True)
    return ride, [here, there]


def shove_ferry(letter, ride, places, station=9, railing=None):
    """A ferry whose passengers are shoved along by camels that nobody sees (`shoves`).

    railing: the kind of `fence` that goes along, if any.
    """
    shoves(ride)
    rise = places[1][1] - places[0][1]
    ways, under_way = {}, {}
    for to in (0, 1):
        begin, end = top(places[1 - to]), top(places[to])
        goes = bent(*BEND) if rise else straight(AWAY, (0, -1))
        if not to:
            goes = [(-x, -z) for x, z in goes[::-1]]
        path, shares = shoved(goes)
        # What is missing to the exact place, a few hundredths, is spread over the whole way.
        n, off = len(path), (end[0] - begin[0] - path[-1][0], end[2] - begin[2] - path[-1][1])
        assert math.hypot(*off) < 0.12, off
        path = [(x + off[0] * (t + 1) / n, z + off[1] * (t + 1) / n) for t, (x, z) in enumerate(path)]
        height, gravity = [0.0] * n, [0.08] * n
        frictions, drags = [friction(s) for s in shares], [1.0] * n
        if rise and to:  # Down: one stays on the ground, as one falls faster than it sinks.
            sinks = eased(rise, 0.06, 12)
            height = [0.0] * 15 + cumulative(sinks)
            height += [float(rise)] * (n - len(height))
        elif rise:  # Up: one hovers, and the air must take as much of the speed as the ground else does.
            first, speeds = 15, eased(-rise + 3 * UNDER, 0.07, 12)
            for t, g in enumerate(lifted(speeds, [drag(s) for s in shares[first:]])):
                gravity[first + t], frictions[first + t], drags[first + t] = g, 0.0, drag(shares[first + t])
            height = [0.0] * first + floor_behind(speeds)
            assert len(height) < len(goes)
            height += [height[-1]] * (n - len(height))
        floor = [plus(begin, x, h, z) for (x, z), h in zip(path, height)]
        # The camels are summoned in the first tick and shove from the second one on.
        goes, floor = goes[:1] + goes, [begin, *floor]
        frictions, drags, gravity = frictions[:1] + frictions, drags[:1] + drags, gravity[:1] + gravity
        show, moves = [ghast_floor(ride, begin)], []
        if railing:
            show += [line for dx, dz, block in FENCE for line in fence(ride, plus(begin, dx, 0, dz), block, railing)]
        for t, p in enumerate(floor):
            before = floor[t - 1] if t else begin
            moves.append((t, pose(ride, p, goes[t] if t < len(goes) else (0, 0), frictions[t], drags[t], gravity[t])))
            moves.append((t, f"tp @e[tag=xp{ride}_floor] {pos(plus(p, 0, -FLOOR_UP, 0))}"))
            moves.append((t, f"function xp:s{ride}/step"))
            if railing:
                by = " ".join("~" + num(a - b) for a, b in zip(p, before))
                moves.append((t, f"execute as @e[tag=xp{ride}_fence] at @s run tp @s {by}"))
        moves.append((len(goes), f"team join xp_solid @e[tag=xp{ride}_camel]"))  # no more shoves: everybody coasts to a stop
        note = "a mob that nobody sees shoves you along" + ("; a fence moves with you" if railing else "")
        ways[to] = {"note": note, "show": show, "moves": moves, "length": len(floor) + 1}
        under_way[to] = lambda t, floor=floor: floor[t]
    ends = platform(station, letter, places, ways)

    def extra(to, t):
        """What isn't ideal: a push, a jump, getting on and off under way, someone beside the platform."""
        if not to:
            return
        start, late, middle = top(places[0]), 60, lambda t: under_way[1](t - 1)
        test(9, t + 42, "execute as @e[tag=xp_test] at @s run tp @s ~0.3 ~ ~-0.35")
        check(9, t + 43, "A_shifted", near(plus(middle(43), 0.3, 0, -0.35), "xp_test", 0.15))
        check(9, t + 118, "A_back_at_its_place", near(middle(118), "xp_test", 0.15))
        test(9, t + 84, "data modify entity @e[tag=xp_test2,limit=1] Motion[1] set value 0.42d")
        check(9, t + 90, "A_jumps", near(plus(middle(90), -0.9, 1.25, 0.8), "xp_test2", 0.4))
        check(9, t + 98, "A_lands_not_far_off", near(plus(middle(98), -0.9, 0, 0.8), "xp_test2", 0.45))
        # Someone stands on the bank in the way of the camels.
        test(9, t - 20, doll(plus(start, 0, 0, 2.2), "xp_test3"))
        check(9, t + 40, "A_bystander_stands_still", near(plus(start, 0, 0, 2.2), "xp_test3", 0.01))
        # They step on board under way, ride along and get off again.
        test(9, t + late, f"tp @e[tag=xp_test3] {pos(plus(middle(late), 0.9, 0, 0.9))}")
        test(9, t + late + 20, "execute as @e[tag=xp_test3] at @s run tp @s ~ ~-1 ~")  # into the floor
        check(9, t + late + 40, "A_latecomer_rides_along", near(plus(middle(late + 40), 0.9, 0, 0.9), "xp_test3", 0.6))
        test(9, t + late + 41, f"tp @e[tag=xp_test3] {pos(plus(start, 0, 0, 2.2))}")
        check(9, t + late + 60, "A_who_gets_off_is_free", f"positioned {pos(plus(start, 0, 0, 2.2))} if entity @e[tag=xp_test3,team=,tag=!xp{ride}_rider,distance=..0.5]")
        test(9, t + late + 61, "kill @e[tag=xp_test3]")

    def rails(to, t):
        """The fence's mobs are there, one per piece in each passenger's team, and go along."""
        n = len(FENCE)
        check_count(station, t + 5, f"{letter}_{to}_rails_count", f"@e[tag=xp{ride}_rail]", n * SLOTS)
        for s in (1, SLOTS):
            check_count(station, t + 5, f"{letter}_{to}_rails_slot{s}", f"@e[tag=xp{ride}_rail,team=xp_{ride}_{s}]", n)
        # The piece on the right, its solid cube half a block up, half way (within a tick's way, as mobs that
        # ride are put in place after the functions have run).
        for part in (2, 3):
            tick = (ends[to] - MOVE) * part // 4
            where = plus(under_way[to](tick), 2, 0.5, 0)
            check(station, t + tick, f"{letter}_{to}_rail_goes_{part}", near(where, f"xp{ride}_rail,team=xp_{ride}_1", 0.12))

    if station == 9:
        test_ride(9, letter, ends, places, ("there", "back"), under_way, 0.2, extra if letter == "A" else None)
    else:
        test_ride(station, letter, ends, places, ("there", "back"), under_way, 0.2, rails)


FENCE = [(side * 2, along, "oak_fence[north=true,south=true]") for side in (-1, 1) for along in (-1, 0, 1)]
FENCE += [(along, side * 2, "oak_fence[east=true,west=true]") for side in (-1, 1) for along in (-1, 0, 1)]
RAIL_GHAST = 0.25  # the scale at which a happy ghast is a cube of 1 block, as a shulker is


def fence(ride, where, block, kind):
    """Commands that summon a piece of a fence. `where` is the middle of the floor's top under it.

    Its solid part is a cube of 1 block, half a block up, so that nobody jumps over it.
      shulker: an invisible shulker that shoves nobody (9B: it is in "xp_solid", whose rule is "never").
      ghasts: an invisible happy ghast for each passenger slot, in that slot's team, so that it shoves
        that passenger out of itself and nobody else (11A). They ride a carrier, as the shulker does.
      loose: the same ghasts, and the fence's look, by themselves; each is teleported along (11B).
      shulkers: like `ghasts`, with shulkers (11C).
    """
    low = plus(where, 0, 0.5, 0)  # the middle of the bottom of the solid cube
    if kind == "shulker":
        return [carry(ride, "fence", low, [mob("shulker", [f"xp{ride}_solid"], 1), riding(ride, block, (-0.5, -0.5, -0.5))])]
    species, scale = ("shulker", 1) if kind == "shulkers" else ("happy_ghast", RAIL_GHAST)
    tags = [f"xp{ride}_solid", f"xp{ride}_rail", *([f"xp{ride}_fence"] if kind == "loose" else [])]
    mobs = [mob(species, tags, scale, team=f"xp_{ride}_{s}", extra=["NoGravity:1b"]) for s in range(1, SLOTS + 1)]
    if kind == "loose":
        look = display(block, [f"xp{ride}", f"xp{ride}_fence"], (-0.5, 0, -0.5), "teleport_duration:1,brightness:{sky:15,block:0},")
        return [*(f"summon {species} {pos(low)} {m}" for m in mobs), f"summon block_display {pos(where)} {{{look}}}"]
    # A happy ghast sits an eighth of its height over what it rides; a shulker right on it.
    up = 0.5 * scale if species == "happy_ghast" else 0
    carrier = plus(low, 0, -up, 0)
    return [carry(ride, "fence", carrier, [*mobs, riding(ride, block, (-0.5, where[1] - carrier[1], -0.5))])]


# ---- Station 11: a fence that shoves --------------------------------------------------------------------------
#
# 9B's fence could be walked through: a solid thing that moves into someone doesn't push them, and once inside it
# they can walk about in it freely. Mobs shove who overlaps with them (each of them adds 0.05 blocks a tick, away
# from its middle), but only whom the teams' collision rules allow. 9B's shulkers were in "xp_solid" (rule
# "never"), and a passenger's team lets only its own members shove them (the camel), so nothing could. Here every
# piece of the fence has one mob in each passenger slot's team. A happy ghast is solid for everybody while it
# "keeps still" (a timer, which the summon sets far ahead), whether it moves or not.


def station11(x0):
    board(
        x0,
        "11. A fence that shoves",
        [
            (
                "DO",
                [
                    "Three ferries like 9B: shoved along, with a fence round the planks. Step on, press the button on the post. "
                    "While it goes, walk into the fence: at the front, the back and the sides, and sprint into it. Stand at "
                    "the edge, leaning on it. Jump against it. Then try 9B again to compare.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- Can you get through, or into it? If you get into it, does it push you back on board?",
                    "- Does it shake you, or your view, when you lean on it?",
                    "- A against B: does the fence lag behind the planks in B, or shove you about?",
                    "- C against A: is there any difference?",
                ],
            ),
            (
                "HOW",
                [
                    "The fence you see is a picture. What stops you: A, invisible happy ghasts of the size of a block, which ride "
                    "with the planks. B: the same ghasts, teleported along every tick by themselves. C: invisible shulkers, which "
                    "ride as in A. In all three they shove whoever is in them, as mobs do, unlike 9B's.",
                ],
            ),
        ],
    )
    for letter, left, notes, railing in (
        ("A", 13, ["fence of happy", "ghasts that ride"], "ghasts"),
        ("B", 22, ["fence of happy", "ghasts, each", "teleported"], "loose"),
        ("C", 31, ["fence of", "shulkers that", "shove"], "shulkers"),
    ):
        ride, places = ferry_site(11, letter, x0 + left, 0, notes)
        shove_ferry(letter, ride, places, station=11, railing=railing)
    put_back(11, x0 + 10, x0 + 38, -AWAY - 12, f"{x0 + 24}.5 {G + 1} 3.5")
    return 40


# Passengers who are pushed by blasts. An explosion pushes everyone in its range away from its middle,
# towards their eyes, and players' games add that to their speed. The push is 1 at the middle and 0 at
# twice the power, by how far the feet are, less `explosion_knockback_resistance`. A minecart with TNT
# has any power we like, goes off at once when a burning arrow hurts it (a command can say so), is
# silent if the cart is, and doesn't hurt the cart's own team. To keep its smoke from sight, the
# passenger is sent 1000 blocks up, pushed there and sent back, all in one tick: all that their game
# sees in the end is the push.
CART = 0.3  # from the cart to the eyes, which is level with them
POWER = 64
BLAST = 1 - math.hypot(1.62, CART) / (2 * POWER)  # its push without any resistance


def blast_functions():
    fn("setup/teams", "team add xp_mates", "team modify xp_mates friendlyFire false", "team modify xp_mates collisionRule never")
    fn(
        "ride/blast",  # pushes by #px, #pz hundred-thousandths of a block per tick
        "execute at @s run tp @s ~ ~1000 ~",
        *(f"execute unless score #p{v} xp matches -20..20 at @s run function xp:ride/blast_{v}" for v in "xz"),
        "execute at @s run tp @s ~ ~-1000 ~",
    )
    for v, offset in (("x", "~{} ~ ~"), ("z", "~ ~ ~{}")):
        fn(
            f"ride/blast_{v}",
            f"scoreboard players operation #p xp = #p{v} xp",
            "execute if score #p xp matches ..-1 run scoreboard players operation #p xp *= #c-1 xp",
            # The resistance is 1 - push / BLAST.
            f"scoreboard players operation #p xp *= #c{round(-1000 / BLAST)} xp",
            "execute store result storage xp:ride p double 0.00000001 run scoreboard players add #p xp 100000000",
            "function xp:ride/resist with storage xp:ride",
            *(
                f"execute if score #p{v} xp matches {sign} anchored eyes positioned ^ ^ ^ positioned {offset.format(num(by))} "
                f'run summon tnt_minecart ~ ~ ~ {{Tags:["xp_cart"],Silent:1b,NoGravity:1b,explosion_power:{POWER}f,explosion_speed_factor:0f,'
                'Passengers:[{id:"minecraft:arrow",Tags:["xp_fuse"],Fire:100s,Silent:1b}]}'
                for sign, by in (("1..", -CART), ("..-1", CART))
            ),
            "team join xp_mates @e[type=tnt_minecart,tag=xp_cart]",
            "damage @e[type=tnt_minecart,tag=xp_cart,limit=1] 1 arrow by @e[type=arrow,tag=xp_fuse,limit=1]",
            "kill @e[type=arrow,tag=xp_fuse]",
        )
    fn("ride/resist", "$attribute @s explosion_knockback_resistance base set $(p)")
    on_ground = 'predicate {type:"minecraft:entity_properties",entity:"this",predicate:{"minecraft:flags":{is_on_ground:true}}}'
    fn(
        "ride/push",  # keeps a passenger going with the platform, and pushes them back to their place
        "function xp:ride/error",
        f"execute store success score #ground xp if {on_ground}",
        # (mannequins never seem to be: a teleport stops their fall, and only a fall that is stopped counts)
        "execute unless entity @s[type=player] run scoreboard players set #ground xp 1",
        f"scoreboard players set #p xp {round(SHOVE * 100000)}",
        f"execute if score #ground xp matches 0 run scoreboard players set #p xp {round(CRUISE * 0.09 * 100000)}",
        "execute if score #ground xp matches 0 run scoreboard players set #ahead xp 0",
        "execute if score #ground xp matches 0 run scoreboard players set #ex xp 0",
        # 1.4 for each thousandth of a block: they come back by 3% of the way per tick.
        *clamp("#ex xp", 700),
        "scoreboard players operation #ahead xp *= #c14 xp",
        "scoreboard players operation #ahead xp /= #c10 xp",
        "scoreboard players operation #p xp -= #ahead xp",
        "scoreboard players operation #pz xp = #p xp",
        "scoreboard players operation #pz xp *= #az xp",
        "scoreboard players operation #pz xp /= #c1000 xp",
        # (across: this is only right for ways along z)
        "scoreboard players operation #px xp = #ex xp",
        "scoreboard players operation #px xp *= #c-14 xp",
        "scoreboard players operation #px xp /= #c10 xp",
        "execute unless score #az xp matches 0 run function xp:ride/blast",
    )


def blast_ferry(letter, ride, places):
    boarding(ride, FLOOR_UP, "function xp:ride/push", begin=["team join xp_mates @s"])
    ways, under_way = {}, {}
    for to in (0, 1):
        begin, end = top(places[1 - to]), top(places[to])
        pushes = [SHOVE] * round(AWAY / CRUISE) + [0] * COAST
        d = v = 0
        gone = []
        for p in pushes:
            v += p
            d += v
            v *= KEPT
            gone.append(d)
        floor = [plus(begin, 0, 0, (end[2] - begin[2]) * d / gone[-1]) for d in gone]
        moves = []
        for t, p in enumerate(floor):
            along = (0, (-1 if to else 1) if pushes[t] else 0)
            moves += [(t, pose(ride, p, along)), (t, f"tp @e[tag=xp{ride}_floor] {pos(plus(p, 0, -FLOOR_UP, 0))}"), (t, f"function xp:s{ride}/step")]
        ways[to] = {"note": "blasts far away push you along", "show": [ghast_floor(ride, begin)], "moves": moves, "length": len(floor) + 1}
        under_way[to] = lambda t, floor=floor: floor[t]
    ends = platform(9, letter, places, ways)

    def extra(to, t):
        if to:
            test(9, t + 42, "execute as @e[tag=xp_test] at @s run tp @s ~0.3 ~ ~-0.35")
            check(9, t + 118, f"{letter}_back_at_its_place", near(under_way[1](117), "xp_test", 0.15))
        check_count(9, t + 150, f"{letter}_{to}_nobody_hurt", "@e[tag=xp_dolls,nbt={Health:20f}]", 2)

    test_ride(9, letter, ends, places, ("there", "back"), under_way, 0.2, extra)


# Passengers who ride, and walk. Each sits on a display of their own, which nobody sees. The server moves
# it with the platform, reads which keys the passenger holds, and also moves it about on the platform as
# they would walk. So the platform may go any way it likes, and nobody can get off it on the way.
WALK, SPRINT = 216, 280  # thousandths of a block per tick, as on the ground
SEAT = 0.6  # from the feet of someone who rides to what they ride
COMPASS = (8.0, 0.0, 8.0)


def seat_functions():
    fn("setup/teams", f'summon marker {pos(COMPASS)} {{Tags:["xp_compass"]}}')
    fn(
        "ride/seat",  # as a seat, in every tick
        "scoreboard players set #wx xp 0",
        "scoreboard players set #wz xp 0",
        "execute on passengers if entity @s[type=player] run function xp:ride/legs",
        # They get going and stop as on the ground: half of the way to the new speed in each tick.
        *(
            line
            for v in "xz"
            for line in (
                f"scoreboard players operation @s xp_v{v} += #w{v} xp",
                f"scoreboard players operation @s xp_v{v} /= #c2 xp",
                f"execute if score @s xp_v{v} matches -2..2 run scoreboard players set @s xp_v{v} 0",  # (it rounds down)
                f"scoreboard players operation @s xp_o{v} += @s xp_v{v}",
                *clamp(f"@s xp_o{v}", 1200),
                f"scoreboard players operation #w{v} xp = #{v} xp",
                f"scoreboard players operation #w{v} xp += @s xp_o{v}",
            )
        ),
        "scoreboard players operation #wy xp = #y xp",
        f"scoreboard players add #wy xp {round(SEAT * 1000)}",
        *(f"execute store result entity @s Pos[{i}] double 0.001 run scoreboard players get #w{v} xp" for i, v in enumerate("xyz")),
    )
    keys = {"f": ("forward", "backward"), "s": ("left", "right")}
    fn(
        "ride/legs",  # as the passenger: #wx, #wz is how fast they want to go
        *(f"execute store success score #{k}{i} xp if {pressed(key)}" for k, pair in keys.items() for i, key in enumerate(pair)),
        *(f"scoreboard players operation #{k}0 xp -= #{k}1 xp" for k in keys),
        "execute if score #f0 xp matches 0 if score #s0 xp matches 0 run return 0",
        f"scoreboard players set #speed xp {WALK}",
        f"execute if score #f0 xp matches 1 if {pressed('sprint')} run scoreboard players set #speed xp {SPRINT}",
        f"execute rotated as @s rotated ~ 0 positioned {pos(COMPASS)} run function xp:ride/aim",
        *(
            line
            for i, v in ((0, "x"), (2, "z"))
            for line in (
                f"execute store result score #w{v} xp run data get entity @e[type=marker,tag=xp_compass,limit=1] Pos[{i}] 1000",
                f"scoreboard players remove #w{v} xp {round(COMPASS[i] * 1000)}",
                f"scoreboard players operation #w{v} xp *= #speed xp",
                f"scoreboard players operation #w{v} xp /= #c1000 xp",
            )
        ),
    )
    for f in (-1, 0, 1):
        for s in (-1, 0, 1):
            if f or s:
                n = math.hypot(f, s)
                fn("ride/aim", f"execute if score #f0 xp matches {f} if score #s0 xp matches {s} run tp @e[type=marker,tag=xp_compass] ^{num(s / n)} ^ ^{num(f / n)}")
    fn("ride/get_up", "ride @s dismount", "tp @s ~ ~0.01 ~")  # at where their feet were


def seat_ferry(letter, ride, places):
    # (someone who sneaks gets off: they get a new seat where they are, in the same tick)
    boarding(
        ride,
        3,
        "scoreboard players set #on xp 0",
        f"execute on vehicle if entity @s[tag=xp{ride}_seat] run scoreboard players set #on xp 1",
        f"execute if score #on xp matches 0 run function xp:s{ride}/sit",
    )
    fn(
        f"s{ride}/sit",
        *(f"scoreboard players operation #s{v} xp = @s xp_o{v}" for v in "xz"),
        f'execute at @s run summon block_display ~ ~{SEAT} ~ {{Tags:["xp{ride}","xp{ride}_seat","xp_new"],teleport_duration:1}}',
        *(f"scoreboard players operation @e[tag=xp_new] xp_o{v} = #s{v} xp" for v in "xz"),
        *(f"scoreboard players set @e[tag=xp_new] xp_v{v} 0" for v in "xz"),
        "ride @s mount @e[tag=xp_new,limit=1]",
        "tag @e[tag=xp_new] remove xp_new",
    )
    fn(
        f"s{ride}/step",
        f"tag @e[tag=xp{ride}_seat] add xp_empty",
        f"execute as @e[tag=xp{ride}_seat] on passengers on vehicle run tag @s remove xp_empty",
        "kill @e[tag=xp_empty]",
        f"execute as @e[tag=xp{ride}_seat] run function xp:ride/seat",
    )
    fn(f"s{ride}/off", "execute at @s run function xp:ride/get_up")
    # The same bend as C's, at an even speed, with a gentle start and stop. It also climbs, gently.
    near_end, far_end = top(places[0]), top(places[1])
    line = [(0, 0)]
    for x, z in bent(*BEND):
        line.append((line[-1][0] + x, line[-1][1] + z))
    total = len(line) - 1
    floor, gone = [near_end], 0
    for v in eased(total, 1, 20):
        gone += v
        i = min(int(gone), total - 1)
        x, z = (a + (b - a) * (gone - i) for a, b in zip(line[i], line[i + 1]))
        part = gone / total
        offsets = (x / line[-1][0] * (far_end[0] - near_end[0]), (far_end[1] - near_end[1]) * part * part * (3 - 2 * part), z / line[-1][1] * (far_end[2] - near_end[2]))
        floor.append(plus(near_end, *offsets))
    floor[-1] = far_end
    ways, under_way = {}, {}
    for to in (0, 1):
        path = floor if to else floor[::-1]
        show = [carry(ride, "floor", plus(path[0], 0, -3, 0), floor_picture(ride, 3))]
        moves = []
        # They take their seats a tick before the blocks go, as there is no other floor here.
        for t, p in enumerate([path[0]] * 5 + path, -5):
            moves += [(t, pose(ride, p)), (t, f"tp @e[tag=xp{ride}_floor] {pos(plus(p, 0, -3, 0))}"), (t, f"function xp:s{ride}/step")]
        ways[to] = {"note": "you ride, but you can walk about", "show": show, "moves": moves, "length": len(path) + 1}
        under_way[to] = lambda t, path=path: path[t]
    ends = platform(9, letter, places, ways)
    test_ride(9, letter, ends, places, ("there", "back"), under_way, 0.05)


# ---- Station 10: going up ----------------------------------------------------------------------------------------

RISE = 12


def station10(x0):
    board(
        x0,
        "10. Going up",
        [
            (
                "DO",
                [
                    "Three lifts, A to C. Step on the planks, press the button on the post. After 1.5 seconds it goes up 12 blocks. "
                    "The button upstairs sends it down. First stand still and look around, next time walk about, then jump.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- A, B: you can see the ghast. Is your view smooth, or does it jump 20 times a second? Do you and the ghast shake against each other?",
                    "- A against B: is there any difference? We expect none.",
                    "- C: does it feel like a lift, or do you float? The start, the end?",
                    "- C, walking on the way up: slow, but not as on ice?",
                    "- Do you ever fall through?",
                ],
            ),
            (
                "HOW",
                [
                    "A: in each tick, first you and then the ghast are teleported up by the same 0.1 blocks. B: first the ghast, then you. "
                    "C: your gravity is turned round just so far that you rise at a chosen speed, and the floor follows right behind.",
                ],
            ),
        ],
    )
    for i, (letter, notes) in enumerate((("A", ["teleported:", "you, the ghast"]), ("B", ["teleported:", "the ghast, you"]), ("C", ["gravity turned", "round, gently"]))):
        ride, x = f"10{letter.lower()}", x0 + 12 + 11 * i
        low, high = G, G + RISE
        seen = letter != "C"  # room for a whole ghast, which is 4 blocks wide, and nothing that hides it
        fn(
            "setup/build",
            f"fill {x - 1} {low - 6} 3 {x + 3} {low} 7 smooth_stone",
            f"fill {x - 1 + (not seen)} {low - 5} {3 + (not seen)} {x + 3 - (not seen)} {low} {7 - (not seen)} {FILLER}",
            f"fill {x - 1} {low + 1} 3 {x + 3} {high + 3} 7 {FILLER if seen else 'glass'}",
            f"fill {x} {low + 1} 4 {x + 2} {high + 3} 6 {FILLER}",
            f"fill {x} {low + 1} 7 {x + 2} {low + 3} 7 {FILLER}",
            # Upstairs, a landing south of the shaft. At both ends, a step from it to the planks.
            f"fill {x - 1} {high} 8 {x + 4} {high} 11 smooth_stone",
            f"fill {x - 1} {high + 1} 8 {x + 4} {high + 1} 11 oak_fence",
            f"fill {x} {high + 1} 7 {x + 3} {high + 3} 10 air",
            *(f"fill {a} {low + 1} 11 {a} {high - 1} 11 stone_bricks" for a in (x - 1, x + 4)),
            *(f"fill {x} {y} 7 {x + 2} {y} 7 smooth_stone" for y in (low, high)),
        )
        for where, base in (("up", low), ("down", high)):
            desk(x + 3, f"10{letter}_{where}", [letter, *notes], f"function xp:s{ride}/button", base=base, z=9)
        desk(x + 1, f"10{letter}R", ["RESET", f"lift {letter}"], f"function xp:s{ride}/reset", reset=True)
        (teleport_lift if seen else gravity_lift)(letter, ride, [(x, low, 4), (x, high, 4)])
    return 12 + 11 * 3


def teleport_lift(letter, ride, places):
    up = 4.5
    boarding(ride, up)
    ways, under_way = {}, {}
    for to in (0, 1):
        begin, end = top(places[1 - to]), top(places[to])
        # From a little under the blocks it replaces to a little over those that replace it.
        speeds = eased(end[1] - begin[1] + 2 * UNDER, 0.1, 15)
        heights = [h - UNDER for h in cumulative(speeds)]
        moves = []
        for t, (v, h) in enumerate(zip(speeds, heights)):
            # A hair more than the ghast, or rounding puts their feet a hair inside it, and they fall through.
            people = f"execute as @e[tag=xp{ride}_rider] at @s run tp @s ~ ~{num(v + 0.0002)} ~"
            ghast = f"tp @e[tag=xp{ride}_floor] {pos(plus(begin, 0, h - up, 0))}"
            order = (people, ghast) if letter == "A" else (ghast, people)
            moves += [(t, c) for c in (pose(ride, plus(begin, 0, h - v, 0)), f"function xp:s{ride}/step", *order)]
        note = "teleported by 0.1 blocks a tick: " + ("you, then the ghast" if letter == "A" else "the ghast, then you")
        show = [ghast_floor(ride, plus(begin, 0, -UNDER, 0), 1, seen=True, smooth=0)]
        ways[to] = {"note": note, "show": show, "moves": moves, "length": len(speeds) + 1}
        under_way[to] = lambda t, heights=heights, begin=begin: plus(begin, 0, heights[t], 0)
    ends = platform(10, letter, places, ways)
    test_ride(10, letter, ends, places, ("up", "down"), under_way, 0.15)


def gravity_lift(letter, ride, places):
    boarding(ride, FLOOR_UP, "scoreboard players operation #own xp = #f xp", "function xp:ride/set_attributes")
    thick = 2.0  # twice the air drag: one walks at half the speed, but also stops in half the time
    speeds = eased(RISE + 3 * UNDER, 0.15, 20)
    gravities = lifted(speeds, [thick] * (len(speeds) + 1))
    up = [(h, *((gravities[t], thick) if t < len(gravities) else (0.08, 1.0))) for t, h in enumerate(floor_behind(speeds))]
    # (a fall starts with 0.98 times the gravity: that must be more than the floor sinks)
    down = [(h, 0.12, 1.0) for h in cumulative(eased(-RISE, 0.1, 15))]
    ways, under_way = {}, {}
    for to, ticks in ((1, up), (0, down)):
        begin = top(places[1 - to])
        moves = []
        for t, (h, g, d) in enumerate(ticks):
            p = plus(begin, 0, h, 0)
            moves += [
                (t, pose(ride, p, drag=d, gravity=g, friction=1.0 if d == 1 else 0.0)),
                (t, f"tp @e[tag=xp{ride}_floor] {pos(plus(p, 0, -FLOOR_UP, 0))}"),
                (t, f"function xp:s{ride}/step"),
            ]
        note = "your gravity is turned round, the floor follows" if to else "the floor sinks, and you stay on it"
        ways[to] = {"note": note, "show": [ghast_floor(ride, begin)], "moves": moves, "length": len(ticks) + 1}
        under_way[to] = lambda t, ticks=ticks, begin=begin: plus(begin, 0, ticks[t][0], 0)
    ends = platform(10, letter, places, ways)
    test_ride(10, letter, ends, places, ("up", "down"), under_way, 0.4)


def put_back(station, x1, x2, z1, home):
    fn(
        "tick",
        f"execute as @a[x={x1},y={LAND + 1},z={z1},dx={x2 - x1},dy={ABYSS - LAND - 2},dz={-2 - z1}] run function xp:s{station}/put_back",
    )
    fn(f"s{station}/put_back", "effect give @s slow_falling 1 0 true", f"tp @s {home} 180 0")


# ---- The whole world ----------------------------------------------------------------------------------------


def setup(x1, flight, ferries, port):
    """The functions that build the world when the pack is first loaded."""
    ground = []
    for a in range(-16, x1 + 1, 40):  # (`fill` takes at most 32768 blocks)
        b = min(a + 39, x1)
        ground += [
            f"fill {a} {LAND} 0 {b} {G - 4} {SOUTH} stone",
            f"fill {a} {G - 3} 0 {b} {G - 1} {SOUTH} dirt",
            f"fill {a} {G} 0 {b} {G} {SOUTH} grass_block",
            f"fill {a} {G} {DESK + 2} {b} {G} {DESK + 5} smooth_stone",
        ]
    FUNCTIONS["setup/build"] = [
        *ground,
        *FUNCTIONS["setup/build"],
        *(f"function xp:s{s}/reset" for s in CLOCKS),
        f"setworldspawn -7 {G + 1} {DESK + 6} 180 0",
        "scoreboard players set #built xp 1",
        f"say The stations are ready. In Minecraft 26.4: Multiplayer, Direct Connection, localhost:{port}. Type stop here to quit.",
    ]
    # Keep the stations and the ways of islands and ferries loaded, also without a player near. They are loaded
    # some ticks after `forceload`, so building waits for that.
    areas = [(-16, 0, x1, SOUTH), (flight[0], -160, flight[1], -1), (ferries[0], -32, ferries[1], -1)]
    for a, b, c, d in areas:
        assert ((c >> 4) - (a >> 4) + 1) * ((d >> 4) - (b >> 4) + 1) <= 256  # as much as one `forceload` takes
    loaded = " ".join(f"if loaded {x << 4} {G} {z << 4}" for a, b, c, d in areas for x in range(a >> 4, (c >> 4) + 1) for z in range(b >> 4, (d >> 4) + 1))
    fn("load", "scoreboard objectives add xp dummy", *(f"scoreboard objectives add xp_{o} dummy" for o in ("ox", "oy", "oz", "rx", "rz", "vx", "vz", "age", "free", "lag", "slot")), "execute unless score #built xp matches 1 run function xp:setup/start")
    constants = {int(n) for lines in FUNCTIONS.values() for line in lines for n in re.findall(r"[*/]= #c(-?\d+) xp", line)}
    fn(
        "setup/start",
        *(f"scoreboard players set #{s} xp -1" for s in (*CLOCKS, "test")),
        *(f"scoreboard players set #c{n} xp {n}" for n in sorted(constants)),
        # The mobs people stand on must not shove them aside, as mobs do.
        "team add xp_solid",
        "team modify xp_solid collisionRule never",
        "function xp:setup/teams",
        "gamerule advance_time false",
        "gamerule advance_weather false",
        "gamerule spawn_mobs false",
        "gamerule command_block_output false",
        "gamerule respawn_radius 0",
        "gamerule fall_damage false",
        NOON,
        "weather clear",
        *(f"forceload add {a} {b} {c} {d}" for a, b, c, d in areas),
        "schedule function xp:setup/wait 1t",
    )
    fn("setup/wait", "schedule function xp:setup/wait 1t", f"execute {loaded} run function xp:setup/now")
    fn("setup/now", "schedule clear xp:setup/wait", "function xp:setup/build")


def main():
    args = sys.argv[1:]
    port = "25565"
    if "--port" in args:
        i = args.index("--port")
        port = args[i + 1]
        del args[i : i + 2]
    if len(args) != 1:
        sys.exit(__doc__)
    out = Path(args[0])

    board(
        -11,
        "Client experiments",
        [
            (
                "WHAT THIS IS",
                [
                    "Stations in a row, to the right. Each has a board like this one, and buttons with signs on them. "
                    "Right-click a button to start. The red one clears up.",
                    "New: 11, a fence that shoves, right here. Then the platforms 9 and 10, and 1 to 5, which you have judged already.",
                ],
            ),
            (
                "BEFORE YOU START",
                [
                    "- Options, Video Settings: Render Distance 14 or more, Entity Distance 100% or more.",
                    "- You can fly: press space twice. To fly faster, hold the sprint key.",
                    "- One station at a time, or the frame rate says nothing.",
                ],
            ),
            (
                "AFTERWARDS",
                ['Tell Claude what you saw, by number and letter, for example "1B: smooth, 1C: jerks once a second". Nothing in this world is kept.'],
            ),
        ],
    )
    fn("tick", "tag @a add xp_can_ride")
    ride_functions()
    shove_functions()
    blast_functions()
    seat_functions()
    x, starts = 3, {}
    for station in (station11, station9, station10, station1, station2, station3, station4, station5):
        starts[station] = x
        x += station(x)
    setup(x + 2, (starts[station1], starts[station3] - 1), (starts[station11], starts[station10] - 1), port)
    tests()

    pack = out / "datapacks" / "xp"
    files = {f"data/xp/function/{name}.mcfunction": "\n".join(lines) + "\n" for name, lines in FUNCTIONS.items()}
    for tag in ("load", "tick"):
        files[f"data/minecraft/tags/function/{tag}.json"] = json.dumps({"values": [f"xp:{tag}"]}) + "\n"
    # The pack format of 26.4, as in src/version/mod.rs.
    files["pack.mcmeta"] = json.dumps({"pack": {"description": "Client experiments", "min_format": 129, "max_format": 129}}) + "\n"
    for name, content in files.items():
        path = pack / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    layers = [("bedrock", 1), ("stone", LAND + 64 - 4), ("dirt", 3), ("grass_block", 1)]
    flat = {"biome": "minecraft:plains", "features": False, "lakes": False, "layers": [{"block": f"minecraft:{b}", "height": h} for b, h in layers]}
    properties = {
        "gamemode": "creative",
        "force-gamemode": "true",
        "difficulty": "peaceful",
        "level-seed": "1",
        "level-type": "minecraft:flat",
        "generator-settings": json.dumps(flat, separators=(",", ":")),
        "generate-structures": "false",
        "spawn-protection": "0",
        # Displays are sent up to 160 blocks away, but never beyond the view distance (in chunks).
        "view-distance": "14",
        "simulation-distance": "10",
    }
    (out / "server.properties.example").write_text("".join(f"{k}={v}\n" for k, v in properties.items()), encoding="utf-8")
    print(f"{len(ISLAND)} blocks in the island, {len(PIECES)} of them as displays; {len(FUNCTIONS)} functions; {len(CHECKS)} checks")


if __name__ == "__main__":
    main()
