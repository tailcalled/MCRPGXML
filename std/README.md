# The RML standard library

Imported with `import "std/<file>.rml";` (the `std/` prefix is reserved and resolves here; set
`RMLC_STD` to use another folder). Written in RML as far as possible; only layouts, terrain
features and a few low-level `build` helpers are native (user, 2026-11-29). See `docs/LANGUAGE.md`.

| file | what |
|---|---|
| `buildings.rml` | `house`, `cottage`, `smithy`, `tavern`, `tower`, `stilt_hut`, `chapel`, `ruined_chapel` |
| `rooms.rml` | furniture (`bed`, `table`, `counter`, `hearth`...) and room kinds (`bedroom`, `storeroom`, `study`...) |
| `places.rml` | `village`, `square`, `plaza`, `well`, `bench`, `signpost`, `milestone`, `notice_board`, `gate`... |

How they work, and how to write your own building: `docs/STRUCTURES.md`.
