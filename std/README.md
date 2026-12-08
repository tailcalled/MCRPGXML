# The RML standard library

Imported with `import "std/<file>.rml";` (the `std/` prefix is reserved and resolves here; set
`RMLC_STD` to use another folder). Written in RML as far as possible; only layouts, terrain
features and a few low-level `build` helpers are native (user, 2026-11-29). See `docs/LANGUAGE.md`.

| file | what |
|---|---|
| `buildings.rml` | `house`, `farmhouse`, `cottage`, `smithy`, `tavern`, `tower`, `stilt_hut`, `chapel`; attachments `window_sill`, `door_hood`, `chimney`, `woodshed`, `gallery`, `balcony` |
| `rooms.rml` | furniture (`bed`, `table`, `counter`, `hearth`...) and room kinds (`bedroom`, `storeroom`, `study`...) |
| `places.rml` | `village`, `square`, `plaza`, `well`, `bench`, `lamppost`, `signpost`, `milestone`, `notice_board`, `gate`...; `tree`, `thicket`, `patch`, `fenced` |
| `landforms.rml` | compositions of the native landforms: `pool`, `beach`, `causeway` |
| `roads.rml` | what roads look like: `road` (the flexible one), `along` (things repeated beside it), `simple_road` (what every road is unless `road` says otherwise), `boardwalk` (the same as a deck over water). Part of every map; import it to write these components (docs/LAYOUT.md, "Road styles") |
| `quests.rml` | `quest`, `step`, `reward` (records) and `quest_journal` (a usable, bound book every player gets on their first join, from `quest`'s `static on join`; right-clicking it runs its `static fn open`, which shows the quest log): docs/SCRIPT.md, "Quests" |

How they work, and how to write your own building: `docs/STRUCTURES.md`.
