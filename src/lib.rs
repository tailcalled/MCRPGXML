//! RML: a compiler from an XML-like markup + script language to vanilla Minecraft Java
//! adventure maps (a world folder with an embedded datapack). See `docs/LANGUAGE.md`.
//!
//! Front end: `syntax` (lexing, parsing, source spans, diagnostics), `check` (resolution and
//! type checking), `expand` (components, properties, templating: the instance tree).
//! Middle: `reactive` (the initial state, a seam for the reactive stage), `switches` (every
//! case of a reactive `{% if %}` placed, for the runtime), `build` (runs `fn build(box)`),
//! `layout` (measure and place), `terrain` (the landscape under the layout), `realize`
//! (blocks, entities, datapack);
//! `reference` runs the scripts from the syntax tree (the judge of compiled code);
//! `compile` runs the pipeline for `rmlc build`.
//! Back end: `world` (chunks, region files, level.dat), `datapack` (functions, pack.mcmeta),
//! with `nbt`, `compress`, `rng` and `version` underneath; `files` is the in-memory output tree
//! and `demo` a hand-built test world. `render` draws a world as PNG pictures for checking by eye.

pub mod api;
pub mod build;
pub mod check;
pub mod compile;
pub mod compress;
pub mod datapack;
pub mod demo;
pub mod expand;
pub mod files;
pub mod fog;
pub mod items;
pub mod late;
pub mod layout;
pub mod limits;
pub mod nbt;
pub mod reactive;
pub mod realize;
pub mod reference;
pub mod render;
pub mod rng;
pub mod roads;
pub mod script;
pub mod structure;
pub mod swaps;
pub mod switches;
pub mod syntax;
pub mod terrain;
pub mod version;
pub mod world;
pub mod zip;

#[cfg(test)]
mod param_audit_tests;
#[cfg(test)]
mod switch_tests;
