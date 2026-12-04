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
    """`oak_log[axis=x]` as a block state in NBT (26.3 reads a name, or `id` and `properties`)."""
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
    boards = sum(line.startswith("summon text_display") for line in FUNCTIONS["setup/build"])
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


# ---- Stations 6 to 8: platforms that carry people ----------------------------------------------------------
#
# A platform at rest is real blocks. For a ride it becomes a picture on an invisible carrier (a
# display), with an invisible mob riding on the same carrier that can be stood on: two kinds of mobs
# are solid, shulkers and happy ghasts. What keeps the passengers on it differs by variant. How all
# this works in the game's code: docs/research/rpg-runtime.md, "Carrying players".

RISE = 12  # blocks between the two floors of a lift
PLATFORM = "spruce_planks"
CUBE = 3  # a shulker at scale 3 and a happy ghast at scale 0.75 are both cubes of this size
STEP_ON = 30  # ticks from the button until the platform becomes a picture
MOVE = STEP_ON + 6  # and until it moves
# The solid mob of a lift starts a little under the blocks it replaces and ends a little above those
# that replace it: feet that are inside something solid, however little, sink through it.
UNDER = 0.02
# Not air, but nothing to see or bump into. With nothing but air round them, the server thinks that
# people who don't fall are flying, and throws them out.
FILLER = "light[level=0]"
RIDERS = "tag=xp_can_ride"  # players, and the mannequins of the test
GLIDE = 0.125  # blocks per tick of what goes sideways
KEPT = 0.6 * 0.91  # what is left of one's speed after a tick on the ground (on most blocks); in the air 0.91
PUSH = GLIDE * (1 - KEPT)  # pushed this much every tick, one goes GLIDE blocks per tick


def cumulative(speeds):
    out, p = [], 0
    for v in speeds:
        p += v
        out.append(p)
    return out


def eased(total, fastest, ramp):
    """Where something is after each tick that speeds up, goes evenly, slows down, and ends at `total`."""
    up = [fastest * (i + 0.5) / ramp for i in range(ramp)]
    even = round((total - 2 * sum(up)) / fastest)
    places = cumulative(up + [fastest] * even + up[::-1])
    return [p * total / places[-1] for p in places]


def levitated(total, level):
    """Where a player with levitation of that level is after each tick, until `total`."""
    places, p, v = [], 0, 0
    while p < total:
        p += v
        places.append(p)
        v = (v + (0.05 * level - v) * 0.2) * 0.98
    return places


def pushed(ticks):
    """Where a player on the ground is after each tick who is pushed for that many."""
    places, p, v = [], 0, 0
    for t in range(ticks + 12):
        v += PUSH if t < ticks else 0
        p += v
        v *= KEPT
        places.append(p)
    return places


def lid(ticks):
    """How far the lid of a shulker at scale 3 is open after that many ticks. It opens by itself, in 20."""
    return 3 * (1 - math.cos(math.pi * min(max(ticks, 0), 20) / 20)) / 2


# The scale that makes it a CUBE, and how far over its vehicle it sits (at scale 1).
SOLIDS = {"shulker": (3, 0), "happy_ghast": (0.75, 0.5)}


def solid(kind, tags, scale=None, mind=False, seen=False):
    """The NBT of a mob that people can stand on."""
    scale = scale or SOLIDS[kind][0]
    parts = [f'id:"minecraft:{kind}"', f"Tags:[{','.join(map(text, tags))}]", "Silent:1b,Invulnerable:1b,PersistenceRequired:1b"]
    attributes = [f'{{id:"minecraft:scale",base:{num(scale)}d}}']
    if not mind:
        parts.append("NoAI:1b")
        if kind == "happy_ghast":
            parts.append("still_timeout:1000000000")  # it is solid for everybody only while it "keeps still"
    if mind == "weak":
        attributes.append('{id:"minecraft:flying_speed",base:0d}')
    if not seen:
        parts.append('active_effects:[{id:"minecraft:invisibility",duration:-1,amplifier:0,show_particles:0b}]')
    parts += ['Team:"xp_solid"', 'DeathLootTable:"minecraft:empty"', f"attributes:[{','.join(attributes)}]"]
    return "{" + ",".join(parts) + "}"


def carry(ride, name, where, riders):
    """Summon a carrier at `where`, with these entities riding on it."""
    return (
        f"summon block_display {pos(where)} {{Tags:[\"xp{ride}\",\"xp{ride}_{name}\"],view_range:3f,teleport_duration:1,"
        f"Passengers:[{','.join(riders)}]}}"
    )


def floor_picture(ride, up, block=PLATFORM, extra=()):
    """Displays of a floor of 3 x 3 blocks, riding on a carrier `up` blocks under the floor's lower side."""
    cells = [((x, 0, z), block) for x in range(3) for z in range(3)] + list(extra)
    return [
        f'{{id:"minecraft:block_display",{display(b, [f"xp{ride}"], (x - 1.5, up + y, z - 1.5), "brightness:{sky:15,block:0},")}}}'
        for (x, y, z), b in cells
    ]


def platform(station, letter, places, filler, ways):
    """A platform that goes between two resting places. Any of its buttons sends it to the other one.

    places: the box of its 9 blocks at each, (x, y, z, x, y, z). filler: what is there without it.
    ways[to]: a dict for the way to place `to`:
      note, show (commands that make the picture), begin (commands for each passenger, as `@s`),
      moves ([(tick, command)], tick 0 being MOVE), length (ticks of the move),
      and optionally blocks_move (the moves take care of the real blocks).
    Returns the tick of the clock at which a move is over, per way.
    """
    ride = f"{station}{letter.lower()}"
    rider = f"xp{ride}_rider"
    sides = []
    for x1, y1, z1, x2, y2, z2 in places:
        box = f"{x1} {y1} {z1} {x2} {y2} {z2}"
        aboard = f"{RIDERS},x={x1},y={y1 + 1},z={z1},dx={x2 - x1},dy=1,dz={z2 - z1}"
        sides.append((box, aboard, y1 + 1, pos(((x1 + x2 + 1) / 2, y1 + 1.1, (z1 + z2 + 1) / 2))))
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
    fn(f"s{ride}/off", "function xp:release", f"tag @s remove {rider}")
    ends = {}
    for to in (0, 1):
        way, (box, aboard, _, _), (box2, _, top, back) = ways[to], sides[1 - to], sides[to]
        tick = f"s{ride}/to_{to}"
        end = ends[to] = MOVE + way["length"]
        fn(f"s{ride}/tick", f"execute if score #{ride}to xp matches {to} run function xp:{tick}")
        fn(f"{tick}_begin", f"tag @s add {rider}", "gamemode adventure @s[type=player]", *way["begin"])
        if not way.get("blocks_move"):
            fn(f"{tick}_show", *way["show"])
            fn(tick, at(ride, STEP_ON, f"function xp:{tick}_show"), at(ride, STEP_ON + 2, f"fill {box} {filler} strict"))
        fn(tick, at(ride, MOVE, f"execute as @e[{aboard}] run function xp:{tick}_begin"))
        fn(tick, *(at(ride, MOVE + t, command) for t, command in way["moves"]))
        fn(
            tick,
            at(ride, end, f"fill {box2} {PLATFORM} strict"),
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
            f"execute if score @s xp matches ..{top * 100 - 30} run tellraw @a {text(f'{station}{letter}: someone was no longer on the platform at the end, and was put back.')}",
            f"execute if score @s xp matches ..{top * 100 - 30} run tp @s {back}",
        )
    fn(f"s{ride}/tick", f"scoreboard players add #{ride} xp 1")
    for to in (0, 1):
        fn(f"s{ride}/tick", f"execute if score #{ride}to xp matches {to} if score #{ride} xp matches {ends[to] + 11}.. run {stop(ride)}")
    fn(
        f"s{ride}/reset",
        f"execute as @e[tag={rider}] run function xp:s{ride}/off",
        f"tag @e[tag=xp{ride}_landed] remove xp{ride}_landed",
        *clean_up,
        f"fill {sides[1][0]} {filler} strict",
        f"fill {sides[0][0]} {PLATFORM} strict",
        f"scoreboard players set #{ride}at xp 0",
        stop(ride),
    )
    return ends


# A mannequin moves as a player does, but the server moves it.
DOLL = 'Tags:["xp_test","xp_can_ride"],CustomName:"Passenger",Silent:1b,Invulnerable:1b,hide_description:1b'


def test_platform(station, letter, ends, places, filler, names, under_way=None, strays=0.3):
    """A mannequin stands on the platform and rides there and back.

    names: of the buttons, at place 0 and at place 1. under_way[to](tick): (where the mannequin should
    be `tick` ticks into the move, how exactly, and where the top of the solid mob is, or None).
    strays: how far from the middle of the platform it may be at the end.
    """
    ride = f"{station}{letter.lower()}"
    middles = [((b[0] + b[3] + 1) / 2, b[1] + 1, (b[2] + b[5] + 1) / 2) for b in places]
    cells = [[(x, b[1], z) for x in range(b[0], b[3] + 1) for z in range(b[2], b[5] + 1)] for b in places]
    test(station, now(station), f"summon mannequin {pos(middles[0])} {{{DOLL}}}")
    idle(station, 20)
    for to in (1, 0):
        t, name, end = press(station, f"{letter}_{names[1 - to]}"), f"{letter}_{names[1 - to]}", ends[to]
        check(station, t + 5, f"{name}_clock", f"if score #{ride} xp matches 6")
        check(station, t + STEP_ON + 4, f"{name}_passenger_stands_on_the_start", near(middles[1 - to], "xp_test", strays))
        for part in (1, 2, 3) if under_way else ():
            tick = (end - MOVE) * part // 4
            place, within, floor = under_way[to](tick)
            check(station, t + MOVE + tick, f"{name}_on_board_{part}", near(place, "xp_test", within))
            if floor:
                check(station, t + MOVE + tick, f"{name}_solid_{part}", near((floor[0], floor[1] - CUBE, floor[2]), f"xp{ride}_solid", 0.15))
        check(station, t + end, f"{name}_platform_there", all_blocks(cells[to], PLATFORM))
        check(station, t + end, f"{name}_other_place_free", all_blocks(cells[1 - to], filler))
        check(station, t + end + 4, f"{name}_no_entities", f"unless entity @e[tag=xp{ride}]")
        check(station, t + end + 9, f"{name}_passenger_arrived", near(middles[to], "xp_test", strays))
        check(station, t + end + 14, f"{name}_passenger_free", f"if entity @e[tag=xp_test,tag=!xp{ride}_rider]")
        idle(station, end + 40)
    press(station, f"{letter}_{names[0]}")
    idle(station, MOVE + 30)  # in the middle of a move
    t = press(station, f"{letter}R")
    check(station, t + 5, f"{letter}_reset_no_entities", f"unless entity @e[tag=xp{ride}] unless entity @e[tag=xp{ride}_rider]")
    check(station, t + 5, f"{letter}_reset_platform", all_blocks(cells[0], PLATFORM))
    check(station, t + 5, f"{letter}_reset_other_place", all_blocks(cells[1], filler))
    test(station, t + 6, "kill @e[tag=xp_test]")
    idle(station, 40)


def station6(x0):
    board(
        x0,
        "6. Lifts that really move",
        [
            (
                "DO",
                [
                    "Four towers, A to D. Step on the planks, press the button on the post beside them, stay on the planks. "
                    "After 1.5 seconds the lift goes up 12 blocks. The button upstairs sends it down. Each button also calls the lift. "
                    "First stand still and look around. Next time walk about on the way, and jump.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- Is your view smooth, or does it shake or jump? The same up and down?",
                    "- Are you carried, or do you float, sink in or fall through?",
                    "- Can you walk about? We expect it to be like ice on the way up, and normal on the way down.",
                    "- The start and the end: a jolt, a drop, a flicker of the planks?",
                ],
            ),
            (
                "WITH SOMEONE ELSE",
                ["Ride together. Do they glide, do their feet stay on the planks? Let one walk while the other stands still."],
            ),
            (
                "ON THE WAY",
                ["You are in adventure mode while you ride: you can't fly, and the server checks your moves as in a real map."],
            ),
        ],
    )
    notes = {
        "A": ["levitation,", "a floor follows"],
        "B": ["gravity reversed,", "a roof holds you"],
        "C": ["the floor pushes,", "in five strokes"],
        "D": ["pistons,", "block by block"],
    }
    for i, letter in enumerate("ABCD"):
        cx, ride = x0 + 13 + 9 * i, f"6{letter.lower()}"
        filler = "air" if letter == "D" else FILLER  # (pistons have blocks round them anyway)
        low, high = G, G + RISE
        fn(
            "setup/build",
            f"fill {cx - 2} {low - 3} 3 {cx + 2} {low} 7 smooth_stone",
            f"fill {cx - 2} {low + 1} 3 {cx + 2} {high + 3} 7 glass",
            f"fill {cx - 2} {low + 1} 3 {cx - 2} {high + 4} 3 stone_bricks",
            f"fill {cx + 2} {low + 1} 3 {cx + 2} {high + 4} 3 stone_bricks",
            f"fill {cx - 1} {low} 4 {cx + 1} {high + 4} 6 {filler}",
            f"fill {cx - 1} {low + 1} 7 {cx + 1} {low + 3} 7 air",
            f"fill {cx - 2} {high} 7 {cx + 3} {high} 11 smooth_stone",
            f"fill {cx - 1} {high + 1} 7 {cx + 1} {high + 3} 7 air",
            f"fill {cx - 2} {high + 1} 8 {cx + 3} {high + 1} 11 oak_fence",
            f"fill {cx - 1} {high + 1} 8 {cx + 2} {high + 1} 10 air",
        )
        for where, base in (("up", low), ("down", high)):
            desk(cx + 2, f"6{letter}_{where}", [letter, *notes[letter]], f"function xp:s{ride}/button", base=base, z=9)
        desk(cx, f"6{letter}R", ["RESET", f"lift {letter}"], f"function xp:s{ride}/reset", reset=True)
        places = [(cx - 1, y, 4, cx + 1, y, 6) for y in (low, high)]
        kind = "happy_ghast" if letter == "A" else "shulker"
        up = CUBE + SOLIDS[kind][0] * SOLIDS[kind][1]  # from the carrier to the floor's top

        def top(h, cx=cx):
            """The middle of the floor's upper side when it is h over the lower floor."""
            return (cx + 0.5, G + 1 + h, 5.5)

        def follow(heights, ride=ride, up=up, top=top):
            return [(t, f"tp @e[tag=xp{ride}_floor] {pos(top(h - up))}") for t, h in enumerate(heights)]

        def show(h, ride=ride, up=up, top=top, kind=kind):
            return carry(ride, "floor", top(h - up), [solid(kind, [f"xp{ride}_solid"]), *floor_picture(ride, up - 1 + UNDER)])

        def finish(heights):
            """From a little under to a little over, so that nobody's feet get into the floor."""
            return [h - UNDER + 2 * UNDER * (t + 1) / len(heights) for t, h in enumerate(heights)]

        gravity = "attribute @s minecraft:gravity modifier add xp:ride {} add_value".format
        sink = finish([RISE - p for p in eased(RISE, 0.1, 15)])
        down = {
            "note": "going down: the floor sinks and you stay on it",
            "show": [show(RISE - UNDER)],
            # In its first tick a fall is 0.98 times the gravity: that must be more than the floor sinks.
            "begin": [gravity("0.04")],
            "moves": follow(sink),
            "length": len(sink) + 1,
        }
        under_way = {0: lambda t, s=sink, top=top: (top(s[t]), 0.25, top(s[t]))}
        if letter == "A":
            rise = [-UNDER] * 2 + [min(p, RISE) - UNDER for p in levitated(RISE, 2)] + [RISE]
            way = {
                "note": "going up: levitation lifts you, the floor keeps 2 ticks behind",
                "show": [show(-UNDER)],
                "begin": ["effect give @s levitation infinite 1 true"],
                "moves": follow(rise),
                "length": len(rise),
            }
            under_way[1] = lambda t, r=rise, top=top: (top(r[t] + 0.2), 0.15, top(r[t]))
        elif letter == "B":
            rise = [-UNDER] * 4 + finish(eased(RISE, 0.1, 15))
            gap = 2.0  # between floor and ceiling; a player is 1.8 tall
            way = {
                "note": "going up: gravity is reversed, and the ceiling holds you",
                "show": [
                    show(-UNDER),
                    carry(ride, "roof", top(gap - UNDER), [solid(kind, [f"xp{ride}_solid"]), *floor_picture(ride, 0.02, "spruce_slab")]),
                ],
                "begin": [gravity("-0.23")],
                "moves": follow(rise) + [(t, f"tp @e[tag=xp{ride}_roof] {pos(top(h + gap))}") for t, h in enumerate(rise)],
                "length": len(rise) + 1,
            }
            under_way[1] = lambda t, r=rise, top=top: (top(r[t] + 0.2), 0.2, top(r[t]))
        elif letter == "C":
            # Each shulker opens right under the feet of the passengers, where the one before has
            # brought them. It starts before that one is done, so that the pause is shorter.
            starts = [0, 8, 25, 41, 56]
            tops = [-UNDER]
            for a, b in zip(starts, starts[1:]):
                tops.append(tops[-1] + lid(b - a) - 0.01)
            # The game looks for solid mobs no more than 4 blocks under the feet, by where their own
            # feet are, but always in whole sections of 16 blocks. An open shulker is 6 high here.
            for h in tops:
                bottom = G + 1 + h - CUBE
                assert (bottom + 6 - 0.08 - 4) // 16 == bottom // 16, f"the shulker at {bottom} would be missed"
            rise = [max(h + lid(t + 1 - s) for s, h in zip(starts, tops) if t >= s) for t in range(starts[-1] + 20)]
            assert RISE < rise[-1] < RISE + 0.1, rise[-1]
            moves = [(t, f"tp @e[tag=xp{ride}_floor] {pos(top(h - UNDER))}") for t, h in enumerate(rise)]
            for k, (s, h) in enumerate(zip(starts, tops)):
                moves.append((s, f"tp @e[tag=xp{ride}_jack{k}] {pos(top(h - up))}"))
                moves.append((s, f"data merge entity @e[tag=xp{ride}_opens{k},limit=1] {{Peek:100b}}"))
            jacks = [carry(ride, f"jack{k}", top(-UNDER - up), [solid(kind, [f"xp{ride}_solid", f"xp{ride}_opens{k}"])]) for k in range(5)]
            way = {
                "note": "going up: the lids of five shulkers push you, one after the other",
                "show": [carry(ride, "floor", top(-2 * UNDER), floor_picture(ride, -1 + UNDER)), *jacks],
                "begin": [],
                "moves": moves,
                "length": len(rise) + 2,
            }
            under_way[1] = lambda t, r=rise, top=top: (top(r[t]), 0.3, None)
        else:
            every, done = 8, 8 * RISE  # ticks per block; a piston takes 2 of them
            layers = f"fill {cx - 1} {{}} 4 {cx + 1} {{}} 6 {{}} strict".format
            rising, lowering = [], []
            for s in range(RISE):
                y, t = G + s, every * s  # the planks are at y; pistons go under them, power under those
                rising += [(t, layers(y - 1, y - 1, "piston[facing=up]")), (t, layers(y - 2, y - 2, "redstone_block").removesuffix(" strict"))]
                if s:
                    rising.append((t, layers(y - 3, y - 3, "air" if y - 3 >= G else "smooth_stone")))
                y = G + RISE - s
                lowering += [(t, layers(y - 1, y - 1, PLATFORM)), (t, layers(y, y, "air"))]
            tidy = [layers(G, G + RISE - 1, "air"), layers(G - 2, G - 1, "smooth_stone")]
            rising += [(done, c) for c in tidy]
            common = {"begin": [], "length": done + 1, "blocks_move": True}
            way = {"note": "going up: pistons, a block every 8 ticks", "moves": rising, **common}
            down = {"note": "going down: the planks go down block by block", "moves": lowering, **common}
            under_way = None
        ends = platform(6, letter, places, filler, {0: down, 1: way})
        if letter == "D":
            fn(f"s{ride}/reset", layers(G + 1, G + RISE, "air"), tidy[1])
        test_platform(6, letter, ends, places, filler, ("up", "down"), under_way)
    return 13 + 9 * 4


ABYSS = G - 8  # whoever falls this far beside the platforms of stations 7 and 8 is put back


def put_back(station, x1, x2, z1, home):
    fn(
        "tick",
        f"execute as @a[x={x1},y={LAND + 1},z={z1},dx={x2 - x1},dy={ABYSS - LAND - 2},dz={-2 - z1}] run function xp:s{station}/put_back",
    )
    fn(f"s{station}/put_back", "effect give @s slow_falling 1 0 true", f"tp @s {home} 180 0")


def station7(x0):
    board(
        x0,
        "7. Ferries",
        [
            (
                "DO",
                [
                    "Two ferries, A and B, 16 blocks in 7 seconds. Step on the planks and press the button on the post beside them. "
                    "The button over there sends it back, and each button also calls it. If you fall off, you are put back here.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- A, standing still: do you keep your place on the planks? After each ride the chat says by how much you were off.",
                    "- A, walking about: does it feel as on the ground?",
                    "- A, jumping: do you land where you started? We expect you a bit too far ahead.",
                    "- B: you sit. Is it smoother than A? Can you look all round? Sneaking makes you get up, and the ferry leaves without you.",
                    "- Does your view shake? Does anything crackle, smoke or blink? (In A there are explosions nobody should see or hear.)",
                ],
            ),
            ("WITH SOMEONE ELSE", ["Ride A together, once close together and once apart: does one push the other away?"]),
            ("HOW", ["A: an invisible happy ghast is the floor, and you are pushed along a little every tick. B: invisible seats."]),
        ],
    )
    away, ticks = 16, round(16 / GLIDE)
    up = CUBE + SOLIDS["happy_ghast"][0] * SOLIDS["happy_ghast"][1]
    for letter, cx in (("A", x0 + 14), ("B", x0 + 23)):
        ride = f"7{letter.lower()}"
        fn(
            "setup/build",
            f"fill {cx - 2} {G - 1} {-away - 8} {cx + 4} {G - 1} {-away - 4} stone",
            f"fill {cx - 2} {G} {-away - 8} {cx + 4} {G} {-away - 4} grass_block",
        )
        notes = {"A": ["you stand, and", "are pushed along"], "B": ["you sit"]}[letter]
        desk(cx + 3, f"7{letter}_there", [letter, *notes], f"function xp:s{ride}/button", z=1)
        desk(cx + 3, f"7{letter}_back", [letter, *notes], f"function xp:s{ride}/button", z=-away - 4)
        desk(cx + 1, f"7{letter}R", ["RESET", f"ferry {letter}"], f"function xp:s{ride}/reset", reset=True)
        places = [(cx - 1, G, z - 3, cx + 1, G, z - 1) for z in (0, -away)]

        def top(d, h=0.0, cx=cx):
            """The middle of the floor's upper side when it is d blocks away."""
            return (cx + 0.5, G + 1 + h, -1.5 - d)

        glide = pushed(ticks) if letter == "A" else eased(away, GLIDE, 15)
        ways, under_way = {}, {}
        for to in (0, 1):
            path = [p if to else away - p for p in glide]
            stools = [((x, 1, z), "spruce_stairs[facing=south]") for x in (0, 2) for z in (0, 2)] if letter == "B" else []
            picture = floor_picture(ride, up - 1, extra=stools)
            # The solid top is exactly level with the blocks at both ends: a floor that rises under
            # someone's feet, however little, lets them through.
            show = [carry(ride, "floor", top(away * (1 - to), -up), [solid("happy_ghast", [f"xp{ride}_solid"]), *picture])]
            moves = [(t, f"tp @e[tag=xp{ride}_floor] {pos(top(d, -up))}") for t, d in enumerate(path)]
            if letter == "A":
                begin = [
                    pusher("@s", ("south", "north")[to]),
                    "execute store result score @s xp_place run data get entity @s Pos[2] 100",
                ]
                moves.append((ticks, f"execute as @e[tag=xp{ride}_rider] run item replace entity @s armor.body with air"))
            else:
                for i, (x, z) in enumerate(((-1, -1), (1, -1), (-1, 1), (1, 1))):
                    seat = [pos((a + x, y, b + z)) for a, y, b in (top(d, 0.5) for d in [away * (1 - to), *path])]
                    show.append(f'summon block_display {seat[0]} {{Tags:["xp{ride}","xp{ride}_seat","xp{ride}_seat{i}"],teleport_duration:1}}')
                    moves += [(t, f"tp @e[tag=xp{ride}_seat{i}] {p}") for t, p in enumerate(seat[1:])]
                begin = [
                    f"tag @e[tag=xp{ride}_seat] add xp_free",
                    f"execute as @e[tag=xp{ride}_seat] on passengers on vehicle run tag @s remove xp_free",
                    "ride @s mount @e[tag=xp_free,limit=1,sort=nearest]",
                    "tag @e[tag=xp_free] remove xp_free",
                ]
            note = "you stand and are pushed along" if letter == "A" else "you sit"
            ways[to] = {"note": note, "show": show, "begin": begin, "moves": moves, "length": len(path) + 1}
            under_way[to] = lambda t, path=path, top=top: (top(path[t]), 0.25, top(path[t]))
        ends = platform(7, letter, places, FILLER, ways)
        if letter == "A":
            for to in (0, 1):
                fn(
                    f"s7a/to_{to}_landed",
                    "execute store result score @s xp run data get entity @s Pos[2] 100",
                    "scoreboard players operation @s xp -= @s xp_place",
                    f"scoreboard players {'add' if to else 'remove'} @s xp {100 * away}",
                    *([] if to else ["scoreboard players operation @s xp *= #minus xp"]),
                    'tellraw @a ["7A: ",{selector:"@s"}," ended ",{score:{name:"@s",objective:"xp"},color:"gold"},'
                    '" hundredths of a block behind the place on the planks where the ride began (minus: ahead)."]',
                )
        else:
            for part, to in ((0, 1), (1, 0)):  # test_platform presses after 20 ticks, and again `end + 40` later
                t = now(7) + 20 + PUSHED + part * (ends[1] + 40) + MOVE + 60
                check(7, t, f"B_passenger_sits_{part + 1}", "as @e[tag=xp_test] on vehicle if entity @s[tag=xp7b_seat]")
        test_platform(7, letter, ends, places, FILLER, ("there", "back"), under_way if letter == "A" else None, 0.3 if letter == "A" else 1.5)
    put_back(7, x0 + 10, x0 + 29, -away - 9, f"{x0 + 18}.5 {G + 1} 3.5")
    return 31


def station8(x0):
    board(
        x0,
        "8. Happy ghasts that go sideways",
        [
            (
                "DO",
                [
                    "Press a button: a happy ghast shows up at the edge, its back level with the ground. Step on it. "
                    "After 4 seconds it goes 12 blocks away in 5 seconds, waits 2 seconds and comes back. If you fall, you are put back here.",
                ],
            ),
            (
                "WATCH FOR",
                [
                    "- Standing still: does it take you along, or slide away under you? We expect: A and B slide away, E and F take you along.",
                    "- Walking on it, along and across: as on the ground?",
                    "- Jumping: do you come down on the same spot of its back?",
                    "- Does it glide or jerk? Is your own view smooth?",
                    "- B and F: can you even stay on something as small as a block?",
                ],
            ),
            (
                "VARIANTS",
                [
                    "A, B: the server teleports it a bit every tick.",
                    "C: it is given a speed (Motion) every tick. We expect it to stop as soon as you are on it.",
                    "D: it flies as it likes. You get a snowball: hold it, and it comes. Then stand on it: we expect it to keep still. RESET takes it away.",
                    "E, F: teleported, but riding on an invisible carrier, and whoever stands on it is pushed along a little every tick.",
                ],
            ),
            ("WITH SOMEONE ELSE", ["Stand on E together, and one walks. Then one stands on it and the other in its way."]),
        ],
    )
    edge = x0 + 18
    away, wait, rest, ticks = 12, 80, 40, round(12 / GLIDE)
    variants = [
        ("A", "full size", "teleported", 1), ("B", "block size", "teleported", 0.25), ("C", "full size", "Motion", 1),
        ("D", "full size", "flies by itself", 1), ("E", "full size", "carries you", 1), ("F", "block size", "carries you", 0.25),
    ]
    for i, (letter, size, how, scale) in enumerate(variants):
        wide = 4 * scale
        x, z = (edge, -2.0) if scale == 1 else (edge + 0.5, -0.5)  # it touches the terrace
        back_y = G + 1 - UNDER
        y = back_y - wide
        carried = how == "carries you"
        # On a carrier, it sits higher than that by half a block (at scale 1).
        tag, seat = ("xp8_carrier", 0.5 * scale) if carried else ("xp8_ghast", 0)
        go = f"s8/{letter.lower()}_go"
        if carried:
            fn(go, carry("8", "carrier", (x, y - seat, z), [solid("happy_ghast", ["xp8_ghast"], scale, seen=True)]))
        else:
            mind = {"Motion": "weak", "flies by itself": True}.get(how, False)
            start_z = z - 6 if how == "flies by itself" else z
            fn(go, f"summon happy_ghast {pos((x, y, start_z))} {solid('happy_ghast', ['xp8_ghast'], scale, mind, seen=True)}")
        if how == "flies by itself":
            fn(go, "give @p snowball")
        start(8, letter, f"{size}, {how}", f"function xp:{go}", f"scoreboard players set #8how xp {i}")
        tick = f"s8/tick_{letter.lower()}"
        path = pushed(ticks) if carried else [GLIDE * (t + 1) for t in range(ticks)]
        back = wait + len(path) + rest
        end = back + len(path) + 20
        if how != "flies by itself":
            fn("s8/tick", f"execute if score #8how xp matches {i} run function xp:{tick}")
        if carried:
            # Whoever is on its back this tick gets the push: a box on it, as wide as it is.
            corner, box = f"~-{num(wide / 2)} ~{num(wide)} ~-{num(wide / 2)}", f"dx={num(wide - 1)},dy=1,dz={num(wide - 1)}"
            fn(tick, "item replace entity @e[tag=xp8_on] armor.body with air", "tag @e[tag=xp8_on] remove xp8_on")
            for a, way in ((wait, "north"), (back, "south")):
                span = f"{a}..{a + ticks - 1}"
                fn(
                    tick,
                    at(8, span, f"execute at @e[tag=xp8_ghast] positioned {corner} run tag @e[{RIDERS},{box}] add xp8_on"),
                    at(8, span, pusher("@e[tag=xp8_on]", way)),
                )
        if how == "Motion":
            for a, speed in ((wait, -GLIDE), (back, GLIDE)):
                fn(tick, at(8, f"{a}..{a + ticks - 1}", f"data modify entity @e[tag=xp8_ghast,limit=1] Motion set value [0d,0d,{num(speed)}d]"))
                fn(tick, at(8, a + ticks, "data modify entity @e[tag=xp8_ghast,limit=1] Motion set value [0d,0d,0d]"))
        elif how != "flies by itself":
            for t, d in enumerate(path):
                fn(tick, at(8, wait + t, f"tp @e[tag={tag}] {pos((x, y - seat, z - d))}"))
                fn(tick, at(8, back + t, f"tp @e[tag={tag}] {pos((x, y - seat, z - path[-1] + d))}"))
        if how != "flies by itself":
            fn(tick, at(8, end, "function xp:s8/reset"))

        # The test: a mannequin stands on its back.
        t = press(8, letter)
        if how == "flies by itself":
            check(8, t + 100, f"{letter}_ghast", "if entity @e[tag=xp8_ghast]")
            idle(8, 130)
            continue
        check(8, t + 5, f"{letter}_ghast", near((x, y, z), "xp8_ghast", 0.01))
        check(8, t + wait + len(path) + 5, f"{letter}_ghast_there", near((x, y, z - path[-1]), "xp8_ghast", 0.2))
        check(8, t + end - 4, f"{letter}_ghast_back", near((x, y, z), "xp8_ghast", 0.3))
        if how != "Motion":
            test(8, t + 5, f"summon mannequin {pos((x, G + 1, z))} {{{DOLL}}}")
            check(8, t + wait - 2, f"{letter}_passenger_stands_on_it", near((x, back_y, z), "xp_test", 0.01))
            early = 8 if scale == 1 else 3
            if carried:
                check(8, t + wait + early, f"{letter}_takes_the_passenger_along", near((x, back_y, z - path[early]), "xp_test", 0.2))
                check(8, t + wait + len(path) + 5, f"{letter}_passenger_there", near((x, back_y, z - path[-1]), "xp_test", 0.2))
                check(8, t + back + len(path) + 5, f"{letter}_passenger_back", near((x, back_y, z), "xp_test", 0.2))
            else:
                check(8, t + wait + early, f"{letter}_slides_away_under_the_passenger", near((x, back_y, z), "xp_test", 0.01))
            test(8, t + end - 2, "kill @e[tag=xp_test]")
        idle(8, end + 30)
    desks(x0 + 11, 8, [(letter, [size, how]) for letter, size, how, _ in variants])
    clock(8)
    fn("s8/tick", "scoreboard players add #8 xp 1")
    fn(
        "s8/reset",
        "item replace entity @e[tag=xp8_on] armor.body with air",
        "tag @e[tag=xp8_on] remove xp8_on",
        "execute as @e[tag=xp8_ghast] run tp @s ~ -100 ~",
        "kill @e[tag=xp8_ghast]",
        "kill @e[tag=xp8]",
        "clear @a snowball",
        stop(8),
        NOON,
    )
    t = press(8, "R")
    check(8, t + 5, "reset_no_entities", "unless entity @e[tag=xp8_ghast] unless entity @e[tag=xp8]")
    put_back(8, x0 + 11, x0 + 26, -away - 10, f"{edge}.0 {G + 1} 3.5")
    return 33


def pusher(who, way):
    """Make them be pushed along: by an item with that enchantment in the slot for an animal's armour.

    Players have that slot too, but never see it. It takes nothing that isn't made for it.
    """
    made_for_it = 'equippable={slot:"body",equip_sound:"minecraft:intentionally_empty"}'
    return f'item replace entity {who} armor.body with stick[{made_for_it},enchantments={{"xp:push_{way}":1}}]'


def push_enchantment(way):
    """An enchantment that pushes its bearer along, as if the ground moved.

    Each tick an explosion without damage, noise or smoke goes off beside the bearer, level with the
    eyes. Explosions push away from their middle, less so the further the feet are from it, and the
    game adds that to the speed one has: one's own steps stay as they are. It reaches just as far as
    the bearer's own feet, so that it leaves the others on the platform alone.
    """
    beside, reach = 0.3, 1.02
    nothing = {"type": "minecraft:block", "block_state": "minecraft:air"}
    effects = []
    for sneaking, eyes in ((False, 1.62), (True, 1.27)):
        for on_ground, kept in ((True, KEPT), (False, 0.91)):
            effects.append(
                {
                    "effect": {
                        "type": "minecraft:explode",
                        "block_interaction": "none",
                        "knockback_multiplier": round(GLIDE * (1 - kept) / (1 - 1 / reach), 6),
                        "offset": [0.0, eyes, beside if way == "north" else -beside],
                        "radius": round(math.hypot(beside, eyes) * reach / 2, 6),
                        "small_particle": nothing,
                        "large_particle": nothing,
                        "sound": "minecraft:intentionally_empty",
                    },
                    "requirements": {
                        "type": "minecraft:entity_properties",
                        "entity": "this",
                        "predicate": {"minecraft:flags": {"is_on_ground": on_ground, "is_sneaking": sneaking}},
                    },
                }
            )
    cost = {"base": 1, "per_level_above_first": 0}
    return {
        "description": "Pushed along",
        "supported_items": "minecraft:stick",
        "weight": 1,
        "max_level": 1,
        "min_cost": cost,
        "max_cost": cost,
        "anvil_cost": 1,
        "slots": ["body"],
        "effects": {"minecraft:tick": effects},
    }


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
        f"say The stations are ready. In Minecraft 26.3: Multiplayer, Direct Connection, localhost:{port}. Type stop here to quit.",
    ]
    # Keep the stations and the ways of islands and ferries loaded, also without a player near. They are loaded
    # some ticks after `forceload`, so building waits for that.
    areas = [(-16, 0, x1, SOUTH), (flight[0], -160, flight[1], -1), (ferries[0], -32, ferries[1], -1)]
    for a, b, c, d in areas:
        assert ((c >> 4) - (a >> 4) + 1) * ((d >> 4) - (b >> 4) + 1) <= 256  # as much as one `forceload` takes
    loaded = " ".join(f"if loaded {x << 4} {G} {z << 4}" for a, b, c, d in areas for x in range(a >> 4, (c >> 4) + 1) for z in range(b >> 4, (d >> 4) + 1))
    fn("load", "scoreboard objectives add xp dummy", "scoreboard objectives add xp_place dummy", "execute unless score #built xp matches 1 run function xp:setup/start")
    fn(
        "setup/start",
        *(f"scoreboard players set #{s} xp -1" for s in (*CLOCKS, "test")),
        "scoreboard players set #minus xp -1",
        # The mobs people stand on must not shove them aside, as mobs do.
        "team add xp_solid",
        "team modify xp_solid collisionRule never",
        "gamerule advance_time false",
        "gamerule advance_weather false",
        "gamerule spawn_mobs false",
        "gamerule command_block_output false",
        "gamerule respawn_radius 0",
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
                    "New: platforms that carry people, 6 to 8, right here. After them 1 to 5, which you have judged already.",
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
    fn(
        "release",  # for a passenger who isn't carried any more
        "effect clear @s levitation",
        "attribute @s minecraft:gravity modifier remove xp:ride",
        "item replace entity @s armor.body with air",
        "ride @s dismount",
        "gamemode creative @s[type=player]",
    )
    x, starts = 3, {}
    for station in (station6, station7, station8, station1, station2, station3, station4, station5):
        starts[station] = x
        x += station(x)
    setup(x + 2, (starts[station1], starts[station3] - 1), (starts[station7], starts[station1] - 1), port)
    tests()

    pack = out / "datapacks" / "xp"
    files = {f"data/xp/function/{name}.mcfunction": "\n".join(lines) + "\n" for name, lines in FUNCTIONS.items()}
    for tag in ("load", "tick"):
        files[f"data/minecraft/tags/function/{tag}.json"] = json.dumps({"values": [f"xp:{tag}"]}) + "\n"
    # The pack format of 26.3, as in src/version/mod.rs.
    files["pack.mcmeta"] = json.dumps({"pack": {"description": "Client experiments", "min_format": 121, "max_format": 121}}) + "\n"
    for way in ("north", "south"):
        files[f"data/xp/enchantment/push_{way}.json"] = json.dumps(push_enchantment(way), indent=2) + "\n"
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
