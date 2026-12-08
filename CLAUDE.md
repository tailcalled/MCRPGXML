# MCRPGXML

A **compiler from an XML-like markup language to Minecraft adventure maps**. LLMs (and people)
write the source files; the compiler deterministically turns them, plus a seed, into a world
folder with an embedded datapack. Think "HTML + CSS + Vue for RPG maps": components, inherited
style properties, a templating layer, and an event-driven script language that compiles to
mcfunction (or runs at compile time to generate blocks).

Target: **Minecraft Java 26.4**, vanilla only (no mods, no server plugins), adventure mode,
multiplayer with shared quest state (solo must also work).

Status: **design phase.** The language is being worked out against a draft adventure in
`examples/lamplighter/`; the notes are in `docs/LANGUAGE.md`. The compiler (`src/`) has a
working parser (`rmlc parse`), resolver and type checker (`rmlc check`), component expansion
(`rmlc explain`), and a first build pipeline (`rmlc build`: `build` scripts, layout v0 on flat
ground, placeholders drawn as markers, and a runtime script compiler v0: state, `use`/`talk`/
`start`/custom events, waits, dialogue, quest steps; `docs/SCRIPT.md`; verified on the server).
Terrain (see `docs/proposals/terrain.md`) and reactive variants come next.
The semantics are provisional and should follow what is natural to implement (user): propose
language changes when something is awkward. The compiler **does type-check**: types guide
resolution (what `<chest/>` means in a slot, string literals as enums/block ids). "Lenient"
means tolerating unfinished features (e.g. standard components not defined yet), not skipping checks.

The user is mostly vibe-coding and is not up to date on Minecraft modding details.
Claude maintains the repo (code, docs, agent roles, rules). Explain reasoning plainly in docs.

## Language priorities (user)

1. **Compositional.** Everything is a component built from smaller components, down to a small
   set of primitives. Multiple files compile together into one map.
2. **No coordinates and no reference graphs in source.** Position comes from where an element sits
   in the tree (flow layout), not from numbers. Names are resolved lexically, outward through
   enclosing elements; keep cross-references rare.
3. **Easy for an LLM to write correctly.** One obvious way to do each thing, and compiler errors
   that say what was expected and what is allowed there.
4. **The generator fills in the procedural detail**; the source says what and roughly how, not every block.
5. The syntax only *looks* like XML. Keep it simpler and stricter than XML/HTML; don't add features
   just because XML or CSS has them.

## Hard rules

1. **No installs of any kind without explicit user permission.** This includes `cargo add`,
   editing `[dependencies]` in Cargo.toml, `cargo install`, npm/pip, downloading jars,
   rustup components. Every request must include a supply-chain risk report: maintainer(s),
   popularity, transitive deps, build scripts / proc-macros (code run at build time), and
   alternatives. Approval is per item; several items may be requested in one bundle.
   Record decisions in `docs/DEPENDENCIES.md`.
2. **Subagents never install.** They stop and report back to the main session.
3. **Subagents do the work; the main session coordinates** (plans, delegates, reviews, talks to the user).
   Language design that depends on the ongoing conversation with the user stays in the main session.
4. **Version-specific details live only in the version layer** (`src/version.rs` or a `version/`
   module): pack format, DataVersion, directory names, command/component syntax quirks.
5. **Seed reproducibility:** same sources + same seed => byte-identical output. Randomness only
   through our own seeded PRNG: keyed by the element's tree path, except that compile-time random
   *expressions* draw from map-wide shuffle bags (one per expression; user, 2026-11-29), so an edit
   may reshuffle later draws of the same expression but nothing else. No `rand`, no HashMap
   iteration in output paths, no wall-clock time.
6. **Never copy code verbatim from `~/GitHub/MCFantasyLife`.** It is a sibling project for a fixed
   map; much of it is specialised or poorly designed. Use it as a reference for file formats
   (NBT, region files, level.dat, datapack layout) and verified Minecraft facts, then write
   clean, general code here.
7. **Tests never hardcode world coordinates**: take them from the layout result under test.

## Tests and time (user rule)

Tests must not depend on wall-clock time: the machine may be suspended mid-run. Measure progress in
game ticks / `time query` / scoreboard counters, wait on log lines or conditions, and use wall-clock
timeouts only as generous hang guards. A timeout after a long gap means "retry", not "the game is broken".

Test speed: suite time should grow with real content, never from hangs or waste.
- Every search/retry loop in generation or layout has a hard iteration cap (no unbounded loops).
- Unit tests use small inputs; only a few tests compile full example maps.
- Any single unit test taking more than a few seconds, or a run far slower than the previous one,
  is a bug to investigate, not something to wait out.
- When the suite gets long, split it into a fast tier (run while iterating) and a full tier
  (run before committing/merging) rather than dropping coverage.

## Commands

```sh
cargo build                                  # (add --offline: all approved crates are cached)
cargo test
cargo clippy --all-targets && cargo fmt
cargo run -- parse examples/lamplighter/map.rml [--dump]   # parse a map and everything it imports
cargo run -- check examples/lamplighter/map.rml           # resolve + type-check; non-zero only on errors
cargo run -- explain examples/tiny/map.rml [path]         # expanded tree, with where every value came from
cargo run -- api [NAME] [--part maps|components]         # std and the prelude as headers (what a map author needs), or one name
scripts/gen-registries.sh                                 # regenerate data/26.4/ id lists from server.jar
cargo run -- gen-colors                                   # regenerate data/26.4/block_colors.txt from the local client jar (~/.minecraft)
cargo run -- build examples/tiny/map.rml --out out/tiny [--seed N]  # compile a map to a world folder
cargo run -- demo-world --out out/demo [--seed N]         # hand-built demo world (back-end check)
scripts/smoke-test.sh [--map examples/tiny/map.rml]       # demo world (or a built map) on the real 26.4 server
#   with --map: --use / --call ID / --expect COND run script functions and wait for conditions (docs/SCRIPT.md, "Testing")
scripts/coverage.sh [tests | maps [MAP...] | gaps]         # which compiler code the tests and the maps reach (docs/COVERAGE.md); ~10 min, `maps` alone ~2 min
scripts/smoke-test.sh --map examples/gallery/map.rml --steps   # the coverage gallery, with the checks written beside its areas
scripts/coverage.sh [maps --name gallery examples/gallery/map.rml]   # which compiler code tests and maps reach (docs/COVERAGE.md)
scripts/play.sh [MAP] [--creative]                         # user play-testing: build MAP (default tiny), run the server in the foreground; connect to localhost
scripts/experiments.sh                                    # client experiments (how vanilla effects look), for the user to judge; experiments/client/README.md
cargo run -- render examples/tiny/map.rml --out out/render/  # build a map in memory and draw it (top.png, oblique.png); or --demo; look with Read
```

**Exploring a big map (for agents):** `rmlc explain` output goes straight into context, so it is
cut to 4 levels by default. For anything beyond a small subtree, write the whole tree to a file
and search it instead: `cargo run -- explain <map> --out <scratch file>` (or `--outline --out`
for structure only: tag, path, source line, kind), then Grep the file for a name or path
(`<wayshrine`, `/wayshrine`) and Read around the matching lines (offset + limit). Every element
line carries its full path, which `cargo run -- explain <map> <path>` accepts back. For quick
looks: `--summary` (node counts per component and placeholder), `--find <name>` (matching paths,
one per line), or a single `<path>`; `--depth N|all` widens the default view.

## Doc map

- `docs/ARCHITECTURE.md`: compiler pipeline and modules
- `docs/GRAMMAR.md`: the grammar the parser implements (precedence, decisions, notes for the type checker)
- `docs/CHECKER.md`: how resolution and type checking work, what is not checked yet, open language questions
- `docs/SCRIPT.md`: the runtime script compiler: naming, events, continuations, what is supported
- `docs/LAYOUT.md`: `build` scripts, layout v0, realize, and their open questions
- `docs/EXPANSION.md`: how component expansion works (properties, randomness, provenance), open questions
- `docs/TERRAIN.md`, `docs/STRUCTURES.md`: the terrain engine and the structure library (with `std/`)
- `docs/proposals/`: design proposals under discussion (terrain, structures, quests in std)
- `docs/LANGUAGE.md`: the language design draft (syntax, components, properties, layout, scripts) and open questions
- `docs/RENDER.md`: rendering a `World` to PNG (top-down map, oblique view, overlays) to look at output
- `docs/COVERAGE.md`: Rust code coverage by the tests and by the maps, and the features no map shows yet
- `docs/BACKLOG.md`: queued play-test findings and follow-ups, by area (read the section for your area before starting)
- `docs/STYLE.md`: Rust, naming, emission, and test conventions
- `docs/DEPENDENCIES.md`: approved and pending dependencies, with risk notes
- `docs/research/`: research notes (`minecraft-tech.md` came from MCFantasyLife; `rpg-runtime.md` covers cutscenes, dialogue, fog, block swaps, NPC talk)
- `examples/lamplighter/`: the draft adventure the language is designed against
- `examples/gallery/`: the coverage gallery, one exhibit per language or compiler feature (a tour for
  visitors, a test, and the idiomatic example of each). **A new feature adds its `<exhibit>` in the same commit**, to
  its topic: title, point, what to do and file on its board, an effect the player sees on the spot, and `// Smoke:`
  lines if it runs in the game (docs/COVERAGE.md, "A new exhibit").
- `docs/COVERAGE.md`: what the maps and the tests reach of the compiler, and what neither does

## Agent roster (`.claude/agents/`)

Trimmed while there is no code; add roles (datapack engineer, world artist, QA) when the work exists.

| Agent | Use when |
|---|---|
| `compiler-engineer` | Rust: parser, component expansion, layout, world writing, script compiler |
| `world-artist` | The look of generated worlds: terrain, the `std/` structure library, ground contact; iterates with renders |
| `reviewer` | Read-only review of a diff, module, or design before it is accepted |
| `researcher` | Web research into Minecraft technical facts; writes to `docs/research/` |

## Finishing a task (user rule)

Fix problems you find within your task's scope before reporting; you already have the context.
Only file a backlog follow-up when it is genuinely blocked on other work or clearly outside your
scope - say why in the item. "Open questions" in a report are for real design decisions the user
must make, not for unfinished work.

## Git

The main session may commit freely to `master` (user-approved). Subagents may commit too (user-approved):
- Commit only when tests pass (and clippy/fmt are clean, once there is code); small, focused commits.
- Subagents work in their own worktree and commit to its branch; the main session merges into `master`.
- Never rewrite history (no rebase/amend/force-push) and never merge; merges are the main session's job.
- **The main checkout is the user's** (user, 2026-12-04): they start the game from it at any time. The main session merges,
  compiles and tests in a worktree of its own (`.claude/worktrees/main-session`, on a branch `integration`) and
  fast-forwards `master` in the main checkout as soon as a merge compiles, so the user can look at new work at once; the full
  tests run afterwards, and what they find is fixed by a new commit (user, 2026-12-08). `scripts/play.sh` compiles into `target/play`,
  which nobody else uses, so it never waits for another build. `scripts/hand-over.sh` (run in
  that worktree) does the fast-forward and also puts a finished, optimized `rmlc` into `target/ready`, so the user doesn't have to
  compile after an update. Builds by the main session and the agents run under `nice`.
- The main session pushes `master` to GitHub after each merge (user, 2026-12-03), normally once the tests
  have passed. An accidental red push is no emergency: fix it with a new commit. Subagents never push.
- End commit messages with the Co-Authored-By line used in this repo's history.

### Worktrees (user-approved policy)
- The main session starts implementation subagents with worktree isolation by default
  (`.claude/worktrees/`, git-ignored), so agents don't step on each other.
- Prefer a **fresh agent per task**. Disk is limited: after merging an agent's branch, the main
  session removes its worktree (`git worktree remove` + `git branch -d`).
- RAM is tight and running out breaks the user's other programs: at most ~3 agents in parallel.
  Minecraft servers: one smoke-test server at a time (its own lock, scratch folder and port) and
  one play session (`scripts/play.sh`, `server/`, port 25565); the two may run side by side
  (user, 2026-11-29). The smoke test still waits for >= 3 GB free RAM.

## Mojang files

Never download anything from Mojang (server.jar, assets, etc.); the user does that by hand
to avoid tripping anti-bot policies. Accepting the EULA is the user's decision, not Claude's.
The 26.4 server jar lives at `server/server.jar` (git-ignored; put there by the user on 2026-12-08,
sha1 `61082a6d523bb729ae1e775a0c3c74bdee576c27`); the old 26.3 one is `server/server-26.3.jar` (sha1
`33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c`), kept only for comparisons. The user has accepted the EULA
(`server/eula.txt`). A smoke-test server and a play session may run side by side; never two of the same kind.
26.4 needs Java 25; system `java` is 21. Use the launcher's bundled runtime (no install):
`~/.minecraft/runtime/java-runtime-epsilon/linux/java-runtime-epsilon/bin/java`
