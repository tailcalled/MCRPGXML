//! `<text>` with `{% %}` blocks and runtime hover and click values (LANGUAGE.md §3, "Text";
//! docs/SCRIPT.md, "Text"), compiled and run in the interpreter ([`super::sim`]).

use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};

fn build(src: &str) -> Compiled {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    match compile(&checked, 0) {
        Ok(c) => c,
        Err(d) => panic!(
            "build failed:\n{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        ),
    }
}

fn lines(c: &Compiled) -> Vec<String> {
    c.pack
        .functions()
        .flat_map(|(_, f)| f.lines().to_vec())
        .collect()
}

fn map(members: &str, markup: &str) -> String {
    format!(
        "enum Mood {{ calm, cross }}
component m() {{
    <map title=\"T\"><area length={{20}}><lever on:use={{go}}/>{markup}</area></map>
    {members}
}}"
    )
}

#[test]
fn blocks_inside_runtime_text_are_decided_when_compiled() {
    let c = build(&map(
        "state lit: bool = false;
    fn go() {
        party.say(<text>{% for i in 1..=3 %}<gold>\"{i} \"</gold>{% endfor %}\"go\"</text>);
        party.say(<text>{% if 2 > 1 %}\"yes\"{% else %}\"no\"{% endif %}</text>);
        party.say(<text>\"Lamp: \"{% if lit %}<green>\"lit\"</green>{% else %}\"dark\"{% endif %}</text>);
        party.say(<text>{% pick %}\"one\"{% or %}\"two\"{% or %}\"three\"{% endpick %}</text>);
        lit = true;
        party.say(<text>\"Lamp: \"{% if lit %}<green>\"lit\"</green>{% else %}\"dark\"{% endif %}</text>);
    }",
        "",
    ));
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    let go = c.report.handlers.iter().find(|h| h.event == "use").unwrap();
    s.call(&go.function.to_string(), Some(0));
    let said = s.said();
    assert_eq!(said[0], "alex: 1 2 3 go");
    assert_eq!(said[1], "alex: yes");
    assert_eq!(said[2], "alex: Lamp: dark");
    assert!(
        ["alex: one", "alex: two", "alex: three"].contains(&said[3].as_str()),
        "{said:?}"
    );
    assert_eq!(said[4], "alex: Lamp: lit");
    // The `for` is unrolled into styled parts; the runtime `if` is a case per branch.
    let ls = lines(&c);
    assert!(
        ls.iter()
            .any(|l| l.contains("{\"text\":\"1 \",\"color\":\"gold\"}")),
        "{ls:#?}"
    );
    assert!(
        ls.iter().any(|l| l.contains("matches 1 run tellraw")
            && l.contains("{\"text\":\"lit\",\"color\":\"green\"}")),
        "{ls:#?}"
    );
    // The pick is drawn once, when compiled: the same build gives the same line.
    let again = build(&map(
        "state lit: bool = false;
    fn go() {
        party.say(<text>{% for i in 1..=3 %}<gold>\"{i} \"</gold>{% endfor %}\"go\"</text>);
        party.say(<text>{% if 2 > 1 %}\"yes\"{% else %}\"no\"{% endif %}</text>);
        party.say(<text>\"Lamp: \"{% if lit %}<green>\"lit\"</green>{% else %}\"dark\"{% endif %}</text>);
        party.say(<text>{% pick %}\"one\"{% or %}\"two\"{% or %}\"three\"{% endpick %}</text>);
        lit = true;
        party.say(<text>\"Lamp: \"{% if lit %}<green>\"lit\"</green>{% else %}\"dark\"{% endif %}</text>);
    }",
        "",
    ));
    assert_eq!(lines(&again), ls);
}

#[test]
fn blocks_inside_markup_text_are_expanded_before_the_text_is_built() {
    let c = build(&map(
        "fn go() { }",
        "<chest><emerald name={<text>{% for i in 0..2 %}<gold>\"*\"</gold>{% endfor %}\"Gem\"</text>}>
            <lore><text>{% if 1 > 2 %}\"never\"{% else %}\"Shiny.\"{% endif %}</text></lore>
        </emerald></chest>",
    ));
    let stack = c
        .world
        .chunks()
        .flat_map(|(_, ch)| ch.block_entities().values())
        .find_map(|b| match b {
            crate::world::BlockEntity::Container { items, .. } => Some(items[0].1.clone()),
            _ => None,
        })
        .expect("a chest");
    assert_eq!(stack.name_plain().as_deref(), Some("**Gem"));
    assert_eq!(crate::syntax::rich::plain(&stack.lore[0]), "Shiny.");
}

#[test]
fn a_hover_text_shows_runtime_values_and_a_click_splits_by_case() {
    let c = build(&map(
        "state n: int = 3;
    state open: bool = false;
    state mood: Mood = Mood.calm;
    fn go() {
        party.say(<text><hover text={<text>\"Lamps: \"<gold>\"{n}\"</gold></text>}>\"[?]\"</hover></text>);
        party.say(<text><click run=\"/trigger door set {open}\">\"Door\"</click></text>);
        party.say(<text><click suggest=\"{mood}\"><b>\"Mood\"</b></click></text>);
    }",
        "",
    ));
    let ls = lines(&c);
    // The hover holds a whole text component with the score in it.
    let hover = "tellraw @a [\"\",{\"text\":\"[?]\",\"hover_event\":{\"action\":\"show_text\",\"value\":[\"\",\"Lamps: \",{\"score\":{\"name\":\"#m.n\",\"objective\":\"m.state\"},\"color\":\"gold\"}]}}]";
    assert!(ls.iter().any(|l| l == hover), "{ls:#?}");
    // A click with a bool: one command per value, under its condition.
    for (v, cmd) in [("0", "false"), ("1", "true")] {
        assert!(
            ls.iter().any(
                |l| l.contains(&format!("#m.open m.state matches {v} run tellraw"))
                    && l.contains(&format!("\"command\":\"/trigger door set {cmd}\""))
            ),
            "{ls:#?}"
        );
    }
    // An enum: one per variant, styles kept.
    assert!(
        ls.iter().any(|l| l.contains("\"bold\":true")
            && l.contains(
                "\"click_event\":{\"action\":\"suggest_command\",\"command\":\"cross\"}"
            )),
        "{ls:#?}"
    );
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    let go = c.report.handlers.iter().find(|h| h.event == "use").unwrap();
    s.call(&go.function.to_string(), Some(0));
    // One line each (the right case ran).
    assert_eq!(s.said(), vec!["alex: [?]", "alex: Door", "alex: Mood"]);
}

#[test]
fn a_runtime_hover_in_a_text_param_reaches_chat() {
    let c = build(
        "component sign_line(children: text) {
    <record/>
    pub let line: text = children;
}
component m() {
    <map title=\"T\"><area length={20}><lever on:use={go}/>
        <sign_line ref=\"l\"><text><hover text=\"{lit}\">\"Lamp\"</hover></text></sign_line>
    </area></map>
    state lit: bool = false;
    fn go() { party.say(l.line); }
}",
    );
    let ls = lines(&c);
    for v in ["false", "true"] {
        assert!(
            ls.iter().any(|l| l.contains(&format!(
                "\"hover_event\":{{\"action\":\"show_text\",\"value\":\"{v}\"}}"
            ))),
            "{ls:#?}"
        );
    }
}

/// A text param that starts with a runtime number is a text: its parts follow one another
/// (two numbers aren't added up), styled, in a `{% for %}` or as a hover alike.
#[test]
fn a_text_param_may_start_with_a_number() {
    let lines_of = [
        (r#""{n} apples""#, "3 apples"),
        (r#""{n}{n}""#, "33"),
        (r#""{n}""#, "3"),
        (r#"{<text>{n}{n}" pears"</text>}"#, "33 pears"),
        (r#"{<text><b>"{n} "</b>{n}</text>}"#, "3 3"),
        (r#"{<text>{% for i in 0..2 %}{n}{% endfor %}</text>}"#, "33"),
        (
            r#"{<text><hover text="{n} in all">"plums"</hover></text>}"#,
            "plums",
        ),
    ];
    let notes: String = lines_of
        .iter()
        .map(|(l, _)| format!("<note line={l}/>"))
        .collect();
    let c = build(&format!(
        "component note(line: text) {{
    <record/>
    pub fn read() {{ party.say(line); }}
}}
component m() {{
    <map title=\"T\"><area length={{20}}><lever on:use={{go}}/>{notes}</area></map>
    state n: int = 3;
    fn go() {{ for x in note.all {{ x.read(); }} }}
}}"
    ));
    assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    let go = c.report.handlers.iter().find(|h| h.event == "use").unwrap();
    s.call(&go.function.to_string(), Some(0));
    let want: Vec<String> = lines_of.iter().map(|(_, w)| format!("alex: {w}")).collect();
    assert_eq!(s.said(), want);
}
