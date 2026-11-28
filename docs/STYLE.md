# Style

## Rust
- Edition 2024, `cargo fmt`, `cargo clippy --all-targets` clean.
- Zero external dependencies unless approved (see `docs/DEPENDENCIES.md`).
- Determinism: no `HashMap` iteration in output paths (use `BTreeMap`/`Vec`), no wall-clock
  time, no `rand`. Layout randomness is forked from the element's tree path, never from a shared stream
  that earlier elements advance; compile-time random expressions draw from their shuffle bag
  (`expand::bags`), the one deliberate shared stream, in documented traversal order.
- Pure passes return data; one thin layer writes files. Every compiler pass is testable on its own.
- Module doc comment (`//!`) on every file explaining what it is and why.
- Errors: no `unwrap()` outside tests and proven invariants. User-facing (source) errors are
  values carrying a source span, never panics.

## Compiler diagnostics (the LLM is the main user)
- Every error has a file, line and column, and says **what was found, what was expected, and what
  is allowed here** (e.g. the child kinds a `<room>` accepts, the params a component declares).
- Suggest the nearest valid name for typos ("unknown param `heigth` on `<lamp_column>`; did you mean `height`?").
- Report all independent errors in one run, not just the first.
- Errors talk about the source language, never about generated mcfunction or Rust internals.

## Generated names (datapack)
- One namespace per map, derived from `<map name=...>`.
- Function paths: lowercase `snake_case`, mirroring the source tree where possible, so a human can
  find the source element of any generated function.
- Comment the intent of non-obvious generated commands, and name the source element they came from.

## Tests
- Unit tests in the same file (`mod tests`). Name tests after the behaviour: `range_value_is_stable_per_path`.
- Pin known-good bytes/values (reference vectors) for formats and the PRNG.
- Golden tests for compiled examples; any change to emitted output updates goldens deliberately, in the same change.
- Tests never hardcode world coordinates (take them from the layout result).
