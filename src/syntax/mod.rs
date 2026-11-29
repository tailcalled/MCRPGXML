//! The syntax front end: lexing, parsing, source spans and diagnostics for `.rml` files.
//!
//! A file holds two languages: C-family declarations and statements, and JSX-like markup used
//! as component bodies and as element values. Both share one lexer ([`lexer`]) and one
//! recursive-descent parser ([`parser`]) that builds a faithful syntax tree ([`ast`]). Nothing
//! is resolved or type-checked here; that is the next pass. The implemented grammar is written
//! down in `docs/GRAMMAR.md`.
//!
//! Parsing is pure ([`parse_source`]); [`loader`] is the thin layer that reads files and
//! follows imports.

pub mod ast;
pub mod diag;
pub mod lexer;
pub mod loader;
pub mod parser;
pub mod rich;
pub mod source;

pub use diag::Diagnostic;
pub use loader::{Program, load, load_with};
pub use source::{FileId, SourceMap, Span};

/// Lexes and parses one file's text. Diagnostics come back in source order of discovery.
pub fn parse_source(file: FileId, text: &str) -> (ast::File, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let toks = lexer::lex(file, text, &mut diags);
    let ast = parser::parse_tokens(file, &toks, &mut diags);
    (ast, diags)
}
