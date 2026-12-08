//! `rmlc api`: the library a map is written with, as headers. The prelude (what every file sees)
//! and every file of `std/`, read from their sources: the signatures (params with their types and
//! defaults, `children`, the kind), the doc comments, and each component's `pub` members, without
//! the bodies. Also the built-in value types, the events and the layout words, which live in the
//! compiler rather than in a source file. Generated, so it can't go stale.
//!
//! Two parts: **making maps** (what one writes in markup and in scripts) and **writing
//! components** (`fn build(box)` and its helpers, road designs, attachments). Everything of std
//! is in the first part; the prelude says where the second begins with a part line
//! (`// ##### Writing components #####`). Sections are the files' own header lines
//! (`// ===== Enums =====`).
//!
//! The doc comment of a declaration is the run of `//` lines right above it, and a `//` comment
//! after it on its last line. Declarations stay grouped as in the source: a blank line in the
//! output where the source has one.

use std::path::{Path, PathBuf};

use crate::check::types::Ty;
use crate::check::{self, Checked, Origin};
use crate::syntax::ast::{self, Item, Member};
use crate::syntax::source::FileId;

/// Which part of the library to print.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// Making maps: elements, properties, enums, script built-ins, events, std's components.
    Maps,
    /// Writing components: builds, road designs, attachments, compile-time checks.
    Components,
}

impl Part {
    pub fn from_word(w: &str) -> Option<Part> {
        match w {
            "maps" => Some(Part::Maps),
            "components" => Some(Part::Components),
            _ => None,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Part::Maps => "Part 1: making maps",
            Part::Components => "Part 2: writing components",
        }
    }

    fn intro(self) -> &'static str {
        match self {
            Part::Maps => {
                "What markup and scripts use: elements, properties, enums, script built-ins, events,\n\
                 layout words, and std's components (each std file is imported where it is used)."
            }
            Part::Components => {
                "What a component of one's own uses beyond part 1: a build (`fn build(box: Box)`, or\n\
                 `fn build(box: Box, shell: Shell)` for an attachment, `fn build(box: Box, ground: Ground)`\n\
                 once the ground is there, `fn build(box: Box, roads: Roads)` for a road design), and\n\
                 compile-time checks of its params."
            }
        }
    }
}

/// What to print.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// One part, or both.
    pub part: Option<Part>,
    /// Only declarations named this (`quest`, `palette` for `palette.*`, `Party` for `Party.*`,
    /// `say` for `Party.say`).
    pub name: Option<String>,
}

/// The library's sources: the prelude and every std file (name, text), in name order.
pub struct Library {
    pub prelude: String,
    pub std_files: Vec<(String, String)>,
    /// The kind and the events of each std component, by (file name, component name).
    comps: Vec<CompFacts>,
}

struct CompFacts {
    file: String,
    name: String,
    kind: String,
    emits: Vec<String>,
}

impl Library {
    /// The prelude this compiler was built with, and the std folder ([`crate::syntax::loader::std_dir`]).
    pub fn load() -> Result<Library, String> {
        let dir = crate::syntax::loader::std_dir();
        let mut std_files = Vec::new();
        let entries =
            std::fs::read_dir(&dir).map_err(|e| format!("cannot read `{}`: {e}", dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("rml") {
                continue;
            }
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read `{}`: {e}", path.display()))?;
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            std_files.push((name, text));
        }
        std_files.sort();
        Ok(Library::new(check::PRELUDE.to_string(), std_files))
    }

    /// From texts: the std files are checked together (with this compiler's prelude) for the
    /// kinds of their components.
    pub fn new(prelude: String, mut std_files: Vec<(String, String)>) -> Library {
        std_files.sort();
        let comps = comp_facts(&std_files);
        Library {
            prelude,
            std_files,
            comps,
        }
    }
}

/// Checks a program importing every std file, and reads each component's kind and events.
fn comp_facts(std_files: &[(String, String)]) -> Vec<CompFacts> {
    let dir = crate::syntax::loader::normalize(&crate::syntax::loader::std_dir());
    let root = PathBuf::from("<api>.rml");
    let imports: String = std_files
        .iter()
        .map(|(n, _)| format!("import \"std/{n}\";\n"))
        .collect();
    let files: Vec<(PathBuf, String)> = std_files
        .iter()
        .map(|(n, t)| (dir.join(n), t.clone()))
        .collect();
    let mut read = |p: &Path| -> std::io::Result<String> {
        if p == root {
            return Ok(imports.clone());
        }
        files
            .iter()
            .find(|(f, _)| f == p)
            .map(|(_, t)| t.clone())
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not in std"))
    };
    let checked: Checked = check::check(crate::syntax::loader::load_with(&root, &mut read));
    let mut out = Vec::new();
    for (i, c) in checked.env.comps.iter().enumerate() {
        let id = check::types::CompId(i as u32);
        if c.origin != Origin::User {
            continue;
        }
        let path = &checked.program.sources.get(c.file).path;
        let Some(file) = path.file_name().map(|f| f.to_string_lossy().into_owned()) else {
            continue;
        };
        let kind = match &c.kind {
            Ty::Unknown | Ty::Error => String::new(),
            k => checked.env.show(k),
        };
        // What it sends, as the checker infers it (its `emit`s and what it bubbles).
        let emits = checked.sends.get(&id).cloned().unwrap_or_default();
        out.push(CompFacts {
            file,
            name: c.name.clone(),
            kind,
            emits,
        });
    }
    out
}

/// One declaration: its name (for the filter) and its lines.
#[derive(Debug)]
struct Entry {
    name: String,
    text: String,
    /// A blank line before it in the source (between groups).
    gap: bool,
}

#[derive(Debug)]
struct Section {
    title: String,
    entries: Vec<Entry>,
}

/// A file's part of a part: a heading, an intro, sections.
#[derive(Debug)]
struct Chapter {
    title: String,
    intro: String,
    sections: Vec<Section>,
}

/// The whole library as headers.
pub fn render(lib: &Library, opts: &Options) -> String {
    let mut out = String::new();
    if opts.name.is_none() {
        out.push_str(
            "// rmlc api: the prelude (built in, no import) and std/ (import \"std/<file>.rml\";),\n\
             // as headers: signatures, doc comments and public members, generated from the sources.\n\
             // A tag or name nothing declares is a placeholder: a warning, and it accepts anything.\n",
        );
    }
    for part in [Part::Maps, Part::Components] {
        if opts.part.is_some_and(|p| p != part) {
            continue;
        }
        let chapters = chapters(lib, part);
        let body = render_chapters(&chapters, opts.name.as_deref());
        if body.is_empty() {
            continue;
        }
        out.push_str(&format!("\n// ######## {} ########\n", part.title()));
        if opts.name.is_none() {
            out.push_str(&comment(part.intro(), ""));
        }
        out.push_str(&body);
    }
    out
}

fn render_chapters(chapters: &[Chapter], name: Option<&str>) -> String {
    let mut out = String::new();
    for ch in chapters {
        let mut body = String::new();
        for s in &ch.sections {
            let entries: Vec<&Entry> = s
                .entries
                .iter()
                .filter(|e| name.is_none_or(|n| matches_name(&e.name, n)))
                .collect();
            if entries.is_empty() {
                continue;
            }
            if !s.title.is_empty() {
                body.push_str(&format!("\n// ---- {} ----\n", s.title));
            }
            for (i, e) in entries.iter().enumerate() {
                if i > 0 && (e.gap || name.is_some()) {
                    body.push('\n');
                }
                body.push_str(&e.text);
                body.push('\n');
            }
        }
        if body.is_empty() {
            continue;
        }
        out.push_str(&format!("\n// ======== {} ========\n", ch.title));
        if name.is_none() && !ch.intro.is_empty() {
            out.push_str(&ch.intro);
            if !body.starts_with('\n') {
                out.push('\n');
            }
        }
        out.push_str(&body);
    }
    out
}

/// `name` is `filter`, or a member of it (`Party.say` for `Party`), or `filter` is its member
/// part (`say`), or a namespace of it (`palette` for `palette.wall`).
fn matches_name(name: &str, filter: &str) -> bool {
    name == filter
        || name
            .strip_prefix(filter)
            .is_some_and(|rest| rest.starts_with('.'))
        || name
            .strip_suffix(filter)
            .is_some_and(|rest| rest.ends_with('.'))
}

/// `text` as `//` lines, each prefixed by `indent`.
fn comment(text: &str, indent: &str) -> String {
    text.lines()
        .map(|l| {
            if l.is_empty() {
                format!("{indent}//\n")
            } else {
                format!("{indent}// {l}\n")
            }
        })
        .collect()
}

/// The chapters of one part: the built-ins (prelude and the compiler's own tables), then each
/// std file.
fn chapters(lib: &Library, part: Part) -> Vec<Chapter> {
    let mut out = Vec::new();
    let mut prelude = file_chapter(&lib.prelude, None, part, lib);
    prelude.title = "Built in (no import)".into();
    prelude.intro.clear();
    if part == Part::Maps {
        prelude.sections.insert(0, value_types());
        prelude.sections.push(events());
        prelude.sections.push(layout_words(&lib.prelude));
    }
    out.push(prelude);
    for (name, text) in &lib.std_files {
        let ch = file_chapter(text, Some(name), part, lib);
        if !ch.sections.is_empty() {
            out.push(ch);
        }
    }
    out
}

/// A header line: `// ===== Title =====` gives a section title.
fn section_title(line: &str) -> Option<&str> {
    let t = line.trim().strip_prefix("//")?.trim();
    let inner = t.strip_prefix("===")?.trim_start_matches('=');
    let inner = inner.trim_end_matches('=');
    (t.ends_with("===")).then(|| inner.trim())
}

/// A part line: `// ##### Title #####` starts part 2 for the rest of the file.
fn is_part_line(line: &str) -> bool {
    line.trim()
        .strip_prefix("//")
        .is_some_and(|t| t.trim().starts_with("###") && t.trim().ends_with("###"))
}

/// The declarations of one file that are in `part`, by section. `file`: a std file's name
/// (none for the prelude).
fn file_chapter(text: &str, file: Option<&str>, part: Part, lib: &Library) -> Chapter {
    let (ast, _) = crate::syntax::parse_source(FileId(0), text);
    let lines: Vec<&str> = text.lines().collect();
    let line_starts = line_starts(text);
    let line_of = |offset: usize| line_starts.partition_point(|s| *s <= offset) - 1;

    let mut sections: Vec<Section> = Vec::new();
    for item in &ast.items {
        let (name, span) = match item {
            Item::Import(_) | Item::Test(_) => continue,
            Item::Component(c) => (c.name.name.clone(), c.span),
            Item::Property(p) => (p.name.text(), p.span),
            Item::Style(s) => (s.name.name.clone(), s.span),
            Item::Enum(e) => (e.name.name.clone(), e.span),
            Item::Native(n) => (n.name.text(), n.span),
        };
        let start = span.start as usize;
        let line = line_of(start);
        let in_part = if lines[..line].iter().any(|l| is_part_line(l)) {
            Part::Components
        } else {
            Part::Maps
        };
        if in_part != part {
            continue;
        }
        let title = lines[..line]
            .iter()
            .rev()
            .find_map(|l| section_title(l))
            .unwrap_or("")
            .to_string();
        let (doc, gap) = doc_above(&lines, line);
        let mut entry_text = doc;
        let sig = match item {
            Item::Component(c) => component(text, c, &lines, &line_of, file, lib),
            Item::Style(s) => format!("style {};", s.name.name),
            _ => {
                let end = span.end as usize;
                let mut sig = text[start..end].trim_end().to_string();
                if !sig.ends_with(';') && !sig.ends_with('}') {
                    sig.push(';');
                }
                sig + &trailing_comment(text, end)
            }
        };
        entry_text.push_str(&sig);
        match sections.last_mut() {
            Some(s) if s.title == title => s.entries.push(Entry {
                name,
                text: entry_text,
                gap,
            }),
            _ => sections.push(Section {
                title,
                entries: vec![Entry {
                    name,
                    text: entry_text,
                    gap,
                }],
            }),
        }
    }
    let (title, intro) = match file {
        Some(f) => {
            let doc: String = lines
                .iter()
                .take_while(|l| l.trim_start().starts_with("//"))
                .filter(|l| section_title(l).is_none())
                .map(|l| format!("{}\n", l.trim_end()))
                .collect();
            (format!("import \"std/{f}\";"), doc)
        }
        None => (String::new(), String::new()),
    };
    Chapter {
        title,
        intro,
        sections,
    }
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut v = vec![0];
    v.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    v
}

/// The `//` lines right above line `line` (not a section or part line), as written, and whether
/// a blank line comes before them.
fn doc_above(lines: &[&str], line: usize) -> (String, bool) {
    let mut first = line;
    while first > 0 {
        let l = lines[first - 1];
        if !l.trim_start().starts_with("//") || section_title(l).is_some() || is_part_line(l) {
            break;
        }
        first -= 1;
    }
    let gap = first == 0 || lines[first - 1].trim().is_empty();
    let doc = lines[first..line]
        .iter()
        .map(|l| format!("{}\n", l.trim_end()))
        .collect();
    (doc, gap)
}

/// A `//` comment after `end` on the same line, with the space before it.
fn trailing_comment(text: &str, end: usize) -> String {
    let rest = &text[end..];
    let line = rest.split('\n').next().unwrap_or("");
    if line.trim_start().starts_with("//") {
        line.trim_end().to_string()
    } else {
        String::new()
    }
}

/// Where the body of a declaration begins: the first `{` after `from` outside brackets,
/// strings and comments.
fn body_start(text: &str, from: usize) -> usize {
    let b = text.as_bytes();
    let mut depth = 0usize;
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b'{' if depth == 0 => return i,
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// A component's header, its kind, and its `pub` members with their doc comments.
fn component(
    text: &str,
    c: &ast::Component,
    lines: &[&str],
    line_of: &dyn Fn(usize) -> usize,
    file: Option<&str>,
    lib: &Library,
) -> String {
    let start = c.span.start as usize;
    let open = body_start(text, c.name.span.end as usize);
    let mut out = format!(
        "component {}",
        text[c.name.span.start as usize..open].trim_end()
    );
    debug_assert!(text[start..].starts_with("component"));
    let facts = lib
        .comps
        .iter()
        .find(|f| Some(f.file.as_str()) == file && f.name == c.name.name);
    if c.kind.is_none()
        && let Some(f) = facts.filter(|f| !f.kind.is_empty())
    {
        out.push_str(&format!(" -> {}", f.kind));
    }
    let mut members = String::new();
    let mut first = true;
    for m in &c.members {
        let (public, span, sig_end) = match m {
            Member::State(s) => (s.public, s.span, s.span.end as usize),
            Member::Let(l) => (l.public, l.span, l.span.end as usize),
            Member::Fn(f) => (f.public, f.span, f.body.span.start as usize),
            _ => continue,
        };
        if !public {
            continue;
        }
        let s = span.start as usize;
        let line = line_of(s);
        let (doc, gap) = doc_above(lines, line);
        if gap && !first {
            members.push('\n');
        }
        first = false;
        members.push_str(&doc);
        let indent = &lines[line][..lines[line].len() - lines[line].trim_start().len()];
        let mut sig = format!("{indent}{}", text[s..sig_end].trim_end());
        if !sig.ends_with(';') {
            sig.push(';');
        }
        members.push_str(&sig);
        members.push_str(&trailing_comment(text, span.end as usize));
        members.push('\n');
    }
    if let Some(f) = facts.filter(|f| !f.emits.is_empty()) {
        if !members.is_empty() {
            members.push('\n');
        }
        let on: Vec<String> = f.emits.iter().map(|e| format!("on:{e}")).collect();
        members.push_str(&format!("    // events it sends: {}\n", on.join(", ")));
    }
    if members.is_empty() {
        out.push(';');
    } else {
        out.push_str(" {\n");
        out.push_str(&members);
        out.push('}');
    }
    out
}

// ===================== The compiler's own tables =====================

/// The built-in value types (`check::BUILTIN_TYPE_NAMES`), with what each is.
pub const VALUE_TYPES: [(&str, &str); 15] = [
    ("int", "a whole number: 3, -1"),
    (
        "real",
        "a number with up to two decimals (kept in hundredths): 0.25; an int fits where a real is wanted",
    ),
    (
        "bool",
        "true, false; a bare attribute is true (`<x locked>`)",
    ),
    (
        "text",
        "\"...\", with {expr} inside; adjacent literals join; <text><gold>\"..\"</gold></text> for styled text",
    ),
    (
        "duration",
        "game time: 10t (ticks; 20 a second), 2s, 1m30s, 1h",
    ),
    (
        "Size",
        "a footprint, width x depth in blocks: 15x13 (`.w`, `.d`)",
    ),
    (
        "Event",
        "the name of an event (`on:x={f}`; what a handler is bound to)",
    ),
    ("Style", "a `style` declaration's name, for `style=`"),
    (
        "Block",
        "a block id, with states if wanted: \"oak_planks\", \"lantern[hanging=true]\"",
    ),
    (
        "ItemType",
        "an item id: \"bread\", or an item component's name",
    ),
    ("EntityType", "an entity id: \"villager\""),
    ("Sound", "a sound event id: \"block.bell.use\""),
    ("Particle", "a particle id: \"flame\""),
    ("EffectType", "a mob effect id: \"speed\""),
    ("Biome", "a biome id: \"plains\""),
];

/// The forms of types, after the names.
const TYPE_FORMS: &str = "[T]: a list ([1, 2]; `.len()`)   T?: T or `none` (read with `x ?? d`, `x?`, or a check)\n\
A | B: either   ref T: an element placed in the world (`ref Room`), where T alone is markup to place\n\
A component is a type: `children: [step]`; a component whose root is a `<record>` too (`quest.all`).";

fn value_types() -> Section {
    let mut entries: Vec<Entry> = VALUE_TYPES
        .iter()
        .map(|(n, d)| Entry {
            name: n.to_string(),
            text: format!("{n:<10} // {d}"),
            gap: false,
        })
        .collect();
    entries.push(Entry {
        name: String::new(),
        text: comment(TYPE_FORMS, "").trim_end().to_string(),
        gap: true,
    });
    Section {
        title: "Value types".into(),
        entries,
    }
}

/// The built-in events (`check::ELEMENT_EVENTS`, `check::BROADCAST_EVENTS`): what fires each,
/// and who `player` is in its handlers.
pub const EVENTS: [(&str, &str); 11] = [
    (
        "talk",
        "a right-click on it (an NPC; a trader opens its trades too). player: who clicked",
    ),
    (
        "use",
        "a right-click on it (a block, a prop; an item component: using the item). player: who clicked",
    ),
    (
        "enter",
        "a player comes into its space (a room, a floor, an area); polled. player: that player",
    ),
    (
        "leave",
        "a player leaves its space; polled. player: that player",
    ),
    (
        "spawn",
        "a spawner or `spawn_near` makes the entity (not the world's first entities). runs as it; no player",
    ),
    (
        "hurt",
        "an entity loses health; polled, so several hits between polls are one. player: the attacker, if a player",
    ),
    ("death", "an entity dies. player: the attacker, if a player"),
    (
        "tick",
        "every `tick={1s}` of an entity (every second without it, with a warning). runs as the entity; no player",
    ),
    (
        "pickup",
        "a right-click picks up a `<pickup>`; it goes on outward like an `emit`. player: who picked it up",
    ),
    (
        "start",
        "every `on start` of every component, once per world, on the first tick with a player online. no player",
    ),
    (
        "join",
        "every `on join` as a player joins the map; `first` on their first join. player: who joined",
    ),
];

fn events() -> Section {
    let mut entries = Vec::new();
    entries.push(Entry {
        name: String::new(),
        text: comment(
            "`on:x={f}` on an element, or `on x(...) { }` in a component. A handler may take the element\n\
             first, then a prefix of the event's values. Handlers start; the event doesn't wait for them.\n\
             A component's own events: `emit x(v);` arrives where it was placed and goes outward through\n\
             the markup of whoever placed it; `bubble x;` passes one on out of a component.\n\
             `player` is `Player?` (maybe nobody) where the list below says no player, in `pub fn`s, `when`\n\
             blocks, custom events, and after a wait.",
            "",
        )
        .trim_end()
        .to_string(),
        gap: false,
    });
    for (name, what) in EVENTS {
        let values = check::builtin_values(name);
        let params: Vec<String> = values
            .iter()
            .map(|(v, t)| {
                let t = match t {
                    check::BuiltinValue::Attacker => "ref Entity?",
                    check::BuiltinValue::Real => "real",
                    check::BuiltinValue::Bool => "bool",
                };
                format!("{v}: {t}")
            })
            .collect();
        let sig = if params.is_empty() {
            format!("on {name}")
        } else {
            format!("on {name}({})", params.join(", "))
        };
        entries.push(Entry {
            name: name.to_string(),
            text: format!("{sig:<40} // {what}"),
            gap: false,
        });
    }
    entries[1].gap = true;
    Section {
        title: "Events".into(),
        entries,
    }
}

/// What each value of the prelude's `Layout` and `AreaLayout` enums does.
pub const LAYOUTS: [(&str, &str); 8] = [
    (
        "route",
        "along a winding road, in order; each child on a `side` (left, right, center, across)",
    ),
    (
        "village",
        "round the first child (the square), biggest first, a street to the gate, a lane to each door",
    ),
    (
        "room",
        "at named spots: `at=\"wall\"`, \"corner\", ... (below)",
    ),
    ("stack", "on top of each other, centred"),
    (
        "contents",
        "not at all: the children join the parent's layout",
    ),
    ("grid", "on a grid (`spacing`, `jitter` on the `<group>`)"),
    ("scatter", "at random, with room between them"),
    (
        "overlay",
        "a build's markup group: each child gets the build's whole space, avoiding what earlier ones placed",
    ),
];

/// The named spots, per kind of parent: (where, layout constant, what they are).
fn spot_lists() -> [(&'static str, &'static [crate::layout::spots::Spot]); 4] {
    use crate::layout::spots::{LANDFORM, MIDDLE, ROOM, ROUTE};
    [
        ("in an area (route)", &ROUTE),
        ("in a room layout", &ROOM),
        ("on a hill or mountain", &LANDFORM),
        ("anywhere else", &MIDDLE),
    ]
}

fn layout_words(prelude: &str) -> Section {
    let (ast, _) = crate::syntax::parse_source(FileId(0), prelude);
    let natives: Vec<String> = ast
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Native(n) if n.what == ast::NativeKind::Component => Some(n.name.text()),
            _ => None,
        })
        .collect();
    let mut entries = vec![Entry {
        name: "layout".into(),
        text: comment(
            "layout=\"...\" is a param of <group> (a `Layout`, `contents` if left out) and <area> (an\n\
             `AreaLayout`: `route` or `village`); a component may take one and pass it on. Other elements\n\
             arrange their children themselves: <map> along its route, <building> and <wing> by the\n\
             building generator, <floor> and <roof> into rooms by `weight`, <room> at its spots, the\n\
             rest in rows.",
            "",
        )
        .trim_end()
        .to_string(),
        gap: false,
    }];
    for (word, what) in LAYOUTS {
        let defaults: Vec<String> = natives
            .iter()
            .filter(|n| crate::layout::spots::default_layout(n) == word)
            .map(|n| format!("<{n}>"))
            .collect();
        let by = if defaults.is_empty() {
            String::new()
        } else {
            format!(" (default of {})", defaults.join(", "))
        };
        entries.push(Entry {
            name: "layout".into(),
            text: format!("{word:<10} // {what}{by}"),
            gap: false,
        });
    }
    let mut spots = String::from(
        "at=\"...\": a spot the parent offers, or a `box.mark` of the parent's build:\n",
    );
    for (where_, list) in spot_lists() {
        let names: Vec<&str> = list.iter().filter(|s| s.at).map(|s| s.name).collect();
        let points: Vec<&str> = list
            .iter()
            .filter(|s| !s.at && s.point)
            .map(|s| s.name)
            .collect();
        let mut line = format!("  {where_}: {}", names.join(" "));
        if !points.is_empty() {
            line.push_str(&format!(
                "{}{} (to face)",
                if names.is_empty() { "" } else { "; " },
                points.join(" ")
            ));
        }
        spots.push_str(&line);
        spots.push('\n');
    }
    let mut points: Vec<&str> = Vec::new();
    for (_, list) in spot_lists() {
        for s in list.iter().filter(|s| s.point) {
            if !points.contains(&s.name) {
                points.push(s.name);
            }
        }
    }
    spots.push_str(&format!(
        "facing=\"...\": {}, or a spot to look at: a mark, {}\n\
         side=\"...\": a `Side`; weight={{n}}: a room's share of its floor",
        crate::layout::spots::DIRECTIONS.join(" "),
        points.join(" ")
    ));
    entries.push(Entry {
        name: "at".into(),
        text: comment(&spots, "").trim_end().to_string(),
        gap: true,
    });
    Section {
        title: "Layout words".into(),
        entries,
    }
}

#[cfg(test)]
mod tests;
