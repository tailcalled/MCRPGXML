# Proposal: documentation by reader (2026-12-05)

Status: **accepted** (user, 2026-12-05). Most docs are written for the compiler's developers. Map authors, LLM or human,
have nothing of their own: `LANGUAGE.md` mixes design, semantics, implementation and a decision log, and docs contradict each
other or are out of date.

## The documents

**For map authors** (what one hands an agent to make a level):
- `docs/reference.md`: terse and normative. Syntax, types, elements, properties, layout words, scripts, events, errors. Settled
  and implemented only, each rule once. **Written for an LLM first** (user); people get a tutorial later.
- `rmlc api`: the std library and the prelude as headers, generated from the sources (signatures and doc comments, no bodies),
  so they can't go stale. In two parts: making maps, and writing one's own components (`road_bed`, `build` functions...).
  Std's members that are `pub` only for other std files are listed like the rest: no visibility level and no marker (user,
  2026-12-05: they are few, and not worth the complexity).
- `docs/conventions.md`: how a map project is laid out (files, imports, where its tests go: a folder of their own), naming,
  and the idioms: the one obvious way to do common things. **The gallery is not the idiom reference** (user): it covers
  everything, not what is practical.
- A tutorial for people: later.

**For the language's design:** `docs/design.md`: the principles (CLAUDE.md's priorities), why the big decisions went as they did,
the decision log as outcomes, open questions. `LANGUAGE.md` is split between this and the reference, then removed.

**For the compiler's developers:** `ARCHITECTURE.md` is the index; the module notes (GRAMMAR, CHECKER, EXPANSION, LAYOUT, TERRAIN,
STRUCTURES, SCRIPT, RENDER, COVERAGE) keep how the compiler works, and lose the language semantics (now in the reference) and
what is obsolete.

**Process:** BACKLOG, DEPENDENCIES, STYLE, `research/` stay. Proposals that are done or superseded move to `proposals/done/`,
their status line saying where the result is documented now.

**A GitHub README**: what RML is, a piece of source beside a render of what it became, status, how to build and play, links.

## Order

1. **Audit** (read-only): every claim in LANGUAGE.md and the module docs: settled / implemented / obsolete / contradicts the
   code (with the place in the code), and what is said twice. A table in `docs/proposals/docs-audit.md`.
2. `rmlc api`.
3. `reference.md` and `conventions.md` from the audit and the code.
4. **The test: a large map** (user). A fresh agent gets only the reference, the conventions and `rmlc api`, and writes a
   **large** adventure (a small one doesn't test enough). Its report: what was frustrating or nice, which Minecraft features it reached for
   and which weren't supported, where the docs were wrong or silent. Fix and repeat as needed.
   **The user plays it once and reads it through** (no iterating on the map itself), to judge what should be documented or changed.
   The agent that wrote it is kept, so it can be asked questions. Only then is the map deleted; the report stays, with the commit
   hash where the map can still be found.
5. `design.md`; LANGUAGE.md goes.
6. The module notes (after the script compiler rewrite is merged: it rewrites SCRIPT.md).
7. The README.
