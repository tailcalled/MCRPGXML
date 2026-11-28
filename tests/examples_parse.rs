//! Every `.rml` file under `examples/` must parse without errors, and the lamplighter map must
//! reach its library and all its areas through imports.

use std::path::{Path, PathBuf};

use rml::syntax::{SourceMap, load, parse_source};

fn rml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()))
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            rml_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rml") {
            out.push(p);
        }
    }
}

#[test]
fn every_example_parses_without_errors() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut files = Vec::new();
    rml_files(&root, &mut files);
    assert!(!files.is_empty(), "no .rml files under examples/");
    let mut report = String::new();
    for path in &files {
        let text = std::fs::read_to_string(path).expect("read example");
        let mut sources = SourceMap::new();
        let id = sources.add(path.clone(), text);
        let (_, diags) = parse_source(id, &sources.get(id).text.clone());
        for d in diags.iter().filter(|d| d.is_error()) {
            report.push_str(&d.render(&sources));
        }
    }
    assert!(report.is_empty(), "examples have syntax errors:\n{report}");
}

#[test]
fn lamplighter_map_imports_reach_every_area() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter/map.rml");
    let prog = load(&root);
    assert!(!prog.has_errors(), "{}", prog.render_diagnostics());
    let mut names: Vec<String> = prog
        .files
        .iter()
        .map(|f| {
            let p = &prog.sources.get(f.file).path;
            p.file_name().unwrap().to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "emberwick.rml",
            "gulls_tooth.rml",
            "lamplight.rml",
            "map.rml",
            "mirefen.rml",
            "underdelve.rml"
        ]
    );
}
