## Commits (branch worktree-agent-abb5d65d76db524fb)
- `9363029`: tiny explain golden updated. It was already failing on master, because `5b9c208` moved line numbers in `std/quests.rml`. Only the two line numbers changed.
- `39e0ff6`: adds `docs/reference.md` (653 lines), `docs/conventions.md` (376 lines) and `tests/author_docs.rs`, plus one entry in `docs/BACKLOG.md`.

The new test runs `check_str` on every ```rml block in both docs:
- a plain `rml` block must give 0 errors and 0 warnings;
- an `rml warning` block must give warnings but no errors;
- an `rml error` block must give at least one error.

`cargo test` (with `--no-fail-fast`), clippy and fmt all pass. Every example also builds cleanly: I merged the reference's examples into one map and the conventions' into another and ran `rmlc build` on both. That caught Thornbury's `length={90}` as too short, so the village idiom no longer sets a length.

LANGUAGE.md and the module notes are untouched, and I stayed out of `src/terrain/` and `src/script/`. I checked rules with probes in `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/ref-a/`.

## Bug filed (BACKLOG, "Checker + script compiler")
- **The checker's policy rule is out of step with the script compiler.** The checker only asks whether a function waits; it doesn't know about a function coming back to itself (recursion, or through `when`/`emit`). Minimal case: `exclusive fn rec(k: int) { if k > 0 { rec(k - 1); } }` warns "`exclusive` changes nothing here", but the compiler builds a wrapper that ignores the inner call. A function like that with no policy is accepted silently and runs as `concurrent`, although script-ir "Decisions" says it must state a policy. The reference describes today's behaviour: no policy needed when a function comes back to itself without waiting.

## Could not settle
- **`on talk { }` / `on use { }` as members.** The checker accepts built-in event members that catch events bubbling from the markup, but I couldn't confirm the runtime behaviour without a server. The reference only documents `on:x={f}` bindings for element events, and members for custom events and the `start`/`join` broadcasts.
- **"places itself"** (a component named like the vanilla id it wraps) is only reported when the component is reachable from a `<map>`. That's how the code works today, so I didn't file it as a bug.
- **`rmlc build` doesn't print the checker's warnings.** It is documented in both files as "run check too". It looks like a design choice, so it isn't filed; you may want to change it.

## What an author agent will likely still trip over
- Text can't be passed to functions, state can't be text, and nothing is per player. These are only build warnings, and the statement is dropped.
- Any unknown tag or property that isn't a near-miss quietly becomes a placeholder: a warning plus a marker, or nothing at all. The examples themselves use `light`, `time` and `weather` this way.
- Area `length` versus content can only be found out by building.
- std buildings' mark names (`bed`, `anvil`, `altar`, `hearth`) appear only in doc comments in `rmlc api`, with no list of them.
- `player` may be none after any wait or `choose`, so `?.` will be needed often.
- A ref or local named like an item hides that item (`ref="lantern"`). I hit this myself; both docs now mention it.
- Building scenes on `cutscene`, `fade_out` or `walk_to` (which only teleports).
- `side` written outside a route is a build error, not a checker error.

