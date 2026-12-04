//! The unread-param lint (`check::unread`, docs/CHECKER.md "Unread params").

use super::check_str;

/// The unread-param warnings of `src`, rendered without positions: "`p` ... `c` ...".
fn unread(src: &str) -> Vec<String> {
    let ck = check_str(src);
    let errs: Vec<_> = ck
        .program
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect();
    assert!(errs.is_empty(), "{errs:?}");
    ck.program
        .diagnostics
        .iter()
        .filter(|d| d.message.contains("never reads it"))
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn a_param_nothing_reads_warns_at_its_declaration() {
    let src = "component tunnel(length: int = 3, climb: int = 0) -> Prop {
        fn build(box: Box) { for x in 0..length { box.set(x, 0, 0, \"stone\"); } }
    }";
    assert_eq!(
        unread(src),
        ["`climb` is declared but `tunnel` never reads it"]
    );
    let ck = check_str(src);
    let d = ck
        .program
        .diagnostics
        .iter()
        .find(|d| d.message.contains("never reads"))
        .unwrap();
    assert_eq!(d.severity, crate::syntax::diag::Severity::Warning);
    let span = d.span.unwrap();
    assert_eq!(&src[span.start as usize..span.end as usize], "climb");
    assert!(d.notes[0].contains("changes nothing"), "{:?}", d.notes);
}

#[test]
fn every_way_of_reading_a_param_counts() {
    // Markup attribute, interpolation, `{children}`, a slot placed by name, `{% if %}`,
    // `{% for %}`, another param's default, a handler, a `let`, a state initialiser, `when`.
    let src = r#"
    component shrine(title: text, lit: bool = false, n: int = 2, m: int = n + 1,
                     greeting: text = "hi", start: int = 0, shown: bool = true,
                     label: text = "x", watch: bool = false,
                     sign: [Prop] = [], children: [Prop | Entity] = []) {
        <group>
            <room door={title}>
                {% if lit %}<lantern/>{% endif %}
                {% for i in 0..m %}<candle/>{% endfor %}
                {sign}
                {children}
                <chest on:use={hello}/>
            </room>
        </group>
        state count: int = start;
        let visible: bool = shown;
        fn hello() { party.say("{greeting} {label}"); }
        when watch { party.say("x"); }
    }
    "#;
    assert_eq!(unread(src), Vec::<String>::new());
}

#[test]
fn forwarding_through_rest_and_placeholders_are_not_reads_of_own_params() {
    // `..rest` forwards the use's attributes, not the component's own params; a param handed
    // on to a placeholder is still read; an undefined component has no params to lint.
    let src = r#"
    component workshop(weight: int = 1, unused: bool = false, ..rest) {
        <room weight={weight} {..rest}><wishing_well depth={weight}/></room>
    }
    component m() { <map title="t"><area><building><floor><workshop door="street"/></floor></building></area></map> }
    "#;
    assert_eq!(
        unread(src),
        ["`unused` is declared but `workshop` never reads it"]
    );
}

#[test]
fn the_standard_library_reads_every_param() {
    let src = r#"
    import "std/buildings.rml";
    import "std/landforms.rml";
    import "std/places.rml";
    import "std/quests.rml";
    import "std/rooms.rml";
    "#;
    assert_eq!(unread(src), Vec::<String>::new());
}

#[test]
fn a_param_that_only_speaks_is_read() {
    let src = r#"
    component bell(witness: ref Entity, other: ref Entity, quiet: ref Entity) {
        <block:bell on:use={ring}/>
        concurrent fn ring() { witness: "Who did that?"; let other = witness; other: "Not me."; }
    }
    component m() { <map title="t"><area><villager ref="v"/><bell witness={v} other={v} quiet={v}/></area></map> }
    "#;
    assert_eq!(
        unread(src),
        [
            "`other` is declared but `bell` never reads it",
            "`quiet` is declared but `bell` never reads it"
        ]
    );
}
