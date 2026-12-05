//! The examples in the map authors' docs (`docs/reference.md`, `docs/conventions.md`) must
//! compile: every code block marked ```rml is a complete file that `rmlc check` accepts with no
//! errors and no warnings. ```rml warning blocks must give warnings and no errors, ```rml error
//! blocks at least one error (a pitfall shown as written wrong). A block may import std.

use std::path::Path;

use rml::check::check_str;

/// What a block is expected to give.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Expect {
    Clean,
    Warning,
    Error,
}

/// The ```rml blocks of a markdown text: (line of the opening fence, expectation, code).
fn rml_blocks(text: &str) -> Vec<(usize, Expect, String)> {
    let mut out = Vec::new();
    let mut open: Option<(usize, Expect, String)> = None;
    // Inside a block of another language.
    let mut other = false;
    for (i, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        // A closing fence has no info string.
        let fence = trimmed.trim_end() == "```";
        if let Some((start, expect, mut code)) = open.take() {
            if fence {
                out.push((start, expect, code));
            } else {
                code.push_str(line);
                code.push('\n');
                open = Some((start, expect, code));
            }
            continue;
        }
        if other {
            other = !fence;
            continue;
        }
        let Some(info) = trimmed.strip_prefix("```") else {
            continue;
        };
        let mut words = info.split_whitespace();
        if words.next() != Some("rml") {
            other = true;
            continue;
        }
        let expect = match words.next() {
            None => Expect::Clean,
            Some("warning") => Expect::Warning,
            Some("error") => Expect::Error,
            Some(other) => panic!("line {}: unknown rml block mark `{other}`", i + 1),
        };
        open = Some((i + 1, expect, String::new()));
    }
    assert!(open.is_none(), "an rml block isn't closed");
    out
}

fn check_doc(name: &str) -> usize {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join(name);
    let text = std::fs::read_to_string(&path).expect("read doc");
    let blocks = rml_blocks(&text);
    let mut report = String::new();
    for (line, expect, code) in &blocks {
        let checked = check_str(code);
        let (errors, warnings) = (checked.errors(), checked.warnings());
        let ok = match expect {
            Expect::Clean => errors == 0 && warnings == 0,
            Expect::Warning => errors == 0 && warnings > 0,
            Expect::Error => errors > 0,
        };
        if !ok {
            report.push_str(&format!(
                "docs/{name}:{line}: expected {expect:?}, got {errors} error(s), {warnings} warning(s):\n{}\n",
                checked.program.render_diagnostics()
            ));
        }
    }
    assert!(report.is_empty(), "{report}");
    blocks.len()
}

/// Fences inside a non-rml block don't start rml blocks; marks are read.
#[test]
fn blocks_are_found_with_their_marks() {
    let text = "a\n```rml\nx\n```\n```sh\n```rml\n```\n```rml error\ny\nz\n```\n";
    let blocks = rml_blocks(text);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0], (2, Expect::Clean, "x\n".to_string()));
    assert_eq!(blocks[1], (8, Expect::Error, "y\nz\n".to_string()));
}

#[test]
fn the_reference_examples_check() {
    assert!(check_doc("reference.md") >= 5);
}

#[test]
fn the_conventions_examples_check() {
    assert!(check_doc("conventions.md") >= 5);
}
