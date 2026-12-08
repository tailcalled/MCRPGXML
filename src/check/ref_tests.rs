//! Blueprints and refs (docs/CHECKER.md, "Blueprints and refs"): `T` is markup to place,
//! `ref T` an element in the world, and the checker never takes one for the other.

use super::check_str;

fn errors(src: &str) -> Vec<String> {
    let c = check_str(src);
    c.program
        .diagnostics
        .iter()
        .filter(|d| d.severity == crate::syntax::diag::Severity::Error)
        .map(|d| d.render(&c.program.sources))
        .collect()
}

fn ok(src: &str) {
    let e = errors(src);
    assert!(e.is_empty(), "{}", e.join("\n"));
}

/// Exactly one error, holding each of `parts`.
fn one(src: &str, parts: &[&str]) {
    let e = errors(src);
    assert_eq!(e.len(), 1, "{}", e.join("\n"));
    for p in parts {
        assert!(e[0].contains(p), "missing {p:?} in:\n{}", e[0]);
    }
}

const LAMP: &str = r#"
component lamp(h: int = 3) -> Prop { <group>{% for i in 0..h %}<bell/>{% endfor %}</group>
    pub state lit: bool = false;
    pub fn light() { lit = true; }
}
"#;

/// A map with a lamp `#a`, and `members` after its markup.
fn map(members: &str) -> String {
    format!(
        "{LAMP}component m() {{ <map title=\"m\"><area><lamp id=\"a\" ref=\"b\"/></area></map>\n{members}\n}}"
    )
}

#[test]
fn refs_and_ids_are_elements_in_the_world() {
    ok(&map("fn go(l: ref Prop) { particles(l, \"soul\"); }
fn f() { go(#a); go(b); b.light(); if #a is ref lamp { } }
fn g(xs: [ref Prop]) { for x in xs { go(x); } }"));
}

#[test]
fn an_element_in_the_world_where_markup_is_expected() {
    one(
        &map("fn go(l: Prop) { }\nfn f() { go(#a); }"),
        &[
            "`#a` is an element in the world (`ref Prop (<lamp>)`); only markup to place goes here (`Prop`)",
            "is declared `ref Prop`",
        ],
    );
    one(
        &format!(
            "{LAMP}component post(top: Prop) {{ <group>{{top}}</group> }}
component m() {{ <map title=\"m\"><area><lamp id=\"a\"/><post top={{#a}}/></area></map> }}"
        ),
        &["`#a` is an element in the world", "only markup to place"],
    );
}

#[test]
fn markup_where_an_element_in_the_world_is_expected() {
    one(
        &format!(
            "{LAMP}component post(top: Prop) {{ <group>{{top}}</group> fn f() {{ particles(top, \"soul\"); }} }}"
        ),
        &[
            "`top` is markup to place (`Prop`), but an element in the world is expected here (`ref Element`)",
            "a `ref`, an `#id`, `x.children`, `T.all`",
        ],
    );
    let e = errors(&map("fn f() { particles(<lamp/>, \"soul\"); }"));
    assert_eq!(e.len(), 1, "{}", e.join("\n"));
    assert!(e[0].contains("is markup to place"), "{}", e[0]);
}

#[test]
fn only_markup_can_be_placed() {
    one(
        &format!(
            "{LAMP}component m() {{ <map title=\"m\"><area><lamp ref=\"b\"/>{{b}}</area></map> }}"
        ),
        &[
            "`b` is an element in the world",
            "only markup can be placed",
        ],
    );
}

#[test]
fn markup_has_no_members() {
    for (member, call) in [
        ("lit", "top.lit"),
        ("h", "top.h > 1"),
        ("tag", "top.tag == \"x\""),
    ] {
        one(
            &format!(
                "{LAMP}component post(top: Prop) {{ <group>{{% if top is lamp && {call} %}}{{top}}{{% endif %}}</group> }}"
            ),
            &[
                &format!("`top` is markup to place (`Prop (<lamp>)`), so it has no `{member}` yet"),
                "give the element it is placed as a `ref`",
            ],
        );
    }
}

#[test]
fn an_element_s_params_are_not_members() {
    one(
        &map("fn f() { if #a.h > 1 { } }"),
        &["has no member `h`", "expose it: `pub let h: T = h;`"],
    );
}

#[test]
fn looping_over_markup_in_the_game_or_a_build_is_an_error() {
    let comp = |members: &str| {
        format!(
            "{LAMP}component row(children: [Prop] = []) -> Prop {{ <group ref=\"items\">{{children}}</group>\n{members}\n}}"
        )
    };
    for (members, ctx) in [
        (
            "on start { for x in children { x.locked = true; } }",
            "a handler",
        ),
        ("for x in children { when x.lit { } }", "a `when` block"),
        (
            "fn build(box: Box) { for x in children { if x is ref lamp { } } }",
            "a `build`",
        ),
    ] {
        one(
            &comp(members),
            &[
                &format!(
                    "`children` is markup to place (`[Prop]`), but {ctx} works on elements in the world"
                ),
                "`<group ref=\"items\">{children}</group>`, then `for x in items.children`",
                "or put the `ref` on the component's root",
            ],
        );
    }
    ok(&comp(
        "on start { for x in items.children { x.locked = true; } }
for x in items.children { when x is ref lamp && x.lit { } }
fn build(box: Box) { for x in items.children { if x is ref lamp { } } }",
    ));
}

/// `x.children` knows what the element holds: the markup params placed in it, through
/// templates, and the elements written there.
#[test]
fn children_are_typed_by_what_the_element_holds() {
    let comp = |extra: &str| {
        format!(
            "component step() {{ <record/> pub state on_: bool = false; }}
component prize() {{ <record/> pub fn grant() {{ }} }}
component job(children: [step]) {{ <record ref=\"parts\">{{children}}{extra}</record>
    fn f() {{ for s in parts.children {{ if s.on_ {{ }} }} }} }}"
        )
    };
    ok(&comp(""));
    ok(&comp("{% if chance(0.5) %}<step/>{% endif %}"));
    one(
        &comp("<prize/>"),
        &["`ref step | ref prize` has no member `on_`"],
    );
}

#[test]
fn is_and_is_ref_test_their_own() {
    one(
        &map("fn f() { if #a is lamp { } }"),
        &[
            "`#a` is an element in the world",
            "test it with `#a is ref lamp`",
        ],
    );
    let post = |body: &str| format!("{LAMP}component post(top: Prop) {{ {body} }}");
    ok(&post("<group>{% if top is lamp %}{top}{% endif %}</group>"));
    one(
        &post("<group>{% if top is ref lamp %}{top}{% endif %}</group>"),
        &["`top` is markup to place", "test it with `top is lamp`"],
    );
    one(
        &post("<group>{top}</group> on start { if top is lamp { } }"),
        &[
            "tests markup, which is decided when the map is compiled, but a handler runs in the game",
        ],
    );
    // Narrowing: the members of the component, after the test only.
    ok(&map(
        "fn f(x: ref Prop) { if x is ref lamp && !x.lit { x.light(); } }",
    ));
}

/// A type may hold both (user, 2026-12-03): what it is used for says which is meant.
#[test]
fn a_type_may_hold_markup_and_refs() {
    // Passed on to a built-in that takes both, by a function that takes both.
    ok(
        "component c() { <record ref=\"prizes\"><item:emerald ref=\"gem\"/></record>
fn grant(x: Item | ref Item) { party.give(x); }
fn f() { grant(gem); grant(<emerald/>); } }",
    );
    // A mixed list: each is tested, then placed or read.
    let row = |body: &str, members: &str| {
        format!(
            "{LAMP}component row(xs: [Prop | ref Prop], one: Prop | ref Prop) {{ <group>{body}</group> {members} }}
component m() {{ <map title=\"m\"><area><lamp id=\"a\"/><row xs={{[<lamp/>, #a]}} one={{#a}}/></area></map> }}"
        )
    };
    ok(&row(
        "{% for x in xs %}{% if x is Prop %}{x}{% endif %}{% endfor %}",
        "fn g(p: ref Prop) { } fn f() { if one is ref lamp && !one.lit { g(one); one.light(); } }",
    ));
    // Untested, it is neither placed, read nor passed on as one of them.
    one(
        &row("{one}", ""),
        &[
            "`one` may be an element in the world (`Prop | ref Prop`); only markup can be placed",
            "`{% if one is Prop %}{one}{% endif %}`",
        ],
    );
    one(
        &row("{xs}", ""),
        &[
            "only markup can be placed",
            "{% for y in xs %}{% if y is Prop %}{y}",
        ],
    );
    one(
        &row("", "fn f() { one.locked = true; }"),
        &[
            "`one` may be markup to place (`Prop | ref Prop`), which has no `locked`",
            "`if one is ref Prop { ... }`",
        ],
    );
    one(
        &row("", "fn g(p: ref Prop) { } fn f() { g(one); }"),
        &[
            "`one` may be markup to place or an element in the world",
            "only an element in the world goes here (`ref Prop`)",
            "`one is ref Prop`",
        ],
    );
}

/// `ref Prop | Entity` where `ref Prop | ref Entity` was meant: found where it is used.
#[test]
fn ref_goes_with_one_name() {
    let src = |t: &str, arg: &str| {
        format!(
            "{LAMP}component m() {{ <map title=\"m\"><area><lamp id=\"a\"/><zombie id=\"z\"/></area></map>
fn go(l: {t}) {{ }} fn f() {{ go({arg}); }} }}"
        )
    };
    ok(&src("ref Prop | Entity", "#a"));
    for (t, arg, found, meant) in [
        (
            "ref Prop | Entity",
            "#z",
            "`#z` is an element in the world (`ref Entity",
            "ref Prop | ref Entity",
        ),
        (
            "[ref Prop | Entity]",
            "[#a, #z]",
            "`#z` is an element in the world (`ref Entity",
            "ref Prop | ref Entity",
        ),
        ("Prop | ref Entity", "<zombie/>", "", "Prop | Entity"),
    ] {
        one(
            &src(t, arg),
            &[
                found,
                &format!("`ref` goes with one name; did you mean `{meant}`?"),
            ],
        );
    }
    // A handler's element.
    one(
        "component m() { <map title=\"m\"><area><zombie on:talk={go}/></area></map> fn go(l: ref Prop | Entity) { } }",
        &[
            "handler `go` doesn't fit",
            "declare `l: ref Prop | ref Entity`",
        ],
    );
    ok(
        "component c(xs: [ref Prop | ref Entity]) { <record/> fn f() { for x in xs { particles(x, \"soul\"); } } }",
    );
}

#[test]
fn ref_goes_before_an_element_type() {
    one(
        "component c() { <record/> fn f(x: ref int) { } }",
        &["`ref` goes before an element type, found `int`"],
    );
    one(
        "component c() { <record/> fn f(x: ref ref Prop) { } }",
        &["`ref ref` is one `ref`"],
    );
    one(
        "component c() -> ref Prop { fn build(box: Box) { } }",
        &["`-> ref Prop` is not an element kind"],
    );
}

#[test]
fn a_handler_s_element_is_in_the_world() {
    let m = |t: &str| {
        format!(
            "component m() {{ <map title=\"m\"><area><block:lever on:use={{go}}/></area></map> fn go(l: {t}) {{ }} }}"
        )
    };
    ok(&m("ref Prop"));
    one(
        &m("Prop"),
        &["handler `go` doesn't fit", "declare `l: ref Prop`"],
    );
}
