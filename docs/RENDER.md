# Rendering worlds to PNG

`src/render/` turns an in-memory `world::World` into PNG pictures, so agents (the Read tool shows
PNGs) and people can look at generated maps without starting Minecraft. It is a checking tool,
not a pretty renderer: flat colours, rough block shapes, no textures or lighting.

## Command

```sh
cargo run -- render --demo --out out/render/ [--seed N]
```

writes, for the hand-built demo world with its layout drawn as overlays:

| File | What |
|---|---|
| `top.png` | the whole world from above, with chunk grid and coordinates |
| `oblique.png` | the whole world as a 2:1 isometric view from the south-east |
| `spawn_se.png`, `spawn_nw.png` | close-ups of the spawn area from two opposite corners |

It prints the files written and any blocks missing from the colour table (see below).
`rmlc render <map.rml> --out <dir> [--seed N] [--ground terrain|flat|hills]` builds the map in
memory and writes `top.png` and `oblique.png` with the layout as overlays, `terrain.png` (the
bare terrain from above), `area<N>_<name>_se.png` / `_nw.png` (each area of the route with 30
blocks around it, from two opposite corners) (`compile::Compiled::views`), plus close-ups of every
building and village (`render::site_views`, up to 24): `site_NN_<name>_se.png`, `_nw.png` and
`_plan.png` (from above, cut away just above the ground floor). The default ground is the terrain
engine; `--ground hills` builds on rolling test ground, `--ground flat` on the flat stand-in.
`--look X,Z,R` (repeatable) adds close-ups of the square of radius R around column (X, Z):
`look<N>_se/sw/nw/ne.png` from the four corners and `look<N>_top.png` from above (for checking a
spot of terrain, e.g. a bridge or a cliff foot; `render::look_views`). `--cut Y` cuts those
close-ups away above y = Y: a cross-section, so tunnels and halls inside a mountain show from
above (a plan) and from the corners (the cut face is the rock at Y).

## Reading the pictures

**Top-down** (`top.png`): north is up, east is right; the margin shows block x along the top and
z down the left at chunk lines (every 16 blocks, or a multiple when labels would not fit); `N`
marks the top-left corner. Each column shows its topmost block; water, glass and ice are
translucent, so the ground under shallow water shows through, and small blocks (flowers,
torches, posts) only partly cover the block below. Hillshading lights edges that face the
north-west and darkens those facing south-east: a light line is the top of a step up from the
north/west. Columns nothing was written to are the dark background.

**Oblique** (`oblique.png`): the camera looks down the diagonal from one corner of a box. Top
faces have the block's colour; the left face is darker, the right face darker still. Face
edges are darkened slightly so single blocks can be counted. Cut faces at the box's sides are
drawn (it is a cross-section). Stairs are drawn as full blocks; fences, walls and panes as
posts without connections; plants, torches and lanterns as small boxes.

Magenta dots are entities (named ones are labelled). Other marks are overlays from the caller.

## Library API (`rml::render`)

```rust
let views = render::standard_views(&world, &overlays)?;   // top.png + oblique.png
render::write(out_dir, &views)?;

let top = render::top_down(&world, &TopDown { area: Some(b), scale: 8, ..TopDown::default() }, &overlays)?;
let iso = render::oblique(&world, &Oblique { facing: Facing::NorthWest, ..Oblique::of(house_box) }, &[])?;
std::fs::write("house.png", iso.image.to_png())?;
```

- `TopDown { area, scale, grid, coords, entities }`: `area` picks the columns and the height
  range; lower `area.max.y` to cut away roofs and look inside buildings.
- `Oblique { area, cell, facing, entities, edges }`: a block cell is `4 * cell` pixels wide;
  `Oblique::of(box)` picks a cell size for an image about 1200 pixels wide.
- `Overlay::point(pos)`, `Overlay::area(box)`, `Overlay::path(points)`, each with
  `.label("text")` and `.color(colors::RED)`. Coordinates are world block positions; each view
  projects them (an area is a footprint from above, a wireframe box obliquely). Labels that
  would cover a marker or another label are moved a line or a few up or down.
- `Rendered::unknown` / `Views::unknown`: blocks drawn without a colour table entry.

Images over 64 Mpixels are refused (`RenderError::TooLarge`): pick a smaller scale or area.
The same `World` and options always give byte-identical PNGs (integer colour arithmetic,
fixed PNG filter choice and compression level).

## Colours

Colours are hand-made (`data/26.3/block_colors.txt`, one `id #rrggbb [flags]` line per block,
flags for alpha and rough shape), not extracted from game textures. Families are derived by
rules in `src/version/looks.rs` instead of being listed: `oak_stairs`/`oak_door`/`oak_sign`
use `oak_planks`, `red_carpet`/`red_bed`/`red_stained_glass` use `red_wool`, `waxed_*` and
`infested_*` the plain block, `stripped_*_log` its planks, `*_wood` its log, and so on. A test
checks that every id in the table is a real 26.3 block.

A block neither the table nor a rule covers is drawn in a stable colour derived from its id and
reported by `rmlc render` as "not in the colour table". Add a line to the data file when that
happens. Known gaps: the blocks new in 26.x that we have not seen (cinnabar, sulfur, poplar
wood and leaves), and biome tints (grass, leaves and water use one plains-like colour everywhere).
