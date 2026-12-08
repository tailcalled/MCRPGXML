The policy rule is changed. Code that waits still needs a policy. Code that only comes back to itself without waiting no longer does: it follows its policy if it has one, otherwise it runs `concurrent`. Tests, clippy, fmt, `rmlc check` on every map and all 11 smoke commands in docs/SCRIPT.md pass.

**Commit:** `d1bcef0` on branch `policy-waits`, based on `d00116b`, in worktree `/home/carl/GitHub/MCRPGXML/.claude/worktrees/agent-a8e2588b05a564e5b`.

**Checker** (`src/check/policy.rs`, `src/check/reentry.rs`): I removed the error for code that comes back to itself with no policy. These stay from 04743f6:
- the reentry analysis;
- the error for a function with a result that comes back to itself and has a word other than `concurrent`; it still names the chain (no word is allowed there too);
- "`X` changes nothing here" only on code that neither waits nor comes back to itself;
- the self-call error for `exclusive`/`queued`;
- the "can wait" error.

**Tests** (`src/check/reentry_tests.rs`, rewritten): 8 tests, covering the four cases you asked for:
- recursion with no word, or any of the four words, is fine;
- the one-shot `when n >= 3 && !done { done = true; ... }` with no word is fine;
- waiting code with no word is an error, also when it recurses, and for a `when` that waits;
- a function with a result marked `exclusive`, `queued` or `restarting` that comes back to itself is an error naming the chain.

The tests for the chain text (through a `when`, through an `emit`, through a binding where the component is placed, through a let and a param) now go through that result error, since it is the only message that still prints a chain.

**Policies removed** (each was added only because of re-entry, and nothing in them waits):
- `std/quests.rml`: `concurrent` on the step `when`, `advance`, `next_step`, `step.begin`, `step.stop` and `step.finish`. No word gives the same `concurrent` behaviour, and the comment on the `when` says so.
- `tests/scripts/comes_back_{concurrent,exclusive,queued,restarting}.rml`: `concurrent when hits == 1` is back to a plain `when`.
- `tests/scripts/comes_back_through_an_event.rml`: `ring` lost its word.
- `src/reference/tests.rs` (the re-entry test), `src/script/tests.rs` (mutual recursion `a`/`b`), `src/check/tests.rs` (static one-shot `when` and `tally`).

**Policies kept:**
- `complete` stays `exclusive` ("a quest completes once"). It does come back to itself: `complete` → `stop` → the step `when` → `advance` → `next_step` → `complete`. So the word changes behaviour, and no warning fires.
- `f` in `comes_back_through_an_event.rml` and the two in `recursion.rml` stay `concurrent`: they were there before 04743f6.

**Generator** (`src/script/net/generate.rs`): main code that comes back to itself without a word now gets no word in about 1 in 5 cases (it runs `concurrent`), otherwise one of the four; one with a result gets `concurrent` or nothing. So the runtime still gets all four policies plus the no-word case. Inner-component code without a word gets nothing, `concurrent` or `restarting` (`restarting` only without a result).

**Goldens:** `tests/golden/tiny_datapack.txt` and `tiny_explain.txt` changed only in `quests.rml` line numbers. Generated commands are identical.

**Docs:** `docs/reference.md` §11.3 and its error list, `docs/LANGUAGE.md` §10, `docs/SCRIPT.md`, `docs/CHECKER.md`, and also `docs/conventions.md` and `docs/ARCHITECTURE.md`.

**Checks run, all under `nice -n 10`:**
- `cargo test --no-fail-fast`: everything passes.
- `cargo clippy --all-targets` and `cargo fmt --check`: clean.
- `rmlc check` on all 7 examples and the 14 `tests/maps`: no errors, no "changes nothing" warnings.
- The 11 smoke commands, run one at a time under the script's lock: all exit 0, none FAILED. They were the lamplighter debug run, gallery `--steps` with and without `CHOICES=dialog --debug`, tiny, script_probe, lamplighter, and the reactive, runtime, place and entity probes, and first_load.

Outside the policy files I touched only the generator, the three test files and the goldens, none of them in `src/check/` apart from `src/check/tests.rs`. No open questions.
