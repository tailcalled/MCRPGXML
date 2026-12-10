# Adversarial review of the `@s` pass (Q)

## Verdict

**Not worth it as proposed.** A whole-program pass that infers "who is `@s` on entry" over all callers comes out as "unknown" in exactly the case that motivated it, because the callers of entity handlers are not in the IR. Where it does find a fact, it is the wrong kind of fact for a spawner's mobs.

**Do instead:** treat a handler's own entity as a fact the dispatcher establishes, not one a pass infers. This is the "known parameter" alternative, with stricter limits than suggested:
- Add an `EntRef::Own` (or `Exec::Entity(elem)` + "this register holds `@s`'s eid") on a dedicated clone of the handler, e.g. `<fn>.self`.
- Only the `tick` and `spawn` dispatchers call that clone. All other callers keep the selector version.
- Only for units that never wait.
- Only in blocks reached from the entry through `Jump`/`Branch`. Never in `Each` bodies, after `JumpAs`, after a `Wait`, or inside lines that `as_picked` or a `Text` template prefixes with `execute as`.
- `hurt`/`death` stay on the rider path.

That gets the shades' `drift`/`puff` saving with no fixpoint and no reasoning across callers.

## Problems, by severity

### Bugs (the proposal would be unsound or would compute nothing)

Q.1 **Handler callers are outside the IR, so the analysis can't see them.** The dispatchers are text built by hand:
   - `dispatch_fn` / `start_unit`: `entities.rs:559-629`, `events.rs:71-119`
   - the tick poll: `entities.rs:1248-1252`
   - `born`: `entities.rs:1425-1426`
   - `as_attacker`: `entities.rs:1033-1048`
   - frames: `frames.rs:702-955`

   Timers re-split polls into scheduled entries from text (`entities.rs:853-864`). `script-ir.md:333` explicitly keeps polls, timers and the frame runtime as fixed recipes, not IR. `link.rs` reads the call graph only from IR ops. So entry `@s` is unknowable for every handler unless the generator asserts it, and at that point it is the "known parameter" design anyway.

Q.2 **Public names are entries with any `@s`.** Every unit's public function can be run by `/function`:
   - `frames.rs:722` says "or /function by hand";
   - smoke `run function ...` lines run as the server (e.g. `examples/gallery/entities.rml:59`);
   - the safety net's `// run:` calls run as Alex, Bo or the server (`docs/SCRIPT.md:2249-2252, 2268`).

   A handler function compiled to assume `@s` is the mob does the wrong thing from all of these. Only a private clone is safe.

Q.3 **"`@s` is element P's entity" is the wrong fact for many mobs per element.**
   - Template refs are `as @e[tag=…] if score @s eid = <reg>` (`entities.rs:254-265`). Turning one into `@s` is sound only if that register holds `@s`'s eid, not merely if `@s` is "some P".
   - Counter-example: in a `hurt` handler with a non-player attacker, `@s` is the hurt mob. `by` (`EntRef::Id`, `entities.rs:243`) can be another mob of the same element.
   - The fact holds at entry only by construction: `own = eid_of_self()` for tick/spawn (`entities.rs:589-590`, `events.rs:243-244`).
   - It stops holding if the param is clobbered. Example: a `spawn` handler that `spawn_near`s its own template re-enters the same unit inline (`entities.rs:1425`, "starts run in place"). The pass also changes behaviour there: today the selector follows the overwritten param, after the pass it is `@s`.

Q.4 **`hurt`/`death` don't run as the mob when a player is the attacker.** `as_attacker` runs the dispatch `on attacker` when `by_player` is 1, and as the mob otherwise (`entities.rs:1038-1046`, used at `:997` and `:1125`; `docs/SCRIPT.md:1119-1120`). `dissolve` in `examples/lamplighter/lib/lamplight.rml:282` therefore usually runs as a player. Merging over callers gives "player or mob", so the pass helps nothing here. Anything that assumes the mob is wrong.

Q.5 **Handlers that wait never run as the mob, not even their first block.** The path is:
   - the public function → `HERE`, which records `spid` only for players, so 0 from a mob (`frames.rs:479-497`);
   - `.new` summons a marker (`:772`);
   - `.frame`/`.resume` run as that marker;
   - `.go` runs `.pcs` as the player with a matching `pid`, else **as the frame marker** (`:948-954`).

   So `@s` in any piece is the frame entity. A wrong `@s` rewrite there acts on the frame: `kill @s` would delete the call. This rules out "print `@s` in the first block" for any unit that waits.

Q.6 **The simulator can't tell the before and after apart on dying mobs.**
   - In the game, `@e` doesn't find a dying mob (`docs/research/minecraft-tech.md:1304-1309`), while `@s` does: `data get entity @s Health` works on one (`:1310-1313`), and `watch_fn` relies on `if entity @s[tag=dead]` (`entities.rs:946-949`).
   - The sim's `@e` filters only removed and unloaded entities, not health 0 (`sim.rs:860-870`; dying is modelled at `:1753-1756`).

   So for unwatched refs, the sim calls a semantic change equivalent. Separately, the reference interpreter stops at entities (`docs/SCRIPT.md:2220-2221`), so the random-program net never exercises this pass. Its only real checks would be new entity tests plus server smoke tests.

### Rule violations / semantic changes that need a ruling

Q.7 **Dying or removed mid-handler.** After a handler hurts, kills or removes its own mob:
   - an unwatched `EntRef::Many`/`One` today finds nothing;
   - with `@s` the remaining commands act on the corpse.
   - `x.alive` for one of many (`ent_context … unless entity @s[tag=dead]`, `entities.rs:457-462`) would flip from false to true until the next watch poll tags the mob dead.

   Watched refs already reach dying mobs through the rider, so they are unchanged. Whether `@s` still resolves a *removed* (not just dying) entity is unverified.

Q.8 **Duplicate "single" entities.** `EntRef::One` is `@e[tag=…,limit=1]` (arbitrary pick) or `…watch…,limit=1] on vehicle` (`entities.rs:249-252`). If an element's mob exists twice, today every tick acts on one arbitrary copy; with `@s`, each copy acts on itself. This is arguably a fix, but it is a change.

Q.9 **Doc inaccuracy, a trap for this very pass.** `docs/SCRIPT.md:1115-1116` says a handler that waits "runs on its frame, as the server". It runs as the frame marker (`frames.rs:954`), not the server. Fix the doc before anyone builds `runs_as` on it.

### Locally trackable, but only once commands are data

Q.10 **Inside one mcfunction file, tracking `@s` is easy.** An executor change is scoped to its command; only `function` (and `return run function`) carries `@s` to the next function. But today the changes hide in text:
    - `as_picked` prepends `execute as @r run` to `Op::Run` lines and `Text` templates (`native.rs:81-136`);
    - `Op::Each(String, Blk)` takes its context as a string (`flow/mod.rs:272`; `choose.rs:137, 223`);
    - `End::JumpAs` makes a block reachable as two different executors (`print.rs:699-704`: `execute ctx run return run …` then the same jump unchanged);
    - entity refs are baked into the text by `ent_context` with the param's holder name spelled in (`entities.rs:239-267`), which is why the param is a pinned `Fixed` reg (`flow/mod.rs:200-203, 658-667`).

    Every `Raw` line and every macro (`$`) line is opaque. A `Raw` line is safe for the commands after it, but nothing inside it can be rewritten, and an executor change inside a `Raw` prefix must make the rewrite refuse.

Q.11 **Blocks are separate functions with several predecessors.** "First block only" is too narrow, because `if` branches are their own functions (`print.rs:710-737`). "All blocks" is too wide, because of `Each` bodies and `JumpAs` targets. The correct set is the blocks reached from the entry through `Jump`/`Branch` only.

Q.12 **Other entries, all "unknown" or "server":**
    - `#minecraft:tick`/load and `schedule` run as the server (`minecraft-tech.md:1070-1072`).
    - Advancement rewards run as the player (`events.rs:3-10`).
    - `when` watchers and reactive updates run inline as whoever stored. That includes the dying mob, through `died_fn` → `call_watchers` (`entities.rs:1110-1113`).
    - `emit`/`fork` run as the starter.

    A merge over callers sends these to ⊤ quickly. That is correct, but it makes the pass dead weight beyond the dispatcher case.

### Suggestions

Q.13 If an interprocedural fixpoint is ever built, give it a hard iteration cap (CLAUDE.md, "Tests and time"). Its call graph would also have to include started handlers and watchers (`link.rs`), not only written calls.

Q.14 **Tests the alternative needs:**
    - a unit test that the `.self` clone is used only by the tick/spawn dispatchers and only for units that don't wait;
    - a test that `as_picked`/`Text` wrapping refuses an `Own` ref;
    - a sim fix so `@e` skips health-0 living entities, matching the game;
    - a smoke check on the shades: particles appear only at each shade's own position with several shades alive, and the tick budget falls from 263 back under 200 at 5 ticks (`docs/SCRIPT.md:1292-1297`).

Q.15 **Expected saving.** `@e[type=marker,…]` scans every loaded marker, and that includes every frame and watch marker. So for tick/spawn handlers the clone removes two of those scans per command that names the own entity, which is all the shades' `drift` and `puff` need.

Main files: `/home/carl/GitHub/MCRPGXML/src/script/entities.rs`, `/home/carl/GitHub/MCRPGXML/src/script/frames.rs`, `/home/carl/GitHub/MCRPGXML/src/script/events.rs`, `/home/carl/GitHub/MCRPGXML/src/script/flow/{mod,print,native,choose}.rs`, `/home/carl/GitHub/MCRPGXML/src/script/sim.rs`, `/home/carl/GitHub/MCRPGXML/docs/SCRIPT.md`, `/home/carl/GitHub/MCRPGXML/docs/proposals/script-ir.md`, `/home/carl/GitHub/MCRPGXML/docs/research/minecraft-tech.md`.

**User (2026-12-10):** Q.1 rethink the line (dispatchers through the IR). Q.2 `/function` by hand needn't be considered. Q.3 agreed. Q.5 caught once frames are post-IR code. The targeted alternative: not worth its complexity yet: `@s` shelved. Q.6 fix. Q.7/Q.8 unimportant. Q.9 fix. Q.10-12 OK.
