//! RML: a compiler from an XML-like markup + script language to vanilla Minecraft Java
//! adventure maps (a world folder with an embedded datapack). See `docs/LANGUAGE.md`.
//!
//! Front end: `syntax` (lexing, parsing, source spans, diagnostics), `check` (resolution and
//! type checking), `expand` (components, properties, templating: the instance tree).
//! Back end: `world` (chunks, region files, level.dat), `datapack` (functions, pack.mcmeta),
//! with `nbt`, `compress`, `rng` and `version` underneath; `files` is the in-memory output tree
//! and `demo` a hand-built test world. `render` draws a world as PNG pictures for checking by eye.

pub mod check;
pub mod compress;
pub mod datapack;
pub mod demo;
pub mod expand;
pub mod files;
pub mod nbt;
pub mod render;
pub mod rng;
pub mod syntax;
pub mod version;
pub mod world;
