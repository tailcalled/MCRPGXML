# Architecture

The language is described in `docs/LANGUAGE.md`; this file is about the compiler that implements it.
Both are young. When implementing makes a language rule look unnatural, raise it rather than bending
the code around it (see CLAUDE.md, "Status").

## Pipeline

```
.rml files ─► syntax (lex, parse; spans, diagnostics)            [in progress]
           ─► resolve + type-check (imports per file, namespaces, #ids, refs; types drive
              resolution of vanilla element names, enum/id string literals, handler binding)
           ─► expand (components, params, inherited props, styles, {% %}, seeded ~ and |)
           ─► build + measure (run `build` scripts in local boxes)
           ─► layout (route / cluster / stack / split / anchor / grid / scatter / overlay / contents)
           ─► realize (blocks, entities, reactive variants and their diffs)
           ─► script compile (handlers → mcfunction state machines)
           ─► write: world folder (level.dat, region .mca) + datapack     [in progress]
```

Every stage is a pure function of the sources plus the seed; only the last step touches the
filesystem. Randomness is keyed by element tree path (`rng`), so editing one element doesn't
reroll the rest.

## Modules (`src/`)

| Module | Responsibility |
|---|---|
| `main.rs` | `rmlc` CLI (`clap`). Thin: each subcommand calls one library function. |
| `syntax` | Lexer, parser and AST for both halves of the language (declarations/script and markup), source spans, diagnostics. Builds a faithful tree; resolution and type checking are the next pass (type-checking is required: it drives resolution). Errors give file:line:col and what was expected. |
| `world` | Version-neutral chunk model, block placement in world coordinates, Anvil region writer, `level.dat`, output folder. |
| `datapack` | Datapack model (`pack.mcmeta`, functions, tags, structure templates later) and writer. |
| `nbt` | NBT tag model and big-endian writer (Java modified UTF-8). |
| `compress` | gzip/zlib helpers (`flate2`). |
| `rng` | Seeded PRNG (SplitMix64-style) with `fork(label)` / path keys. |
| `version` | **All** Minecraft-version-specific constants and syntax (26.3: DataVersion, pack format...). |

## Testing

- Unit tests in each module; reference bytes for NBT, region headers and the PRNG.
- `tests/`: every file under `examples/` must parse; golden output for small examples later.
- `scripts/smoke-test.sh`: generate a world, load it on the 26.3 server in `server/`, fail on
  errors in the log. No wall-clock dependence beyond generous hang guards (CLAUDE.md).
