I've committed the findings as `82150e7` on branch `worktree-agent-a4aca7288c63c0ba6`. It adds one file, `/home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-a4aca7288c63c0ba6/docs/proposals/reference-review-findings.md`, with parts 1–3; every finding has `file:line` evidence or a probe result. It's docs only and no test reads `docs/proposals`, so I didn't run the test suite. The probe maps are in `/tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/rv-probes/`.

The ten findings that matter most:

1. **C1, reals:** a literal with more than two decimals is an error, not floored (`check/expr.rs:1575`). Arithmetic results round down (toward minus infinity), and the game does the same (`/=` is `floorDiv`, `data get` with a scale floors). No command we use truncates the way Java's `/` does. Doc fix.
2. **C8, area inside an area:** any `<area>` met inside an area or a route group is a side path, whether or not it has `side` (`layout/mod.rs:793`). An `<area layout="cluster">` is the exception, so a village inside an area is not a side path. A side path ignores `<turn>`, offers no `at` spots, treats `length` as a minimum and puts its last child at the end. The user already decided on "road trees" (2026-12-03, `road-styles.md:74`), but it isn't implemented yet.
3. **C9, `route` rules:** the engine picks the route layout by tag for `<map>`/`<area>` and by the word only for `<group>`. `length` is a parameter of `<area>`, but only `route` uses it: it's an error on a route group and does nothing with `cluster`. The finding has a table sorting each §8.1 rule into the route layout or the area.
4. **C11, `wait until`:** it polls every tick (about 25 commands per waiting frame) and may read anything, including `holds`, which a `when` can't watch. Waking it through the sources `when` already uses would remove that per-tick cost and end the wait in the same tick as the change. This needs no language change, only a polling fallback for conditions that can't be watched.
5. **C4/C10, compile-time numbers:** counts, volume, pitch, effect level and particle numbers must be written in the call; even `let k = 2; give(x, k)` is dropped. The compiler already uses macros elsewhere, so making them runtime would cost about 3 commands per call. Runtime `wait` durations are nearly free: the frame runtime already accepts a score as the delay (`print.rs:764`). Only the lack of a runtime duration type blocks them.
6. **C5, command limit:** the 65,536 limit is per chain. A function that waits only counts the work between waits, but every frame resumed in one tick shares that tick's budget. `wait 0t` and a `wait until` that already holds don't yield.
7. **D13, the key idiom:** there is no `.open()`, but `door.open` is an assignable field. `if door.open {…}` with `if player.take(key) { door.open = true; }` builds clean, and the `opened` state is redundant.
8. **The two docs give false rules about builds and handlers:**
   - The build rule says a build may read only bool and enum values. What actually matters is the type of the state behind the value: an `int` property computed from a bool state builds fine.
   - `on use { }` as a component member compiles but is never called, with no diagnostic.
   - `quest.hint` does nothing because its body is empty, not because text can't be passed.
9. **`rmlc check` misses several errors that only `build` reports:** two map components (and build then adds a wrong second error, "this file has no map"), a runtime value reaching an item through a param, and an int-state read in a build. Built-in events aren't checked against the element's kind at all: `on:pickup` on a zombie does nothing, silently.
10. **S5 and L22:**
    - **S5:** `party.has(emerald)` excludes item components built on emeralds, but a vanilla emerald trade cost accepts them, and so do crafting and brewing.
    - **L22:** spawners are bounded by their slots, while `spawn_near` has no bound across calls. All mobs are persistent, so the Lamplighter's summoning loop grows without limit while the boss lives.

There are no open questions beyond the items already marked "decide".
