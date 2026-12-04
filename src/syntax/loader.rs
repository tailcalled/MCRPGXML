//! The import loader: starts at a root file, follows `import` paths (relative to the importing
//! file), and parses each file once. Import cycles are fine: a file already loaded is not
//! loaded again.
//!
//! Paths are normalised lexically (`a/b/../c` becomes `a/c`) rather than through the file
//! system, so the same file reached by two relative routes is loaded once, and tests can supply
//! files from memory through [`load_with`]. Files are loaded breadth-first in import order, so
//! the result is deterministic.

use std::collections::{BTreeSet, VecDeque};
use std::io;
use std::path::{Component, Path, PathBuf};

use super::ast::{self, Item};
use super::diag::Diagnostic;
use super::source::{FileId, SourceMap, Span};

/// Everything the loader found: the sources, one parsed file per source (same order, so
/// `files[i].file == FileId(i)`), and all diagnostics.
#[derive(Debug)]
pub struct Program {
    pub sources: SourceMap,
    pub files: Vec<ast::File>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Program {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(Diagnostic::is_error)
    }

    /// All diagnostics, rendered.
    pub fn render_diagnostics(&self) -> String {
        self.diagnostics
            .iter()
            .map(|d| d.render(&self.sources))
            .collect()
    }
}

/// Loads `root` and everything it imports from disk.
pub fn load(root: &Path) -> Program {
    load_with(root, &mut |p: &Path| std::fs::read_to_string(p))
}

/// Like [`load`], with a custom file reader.
pub fn load_with(root: &Path, read: &mut dyn FnMut(&Path) -> io::Result<String>) -> Program {
    let mut prog = Program {
        sources: SourceMap::new(),
        files: Vec::new(),
        diagnostics: Vec::new(),
    };
    let mut seen = BTreeSet::new();
    // (path, the import that asked for it)
    let mut queue: VecDeque<(PathBuf, Option<Span>)> = VecDeque::new();
    let root = normalize(root);
    seen.insert(root.clone());
    queue.push_back((root, None));

    while let Some((path, from)) = queue.pop_front() {
        let text = match read(&path) {
            Ok(t) => t,
            Err(e) => {
                let msg = format!("cannot read `{}`: {e}", path.display());
                prog.diagnostics.push(match from {
                    Some(span) => Diagnostic::error(span, msg),
                    None => Diagnostic::file_error(path.clone(), msg),
                });
                continue;
            }
        };
        let id = FileId(prog.sources.len() as u32);
        let (file, diags) = super::parse_source(id, &text);
        prog.sources.add(path.clone(), text);
        prog.diagnostics.extend(diags);
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        for item in &file.items {
            if let Item::Import(imp) = item {
                if imp.path.is_empty() {
                    continue; // already reported
                }
                let target = resolve_import(&dir, &imp.path);
                // (Part of every program, after the files it is made of: `crate::check` adds it.)
                if target == roads_path() {
                    continue;
                }
                if seen.insert(target.clone()) {
                    queue.push_back((target, Some(imp.path_span)));
                }
            }
        }
        prog.files.push(file);
    }
    prog
}

/// The folder `import "std/..."` resolves to: the standard library that ships with the compiler.
/// `RMLC_STD` overrides it (useful when testing a changed library or running an installed binary).
pub fn std_dir() -> PathBuf {
    match std::env::var_os("RMLC_STD") {
        Some(d) => PathBuf::from(d),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("std"),
    }
}

/// The road styles (std/roads.rml): the default of the prelude's `road` is declared there, so
/// the file is part of every program, imported or not.
pub fn roads_path() -> PathBuf {
    normalize(&std_dir().join("roads.rml"))
}

/// [`roads_path`] and its text (the one this compiler was built with, if it can't be read).
pub fn roads() -> (PathBuf, String) {
    let path = roads_path();
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| include_str!("../../std/roads.rml").to_string());
    (path, text)
}

/// Where an `import` written in a file in `dir` points. Paths starting with the reserved prefix
/// `std/` go to [`std_dir`]; all others are relative to the importing file.
pub fn resolve_import(dir: &Path, import: &str) -> PathBuf {
    match import.strip_prefix("std/") {
        Some(rest) => normalize(&std_dir().join(rest)),
        None => normalize(&dir.join(import)),
    }
}

/// Resolves `.` and `..` components without touching the file system.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn mem(files: &[(&str, &str)]) -> impl FnMut(&Path) -> io::Result<String> {
        let map: BTreeMap<PathBuf, String> = files
            .iter()
            .map(|(p, t)| (PathBuf::from(p), t.to_string()))
            .collect();
        move |p: &Path| {
            map.get(p)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found"))
        }
    }

    #[test]
    fn std_imports_resolve_to_the_bundled_library() {
        let dir = Path::new("/maps/x/areas");
        assert_eq!(
            resolve_import(dir, "std/buildings.rml"),
            normalize(&std_dir().join("buildings.rml"))
        );
        assert_eq!(
            resolve_import(dir, "../lib/a.rml"),
            PathBuf::from("/maps/x/lib/a.rml")
        );
    }

    #[test]
    fn normalize_resolves_dots() {
        assert_eq!(normalize(Path::new("a/b/../c/./d")), PathBuf::from("a/c/d"));
        assert_eq!(normalize(Path::new("../x")), PathBuf::from("../x"));
    }

    #[test]
    fn follows_imports_once_with_cycles() {
        let mut read = mem(&[
            ("m/map.rml", r#"import "lib/a.rml"; import "areas/b.rml";"#),
            ("m/lib/a.rml", r#"import "../areas/b.rml";"#),
            (
                "m/areas/b.rml",
                r#"import "../lib/a.rml"; import "../map.rml";"#,
            ),
        ]);
        let prog = load_with(Path::new("m/map.rml"), &mut read);
        assert!(prog.diagnostics.is_empty(), "{}", prog.render_diagnostics());
        let paths: Vec<_> = (0..prog.sources.len())
            .map(|i| prog.sources.get(FileId(i as u32)).path.clone())
            .collect();
        assert_eq!(
            paths,
            vec![
                PathBuf::from("m/map.rml"),
                PathBuf::from("m/lib/a.rml"),
                PathBuf::from("m/areas/b.rml"),
            ]
        );
        assert_eq!(prog.files.len(), 3);
    }

    #[test]
    fn missing_import_is_reported_at_the_import() {
        let mut read = mem(&[("map.rml", "import \"nope.rml\";\n")]);
        let prog = load_with(Path::new("map.rml"), &mut read);
        assert_eq!(prog.diagnostics.len(), 1);
        let text = prog.render_diagnostics();
        assert!(
            text.starts_with("map.rml:1:8: error: cannot read `nope.rml`"),
            "{text}"
        );
    }
}
