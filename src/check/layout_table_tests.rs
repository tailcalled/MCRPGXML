//! The layout tables in docs/LANGUAGE.md §8 and docs/LAYOUT.md say which layout each element
//! has by default; these tests read them against the code ([`default_layout`] and the
//! prelude's `layout` params) so they can't drift again.

use crate::layout::spots::default_layout;

const LANGUAGE: &str = include_str!("../../docs/LANGUAGE.md");
const LAYOUT: &str = include_str!("../../docs/LAYOUT.md");
const PRELUDE: &str = include_str!("prelude.rml");

/// The cells of a markdown table row (`\|` inside a cell is not a separator).
fn cells(line: &str) -> Vec<String> {
    let line = line.trim().trim_start_matches('|').trim_end_matches('|');
    let mut out = vec![String::new()];
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                out.last_mut().unwrap().push('|');
                chars.next();
            }
            '|' => out.push(String::new()),
            _ => out.last_mut().unwrap().push(c),
        }
    }
    out.into_iter().map(|c| c.trim().to_string()).collect()
}

/// The backticked spans of a cell, in order.
fn code_spans(cell: &str) -> Vec<&str> {
    cell.split('`').skip(1).step_by(2).collect()
}

/// The element tags a cell names as `` `<tag>` `` (not `` `<tag attr...>` ``).
fn tags(cell: &str) -> Vec<&str> {
    code_spans(cell)
        .into_iter()
        .filter_map(|s| s.strip_prefix('<')?.strip_suffix('>'))
        .filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect()
}

/// The rows of the markdown table whose header line starts with `header`.
fn table(doc: &str, header: &str) -> Vec<Vec<String>> {
    let mut lines = doc.lines().skip_while(|l| !l.starts_with(header));
    assert!(lines.next().is_some(), "no table starting `{header}`");
    lines
        .skip(1) // the |---| line
        .take_while(|l| l.starts_with('|'))
        .map(cells)
        .collect()
}

/// Every native component of the prelude.
fn natives() -> Vec<&'static str> {
    PRELUDE
        .lines()
        .filter_map(|l| l.trim().strip_prefix("native component "))
        .filter_map(|rest| {
            rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
        })
        .collect()
}

/// The variants of the prelude's enum `name`.
fn enum_variants(name: &str) -> Vec<&'static str> {
    let line = PRELUDE
        .lines()
        .find(|l| l.starts_with(&format!("enum {name} ")))
        .unwrap_or_else(|| panic!("enum {name} in the prelude"));
    let inner = line.split('{').nth(1).unwrap().split('}').next().unwrap();
    inner.split(',').map(str::trim).collect()
}

/// The words `layout=` takes anywhere: the `Layout` and `AreaLayout` enums.
fn layout_enum() -> Vec<&'static str> {
    let mut v = enum_variants("Layout");
    v.extend(enum_variants("AreaLayout"));
    v
}

/// The layouts native `tag` takes as its `layout` param (`None`: it has no such param).
fn native_layouts(tag: &str) -> Option<Vec<&'static str>> {
    let start = PRELUDE.find(&format!("native component {tag}("))?;
    let decl = &PRELUDE[start..];
    let decl = &decl[..decl.find(" -> ").unwrap_or(decl.len())];
    let ty = decl.split("layout: ").nth(1)?;
    let ty = ty.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    Some(enum_variants(ty))
}

/// `layout` is a default of `tag` in the code, and allowed there by the checker.
fn check_default(doc: &str, tag: &str, layout: &str) {
    assert_eq!(
        default_layout(tag),
        layout,
        "{doc} says `<{tag}>` defaults to `{layout}`; the code says `{}`",
        default_layout(tag)
    );
    if let Some(allowed) = native_layouts(tag) {
        assert!(
            allowed.contains(&layout),
            "`<{tag}>`'s default `{layout}` isn't among its `layout` param's: {allowed:?}"
        );
    }
}

/// Every native with a default other than rows (`pack`) is among `listed`.
fn check_coverage(doc: &str, listed: &[String]) {
    let natives = natives();
    assert!(
        natives.contains(&"building"),
        "no natives read: {natives:?}"
    );
    for n in natives {
        if default_layout(n) != "pack" {
            assert!(
                listed.iter().any(|t| t == n),
                "{doc} doesn't list `<{n}>`'s default layout `{}`",
                default_layout(n)
            );
        }
    }
}

#[test]
fn language_layout_table_matches_the_code() {
    let rows = table(LANGUAGE, "| Layout | Places children... | Default for |");
    let names = layout_enum();
    let mut listed = Vec::new();
    let mut documented = Vec::new();
    for row in &rows {
        assert_eq!(row.len(), 4, "row {row:?}");
        let layouts = code_spans(&row[0]);
        let defaults = tags(&row[2]);
        for l in &layouts {
            // A word no `layout` param takes is only what its elements do themselves.
            assert!(
                names.contains(l) || defaults.iter().all(|t| native_layouts(t).is_none()),
                "`{l}` isn't in the prelude's `Layout` or `AreaLayout`"
            );
            documented.push(l.to_string());
        }
        assert!(
            defaults.is_empty() || layouts.len() == 1,
            "a row naming several layouts can't be a default: {row:?}"
        );
        for t in defaults {
            check_default("LANGUAGE.md §8", t, layouts[0]);
            listed.push(t.to_string());
        }
        for t in tags(&row[3]) {
            let allowed = native_layouts(t).unwrap_or_else(|| {
                panic!("LANGUAGE.md §8 allows `layout` on `<{t}>`, which has no such param")
            });
            for l in &layouts {
                assert!(
                    allowed.contains(l),
                    "LANGUAGE.md §8 allows `{l}` on `<{t}>`, its param doesn't: {allowed:?}"
                );
            }
        }
    }
    check_coverage("LANGUAGE.md §8", &listed);
    for l in names {
        assert!(
            documented.iter().any(|d| d == l),
            "the prelude's layouts have `{l}`, which the LANGUAGE.md §8 table doesn't describe"
        );
    }
}

#[test]
fn layout_md_table_matches_the_code() {
    let rows = table(
        LAYOUT,
        "| Element (its default layout) or layout | Layout |",
    );
    let mut listed = Vec::new();
    for row in &rows {
        assert_eq!(row.len(), 2, "row {row:?}");
        // A default row: `<tag>`s, then the layout's name first in the second column.
        let Some(rest) = row[1].strip_prefix('`') else {
            continue;
        };
        let layout = rest.split('`').next().unwrap_or_default();
        for t in tags(&row[0]) {
            check_default("LAYOUT.md", t, layout);
            listed.push(t.to_string());
        }
    }
    check_coverage("LAYOUT.md", &listed);
}

#[test]
fn the_table_reader_reads_cells_and_tags() {
    assert_eq!(cells("| `a` | b \\| c | |"), vec!["`a`", "b | c", ""]);
    assert_eq!(
        tags("`<map>`, `<area layout=\"x\">`, `<group>`'s, `room`"),
        vec!["map", "group"]
    );
}
