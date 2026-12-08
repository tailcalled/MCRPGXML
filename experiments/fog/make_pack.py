#!/usr/bin/env python3
"""Writes the fog experiment's packs into a copy of the Lamplighter world.

    make_pack.py WORLD RP_ZIP

- WORLD/datapacks/fog: the hand-written functions (experiments/fog/datapack) plus what is generated
  here: the fog biomes, their tags, the gloom clock and timeline, and the fog-sheet grid.
- WORLD/data/minecraft/custom_boss_events.dat: adds the boss bars `fog:wall` and `fog:wall_dark`
  with the CreateWorldFog flag, which no command can set.
- RP_ZIP: the resource pack (veil overlays drawn here, a grey pumpkin blur, an invisible white boss
  bar, an empty item model). Prints its sha1.

Everything is deterministic: same inputs, same bytes.
"""
import hashlib
import json
import os
import shutil
import struct
import sys
import zipfile
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import nbt  # noqa: E402

# Minecraft 26.4 (server.jar version.json: data_major 129, resource_major 104).
DATA_FORMAT = 129
RESOURCE_FORMAT = 104

# The two stretches of the Lamplighter (seed 42) that the biome options paint. Found from the
# world's own biome palettes (the Mirefen is the swamp, the road into it the strip of plains before
# it) and the debug book's teleports (road 202 66 69, Mirefen 347 65 57). Each zone only replaces
# its own base biome (and our fog biomes), so switching back restores exactly what was there.
ZONES = {
    # name: (base biome, x1, z1, x2, z2)
    'mire': ('swamp', 240, -48, 431, 127),
    'road': ('plains', 176, 16, 239, 111),
}
Y1, Y2 = 40, 127  # the walkable height and some margin: the client blends biomes over +-2 cells
WIPE_CHUNKS_PER_TICK = 2

# Base biomes as in the 26.4 jar (data/minecraft/worldgen/biome/*.json), the fields that matter once
# the chunks exist: colours of grass, leaves and water, temperature (snow, breath) and music.
BASES = {
    'swamp': {
        'temperature': 0.8, 'downfall': 0.9, 'has_precipitation': True,
        'effects': {'dry_foliage_color': '#7b5334', 'foliage_color': '#6a7039',
                    'grass_color_modifier': 'swamp', 'water_color': '#617b64'},
        'attributes': {
            'minecraft:audio/background_music': {'default': {
                'max_delay': 24000, 'min_delay': 12000, 'sound': 'minecraft:music.overworld.swamp'}},
            'minecraft:visual/water_fog_color': '#232317',
        },
    },
    'plains': {
        'temperature': 0.8, 'downfall': 0.4, 'has_precipitation': True,
        'effects': {'water_color': '#3f76e4'},
        'attributes': {},
    },
}

# Fog levels: (fog start, fog end, colour). Distances in blocks from the camera; the client draws
# the fog linearly from start (clear) to end (solid fog colour).
LEVELS = {
    'light': (16, 96, '#c4c9cf'),
    'medium': (8, 48, '#bcc1c6'),
    'heavy': (2, 24, '#b4b9bd'),
    'murk': (4, 32, '#8c968a'),   # greenish, for the Mirefen
    # The gloom stages, 1 (a haze) to 5 (a wall). Gloom 0 is the base biome itself.
    'g1': (40, 160, '#c6ccd2'),
    'g2': (24, 96, '#bec4ca'),
    'g3': (12, 56, '#b2b8bd'),
    'g4': (6, 32, '#a5abb0'),
    'g5': (2, 18, '#979da2'),
}


def biome_json(base, level):
    start, end, colour = LEVELS[level]
    b = BASES[base]
    attrs = dict(b['attributes'])
    attrs.update({
        'minecraft:visual/fog_start_distance': float(start),
        'minecraft:visual/fog_end_distance': float(end),
        'minecraft:visual/fog_color': colour,
        # The sky would stay blue above a grey wall: give it the fog's colour, and let the sky and
        # the clouds fade into the fog at the same distance.
        'minecraft:visual/sky_color': colour,
        'minecraft:visual/sky_fog_end_distance': float(end),
        'minecraft:visual/cloud_fog_end_distance': float(end),
        # No natural_mob_spawns: nothing spawns by itself in a fog biome (the map spawns its own).
    })
    return {
        'attributes': dict(sorted(attrs.items())),
        'carvers': [],
        'downfall': b['downfall'],
        'effects': b['effects'],
        'features': [],
        'has_precipitation': b['has_precipitation'],
        'temperature': b['temperature'],
    }


def write_json(path, obj):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, 'w') as f:
        json.dump(obj, f, indent=2)
        f.write('\n')


def write_text(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, 'w') as f:
        f.write(text)


def gen_datapack(world):
    dp = os.path.join(world, 'datapacks', 'fog')
    if os.path.exists(dp):
        shutil.rmtree(dp)
    shutil.copytree(os.path.join(HERE, 'datapack'), dp)
    write_json(os.path.join(dp, 'pack.mcmeta'), {'pack': {
        'description': 'Fog experiments (experiments/fog)',
        'min_format': DATA_FORMAT, 'max_format': DATA_FORMAT}})
    d = os.path.join(dp, 'data')

    # Biomes: one per base x level, e.g. fog:swamp_medium.
    for base in BASES:
        for level in LEVELS:
            write_json(os.path.join(d, 'fog/worldgen/biome', f'{base}_{level}.json'), biome_json(base, level))
        # Everything a zone on this base may hold: the base, our fogs, and the vanilla pale garden.
        write_json(os.path.join(d, 'fog/tags/worldgen/biome', f'{base}_any.json'), {'values': [
            f'minecraft:{base}', 'minecraft:pale_garden'] + [f'fog:{base}_{lv}' for lv in LEVELS]})

    # The zone functions: fill each zone with a level (macro argument `level`), or restore it.
    fill = []
    restore = []
    for name, (base, x1, z1, x2, z2) in ZONES.items():
        box = f'{x1} {Y1} {z1} {x2} {Y2} {z2}'
        fill.append(f'$fillbiome {box} fog:{base}_$(level) replace #fog:{base}_any')
        restore.append(f'fillbiome {box} minecraft:{base} replace #fog:{base}_any')
    head = '# Generated by make_pack.py from ZONES.\n'
    write_text(os.path.join(d, 'fog/function/zones/fill.mcfunction'), head + '\n'.join(fill) + '\n')
    write_text(os.path.join(d, 'fog/function/zones/restore.mcfunction'), head + '\n'.join(restore) + '\n')
    pale = [f'fillbiome {x1} {Y1} {z1} {x2} {Y2} {z2} minecraft:pale_garden replace #fog:{base}_any'
            for base, x1, z1, x2, z2 in ZONES.values()]
    write_text(os.path.join(d, 'fog/function/zones/pale.mcfunction'), head + '\n'.join(pale) + '\n')
    loads = [f'forceload add {x1} {z1} {x2} {z2}' for _, x1, z1, x2, z2 in ZONES.values()]
    write_text(os.path.join(d, 'fog/function/zones/forceload.mcfunction'), head + '\n'.join(loads) + '\n')
    unloads = [f'forceload remove {x1} {z1} {x2} {z2}' for _, x1, z1, x2, z2 in ZONES.values()]
    write_text(os.path.join(d, 'fog/function/zones/unforceload.mcfunction'), head + '\n'.join(unloads) + '\n')

    # The wipe: the same fill, but a few chunks a tick (one fillbiome costs the server ~6 ms per
    # chunk, so the whole zone at once is a ~0.9 s hitch). Steps go west to east: the fog rolls in
    # from the road. Storage fog:wipe holds the biome for each base (`swamp`, `plains`).
    chunks = []
    for name, (base, x1, z1, x2, z2) in ZONES.items():
        for cx in range(x1 // 16, x2 // 16 + 1):
            for cz in range(z1 // 16, z2 // 16 + 1):
                bx1, bz1 = max(x1, cx * 16), max(z1, cz * 16)
                bx2, bz2 = min(x2, cx * 16 + 15), min(z2, cz * 16 + 15)
                chunks.append((cx, cz, f'$fillbiome {bx1} {Y1} {bz1} {bx2} {Y2} {bz2} $({base}) replace #fog:{base}_any'))
    chunks.sort(key=lambda c: (c[0], c[1]))
    steps = [chunks[i:i + WIPE_CHUNKS_PER_TICK] for i in range(0, len(chunks), WIPE_CHUNKS_PER_TICK)]
    for i, step in enumerate(steps):
        write_text(os.path.join(d, f'fog/function/zones/wipe/{i}.mcfunction'),
                   '\n'.join(c[2] for c in step) + '\n')
    write_text(os.path.join(d, 'fog/function/zones/wipe_tick.mcfunction'),
               '# Generated by make_pack.py: one step of the wipe a tick.\n'
               'execute store result storage fog:wipe i int 1 run scoreboard players get #wipe_i fog.opt\n'
               'function fog:zones/wipe_step with storage fog:wipe\n'
               'scoreboard players add #wipe_i fog.opt 1\n'
               f'execute if score #wipe_i fog.opt matches {len(steps)}.. run scoreboard players set #wipe fog.opt 0\n')
    write_text(os.path.join(d, 'fog/function/zones/wipe_step.mcfunction'),
               '$function fog:zones/wipe/$(i) with storage fog:wipe\n')

    # The gloom clock: a world clock of our own and a timeline on it, added to the overworld's
    # timelines. Its time (0..1000, set with `time of fog:gloom set`) is the gloom: 0 changes nothing,
    # 1000 is fog from 0 to 16 blocks. `minimum` and `alpha_blend` leave the biome's own values alone
    # where they are already foggier.
    write_json(os.path.join(d, 'fog/world_clock/gloom.json'), {})
    grey = 'c0c6cc'
    write_json(os.path.join(d, 'fog/timeline/gloom.json'), {
        'clock': 'fog:gloom',
        'tracks': {
            'minecraft:visual/fog_end_distance': {
                'modifier': 'minimum',
                'keyframes': [{'ticks': 0, 'value': 1024.0}, {'ticks': 250, 'value': 128.0},
                              {'ticks': 500, 'value': 56.0}, {'ticks': 750, 'value': 28.0},
                              {'ticks': 1000, 'value': 16.0}]},
            'minecraft:visual/sky_fog_end_distance': {
                'modifier': 'minimum',
                'keyframes': [{'ticks': 0, 'value': 1024.0}, {'ticks': 250, 'value': 128.0},
                              {'ticks': 500, 'value': 56.0}, {'ticks': 1000, 'value': 16.0}]},
            'minecraft:visual/cloud_fog_end_distance': {
                'modifier': 'minimum',
                'keyframes': [{'ticks': 0, 'value': 2048.0}, {'ticks': 500, 'value': 56.0},
                              {'ticks': 1000, 'value': 16.0}]},
            'minecraft:visual/fog_color': {
                'modifier': 'alpha_blend',
                'keyframes': [{'ticks': 0, 'value': f'#00{grey}'}, {'ticks': 500, 'value': f'#ff{grey}'}]},
            'minecraft:visual/sky_color': {
                'modifier': 'alpha_blend',
                'keyframes': [{'ticks': 0, 'value': f'#00{grey}'}, {'ticks': 500, 'value': f'#ff{grey}'}]},
        },
    })
    write_json(os.path.join(d, 'minecraft/tags/timeline/in_overworld.json'), {'values': ['fog:gloom']})

    # Fog sheets fixed in the Mirefen: a grid of translucent, camera-facing text-display backgrounds.
    # Ground there is about y 63..66; a sheet is 16 wide and 6 tall, its foot at y 62.
    lines = ['# Generated by make_pack.py: a grid of fog sheets over the Mirefen.']
    _, x1, z1, x2, z2 = ZONES['mire']
    for x in range(x1 + 6, x2, 14):
        for z in range(z1 + 6, z2, 14):
            lines.append(f'function fog:sheets/one {{x:{x},z:{z}}}')
    write_text(os.path.join(d, 'fog/function/sheets/grid.mcfunction'), '\n'.join(lines) + '\n')

    gen_book(d)


# The book at spawn: one page per group, each line a button. (option function, its stop function)
BOOK = [
    ('Places', [('go/road', None, 'road (east)'), ('go/edge', None, 'edge of the fog zone'),
                ('go/mirefen', None, 'Mirefen'), ('go/spawn', None, 'spawn'), ('off', None, 'ALL OFF')]),
    ('Effects', [('option/blindness', 'stop/blindness', 'blindness'), ('option/blindness_amp', 'stop/blindness', 'blindness amp 4'),
                 ('option/darkness', 'stop/darkness', 'darkness'), ('option/freezing', 'stop/freezing', 'freezing'),
                 ('option/freezing_safe', 'stop/freezing', 'freezing safe')]),
    ('Particles', [('option/particles_ash', 'stop/particles', 'ash'), ('option/particles_smoke', 'stop/particles', 'smoke'),
                   ('option/particles_cloud', 'stop/particles', 'cloud'), ('option/particles_spore', 'stop/particles', 'spore'),
                   ('option/particles_dust', 'stop/particles', 'dust'), ('option/particles_mix', 'stop/particles', 'ash+cloud')]),
    ('Mood', [('option/dusk', 'stop/mood', 'dusk'), ('option/night', 'stop/mood', 'night'),
              ('option/rain', 'stop/mood', 'rain'), ('option/thunder', 'stop/mood', 'thunder')]),
    ('Biome fog', [('option/biome_light', 'stop/biome', 'light 16-96'), ('option/biome_medium', 'stop/biome', 'medium 8-48'),
                   ('option/biome_heavy', 'stop/biome', 'heavy 2-24'), ('option/biome_murk', 'stop/biome', 'murk 4-32'),
                   ('option/pale_garden', 'stop/biome', 'pale garden')]),
    ('Gloom', [('option/gloom', 'stop/biome', 'gloom 3'), ('gloom/up', None, 'gloom +1'), ('gloom/down', None, 'gloom -1'),
               ('option/gloom_ramp', 'stop/biome', 'ramp 0-5-0'), ('option/clock', 'stop/clock', 'clock 500'),
               ('option/clock_heavy', 'stop/clock', 'clock 1000'), ('option/clock_ramp', 'stop/clock', 'clock ramp')]),
    ('Overlays', [('option/veil_1', 'stop/veil', 'veil 1'), ('option/veil_2', 'stop/veil', 'veil 2'),
                  ('option/veil_3', 'stop/veil', 'veil 3'), ('option/veil_4', 'stop/veil', 'veil 4'),
                  ('option/veil_offhand', 'stop/veil', 'veil offhand'), ('option/pumpkin', 'stop/veil', 'pumpkin')]),
    ('Other', [('option/bossbar', 'stop/bossbar', 'boss-bar fog'), ('option/bossbar_dark', 'stop/bossbar', 'boss-bar dark'),
               ('option/sheets_grid', 'stop/sheets', 'sheets grid'), ('option/sheets_follow', 'stop/sheets', 'sheets follow'),
               ('option/sheets_glass', 'stop/sheets', 'glass walls')]),
    ('Combos', [('option/combo_mire', None, 'murk+spores+rain'), ('option/combo_gloom', None, 'gloom+ash+veil'),
                ('option/combo_bossbar', None, 'bossbar+pale+cloud'), ('off', None, 'ALL OFF')]),
]


def gen_book(d):
    def button(fn, text, colour):
        return {'text': text, 'color': colour,
                'click_event': {'action': 'run_command', 'command': f'/function fog:{fn}'}}
    pages = [{'text': '', 'extra': [
        {'text': 'Fog experiments\n\n', 'bold': True},
        {'text': 'Click a name to switch it on, [x] to switch it off. ALL OFF clears everything. '
                 'Needs operator rights.\n\nNo book? /function fog:book\n\nexperiments/fog/README.md'}]}]
    help_lines = []
    for title, rows in BOOK:
        extra = [{'text': title + '\n', 'bold': True}]
        for fn, stop, label in rows:
            extra.append(button(fn, label, 'dark_blue'))
            if stop:
                extra.append({'text': ' '})
                extra.append(button(stop, '[x]', 'dark_red'))
            extra.append({'text': '\n'})
            help_lines.append(fn)
        pages.append({'text': '', 'extra': extra})
    book = json.dumps(pages, separators=(',', ':'))
    write_text(os.path.join(d, 'fog/function/book.mcfunction'),
               '# Generated by make_pack.py from BOOK. Gives the book once (tag fog.booked).\n'
               'tag @s add fog.booked\n'
               'clear @s minecraft:written_book[custom_data~{fogbook:1b}]\n'
               f'give @s minecraft:written_book[custom_data={{fogbook:1b}},written_book_content={{title:"Fog",author:"rmlc",pages:{book}}}]\n')
    seen = sorted(set(help_lines))
    write_text(os.path.join(d, 'fog/function/help.mcfunction'),
               '# Generated by make_pack.py from BOOK.\n'
               'tellraw @s {"text":"[fog] options (stop: fog:stop/<group>, everything: fog:off):","color":"gray"}\n'
               + ''.join('tellraw @s %s\n' % json.dumps(
                   {'text': f'  fog:{fn}', 'color': 'aqua',
                    'click_event': {'action': 'run_command', 'command': f'/function fog:{fn}'}})
                   for fn in seen)
               + 'function fog:book\n')


def patch_bossbars(world):
    """Adds two hidden boss bars with CreateWorldFog (the dragon's and the wither's flag: the client
    then draws fog from 10 to 96 blocks). Their colour is white, which the resource pack makes
    invisible; their name is empty."""
    path = os.path.join(world, 'data', 'minecraft', 'custom_boss_events.dat')
    if os.path.exists(path):
        root = nbt.load_gz(path)
    else:
        root = {'data': (nbt.COMPOUND, {}), 'DataVersion': (nbt.INT, 5136)}
    data = root.setdefault('data', (nbt.COMPOUND, {}))[1]
    for key, darken in (('fog:wall', 0), ('fog:wall_dark', 1)):
        data[key] = (nbt.COMPOUND, {
            'Name': (nbt.STRING, ''),
            'Color': (nbt.STRING, 'white'),
            'Overlay': (nbt.STRING, 'progress'),
            'Visible': (nbt.BYTE, 0),
            'Value': (nbt.INT, 0),
            'Max': (nbt.INT, 1),
            'DarkenScreen': (nbt.BYTE, darken),
            'PlayBossMusic': (nbt.BYTE, 0),
            'CreateWorldFog': (nbt.BYTE, 1),
        })
    os.makedirs(os.path.dirname(path), exist_ok=True)
    nbt.save_gz(path, root)


# ---- resource pack ----

def png(width, height, pixel):
    """RGBA PNG bytes; pixel(x, y) -> (r, g, b, a)."""
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        for x in range(width):
            raw.extend(pixel(x, y))

    def chunk(kind, data):
        c = struct.pack('>I', len(data)) + kind + data
        return c + struct.pack('>I', zlib.crc32(kind + data) & 0xffffffff)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 6, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(bytes(raw), 9)) + chunk(b'IEND', b''))


def veil(centre_alpha, edge_alpha, colour=(232, 236, 240), size=256, power=1.6):
    """A soft vignette: alpha grows from the centre to the corners. Drawn stretched over the screen."""
    def pixel(x, y):
        dx = (x + 0.5) / size * 2 - 1
        dy = (y + 0.5) / size * 2 - 1
        r = min(1.0, (dx * dx + dy * dy) ** 0.5 / 1.41421356)
        a = centre_alpha + (edge_alpha - centre_alpha) * (r ** power)
        return (*colour, max(0, min(255, round(a * 255))))
    return png(size, size, pixel)


def gen_resource_pack(zip_path):
    files = {
        'pack.mcmeta': json.dumps({'pack': {
            'description': 'Fog experiments (experiments/fog)',
            'min_format': RESOURCE_FORMAT, 'max_format': RESOURCE_FORMAT}}, indent=2).encode(),
        # Head veils, light to heavy (fog:misc/veil_N as camera_overlay).
        'assets/fog/textures/misc/veil_1.png': veil(0.04, 0.45),
        'assets/fog/textures/misc/veil_2.png': veil(0.12, 0.65),
        'assets/fog/textures/misc/veil_3.png': veil(0.25, 0.85),
        'assets/fog/textures/misc/veil_4.png': veil(0.40, 0.95),
        # Smooth when stretched over the screen, as the vanilla pumpkin blur is.
        **{f'assets/fog/textures/misc/veil_{i}.png.mcmeta': b'{"texture": {"blur": true}}\n' for i in range(1, 5)},
        # The carved pumpkin's own overlay, replaced: an even grey haze, heavier at the rim.
        'assets/minecraft/textures/misc/pumpkinblur.png': veil(0.30, 0.90, colour=(200, 204, 208), power=3.0),
        # White boss bars become invisible, so the fog boss bars show no bar.
        'assets/minecraft/textures/gui/sprites/boss_bar/white_background.png': png(182, 5, lambda x, y: (0, 0, 0, 0)),
        'assets/minecraft/textures/gui/sprites/boss_bar/white_progress.png': png(182, 5, lambda x, y: (0, 0, 0, 0)),
        # An item that looks like nothing, for the veil worn in the off hand.
        'assets/fog/items/nothing.json': json.dumps({'model': {'type': 'minecraft:empty'}}).encode(),
    }
    os.makedirs(os.path.dirname(os.path.abspath(zip_path)), exist_ok=True)
    with zipfile.ZipFile(zip_path, 'w', zipfile.ZIP_DEFLATED) as z:
        for name in sorted(files):
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, files[name])
    return hashlib.sha1(open(zip_path, 'rb').read()).hexdigest()


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    world, rp = sys.argv[1], sys.argv[2]
    gen_datapack(world)
    patch_bossbars(world)
    print(gen_resource_pack(rp))


main()
