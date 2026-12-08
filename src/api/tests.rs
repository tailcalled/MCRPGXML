use super::*;
use std::sync::OnceLock;

/// The library as this checkout has it (std/ from disk), loaded once.
fn lib() -> &'static Library {
    static LIB: OnceLock<Library> = OnceLock::new();
    LIB.get_or_init(|| Library::load().expect("std/ is readable"))
}

fn all() -> String {
    render(lib(), &Options::default())
}

/// Every entry of both parts: (part, chapter title, entry).
fn entries(lib: &Library) -> Vec<(Part, String, &'static str, String, String)> {
    let mut out = Vec::new();
    for part in [Part::Maps, Part::Components] {
        for ch in chapters(lib, part) {
            for s in ch.sections {
                for e in s.entries {
                    out.push((part, ch.title.clone(), "", e.name, e.text));
                }
            }
        }
    }
    out
}

fn names(lib: &Library) -> Vec<String> {
    entries(lib).into_iter().map(|e| e.3).collect()
}

/// The name of every declaration a file makes (no imports, no tests).
fn declared(text: &str) -> Vec<String> {
    let (ast, diags) = crate::syntax::parse_source(FileId(0), text);
    assert!(diags.is_empty(), "{diags:?}");
    ast.items
        .iter()
        .filter_map(|i| match i {
            Item::Import(_) | Item::Test(_) => None,
            Item::Component(c) => Some(c.name.name.clone()),
            Item::Property(p) => Some(p.name.text()),
            Item::Style(s) => Some(s.name.name.clone()),
            Item::Enum(e) => Some(e.name.name.clone()),
            Item::Native(n) => Some(n.name.text()),
        })
        .collect()
}

#[test]
fn the_output_is_deterministic() {
    let a = all();
    let again = Library::load().unwrap();
    assert_eq!(a, render(&again, &Options::default()));
    // The files in another order give the same output.
    let mut files = lib().std_files.clone();
    files.reverse();
    let shuffled = Library::new(lib().prelude.clone(), files);
    assert_eq!(a, render(&shuffled, &Options::default()));
}

#[test]
fn every_std_file_has_its_chapter() {
    let out = all();
    assert!(!lib().std_files.is_empty());
    for (name, _) in &lib().std_files {
        assert!(
            out.contains(&format!("// ======== import \"std/{name}\"; ========")),
            "std/{name} is missing"
        );
    }
}

#[test]
fn every_declaration_of_the_prelude_and_std_is_listed() {
    let listed = names(lib());
    let mut missing = Vec::new();
    for name in declared(&lib().prelude) {
        if !listed.contains(&name) {
            missing.push(format!("prelude: {name}"));
        }
    }
    for (file, text) in &lib().std_files {
        for name in declared(text) {
            if !listed.contains(&name) {
                missing.push(format!("std/{file}: {name}"));
            }
        }
    }
    assert!(missing.is_empty(), "not in `rmlc api`: {missing:?}");
}

/// Every component (native elements, the vanilla signatures, std's) says what it is.
#[test]
fn every_component_has_a_doc_comment() {
    let mut components: Vec<String> = Vec::new();
    let (ast, _) = crate::syntax::parse_source(FileId(0), &lib().prelude);
    for i in &ast.items {
        if let Item::Native(n) = i
            && matches!(
                n.what,
                ast::NativeKind::Component | ast::NativeKind::Vanilla
            )
        {
            components.push(n.name.text());
        }
    }
    for (_, text) in &lib().std_files {
        let (ast, _) = crate::syntax::parse_source(FileId(0), text);
        for i in &ast.items {
            if let Item::Component(c) = i {
                components.push(c.name.name.clone());
            }
        }
    }
    let entries = entries(lib());
    let bare: Vec<&String> = components
        .iter()
        .filter(|c| {
            entries
                .iter()
                .find(|e| &e.3 == *c)
                .is_none_or(|e| !e.4.trim_start().starts_with("//"))
        })
        .collect();
    assert!(
        bare.is_empty(),
        "components without a doc comment: {bare:?}"
    );
}

#[test]
fn the_compilers_tables_are_described() {
    let types: Vec<&str> = VALUE_TYPES.iter().map(|(n, _)| *n).collect();
    assert_eq!(types, crate::check::BUILTIN_TYPE_NAMES);
    let events: Vec<&str> = EVENTS.iter().map(|(n, _)| *n).collect();
    let known: Vec<&str> = crate::check::ELEMENT_EVENTS
        .iter()
        .chain(crate::check::BROADCAST_EVENTS.iter())
        .copied()
        .collect();
    assert_eq!(events, known);
    let (ast, _) = crate::syntax::parse_source(FileId(0), &lib().prelude);
    let mut words: Vec<&str> = Vec::new();
    for name in ["Layout", "AreaLayout"] {
        let layout = ast
            .items
            .iter()
            .find_map(|i| match i {
                Item::Enum(e) if e.name.name == name => Some(e),
                _ => None,
            })
            .expect("the enum in the prelude");
        words.extend(layout.variants.iter().map(|v| v.name.as_str()));
    }
    words.sort();
    words.dedup();
    let mut described: Vec<&str> = LAYOUTS.iter().map(|(n, _)| *n).collect();
    described.sort();
    assert_eq!(described, words);
}

#[test]
fn the_parts_split_builds_from_maps() {
    let part = |name: &str| -> Vec<Part> {
        entries(lib())
            .into_iter()
            .filter(|e| e.3 == name)
            .map(|e| e.0)
            .collect()
    };
    assert_eq!(part("Box.set"), vec![Part::Components]);
    assert_eq!(part("road_bed"), vec![Part::Components]);
    assert_eq!(part("place"), vec![Part::Components]);
    assert_eq!(part("Party.say"), vec![Part::Maps]);
    assert_eq!(part("quest"), vec![Part::Maps]);
    assert_eq!(part("palette.wall"), vec![Part::Maps]);
    let maps = render(
        lib(),
        &Options {
            part: Some(Part::Maps),
            name: None,
        },
    );
    assert!(maps.contains("Part 1") && !maps.contains("Part 2"));
    assert!(!maps.contains("Box.set"));
}

#[test]
fn components_show_their_kind_public_members_and_events() {
    let out = all();
    assert!(out.contains("component well() -> Prop;"), "{out}");
    // A kind from the root element.
    assert!(out.contains("component islet("), "{out}");
    let islet = out
        .lines()
        .skip_while(|l| !l.starts_with("component islet("))
        .nth(1);
    assert!(
        islet.is_some_and(|l| l.contains("-> Landform;")),
        "{islet:?}"
    );
    // Public members with their doc comments; no bodies, no private members.
    assert!(out.contains("    pub fn start();"), "{out}");
    assert!(out.contains("    pub state started: bool = active;"));
    assert!(!out.contains("fn announce_first"));
    assert!(!out.contains("party.say(<text>"));
    assert!(out.contains("// events it sends: on:abandoned, on:done, on:progress, on:started"));
}

#[test]
fn a_name_filter_shows_that_name_and_its_members() {
    let only = |name: &str| {
        render(
            lib(),
            &Options {
                part: None,
                name: Some(name.into()),
            },
        )
    };
    let party = only("Party");
    assert!(
        party.contains("native fn Party.say(line: text);"),
        "{party}"
    );
    assert!(!party.contains("Player.tell"));
    let palette = only("palette");
    assert!(palette.contains("inherit property palette.wall"));
    assert!(
        palette.contains("inherit property palette.gate"),
        "{palette}"
    );
    assert!(only("say").contains("Party.say"));
    assert!(only("talk").contains("on talk"));
    assert!(only("no_such_thing").is_empty());
}

/// The point is a file an LLM loads whole: a guard against it growing by accident.
#[test]
fn the_output_stays_small() {
    let out = all();
    let lines = out.lines().count();
    assert!(lines < 2500, "{lines} lines");
}
