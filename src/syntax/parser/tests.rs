//! Parser tests: precedence, interpolation, statement forms, markup, and error recovery.

use super::super::ast::*;
use super::super::diag::Diagnostic;
use super::super::source::FileId;
use super::super::{lexer, parse_source};
use super::Parser;

fn expr_with_diags(src: &str) -> (String, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let toks = lexer::lex(FileId(0), src, &mut diags);
    let mut next_id = 0;
    let mut p = Parser {
        toks: &toks,
        pos: 0,
        diags: &mut diags,
        next_id: &mut next_id,
        open_tags: Vec::new(),
    };
    let e = p.expr();
    let rest_ok = p.at_eof();
    let s = match e {
        Ok(e) if rest_ok => e.sexpr(),
        Ok(e) => format!("{} <trailing>", e.sexpr()),
        Err(_) => "<err>".into(),
    };
    (s, diags)
}

fn expr(src: &str) -> String {
    let (s, d) = expr_with_diags(src);
    assert!(d.is_empty(), "{src}: {d:?}");
    s
}

fn parse_ok(src: &str) -> File {
    let (f, d) = parse_source(FileId(0), src);
    assert!(d.is_empty(), "unexpected diagnostics: {d:#?}");
    f
}

fn errors(src: &str) -> Vec<String> {
    let (_, d) = parse_source(FileId(0), src);
    d.into_iter().map(|d| d.message).collect()
}

/// The statements of the first function of the first component.
fn fn_body(src: &str) -> Vec<Stmt> {
    let mut f = parse_ok(src);
    let Item::Component(c) = f.items.remove(0) else {
        panic!("not a component")
    };
    for m in c.members {
        if let Member::Fn(f) = m {
            return f.body.stmts;
        }
    }
    panic!("no fn");
}

#[test]
fn random_range_binds_tighter_than_mul() {
    assert_eq!(expr("2 * 3~5"), "(* 2 (~ 3 5))");
    assert_eq!(expr("(8~15) * 1s"), "(* (~ 8 15) 1s)");
    assert_eq!(expr("-3~5"), "(~ (neg 3) 5)");
}

#[test]
fn choice_binds_loosest() {
    assert_eq!(
        expr(r#""oak" | "birch" | "x""#),
        r#"(| (str "oak") (str "birch") (str "x"))"#
    );
    assert_eq!(expr("a || b | c && d"), "(| (|| a b) (&& c d))");
    assert_eq!(expr("0..2 | 3..5"), "(| (.. 0 2) (.. 3 5))");
    assert_eq!(expr("1 + 2 | 3~4"), "(| (+ 1 2) (~ 3 4))");
}

#[test]
fn range_is_looser_than_arithmetic() {
    assert_eq!(expr("0..2~4"), "(.. 0 (~ 2 4))");
    assert_eq!(expr("0..4~6"), "(.. 0 (~ 4 6))");
    assert_eq!(
        expr("-width / 2 ..= width / 2"),
        "(..= (/ (neg width) 2) (/ width 2))"
    );
    assert_eq!(expr("1..height"), "(.. 1 height)");
}

#[test]
fn arithmetic_comparison_logic() {
    assert_eq!(expr("1 + 2 * 3 - 4"), "(- (+ 1 (* 2 3)) 4)");
    assert_eq!(
        expr("phase == 1 && boss.health < 160"),
        "(&& (== phase 1) (< (. boss health) 160))"
    );
    assert_eq!(expr("!a || b"), "(|| (! a) b)");
    assert_eq!(expr("0.3 + gloom * 0.4"), "(+ 0.3 (* gloom 0.4))");
}

#[test]
fn optional_chains_conditional_arguments_and_fallbacks() {
    // `?` is postfix, as tight as `.` and calls.
    assert_eq!(
        expr("by?.effect(\"slowness\")"),
        "(call (. (? by) effect) (str \"slowness\"))"
    );
    assert_eq!(
        expr("by?.room.lock_doors()"),
        "(call (. (. (? by) room) lock_doors))"
    );
    assert_eq!(expr("heal(by?, 4)"), "(call heal (? by) 4)");
    assert_eq!(expr("f(amount: x?)"), "(call f amount=(? x))");
    assert_eq!(expr("a.b?.c"), "(. (? (. a b)) c)");
    // `??` sits between comparisons and `+`, and groups to the right.
    assert_eq!(expr("by.health ?? 0"), "(?? (. by health) 0)");
    assert_eq!(expr("x ?? 0 + 1"), "(?? x (+ 0 1))");
    assert_eq!(expr("x ?? 0 > 3"), "(> (?? x 0) 3)");
    assert_eq!(expr("a ?? b ?? c"), "(?? a (?? b c))");
    assert_eq!(expr("x ?? 1 | 2"), "(| (?? x 1) 2)");
    assert_eq!(expr("ok && x ?? true"), "(&& ok (?? x true))");
    assert_eq!(expr("-x ?? 2 * y"), "(?? (neg x) (* 2 y))");
    // Without spaces `??` is still one token.
    assert_eq!(expr("x??0"), "(?? x 0)");
}

#[test]
fn optional_types_still_parse_with_question_marks() {
    let f = parse_ok("component c(a: int? = none, b: Entity?? = none) { }");
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    assert!(matches!(&c.params[0].ty.kind, TypeKind::Optional(_)));
    let TypeKind::Optional(inner) = &c.params[1].ty.kind else {
        panic!()
    };
    assert!(
        matches!(&inner.kind, TypeKind::Optional(_)),
        "`??` in a type is two `?`s"
    );
}

#[test]
fn chained_comparison_and_range_are_errors() {
    let (_, d) = expr_with_diags("a < b < c");
    assert!(d[0].message.contains("comparisons can't be chained"));
    let (_, d) = expr_with_diags("1..2..3");
    assert!(d[0].message.contains("ranges can't be chained"));
}

#[test]
fn postfix_calls_members_and_named_args() {
    assert_eq!(
        expr("party.near(boss, 24).effect(\"darkness\", duration: 6s)"),
        "(call (. (call (. party near) boss 24) effect) (str \"darkness\") duration=6s)"
    );
    assert_eq!(
        expr("#the_road_dark.lantern.done"),
        "(. (. #the_road_dark lantern) done)"
    );
    assert_eq!(
        expr("sim.entities(name: \"Murk Shade\").len() == 3"),
        "(== (call (. (call (. sim entities) name=(str \"Murk Shade\")) len)) 3)"
    );
}

#[test]
fn colon_in_arguments_is_always_a_named_argument() {
    assert_eq!(expr("f(from:here)"), "(call f from=here)");
    assert_eq!(expr("f(from: here)"), "(call f from=here)");
    assert_eq!(expr("f(from :here)"), "(call f from=here)");
    assert_eq!(expr("f(a, from:here.x)"), "(call f a from=(. here x))");
}

#[test]
fn alias_qualified_names_are_members() {
    // The checker decides whether `lamp` is an import alias (LANGUAGE.md §7).
    assert_eq!(expr("lamp.hollowmere"), "(. lamp hollowmere)");
}

#[test]
fn colon_qualified_name_in_expression_says_use_a_dot() {
    let (s, d) = expr_with_diags("lamp:hollowmere");
    assert_eq!(s, "(. lamp hollowmere)");
    assert_eq!(d.len(), 1);
    assert!(d[0].message.contains("uses `:` in an expression"));
    assert!(d[0].notes.iter().any(|n| n.contains("`lamp.hollowmere`")));
}

#[test]
fn dialogue_speaker_ignores_spacing() {
    let stmts = fn_body(r#"component c() { fn f() { mira:"hi"; mira : "ho"; } }"#);
    assert_eq!(stmts.len(), 2);
    assert!(
        stmts
            .iter()
            .all(|s| matches!(&s.kind, StmtKind::Say { .. }))
    );
}

fn first_element(src: &str) -> (Element, Vec<Diagnostic>) {
    let (mut f, d) = parse_source(FileId(0), src);
    let Item::Component(c) = f.items.remove(0) else {
        panic!("not a component")
    };
    let Some(Node::Element(el)) = c.markup else {
        panic!("no element root")
    };
    (el, d)
}

#[test]
fn registry_prefixed_tags() {
    for (src, reg, id) in [
        ("<item:armor_stand/>", Registry::Item, "armor_stand"),
        ("<block:chest></block:chest>", Registry::Block, "chest"),
        ("<entity : armor_stand/>", Registry::Entity, "armor_stand"),
    ] {
        let (el, d) = first_element(&format!("component c() {{ {src} }}"));
        assert!(d.is_empty(), "{src}: {d:?}");
        assert_eq!(el.name.registry.as_ref().map(|r| r.registry), Some(reg));
        assert_eq!(el.name.path.text(), id);
        assert_eq!(el.name.text(), format!("{}:{id}", reg.prefix()));
    }
}

#[test]
fn dotted_tags_keep_their_segments() {
    let (el, d) = first_element("component c() { <lamp.wayshrine><x/></lamp.wayshrine> }");
    assert!(d.is_empty(), "{d:?}");
    assert!(el.name.registry.is_none());
    let parts: Vec<&str> = el.name.path.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(parts, ["lamp", "wayshrine"]);
    assert_eq!(el.children.len(), 1);
    let (el, _) = first_element("component c() { <chest/> }");
    assert_eq!(el.name.path.parts.len(), 1);
}

#[test]
fn colon_alias_tag_says_use_a_dot() {
    let (el, d) = first_element(r#"component c() { <lamp:wayshrine>"x"</lamp:wayshrine> }"#);
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0].message, "`lamp:` is not a registry prefix");
    assert!(d[0].notes.iter().any(|n| n.contains("<lamp.wayshrine/>")));
    // Recovered as the dotted name it now means.
    assert!(el.name.registry.is_none());
    assert_eq!(el.name.path.text(), "lamp.wayshrine");
    assert_eq!(el.children.len(), 1);
}

#[test]
fn registry_id_is_one_word() {
    let (_, d) = first_element("component c() { <item:a.b/> }");
    assert_eq!(d.len(), 1);
    assert!(d[0].message.contains("is not a vanilla id"));
}

#[test]
fn mismatched_dotted_closing_tag() {
    let errs = errors("component c() { <lamp.a></lamp.b> }");
    assert_eq!(errs, ["closing tag </lamp.b> doesn't match <lamp.a>"]);
}

#[test]
fn positional_after_named_is_an_error() {
    let (_, d) = expr_with_diags("f(a: 1, 2)");
    assert_eq!(d.len(), 1);
    assert!(
        d[0].message
            .contains("positional argument after a named one")
    );
}

#[test]
fn literals_lists_if_and_elements() {
    assert_eq!(
        expr("[\"white\", 7x7, 2s, 10t, none, true,]"),
        "[(str \"white\") 7x7 2s 10t none true]"
    );
    assert_eq!(
        expr("if phase == 3 { 8s } else { 15s }"),
        "(if (== phase 3) 8s 15s)"
    );
    assert_eq!(
        expr("if a { 1 } else if b { 2 } else { 3 }"),
        "(if a 1 (if b 2 3))"
    );
    assert_eq!(
        expr("spawn_near(boss, <murk_shade count={phase}/>)"),
        "(call spawn_near boss <murk_shade>)"
    );
    let (_, d) = expr_with_diags("if a { 1 }");
    assert!(d[0].message.contains("expected `else`"));
}

#[test]
fn string_interpolation_keeps_parts() {
    assert_eq!(
        expr(r#""{lamps_lit} of 4 lamps""#),
        r#"(str "" {lamps_lit} " of 4 lamps")"#
    );
    assert_eq!(
        expr(r#""SLUICE {valve + 1}!""#),
        r#"(str "SLUICE " {(+ valve 1)} "!")"#
    );
    assert_eq!(expr(r#""a \{b\}""#), r#"(str "a {b}")"#);
    assert_eq!(expr(r#"r"raw {x}""#), r#"(str "raw {x}")"#);
    let (_, d) = expr_with_diags(r#""bad {1 +}""#);
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].message.contains("expected an expression"));
}

#[test]
fn dialogue_lines_vs_other_statements() {
    let stmts = fn_body(
        r#"component c() {
            fn f() {
                mira: "Hello.";
                #bram: "Huh.";
                "Oswin's Echo": "Apprentices.";
                party.say("x");
                x = 1;
                lamps_lit += 1;
                boss.wake();
                let p = sim.join();
                emit ending(Ending.bell);
                emit lit;
                fork summoning();
                wait 3s;
                wait until done;
                return;
            }
        }"#,
    );
    let kinds: Vec<&str> = stmts
        .iter()
        .map(|s| match &s.kind {
            StmtKind::Say {
                speaker: Speaker::Ref(_),
                ..
            } => "say-ref",
            StmtKind::Say {
                speaker: Speaker::Id(_),
                ..
            } => "say-id",
            StmtKind::Say {
                speaker: Speaker::Name(_),
                ..
            } => "say-name",
            StmtKind::Expr(_) => "expr",
            StmtKind::Assign {
                op: AssignOp::Set, ..
            } => "set",
            StmtKind::Assign {
                op: AssignOp::Add, ..
            } => "add",
            StmtKind::Let { .. } => "let",
            StmtKind::Emit { args: Some(_), .. } => "emit-args",
            StmtKind::Emit { args: None, .. } => "emit",
            StmtKind::Fork(_) => "fork",
            StmtKind::Wait(_) => "wait",
            StmtKind::WaitUntil(_) => "wait-until",
            StmtKind::Return(None) => "return",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "say-ref",
            "say-id",
            "say-name",
            "expr",
            "set",
            "add",
            "expr",
            "let",
            "emit-args",
            "emit",
            "fork",
            "wait",
            "wait-until",
            "return"
        ]
    );
}

#[test]
fn choose_options_with_conditions_and_single_statements() {
    let stmts = fn_body(
        r#"component c() {
            fn f() {
                choose {
                    "A" => { mira: "a"; offer(); },
                    "B" if party.has(fen_glass) => party.say("b"),
                    "C" => {},
                }
            }
        }"#,
    );
    let StmtKind::Choose(opts) = &stmts[0].kind else {
        panic!()
    };
    assert_eq!(opts.len(), 3);
    assert_eq!(opts[0].body.stmts.len(), 2);
    assert!(opts[1].cond.is_some());
    assert_eq!(opts[1].body.stmts.len(), 1);
    assert!(opts[2].body.stmts.is_empty());
}

#[test]
fn control_flow_statements() {
    let stmts = fn_body(
        r#"component c() {
            fn f() {
                if a { x(); } else if b { y(); } else { z(); }
                for k in 0..3 { wait 2s; }
                while boss.alive { wait if phase == 3 { 8s } else { 15s }; }
                cutscene { parallel { #bram.walk_to(#square); #mira: "x"; } }
            }
        }"#,
    );
    assert!(
        matches!(&stmts[0].kind, StmtKind::If { branches, else_body: Some(_) } if branches.len() == 2)
    );
    assert!(matches!(&stmts[1].kind, StmtKind::For { .. }));
    assert!(matches!(&stmts[2].kind, StmtKind::While { .. }));
    let StmtKind::Cutscene(b) = &stmts[3].kind else {
        panic!()
    };
    assert!(matches!(&b.stmts[0].kind, StmtKind::Parallel(p) if p.stmts.len() == 2));
}

#[test]
fn declarations() {
    let f = parse_ok(
        r#"
        import "lib/lamplight.rml";
        import "x.rml" as lamp;
        inherit property palette.lamp: Block = "lantern";
        enum Ending { beacon, bell, }
        style fen extends lamp.hollowmere { palette.wall: "mud", wear: 0.1, }
        component lamp_column(height: int = 3~5, lit: bool = false,) -> Prop {
            fn build(box: Box) { box.set(0, 0, 0, palette.stone); }
        }
        component v(key: ItemType? = none, children: [Prop | Entity] = []) {
            <chamber size={9x9}/>
            state done: bool = false;
            pub fn turn(wheel: Prop) -> bool { return done; }
            on ending(choice: Ending) { }
            on lit { }
            bubble lit;
        }
        test "a test" {
            <wayshrine ref="shrine"/>
            let p = sim.join();
            assert(!shrine.burning);
        }
        "#,
    );
    assert_eq!(f.items.len(), 8);
    let Item::Import(i) = &f.items[1] else {
        panic!()
    };
    assert_eq!(i.alias.as_ref().unwrap().name, "lamp");
    let Item::Property(p) = &f.items[2] else {
        panic!()
    };
    assert_eq!(p.name.text(), "palette.lamp");
    let Item::Style(s) = &f.items[4] else {
        panic!()
    };
    assert_eq!(s.extends.as_ref().unwrap().text(), "lamp.hollowmere");
    assert_eq!(s.entries.len(), 2);
    let Item::Component(c) = &f.items[5] else {
        panic!()
    };
    assert!(c.kind.is_some() && c.markup.is_none());
    let Item::Component(c) = &f.items[6] else {
        panic!()
    };
    let TypeKind::Optional(inner) = &c.params[0].ty.kind else {
        panic!()
    };
    assert!(matches!(&inner.kind, TypeKind::Named(n) if n.text() == "ItemType"));
    let TypeKind::List(inner) = &c.params[1].ty.kind else {
        panic!()
    };
    assert!(matches!(&inner.kind, TypeKind::Union(alts) if alts.len() == 2));
    assert_eq!(c.members.len(), 5);
    assert!(matches!(&c.members[1], Member::Fn(f) if f.public && f.ret.is_some()));
    let Item::Test(t) = &f.items[7] else { panic!() };
    assert!(t.markup.is_some());
    assert_eq!(t.body.stmts.len(), 2);
}

#[test]
fn policy_prefixes_go_on_functions_and_handlers() {
    let f = parse_ok(
        "component c() {
            exclusive fn a() { }
            pub queued fn b() { }
            restarting on lit { }
            fn d() { }
            concurrent when x { }
            for s in xs { queued when s.y { } when s.z { } }
        }",
    );
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    let pol = |i: usize| match &c.members[i] {
        Member::Fn(f) => f.policy.map(|(p, _)| p),
        Member::On(o) => o.policy.map(|(p, _)| p),
        Member::When(w) => w.policy.map(|(p, _)| p),
        _ => panic!(),
    };
    assert_eq!(pol(0), Some(Policy::Exclusive));
    assert_eq!(pol(1), Some(Policy::Queued));
    assert!(matches!(&c.members[1], Member::Fn(f) if f.public));
    assert_eq!(pol(2), Some(Policy::Restarting));
    assert_eq!(pol(3), None);
    assert_eq!(pol(4), Some(Policy::Concurrent));
    let Member::For(f) = &c.members[5] else {
        panic!()
    };
    let whens: Vec<_> = f.whens.iter().map(|w| w.policy.map(|(p, _)| p)).collect();
    assert_eq!(whens, [Some(Policy::Queued), None]);
    // A policy needs a `fn`, `on` or `when` after it, and the words are reserved.
    let e = errors("component c() { exclusive state x: int = 0; }");
    assert!(
        e.iter()
            .any(|m| m.contains("`fn`, `on` or `when` after `exclusive`")),
        "{e:?}"
    );
    let e = errors("component c() { fn f() { let queued = 1; } }");
    assert!(e.iter().any(|m| m.contains("keyword")), "{e:?}");
}

#[test]
fn a_loop_variable_takes_a_type_before_in() {
    let f = parse_ok(
        "component c() { <area>{% for b: Block in xs %}<a/>{% endfor %}</area>
            fn f() { for b: [int]? in xs { } for i in xs { } } }",
    );
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    let Some(Node::Element(area)) = &c.markup else {
        panic!()
    };
    let Node::For(l) = &area.children[0] else {
        panic!()
    };
    assert_eq!(l.ty.as_ref().map(|t| t.show()).as_deref(), Some("Block"));
    let Member::Fn(g) = &c.members[0] else {
        panic!()
    };
    let tys: Vec<_> = g
        .body
        .stmts
        .iter()
        .map(|s| match &s.kind {
            StmtKind::For { ty, .. } => ty.as_ref().map(|t| t.show()),
            _ => panic!(),
        })
        .collect();
    assert_eq!(tys, [Some("[int]?".to_string()), None]);
    let e = errors("component c() { <area>{% for b in xs: Block %}<a/>{% endfor %}</area> }");
    assert!(!e.is_empty());
    let e = errors("component c() { <area/> fn f() { for b = xs { } } }");
    assert!(
        e.iter().any(|m| m.contains("`in` after the loop variable")),
        "{e:?}"
    );
}

#[test]
fn pick_blocks_parse_with_weights() {
    let f = parse_ok(
        r#"component c() { <area>
            {% pick %}<a/>{% or weight 3 %}<b/>"t"{% for i in 0..2 %}<c/>{% endfor %}{% or %}{% endpick %}
        </area> }"#,
    );
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    let Some(Node::Element(area)) = &c.markup else {
        panic!()
    };
    let Node::Pick(p) = &area.children[0] else {
        panic!("{:?}", area.children[0])
    };
    let shape: Vec<(u32, usize)> = p
        .branches
        .iter()
        .map(|b| (b.weight, b.body.len()))
        .collect();
    assert_eq!(shape, [(1, 1), (3, 3), (1, 0)]);

    for (src, msg) in [
        (
            "{% pick weight 0 %}<a/>{% endpick %}",
            "a pick weight is a positive whole number",
        ),
        (
            "{% pick weight x %}<a/>{% endpick %}",
            "a pick weight is a positive whole number",
        ),
        (
            "{% pick heavy %}<a/>{% endpick %}",
            "`weight N` after `{% pick`",
        ),
        (
            "{% pick %}<a/>{% endif %}",
            "expected `{% endpick %}`, found `{% endif %}`",
        ),
        ("<pick><a/></pick>", "`<pick>` is a template block"),
    ] {
        let errs = errors(&format!("component c() {{ <area>{src}</area> }}"));
        assert_eq!(errs.len(), 1, "{src}: {errs:#?}");
        assert!(errs[0].contains(msg), "{src}: {}", errs[0]);
    }
    let errs = errors("component c() { {% pick %}<a/>{% endpick %} }");
    assert!(
        errs[0].contains("markup root can't be a `{% pick %}`"),
        "{errs:#?}"
    );
}

#[test]
fn markup_elements_attrs_and_templates() {
    let f = parse_ok(
        r#"component c() {
            {% if gloom > 0.5 %}
            <lamp.spawner count={2} on:use={try_light} palette.roof="x" locked label="p. {n}">
                // a comment
                <item:armor_stand slot="head"/>
                "Some text"
                {children}
                {% for i in 0..2~4 %}<flower_pot/>{% endfor %}
                {% if a %}<x/>{% elif b %}<y/>{% else %}<z/>{% endif %}
            </lamp.spawner>
            {% endif %}
        }"#,
    );
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    let Some(Node::If(root)) = &c.markup else {
        panic!()
    };
    let Node::Element(el) = &root.branches[0].1[0] else {
        panic!()
    };
    assert_eq!(el.name.text(), "lamp.spawner");
    let names: Vec<String> = el.attrs.iter().map(|a| a.name.text()).collect();
    assert_eq!(
        names,
        vec!["count", "on:use", "palette.roof", "locked", "label"]
    );
    assert!(matches!(el.attrs[3].value, AttrValue::Flag));
    assert!(matches!(&el.attrs[4].value, AttrValue::Str(s) if s.parts.len() == 2));
    let kinds: Vec<&str> = el
        .children
        .iter()
        .map(|n| match n {
            Node::Element(_) => "el",
            Node::Text(_) => "text",
            Node::Expr(_) => "expr",
            Node::For(_) => "for",
            Node::If(_) => "if",
            Node::Pick(_) => "pick",
        })
        .collect();
    assert_eq!(kinds, vec!["el", "text", "expr", "for", "if"]);
    let Node::If(inner) = &el.children[4] else {
        panic!()
    };
    assert_eq!(inner.branches.len(), 2);
    assert!(inner.else_body.is_some());
}

#[test]
fn node_ids_are_dense_and_unique() {
    let f = parse_ok(r#"component c(a: int = 1~2) { <x b={a + 1}>"t {a}"</x> fn f() { g(a); } }"#);
    let mut ids = Vec::new();
    fn walk_expr(e: &Expr, ids: &mut Vec<u32>) {
        ids.push(e.id.0);
        match &e.kind {
            ExprKind::Binary(_, a, b) => {
                walk_expr(a, ids);
                walk_expr(b, ids);
            }
            ExprKind::Call(c, args) => {
                walk_expr(c, ids);
                for a in args {
                    walk_expr(&a.value, ids);
                }
            }
            ExprKind::Str(s) => {
                for p in &s.parts {
                    if let StrPart::Expr(e) = p {
                        walk_expr(e, ids);
                    }
                }
            }
            _ => {}
        }
    }
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    ids.push(c.id.0);
    for p in &c.params {
        ids.push(p.id.0);
        ids.push(p.ty.id.0);
        walk_expr(p.default.as_ref().unwrap(), &mut ids);
    }
    let Some(Node::Element(el)) = &c.markup else {
        panic!()
    };
    ids.push(el.id.0);
    for a in &el.attrs {
        ids.push(a.id.0);
        if let AttrValue::Expr(e) = &a.value {
            walk_expr(e, &mut ids);
        }
    }
    let Node::Text(t) = &el.children[0] else {
        panic!()
    };
    for p in &t.parts {
        if let StrPart::Expr(e) = p {
            walk_expr(e, &mut ids);
        }
    }
    let Member::Fn(func) = &c.members[0] else {
        panic!()
    };
    ids.push(func.id.0);
    for s in &func.body.stmts {
        ids.push(s.id.0);
        if let StmtKind::Expr(e) = &s.kind {
            walk_expr(e, &mut ids);
        }
    }
    ids.sort();
    let n = ids.len() as u32;
    assert_eq!(ids, (0..n).collect::<Vec<_>>());
    assert_eq!(f.node_count, n);
}

// ---------- error recovery ----------

#[test]
fn several_independent_errors_in_one_run() {
    let errs = errors(
        r#"
        component a() {
            fn f() {
                let x = ;
                mira: "fine";
                y = 2
                z();
            }
            fn g() { return 1 +; }
        }
        component b() {
            <room>
                Hello there
                <bench at=wall/>
            </room>
        }
        style s { wear: 0.1; moss: 0.2 }
        "#,
    );
    assert_eq!(errs.len(), 6, "{errs:#?}");
    assert!(errs[0].starts_with("expected an expression, found `;`"));
    assert!(errs[1].starts_with("expected `;` after the statement, found `z`"));
    assert!(errs[2].starts_with("expected an expression, found `;`"));
    assert!(errs[3].starts_with("unquoted text in markup: found `Hello`"));
    assert!(errs[4].starts_with("unquoted value for attribute `at` on <bench>"));
    assert!(errs[5].starts_with("style entries are separated by `,`"));
}

#[test]
fn unclosed_and_mismatched_tags() {
    // A closing tag that names an outer element closes the unclosed inner one: one error.
    let errs = errors("component a() { <room><bench></room> }");
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert!(errs[0].contains("<bench> is never closed"));

    // Same-name nesting closes innermost first.
    let errs = errors("component a() { <area><area><bench/></area></area> }");
    assert!(errs.is_empty(), "{errs:#?}");

    // A closing tag that matches nothing open is a plain mismatch.
    let errs = errors("component a() { <room><bench></chair></room> }");
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert!(errs[0].contains("closing tag </chair> doesn't match <bench>"));

    let errs = errors("component a() { {% if x %}<a/>{% endfor %} }");
    assert!(errs[0].contains("expected `{% endif %}`"), "{errs:#?}");
}

#[test]
fn missing_brace_does_not_swallow_the_next_component() {
    let (f, d) = parse_source(
        FileId(0),
        "component a() {\n fn f() { x();\n}\ncomponent b() { fn g() { y(); } }\n",
    );
    assert_eq!(d.len(), 1, "{d:#?}");
    assert!(d[0].message.contains("expected `}` to close component `a`"));
    assert_eq!(f.items.len(), 2);
}

#[test]
fn missing_fn_brace_stops_at_next_member() {
    let (f, d) = parse_source(
        FileId(0),
        "component a() {\n fn f() { x();\n fn g() { y(); }\n}\n",
    );
    assert_eq!(d.len(), 1, "{d:#?}");
    assert!(d[0].message.contains("expected `}` to close the block"));
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    assert_eq!(c.members.len(), 2);
}

#[test]
fn test_inside_component_is_reported() {
    let errs = errors("component a() { <x/> test \"t\" { } }");
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("`test` is a top-level declaration"));
}

#[test]
fn second_markup_root_is_reported() {
    let errs = errors("component a() { <x/> <y/> }");
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("exactly one markup root"));
}

#[test]
fn junk_at_top_level() {
    let errs = errors("fn f() { }\ncomponent a() { }");
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert!(errs[0].starts_with("expected a declaration, found `fn`"));
}

#[test]
fn missing_semicolon_at_line_end_keeps_checking_the_next_line() {
    let errs = errors("component a() {\n fn f() {\n  mira: \"hi\"\n  wait 2 seconds;\n }\n}\n");
    assert_eq!(errs.len(), 2, "{errs:#?}");
    assert!(errs[0].contains("expected `;` after the statement, found `wait`"));
    assert!(errs[1].contains("expected `;` after the statement, found `seconds`"));
}

#[test]
fn wrong_template_closer_closes_the_block() {
    let errs = errors("component a() { <r>{% for i in 0..3 %}<b/>{% endif %}</r> }");
    assert_eq!(errs, vec!["expected `{% endfor %}`, found `{% endif %}`"]);
}

#[test]
fn missing_paren_in_params_still_parses_the_body() {
    let errs = errors("component a(x: int = 1 {\n <r><b height=5/></r>\n}\n");
    assert_eq!(errs.len(), 2, "{errs:#?}");
    assert!(errs[0].contains("expected `,` or `)` after the parameter"));
    assert!(errs[1].contains("unquoted value for attribute `height`"));
}

#[test]
fn forgotten_close_tag_closes_at_the_outer_tag() {
    // `</plaza>` closes the unclosed <bench> too, so the members after the markup still parse
    // and their own errors (the missing `;`) are reported instead of a cascade.
    let errs = errors(
        r#"
        component a() {
            <plaza>
                <bench at="edge">
            </plaza>
            state lit: bool = false
            fn f() { }
        }
        "#,
    );
    assert_eq!(errs.len(), 2, "{errs:#?}");
    assert!(errs[0].starts_with("<bench> is never closed"));
    assert!(errs[1].starts_with("expected `;` after the state declaration"));
}

#[test]
fn script_keywords_are_reserved_in_script() {
    let errs = errors(
        "component c(in: int) { state wait: bool = false; fn f() { let for = 1; x.choose(); } }",
    );
    assert_eq!(errs.len(), 4, "{errs:?}");
    for (e, kw) in errs.iter().zip(["in", "wait", "for", "choose"]) {
        assert!(
            e.contains(&format!("`{kw}` is a keyword and can't be used as a name")),
            "{e}"
        );
    }
}

#[test]
fn markup_names_may_be_script_keywords() {
    let f = parse_ok(r#"component c() { <area style={s} for="x" in={1}><test_dummy/></area> }"#);
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    let Some(Node::Element(e)) = &c.markup else {
        panic!()
    };
    let names: Vec<String> = e.attrs.iter().map(|a| a.name.text()).collect();
    assert_eq!(names, vec!["style", "for", "in"]);
}

#[test]
fn native_declarations_for_the_prelude() {
    let f = parse_ok(
        "native kind Room;\n\
         native kind Area: Region;\n\
         native type Party;\n\
         native component room(weight: int = 1) -> Room;\n\
         native vanilla block(count: int = 1) -> Prop;\n\
         native fn Party.say(line: text);\n\
         native fn chance(p: real) -> bool;\n\
         native let party: Party;\n\
         native placement side: Side;\n",
    );
    let kinds: Vec<(NativeKind, String, usize, bool)> = f
        .items
        .iter()
        .map(|i| match i {
            Item::Native(n) => (n.what, n.name.text(), n.params.len(), n.ty.is_some()),
            _ => panic!("not native"),
        })
        .collect();
    use NativeKind::*;
    assert_eq!(
        kinds,
        vec![
            (ElementKind, "Room".into(), 0, false),
            (ElementKind, "Area".into(), 0, true),
            (Type, "Party".into(), 0, false),
            (Component, "room".into(), 1, true),
            (Vanilla, "block".into(), 1, true),
            (Fn, "Party.say".into(), 1, false),
            (Fn, "chance".into(), 1, true),
            (Let, "party".into(), 0, true),
            (Placement, "side".into(), 0, true),
        ]
    );
}

#[test]
fn duration_literals_keep_their_text() {
    assert_eq!(expr("1m30s + 2s10t"), "(+ 1m30s 2s10t)");
}

#[test]
fn rest_param_and_spread() {
    let f = parse_ok(
        "component workshop(weight: int = 1, ..rest,) { <room weight={weight} {..rest} door=\"x\"/> }",
    );
    let Item::Component(c) = &f.items[0] else {
        panic!("not a component")
    };
    assert_eq!(c.params.len(), 1);
    assert_eq!(c.rest.as_ref().map(|r| r.name.name.as_str()), Some("rest"));
    let Some(Node::Element(room)) = &c.markup else {
        panic!("no root element")
    };
    let spreads: Vec<&str> = room.spreads.iter().map(|s| s.name.name.as_str()).collect();
    assert_eq!(spreads, ["rest"]);
    let attrs: Vec<String> = room.attrs.iter().map(|a| a.name.text()).collect();
    assert_eq!(attrs, ["weight", "door"]);
}

#[test]
fn rest_param_errors() {
    assert_eq!(
        errors("component c(..rest, x: int) { <area/> }"),
        ["`..rest` must be the last parameter"]
    );
    assert_eq!(
        errors("component c(..rest: Room) { <area/> }"),
        ["`..rest` has no type"]
    );
    assert_eq!(
        errors("component c(..a, ..b) { <area/> }"),
        ["a component takes at most one `..rest`"]
    );
    assert_eq!(
        errors("component c() { <area/> fn f(..rest) { } }"),
        ["only a component can take `..rest`"]
    );
    assert_eq!(
        errors("component c(..rest) { <area>{..rest}</area> }"),
        ["`{..rest}` goes among an element's attributes, not its children"]
    );
    assert_eq!(
        errors("component c(..rest) { <area {..rest x}/> }"),
        ["expected `}` after `{..rest`, found `x`"]
    );
}

#[test]
fn public_state_let_members_and_for_members() {
    let f = parse_ok(
        "component q(children: [step] = []) {
    <record>{children}</record>
    pub state started: bool = false;
    state secret: int = 0;
    pub let running: bool = started && !done;
    let half: int = secret / 2;
    for s in children {
        when s.ready { advance(); }
        when s.gone { }
    }
    fn advance() { for s in children { let n: int = 1; } }
}",
    );
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    assert!(matches!(&c.members[0], Member::State(s) if s.public && s.name.name == "started"));
    assert!(matches!(&c.members[1], Member::State(s) if !s.public));
    assert!(
        matches!(&c.members[2], Member::Let(l) if l.public && l.value.sexpr() == "(&& started (! done))")
    );
    assert!(matches!(&c.members[3], Member::Let(l) if !l.public));
    let Member::For(fw) = &c.members[4] else {
        panic!("{:?}", c.members[4])
    };
    assert_eq!(
        (fw.var.name.as_str(), fw.iter.sexpr()),
        ("s", "children".to_string())
    );
    assert_eq!(fw.whens.len(), 2);
    // A `for` and a typed `let` inside a function are statements, not members.
    assert!(matches!(&c.members[5], Member::Fn(f) if f.body.stmts.len() == 1));
    assert_eq!(whens(&c.members).len(), 2);
    assert_eq!(
        errors("component c() { <record/> for s in x { fn f() { } } }")[0],
        "expected `when` or `}` in a `for` member, found `fn`"
    );
}

#[test]
fn when_changes_members() {
    let f = parse_ok(
        "component c(level: int = 0) {
    <record/>
    when level changes { }
    static when level * 2 + 1 changes { }
    when ready { }
    for s in children { when s.level changes { } }
}",
    );
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    let ws = whens(&c.members);
    let got: Vec<(String, bool, bool)> = ws
        .iter()
        .map(|(w, _)| (w.cond.sexpr(), w.changes.is_some(), w.static_kw.is_some()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("level".to_string(), true, false),
            ("(+ (* level 2) 1)".to_string(), true, true),
            ("ready".to_string(), false, false),
            ("(. s level)".to_string(), true, false),
        ]
    );
    assert!(!errors("component c() { <record/> when x changes ; }").is_empty());
    // `changes` is a keyword: no name, not even the value of a `when`.
    assert!(
        errors("component c() { <record/> let changes: int = 1; }")
            .iter()
            .any(|d| d.contains("`changes` is a keyword"))
    );
    // Nor is `on`, after a `.` too.
    assert!(
        errors("component c() { <record/> fn f() { x.on = true; } }")
            .iter()
            .any(|d| d.contains("`on` is a keyword"))
    );
}

#[test]
fn is_tests_a_type_at_the_level_of_comparisons() {
    assert_eq!(expr("s is step && s.ready"), "(&& (is s step) (. s ready))");
    assert_eq!(expr("!(x is Item)"), "(! (is x Item))");
    let (_, d) = expr_with_diags("s is step == true");
    assert_eq!(d[0].message, "comparisons can't be chained");
}

#[test]
fn ref_types_bind_to_one_name() {
    assert_eq!(expr("s is ref step"), "(is s ref step)");
    assert_eq!(
        expr("s is ref step && s.ready"),
        "(&& (is s ref step) (. s ready))"
    );
    let f = parse_ok(
        "component c(target: ref chest?, xs: [ref step | ref reward], ys: [Prop]) { <record/> \
         fn f(l: ref Prop) { } on hit(by: ref Entity) { } }",
    );
    let Item::Component(c) = &f.items[0] else {
        panic!()
    };
    let shown: Vec<String> = c.params.iter().map(|p| p.ty.show()).collect();
    assert_eq!(shown, ["ref chest?", "[ref step | ref reward]", "[Prop]"]);
    let TypeKind::Optional(inner) = &c.params[0].ty.kind else {
        panic!()
    };
    assert!(matches!(&inner.kind, TypeKind::Ref(t) if matches!(t.kind, TypeKind::Named(_))));
    // `ref` alone is a type name (an unknown one, for the checker), not a prefix.
    let f = parse_ok("component d(x: ref) { <record/> }");
    let Item::Component(d) = &f.items[0] else {
        panic!()
    };
    assert!(matches!(&d.params[0].ty.kind, TypeKind::Named(n) if n.text() == "ref"));
}
