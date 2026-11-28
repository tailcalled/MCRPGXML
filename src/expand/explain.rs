//! `rmlc explain`: the expanded tree as indented text, one attribute per line, each value's
//! provenance in a trailing comment. Written for an LLM to read (and to grep): every element
//! line carries its full path, which `rmlc explain <file> <path>` accepts back.
//!
//! ```text
//! <wayshrine>  // last_lamplighter/map/mirefen/area/wayshrine · mirefen.rml:39 · component
//!   lit = false  // default
//!   on:lit = cleanse  // fn of last_lamplighter/map/mirefen
//!   state burning = false
//! ```
//!
//! The subtree's root also lists the properties it inherits (set above it), like devtools'
//! computed styles; below the root only what is set at each node is shown.

use std::fmt::Write as _;

use super::value::{Value, quote};
use super::{Attr, Expansion, Instance, Kind, Path, Pick, Provenance};
use crate::syntax::source::{SourceMap, Span};

/// The subtrees at `query` (a full path, or its last segments: `wayshrine`,
/// `mirefen/area`), or the whole tree.
pub fn explain(
    exp: &Expansion,
    sources: &SourceMap,
    query: Option<&str>,
) -> Result<String, String> {
    let Some(root) = &exp.root else {
        return Err("nothing was expanded".into());
    };
    let Some(q) = query else {
        return Ok(render(root, sources));
    };
    let want: Vec<&str> = q.split('/').filter(|s| !s.is_empty()).collect();
    let mut found: Vec<&Instance> = Vec::new();
    collect_matches(root, &want, &mut found);
    if found.is_empty() {
        let last = want.last().copied().unwrap_or("");
        let base = last.split('#').next().unwrap_or(last);
        let near: Vec<String> = root
            .walk()
            .into_iter()
            .filter(|n| {
                n.path
                    .0
                    .last()
                    .is_some_and(|s| s.split('#').next() == Some(base))
            })
            .take(10)
            .map(|n| format!("  {}", n.path))
            .collect();
        let mut msg = format!("no element at path `{q}`");
        if !near.is_empty() {
            msg.push_str(&format!("; paths ending in `{base}`:\n{}", near.join("\n")));
        }
        return Err(msg);
    }
    Ok(found
        .iter()
        .map(|n| render(n, sources))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Nodes whose path ends with `want` (not descending into a match).
fn collect_matches<'t>(n: &'t Instance, want: &[&str], out: &mut Vec<&'t Instance>) {
    if n.path.0.len() >= want.len() && n.path.0[n.path.0.len() - want.len()..] == *want {
        out.push(n);
        return;
    }
    for c in &n.children {
        collect_matches(c, want, out);
    }
}

/// The subtree at `root`, with the properties it inherits.
pub fn render(root: &Instance, sources: &SourceMap) -> String {
    let mut out = String::new();
    node(&mut out, root, sources, 0, true);
    out
}

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn location(sources: &SourceMap, span: Span) -> String {
    let f = sources.get(span.file);
    let (line, _) = f.line_col(span.start as usize);
    let name = f
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| f.path.display().to_string());
    format!("{name}:{line}")
}

fn node(out: &mut String, n: &Instance, sources: &SourceMap, depth: usize, is_root: bool) {
    match &n.kind {
        Kind::Text(v) => {
            indent(out, depth);
            match v {
                Value::Text(t) => {
                    let _ = writeln!(out, "{}", quote(t));
                }
                v => {
                    let _ = writeln!(out, "{{{v}}}{}", comment(&[reactive(v)]));
                }
            }
            return;
        }
        Kind::Switch => {
            let mut first = true;
            for case in &n.children {
                indent(out, depth);
                match &case.kind {
                    Kind::Case { cond: Some(c) } => {
                        let kw = if first { "if" } else { "elif" };
                        let mut notes = vec![reactive(c)];
                        if first {
                            notes.push(n.path.to_string());
                            notes.push(location(sources, n.span));
                        }
                        let _ = writeln!(out, "{{% {kw} {c} %}}{}", comment(&notes));
                    }
                    _ => {
                        let _ = writeln!(out, "{{% else %}}");
                    }
                }
                first = false;
                for c in &case.children {
                    node(out, c, sources, depth + 1, false);
                }
            }
            indent(out, depth);
            out.push_str("{% endif %}\n");
            return;
        }
        _ => {}
    }

    // <tag ref=".." id=".." slot="..">  // path · file:line · kind
    indent(out, depth);
    let mut head = format!("<{}", n.tag);
    for (k, v) in [("ref", &n.ref_name), ("id", &n.id), ("slot", &n.slot)] {
        if let Some(v) = v {
            let _ = write!(head, " {k}=\"{v}\"");
        }
    }
    head.push('>');
    let mut notes = vec![n.path.to_string(), location(sources, n.span)];
    match &n.kind {
        Kind::Component { build: true, .. } => {
            notes.push("component; `fn build` runs in the build stage".into())
        }
        Kind::Component { .. } => notes.push("component".into()),
        Kind::Vanilla { registry, .. } => notes.push(format!("vanilla {}", registry.prefix())),
        Kind::Placeholder(_) => {
            notes.push("placeholder: not defined yet, children expanded in place".into())
        }
        Kind::Test(name) => notes.push(format!("test {}", quote(name))),
        _ => {}
    }
    if let Some(note) = &n.note {
        notes.push(note.clone());
    }
    let _ = writeln!(out, "{head}{}", comment(&notes));

    let inner = depth + 1;
    for a in &n.attrs {
        attr(out, a, inner);
    }
    if is_root {
        let mut inherited: Vec<(String, String)> = n
            .props
            .values()
            .filter(|p| p.set_at.as_ref().is_some_and(|s| *s != n.path))
            .map(|p| {
                let mut notes = vec![provenance(&p.provenance_at(&n.path))];
                notes.extend(picks(&p.picks));
                notes.push(reactive(&p.value));
                (
                    p.name.clone(),
                    format!("{} = {}{}", p.name, p.value, comment(&notes)),
                )
            })
            .collect();
        inherited.sort();
        for (_, line) in inherited {
            indent(out, inner);
            let _ = writeln!(out, "{line}");
        }
    }
    for h in &n.handlers {
        indent(out, inner);
        let _ = writeln!(out, "on:{} = {}  // fn of {}", h.event, h.func, h.owner);
    }
    for s in &n.states {
        indent(out, inner);
        let mut notes = vec!["initial value".to_string()];
        notes.extend(picks(&s.picks));
        notes.push(reactive(&s.init));
        let _ = writeln!(out, "state {} = {}{}", s.name, s.init, comment(&notes));
    }
    for c in &n.children {
        node(out, c, sources, inner, false);
    }
}

fn attr(out: &mut String, a: &Attr, depth: usize) {
    indent(out, depth);
    let mut notes = vec![provenance(&a.from)];
    if a.role == super::Role::Placeholder {
        notes[0].push_str(", undefined");
    }
    notes.extend(picks(&a.picks));
    notes.push(reactive(&a.value));
    let _ = writeln!(out, "{} = {}{}", a.name, a.value, comment(&notes));
}

fn picks(p: &[Pick]) -> Vec<String> {
    p.iter()
        .map(|p| format!("`{}` picked {}", p.expr, p.result))
        .collect()
}

fn reactive(v: &Value) -> String {
    match v {
        Value::Runtime(r) => format!("reactive: reads {}", super::markup::reads_text(r)),
        _ => String::new(),
    }
}

fn comment(notes: &[String]) -> String {
    let v: Vec<&str> = notes
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    if v.is_empty() {
        String::new()
    } else {
        format!("  // {}", v.join(" · "))
    }
}

pub fn provenance(p: &Provenance) -> String {
    match p {
        Provenance::Written => "written".into(),
        Provenance::Slot => "slot child".into(),
        Provenance::Children => "children".into(),
        Provenance::Default => "default".into(),
        Provenance::Style { style, declared_in } if style == declared_in => {
            format!("style {style}")
        }
        Provenance::Style { style, declared_in } => {
            format!("style {style}, from {declared_in}")
        }
        Provenance::PropertyDefault => "property default".into(),
        Provenance::Inherited { from, how } => {
            format!("inherited from {} ({})", show_path(from), provenance(how))
        }
    }
}

fn show_path(p: &Path) -> String {
    p.to_string()
}
