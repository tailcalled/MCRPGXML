# The flaky copper bulb (F)

The flaky check is fixed at its cause. The gallery smoke (`--steps`, default timeouts, `nice -n 10`, under the lock) then passed 10 runs in a row, and script_163 passed in all 10. The check itself is unchanged. Commit 7a40aff on branch worktree-agent-ad4a8c4659cb91830. `cargo test` passes (1053 + integration), clippy and fmt are clean. All smoke runs went one at a time under the lock. I never touched port 25565, `target/play` or `src/terrain/`.

**F.1 Cause: the exhibit was wrong.** The gallery's `bulb` (`examples/gallery/lib.rml`) was an unwaxed `copper_bulb`. Unwaxed copper ages by itself on random ticks: `copper_bulb[lit=true]` becomes `exposed_copper_bulb[lit=true]`. Forceloaded chunks get random ticks even with no player online: the `forced` ticket type has the simulation flag (checked with `javap` on the 26.4 jar). The swap placed the lit bulb correctly. If the bulb aged in the minute or two before check 163 ran, `if block … copper_bulb[lit=true]` could never pass again.
- **Why only sometimes:** at the default `random_tick_speed` of 3, one ageing step takes about 27 minutes on average. So a 1–2 minute window fails roughly 4–10 % of runs. That matches 2 in about 12 runs for the main session, and 2 in about 20 for me.
- The type_members check is late in the run (163 of 165), so its window is the longest.

**F.2 What I ruled out:**
- **Redstone toggling the bulb:** there is no lever, redstone or power source next to it.
- **Two writers:** the bulb's swap is the only function or template that writes chunk c234_6.
- **Chunk loading, retry and variant timing:** in a failing run the state probes showed `want=1`, `blocks=1`, `bpending=0`, `left=0`, the marker present with score 1, and the chunk loaded. So the swap had run correctly. The block was neither `copper_bulb[lit=false]` nor `copper_bulb[lit=true]`.
- **A trap I hit:** speeding up random ticks on the whole gallery (`random_tick_speed 1000`) slows the server to a crawl (about 6800 forced chunks), so it showed no ageing at all. Testing the ageing needs a small map.

**F.3 Proof.** I added a server test that reproduces the old failure every time: `tests/maps/weathering_probe.rml`, run with `random_tick_speed 4096`.
- With the old unwaxed reactive bulb (a scratch copy): the plain bulb reached `oxidized_copper_bulb[lit=true]`, and `if block {swap:lamp} {swap:lamp:1}` never passed.
- With the committed waxed version: all 3 checks pass.
- The exact command is in docs/SCRIPT.md under "Testing".

**F.4 Fix.** The gallery `bulb` is now `waxed_copper_bulb`; it looks the same and never ages. All 16 bulb looks in the gallery's swaps are now waxed.

**F.5 A guard so this can't happen silently again.** The compiler now warns when a reactive unit places unwaxed copper: `swaps::weathering`, called from `compile.rs`. The version layer has `families::unweathering_of`, which gives the waxed twin of any copper block that ages. The warning names the block and says which waxed id to use instead. Unit tests are `unwaxed_copper_in_a_swap_warns` and `copper_that_ages_has_a_waxed_twin`. The gallery and the Lamplighter build with no such warning. The Lamplighter's copper is outside any reactive unit, so it is free to go green as decoration.

**F.6 Docs and backlog.**
- New section 31 in `docs/research/minecraft-tech.md`, marked [JAR, SERVER], covering ageing rates and forced-chunk ticking.
- A note in docs/SCRIPT.md under "Reactive blocks", plus the probe command under "Testing".
- I removed the backlog entry for the flaky check; nothing is left of it.

**Open question for the main session:** the warning is new compiler behaviour, though it only adds a diagnostic and changes no meaning. If you'd rather not have it, drop the `swaps::weathering` call in `compile.rs`; the gallery fix stands without it.

Files changed:
- /home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-ad4a8c4659cb91830/examples/gallery/lib.rml
- /home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-ad4a8c4659cb91830/src/swaps.rs
- /home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-ad4a8c4659cb91830/src/compile.rs
- /home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-ad4a8c4659cb91830/src/version/families.rs
- /home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-ad4a8c4659cb91830/tests/maps/weathering_probe.rml
- /home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-ad4a8c4659cb91830/docs/SCRIPT.md
- /home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-ad4a8c4659cb91830/docs/research/minecraft-tech.md
- /home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-ad4a8c4659cb91830/docs/BACKLOG.md

Run logs:
- The 10 passing runs: /tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/runs/verify/summary
- The failing run with state probes: /tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/runs/probe/summary
- The weathering probe, old and new: /tmp/claude-1001/-home-carl-GitHub-MCRPGXML/ee38e7fe-ebd6-446b-96be-1dd18c4f38ad/scratchpad/runs/probes.log

## Main session's review
- **F.7 (fine)** The fix is at the cause (the exhibit used unwaxed copper, which ages in force-loaded chunks); the check is
  unchanged; a probe reproduces the old failure every time; 10 passing runs.
- **F.8 (kept)** The new warning for unwaxed copper in a reactive unit only adds a diagnostic, and catches exactly this
  mistake for map authors. I'd keep it.
