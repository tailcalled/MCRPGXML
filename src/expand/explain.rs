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
//!
//! The output stays small by default, because tools paste it straight into an LLM's context:
//! [`DEFAULT_DEPTH`] levels below the printed root, and at most [`MAX_CHILDREN`] children per
//! node. Whatever is cut is replaced by one line saying how many nodes it holds and the
//! command that shows them. [`find`] lists matching paths and [`summary`] counts nodes, for
//! finding one's way around a big map first.
//!
//! For more than a small subtree, `--out FILE` writes everything (no limits) to a file and
//! prints only [`out_summary`]: an agent Greps the file for a name or path and Reads around
//! the hit. [`Options::outline`] prints the structure only: one line per node with its tag,
//! path, source line and kind, no attributes.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::value::{Value, quote};
use super::{Attr, Expansion, Instance, Kind, Path, Pick, Provenance};
use crate::syntax::source::{SourceMap, Span};

/// Levels shown below the printed root unless `--depth` says otherwise.
pub const DEFAULT_DEPTH: usize = 4;
/// Children shown per node when the depth is limited; the rest become one summary line.
pub const MAX_CHILDREN: usize = 25;
/// Characters of a text node `--outline` shows.
pub const OUTLINE_TEXT: usize = 40;
/// Most lines `--find` prints.
pub const MAX_FOUND: usize = 100;
/// Most rows per section of `--summary`.
pub const MAX_SUMMARY_ROWS: usize = 30;

/// What to print.
#[derive(Clone, Debug)]
pub struct Options<'o> {
    /// A full path, or its last segments (`wayshrine`, `mirefen/area`); `None`: the whole tree.
    pub query: Option<&'o str>,
    /// Levels below each printed root (`None`: everything, with no limit on children either).
    pub depth: Option<usize>,
    /// The root file as the user gave it, for the `rmlc explain <file> <path>` hints.
    pub file: &'o str,
    /// Structure only: a line per node (tag, path, source line, kind), no attributes.
    pub outline: bool,
}

impl Options<'_> {
    /// Everything, no limits (the golden test, and tools that want the whole tree).
    pub fn all(file: &str) -> Options<'_> {
        Options {
            query: None,
            depth: None,
            file,
            outline: false,
        }
    }
}

/// The subtrees at `opts.query`, or the whole tree, within the limits.
pub fn explain(exp: &Expansion, sources: &SourceMap, opts: &Options) -> Result<String, String> {
    let found = select(exp, opts.query)?;
    let r = Renderer {
        sources,
        depth: opts.depth,
        file: opts.file,
        outline: opts.outline,
    };
    Ok(found
        .iter()
        .map(|n| {
            let mut out = String::new();
            r.node(&mut out, n, 0, true);
            out
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// What `--out FILE` prints instead of the tree: how big the file is and how to search it.
/// `text` is what was written to `out` (from [`explain`] with the same options).
pub fn out_summary(
    exp: &Expansion,
    opts: &Options,
    text: &str,
    out: &str,
) -> Result<String, String> {
    let nodes: usize = select(exp, opts.query)?.into_iter().map(count).sum();
    let what = if opts.outline { "outline" } else { "tree" };
    let lines = text.lines().count();
    let mut s = format!("wrote the {what} to {out}: {lines} lines, {nodes} nodes\n");
    let _ = writeln!(
        s,
        "Grep {out} for a component or tag (`<wayshrine`) or a path segment (`/wayshrine`), then \
         Read around the matching line (offset = line number, limit = a few dozen)."
    );
    let _ = writeln!(
        s,
        "Each element line ends in `// <full path> · file:line · kind`; `rmlc explain {} <path>` \
         shows that subtree alone.",
        opts.file
    );
    Ok(s)
}

/// The roots `query` selects (or the whole tree), or an error naming close paths.
fn select<'e>(exp: &'e Expansion, query: Option<&str>) -> Result<Vec<&'e Instance>, String> {
    let Some(root) = &exp.root else {
        return Err("nothing was expanded".into());
    };
    let Some(q) = query else {
        return Ok(vec![root]);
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
                    || n.tag == base
            })
            .take(10)
            .map(|n| format!("  {}", n.path))
            .collect();
        let mut msg = format!("no element at path `{q}`");
        if !near.is_empty() {
            msg.push_str(&format!("; elements named `{base}`:\n{}", near.join("\n")));
        } else {
            msg.push_str("; `--find <name>` lists the paths of elements with a name");
        }
        return Err(msg);
    }
    Ok(found)
}

/// Nodes whose path ends with `want` (not descending into a match). A road's design isn't part of
/// the tree that is shown, but is found by its path: `<area>/road=`.
fn collect_matches<'t>(n: &'t Instance, want: &[&str], out: &mut Vec<&'t Instance>) {
    let ends = |p: &super::Path| p.0.len() >= want.len() && p.0[p.0.len() - want.len()..] == *want;
    if ends(&n.path) {
        out.push(n);
        return;
    }
    if let Some(r) = &n.road {
        if ends(&n.path.child(super::ROAD_SEG)) {
            out.push(r);
            return;
        }
        collect_matches(r, want, out);
    }
    for c in &n.children {
        collect_matches(c, want, out);
    }
}

/// The subtree at `root` in full, with the properties it inherits.
pub fn render(root: &Instance, sources: &SourceMap) -> String {
    let mut out = String::new();
    Renderer {
        sources,
        depth: None,
        file: "",
        outline: false,
    }
    .node(&mut out, root, 0, true);
    out
}

/// What a node is, in a word or two (`component`, `vanilla block`, `placeholder`).
fn kind_text(n: &Instance) -> String {
    match &n.kind {
        Kind::Component { build: true, .. } => "component (build)".into(),
        Kind::Component {
            positioned: true, ..
        } => "component (build on the ground)".into(),
        Kind::Component { .. } => "component".into(),
        Kind::Native(_) => "native".into(),
        Kind::Vanilla { registry, .. } => format!("vanilla {}", registry.prefix()),
        Kind::Placeholder(_) => "placeholder".into(),
        Kind::Text(_) => "text".into(),
        Kind::Switch => "reactive if".into(),
        Kind::Case { .. } => "case".into(),
        Kind::Test(_) => "test".into(),
    }
}

/// `--find <name>`: every node (below the query's roots) whose name, tag, component, `ref` or
/// `id` is `name`, one per line with what it is. At most [`MAX_FOUND`] lines.
pub fn find(exp: &Expansion, query: Option<&str>, name: &str) -> Result<String, String> {
    let roots = select(exp, query)?;
    let mut hits: Vec<&Instance> = Vec::new();
    for r in roots {
        for n in r.walk() {
            let seg = n.path.0.last().map(|s| s.split('#').next().unwrap_or(s));
            let comp = match &n.kind {
                Kind::Component { name, .. } | Kind::Placeholder(name) | Kind::Native(name) => {
                    Some(name.as_str())
                }
                Kind::Vanilla { id, .. } => Some(id.as_str()),
                _ => None,
            };
            if seg == Some(name)
                || n.tag == name
                || comp == Some(name)
                || n.ref_name.as_deref() == Some(name)
                || n.id.as_deref() == Some(name)
            {
                hits.push(n);
            }
        }
    }
    if hits.is_empty() {
        return Err(format!(
            "nothing named `{name}`; `--summary` lists the components in the map"
        ));
    }
    let mut out = String::new();
    for n in hits.iter().take(MAX_FOUND) {
        let _ = writeln!(out, "{}  // <{}> · {}", n.path, n.tag, kind_text(n));
    }
    if hits.len() > MAX_FOUND {
        let _ = writeln!(
            out,
            "… {} more; narrow the search to a subtree: rmlc explain <file> <path> --find {name}",
            hits.len() - MAX_FOUND
        );
    }
    Ok(out)
}

/// `--summary`: how many nodes there are, per kind, per component and per placeholder.
pub fn summary(exp: &Expansion, query: Option<&str>) -> Result<String, String> {
    let roots = select(exp, query)?;
    let mut total = 0usize;
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut comps: BTreeMap<String, usize> = BTreeMap::new();
    let mut holes: BTreeMap<String, usize> = BTreeMap::new();
    for r in &roots {
        for n in r.walk() {
            total += 1;
            let k = match &n.kind {
                Kind::Component { .. } => "component",
                Kind::Native(_) => "native",
                Kind::Vanilla { .. } => "vanilla",
                Kind::Placeholder(_) => "placeholder",
                Kind::Text(_) => "text",
                Kind::Switch => "reactive if",
                Kind::Case { .. } => "case",
                Kind::Test(_) => "test",
            };
            *kinds.entry(k.into()).or_default() += 1;
            match &n.kind {
                Kind::Component { name, .. } => *comps.entry(name.clone()).or_default() += 1,
                Kind::Placeholder(name) => *holes.entry(name.clone()).or_default() += 1,
                _ => {}
            }
        }
    }
    let mut out = String::new();
    let what = match query {
        Some(q) => format!(" under `{q}`"),
        None => String::new(),
    };
    let _ = writeln!(out, "{total} nodes{what}");
    for (title, map) in [
        ("kinds", &kinds),
        ("components", &comps),
        ("placeholders (not defined yet)", &holes),
    ] {
        if map.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{title}:");
        // Most first, then by name (deterministic).
        let mut rows: Vec<(&String, &usize)> = map.iter().collect();
        rows.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        for (name, n) in rows.iter().take(MAX_SUMMARY_ROWS) {
            let _ = writeln!(out, "  {name}  {n}");
        }
        if rows.len() > MAX_SUMMARY_ROWS {
            let rest = &rows[MAX_SUMMARY_ROWS..];
            let n: usize = rest.iter().map(|(_, n)| **n).sum();
            let _ = writeln!(
                out,
                "  … {} more, {n} nodes in all (at most {} each)",
                rest.len(),
                rest[0].1
            );
        }
    }
    Ok(out)
}

/// `file.rml:12`.
pub fn location(sources: &SourceMap, span: Span) -> String {
    let f = sources.get(span.file);
    let (line, _) = f.line_col(span.start as usize);
    let name = f
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| f.path.display().to_string());
    format!("{name}:{line}")
}

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// Nodes in a subtree (the node itself included).
fn count(n: &Instance) -> usize {
    1 + n.children.iter().map(count).sum::<usize>()
}

fn nodes_text(n: usize) -> String {
    if n == 1 {
        "1 more node".into()
    } else {
        format!("{n} more nodes")
    }
}

struct Renderer<'r> {
    sources: &'r SourceMap,
    depth: Option<usize>,
    file: &'r str,
    outline: bool,
}

impl Renderer<'_> {
    fn hint(&self, path: &Path) -> String {
        let flag = if self.outline { " --outline" } else { "" };
        format!("rmlc explain {} {path}{flag}", self.file)
    }

    /// `--outline`: `<tag ref=.. id=.. slot=..>  // path · file:line · kind`, then the children.
    fn outline_node(&self, out: &mut String, n: &Instance, depth: usize) {
        indent(out, depth);
        let notes = vec![
            n.path.to_string(),
            location(self.sources, n.span),
            kind_text(n),
        ];
        let head = match &n.kind {
            // Text is no element: a short preview instead of `<text>` (so a Grep for a tag
            // does not hit it, and one for a line of dialogue does).
            Kind::Text(Value::Text(t)) => {
                let short: String = t.chars().take(OUTLINE_TEXT).collect();
                let more = if short.len() < t.len() { "…" } else { "" };
                format!("{}{more}", quote(&short))
            }
            Kind::Text(v) => format!("{{{v}}}"),
            _ => head(n),
        };
        let _ = writeln!(out, "{head}{}", comment(&notes));
        self.children(out, n, &n.children, depth + 1);
    }

    /// The children of `n` at `level` (relative to the printed root): all of them, or a
    /// summary line when the depth limit is reached, and at most [`MAX_CHILDREN`].
    fn children(&self, out: &mut String, n: &Instance, kids: &[Instance], level: usize) {
        if kids.is_empty() {
            return;
        }
        if let Some(max) = self.depth {
            // Past the limit, a summary line; but a few leaves are shown as they are (a line
            // each, no longer than the summary would be).
            let few_leaves = kids.len() <= 2 && kids.iter().all(|c| c.children.is_empty());
            if level > max && !few_leaves {
                let k: usize = kids.iter().map(count).sum();
                indent(out, level);
                let _ = writeln!(out, "… {}: {}", nodes_text(k), self.hint(&n.path));
                return;
            }
            if kids.len() > MAX_CHILDREN {
                for c in &kids[..MAX_CHILDREN] {
                    self.node(out, c, level, false);
                }
                let rest = &kids[MAX_CHILDREN..];
                let k: usize = rest.iter().map(count).sum();
                indent(out, level);
                let _ = writeln!(
                    out,
                    "… {} more children ({k} node{}), from {} on: list them with {} --find <name>, then show one with rmlc explain {} <path>",
                    rest.len(),
                    if k == 1 { "" } else { "s" },
                    rest[0].path,
                    self.hint(&n.path),
                    self.file,
                );
                return;
            }
        }
        for c in kids {
            self.node(out, c, level, false);
        }
    }

    fn node(&self, out: &mut String, n: &Instance, depth: usize, is_root: bool) {
        if self.outline {
            return self.outline_node(out, n, depth);
        }
        let sources = self.sources;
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
                    self.children(out, case, &case.children, depth + 1);
                }
                indent(out, depth);
                out.push_str("{% endif %}\n");
                return;
            }
            _ => {}
        }

        // <tag ref=".." id=".." slot="..">  // path · file:line · kind
        indent(out, depth);
        let head = head(n);
        let mut notes = vec![n.path.to_string(), location(sources, n.span)];
        match &n.kind {
            Kind::Component { build: true, .. } => {
                notes.push("component; `fn build` runs in the build stage".into())
            }
            Kind::Component {
                positioned: true, ..
            } => notes.push("component; `fn build` runs on the finished ground".into()),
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
            if let Some(at) = &s.static_at {
                notes.push(format!("one for every `{}`, at {at}", n.tag));
            }
            notes.extend(picks(&s.picks));
            notes.push(reactive(&s.init));
            let kw = if s.static_at.is_some() {
                "static state"
            } else {
                "state"
            };
            let _ = writeln!(out, "{kw} {} = {}{}", s.name, s.init, comment(&notes));
        }
        self.children(out, n, &n.children, inner);
    }
}

/// `<tag ref=".." id=".." slot="..">`.
fn head(n: &Instance) -> String {
    let mut head = format!("<{}", n.tag);
    for (k, v) in [("ref", &n.ref_name), ("id", &n.id), ("slot", &n.slot)] {
        if let Some(v) = v {
            let _ = write!(head, " {k}=\"{v}\"");
        }
    }
    head.push('>');
    head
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
            format!("inherited from {from} ({})", provenance(how))
        }
        Provenance::Forwarded { from, at } => format!("forwarded from <{from}> at {at}"),
    }
}
