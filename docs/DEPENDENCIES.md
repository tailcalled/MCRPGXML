# Dependencies ledger

Rule: nothing is installed or added without explicit user approval (see CLAUDE.md).
Each request needs: maintainer(s), popularity, transitive deps, build scripts/proc-macros, alternatives.

## Approved (2026-11-28, user: "add the dependencies from Fantasy Life")

Both were vetted for the sibling project MCFantasyLife on 2026-11-23. The lockfile was seeded
from MCFantasyLife's `Cargo.lock`, so the exact versions match (clap 4.6.9, flate2 1.1.11),
and the first build ran `--offline` from the local cache: nothing new was downloaded.

### `clap` 4 with `derive` (CLI parsing)
- **Why:** subcommands (`parse`, `check`, `build`, `test`, `render`...) with `--help` and validation.
- **Maintainers:** clap-rs org (Ed Page and others); one of the most downloaded crates.
- **Risk:** several transitive crates (`clap_builder`, `clap_lex`, `anstream`, `strsim`...). The
  `derive` feature adds the `clap_derive` proc-macro (runs code at build time) plus `syn`/`quote`/`proc-macro2`.
- **Alternatives:** a hand-rolled parser; `lexopt` (tiny, zero deps).

### `flate2` 1 (gzip/zlib), default `miniz_oxide` backend
- **Why:** `level.dat` is gzip-compressed NBT; region-file chunks are zlib-compressed.
- **Maintainers:** rust-lang org; extremely widely used.
- **Risk:** the default backend is pure Rust (`miniz_oxide`, `adler2`, `crc32fast`). Other backends
  (`zlib`, `zlib-ng`) use C build scripts; stay on the default.
- **Alternatives:** stored (uncompressed) deflate blocks plus our own CRC32/Adler-32 (~60 lines).

### Transitive crates (`cargo tree -e normal,build`: 28 crates plus ours)
- **Proc-macros / build-time code:** `clap_derive`, `syn`, `quote`, `proc-macro2`, `unicode-ident`, `heck`.
- **clap runtime:** `clap_builder`, `clap_lex`, `strsim`, and the `anstream`/`anstyle` family.
- **flate2:** `miniz_oxide`, `adler2`, `simd-adler32`, `crc32fast`, `cfg-if`.

### Dev tools (not crates): `cargo-llvm-cov` and the rustup component `llvm-tools-preview`
- **Approved by the user (2026-12-02)** for Rust code coverage, if the coverage work goes ahead; the user
  waived the usual risk report as both are extremely widely used.
- **Already installed** on the user's machine when checked on 2026-12-03 (`cargo-llvm-cov` 0.9.1 and the
  `llvm-tools` component), so nothing was installed for this project.
- **What:** `cargo install cargo-llvm-cov` (taiki-e; the standard coverage wrapper) and
  `rustup component add llvm-tools-preview` (the rust-lang project's own `llvm-profdata`/`llvm-cov`).
- **Risk:** developer tools only, never linked into `rmlc`; `cargo install` builds them from crates.io
  source (its build scripts run once at install).

## Pending
_None._

## Deliberately avoided
- **XML parser crates** (`quick-xml`, `roxmltree`, ...): the language is deliberately *not* XML;
  a general XML parser would accept the wrong things and give the wrong errors. We write our own.
- **`fastnbt`**: single maintainer; NBT writing is small enough to own.
- **`rand`**: `StdRng` output is not stable across versions. We use our own seeded PRNG.
