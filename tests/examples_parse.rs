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
            "buildings.rml",
            "emberwick.rml",
            "gulls_tooth.rml",
            "lamplight.rml",
            "landforms.rml",
            "map.rml",
            "mirefen.rml",
            "places.rml",
            // lib/quests.rml and std/quests.rml
            "quests.rml",
            "quests.rml",
            "rooms.rml",
            "underdelve.rml"
        ]
    );
}

/// `#id`s follow imports and nothing refers upward, so the example's imports form no cycle
/// (the loader itself tolerates cycles).
#[test]
fn lamplighter_imports_have_no_cycles() {
    use rml::syntax::ast::Item;
    use rml::syntax::loader::normalize;
    use std::collections::BTreeMap;

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/lamplighter");
    let mut files = Vec::new();
    rml_files(&dir, &mut files);
    // Every file's imports, by path.
    let mut graph: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for root in &files {
        let prog = load(root);
        assert!(!prog.has_errors(), "{}", prog.render_diagnostics());
        for f in &prog.files {
            let path = prog.sources.get(f.file).path.clone();
            let base = path.parent().unwrap().to_path_buf();
            let targets = f
                .items
                .iter()
                .filter_map(|i| match i {
                    Item::Import(imp) => Some(normalize(&base.join(&imp.path))),
                    _ => None,
                })
                .collect();
            graph.insert(normalize(&path), targets);
        }
    }
    // Depth-first search with colours: 1 = on the current path, 2 = done.
    fn visit(
        n: &PathBuf,
        g: &BTreeMap<PathBuf, Vec<PathBuf>>,
        colour: &mut BTreeMap<PathBuf, u8>,
        path: &mut Vec<PathBuf>,
    ) {
        match colour.get(n) {
            Some(2) => return,
            Some(1) => panic!("import cycle: {path:?} -> {n:?}"),
            _ => {}
        }
        colour.insert(n.clone(), 1);
        path.push(n.clone());
        for m in g.get(n).into_iter().flatten() {
            visit(m, g, colour, path);
        }
        path.pop();
        colour.insert(n.clone(), 2);
    }
    let mut colour = BTreeMap::new();
    for n in graph.keys() {
        visit(n, &graph, &mut colour, &mut Vec::new());
    }
    assert!(graph.len() >= 10, "{:?}", graph.keys());
}
