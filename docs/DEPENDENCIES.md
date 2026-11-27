# Dependencies ledger

Rule: nothing is installed or added without explicit user approval (see CLAUDE.md).
Each request needs: maintainer(s), popularity, transitive deps, build scripts/proc-macros, alternatives.

## Approved
_None yet._ (There is no Cargo project yet.)

## Likely requests (not approved; listed so they can be decided together)
These were approved for the sibling project MCFantasyLife on 2026-11-23. That approval does
**not** carry over; ask again when the Cargo project is created.
- **`flate2`** (gzip/zlib, default pure-Rust `miniz_oxide` backend): `level.dat` is gzipped NBT and
  region chunks are zlib-compressed. Alternative: stored (uncompressed) deflate blocks plus our own
  CRC32/Adler-32 (~60 lines, valid but larger files).
- **`clap`** (CLI parsing): optional; a hand-rolled parser or `lexopt` (zero deps) is enough for a
  compiler with a handful of flags.

## Deliberately avoided
- **XML parser crates** (`quick-xml`, `roxmltree`, ...): the source language is deliberately *not*
  XML, so a general XML parser would accept the wrong things and give the wrong errors. We write our own.
- **`fastnbt`**: single maintainer; NBT writing is small enough to own.
- **`rand`**: `StdRng` output is not stable across versions. We use our own seeded PRNG.
