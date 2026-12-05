//! Reactive sources ([`super::sources`]), run in the interpreter: a reactive value follows an
//! entity's `alive` and `health` (the entity poll), who is in a place (the region poll), a pure
//! function (through its dependency set), and `chance(level)` (a draw made when the map is
//! compiled, compared at runtime); `when` blocks on the same; and the build errors for what the
//! runtime can't observe.

use std::collections::BTreeSet;

use super::entities::WATCH_TICKS;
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
    compile(&checked, 0).unwrap_or_else(|d| {
        panic!(
            "{}",
            d.iter()
                .map(|d| d.render(&checked.program.sources))
                .collect::<String>()
        )
    })
}

/// The build errors of a map the checker accepts.
fn build_errors(src: &str) -> Vec<String> {
    let checked = check_str(src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    match compile(&checked, 0) {
        Ok(_) => panic!("the build should fail"),
        Err(d) => d
            .iter()
            .filter(|d| d.is_error())
            .map(|d| d.render(&checked.program.sources))
            .collect(),
    }
}

/// A map `m`: a yard with `yard` in it, a second area with `markup`, and `members`.
fn map(members: &str, yard: &str, markup: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\">
        <area ref=\"yard\" length={{24}}>
            {yard}
        </area>
        <area length={{64}}>
            {markup}
        </area>
    </map>
    {members}
}}
"
    )
}

/// The compiled map in the interpreter, with the world's entities and one player online.
fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    for (_, ch) in c.world.chunks() {
        for e in ch.entities() {
            let data = crate::nbt::Tag::Compound(crate::version::chunk::entity_data(e)).to_snbt();
            s.add_entity(&e.id, &e.tags, &data);
        }
    }
    s.join("alex");
    s.call("m:load", None);
    s
}

fn st(s: &Sim, name: &str) -> Option<i32> {
    s.score(&format!("#m.{name}"), "m.state")
}

/// The sim's entity tagged as the element whose path ends in `area/<name>` of the yard.
fn ent(s: &Sim, name: &str) -> usize {
    s.tagged(&format!("m.e.m.map.yard.{name}"))
        .unwrap_or_else(|| panic!("no entity {name}"))
}

/// How many living entities of a type carry `name` (in their custom name).
fn named(s: &Sim, ty: &str, name: &str) -> usize {
    s.living(ty)
        .iter()
        .filter(|d| d.contains(&format!("\"{name}\"")))
        .count()
}

fn function<'c>(c: &'c Compiled, suffix: &str) -> &'c [String] {
    c.pack
        .functions()
        .find(|(id, _)| id.to_string().ends_with(suffix))
        .map(|(_, f)| f.lines())
        .unwrap_or_else(|| {
            let all: Vec<String> = c.pack.functions().map(|(id, _)| id.to_string()).collect();
            panic!("no function ending in {suffix}: {all:?}")
        })
}

const BOSS: &str = "<zombie ref=\"boss\" name=\"Boss\" max_health={20} ai={false}/>";

#[test]
fn an_if_on_alive_swaps_when_the_boss_dies() {
    let c = build(&map(
        "",
        BOSS,
        "{% if boss.alive %}<fox name=\"Watcher\" ai={false}/>{% else %}<wolf name=\"Mourner\" ai={false}/>{% endif %}",
    ));
    let mut s = loaded(&c);
    // The initial world: the boss is alive.
    assert_eq!(named(&s, "minecraft:fox", "Watcher"), 1);
    assert_eq!(named(&s, "minecraft:wolf", "Mourner"), 0);
    s.run_ticks(u64::from(WATCH_TICKS) * 2);
    assert_eq!(named(&s, "minecraft:fox", "Watcher"), 1, "{:?}", s.log);
    // Its death (noticed by the entity poll) swaps them.
    let b = ent(&s, "boss");
    s.health[b] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS) * 2);
    assert_eq!(named(&s, "minecraft:fox", "Watcher"), 0);
    assert_eq!(named(&s, "minecraft:wolf", "Mourner"), 1);
}

#[test]
fn an_if_on_health_follows_the_entity_poll_both_ways() {
    let c = build(&map(
        "",
        BOSS,
        "{% if boss.health < 10 %}<wolf name=\"Hunter\" ai={false}/>{% endif %}",
    ));
    let mut s = loaded(&c);
    let b = ent(&s, "boss");
    s.run_ticks(u64::from(WATCH_TICKS) * 2);
    assert_eq!(named(&s, "minecraft:wolf", "Hunter"), 0);
    s.health[b] = 7.0;
    s.run_ticks(u64::from(WATCH_TICKS) * 2);
    assert_eq!(named(&s, "minecraft:wolf", "Hunter"), 1);
    // Healing is a change too (not a `hurt`).
    s.health[b] = 15.0;
    s.run_ticks(u64::from(WATCH_TICKS) * 2);
    assert_eq!(named(&s, "minecraft:wolf", "Hunter"), 0);
    // The poll calls the update only when the health changed.
    let watch = function(&c, "yard/boss.watch").join("\n");
    assert!(
        watch
            .contains("unless score @s m.hp = #sys.hp m.var run function m:m/map/yard/boss.health"),
        "{watch}"
    );
}

#[test]
fn a_reactive_value_follows_who_is_in_a_room() {
    let c = build(&map(
        "",
        "<lever/>",
        "{% if party.inside(yard).size() > 0 %}<fox name=\"Greeter\" ai={false}/>{% endif %}",
    ));
    // The yard has no handlers, but a reactive value reads it: the region poll checks its box.
    let regions = function(&c, "sys/regions").join("\n");
    assert!(regions.contains("m.in.m.map.yard"), "{regions}");
    let mut s = loaded(&c);
    assert_eq!(named(&s, "minecraft:fox", "Greeter"), 0);
    // The region poll's `enter` and `leave`, run as the player.
    s.call("m:m/map/yard.enter", Some(0));
    assert_eq!(named(&s, "minecraft:fox", "Greeter"), 1, "{:?}", s.log);
    s.call("m:m/map/yard.leave", Some(0));
    assert_eq!(named(&s, "minecraft:fox", "Greeter"), 0);
}

#[test]
fn a_pure_function_in_a_condition_is_called_and_watched_through_what_it_reads() {
    let c = build(&map(
        "state lit: int = 0;
    fn go() { lit += 1; }
    fn lamps() -> int { return twice(lit) + 1; }
    fn twice(n: int) -> int { let m = n * 2; return m; }",
        "<lever on:use={go}/>",
        "{% if lamps() > 4 %}<fox name=\"Bright\" ai={false}/>{% endif %}",
    ));
    // Called as is, not inlined; the update is a watcher of `lit` (through `twice`).
    let update = function(&c, "map/area/if.update").join("\n");
    assert!(update.contains("function m:m/lamps"), "{update}");
    let go = function(&c, "m/go").join("\n");
    assert!(go.contains("function m:m/map/area/if.update"), "{go}");
    let mut s = loaded(&c);
    s.call("m:m/go", None);
    assert_eq!(named(&s, "minecraft:fox", "Bright"), 0);
    s.call("m:m/go", None);
    assert_eq!(named(&s, "minecraft:fox", "Bright"), 1, "lamps() is 5");
}

#[test]
fn chance_of_a_runtime_level_is_monotone_and_keeps_its_proportion() {
    let c = build(&map(
        "state level: real = 0.0;
    fn up() { level += 0.25; }
    fn down() { level -= 0.25; }",
        "",
        "{% for i in 0..48 %}{% if chance(level) %}<chicken name=\"C{i}\" ai={false}/>{% endif %}{% endfor %}",
    ));
    let mut s = loaded(&c);
    let shown = |s: &Sim| -> BTreeSet<String> {
        s.living("minecraft:chicken")
            .iter()
            .filter_map(|d| {
                let i = d.find("\"C")?;
                let rest = &d[i + 1..];
                Some(rest[..rest.find('"')?].to_string())
            })
            .collect()
    };
    let mut up = vec![shown(&s)];
    for _ in 0..4 {
        s.call("m:m/up", None);
        up.push(shown(&s));
    }
    // Rising: elements only appear (each keeps its draw); at 0 none, at 1 every one.
    assert!(up[0].is_empty(), "{:?}", up[0]);
    assert_eq!(up[4].len(), 48);
    for w in up.windows(2) {
        assert!(w[0].is_subset(&w[1]), "{:?} then {:?}", w[0], w[1]);
    }
    // About the right share at each level (48 independent draws: within ±0.2).
    for (k, set) in up.iter().enumerate() {
        let p = k as f64 / 4.0;
        let got = set.len() as f64 / 48.0;
        assert!((got - p).abs() <= 0.2, "level {p}: {got}");
    }
    // Falling: the same elements disappear again, level by level.
    for k in (0..4).rev() {
        s.call("m:m/down", None);
        assert_eq!(shown(&s), up[k], "level {}", k as f64 / 4.0);
    }
}

#[test]
fn when_blocks_on_entity_fields_run() {
    let c = build(&map(
        "state deaths: int = 0;
    state lows: int = 0;
    when !boss.alive { deaths += 1; }
    when boss.health < 10 { lows += 1; }",
        BOSS,
        "",
    ));
    let mut s = loaded(&c);
    let b = ent(&s, "boss");
    s.run_ticks(u64::from(WATCH_TICKS) * 2);
    assert_eq!((st(&s, "deaths"), st(&s, "lows")), (Some(0), Some(0)));
    s.health[b] = 6.0;
    s.run_ticks(u64::from(WATCH_TICKS) * 2);
    assert_eq!((st(&s, "deaths"), st(&s, "lows")), (Some(0), Some(1)));
    s.health[b] = 0.0;
    s.run_ticks(u64::from(WATCH_TICKS) * 4);
    assert_eq!((st(&s, "deaths"), st(&s, "lows")), (Some(1), Some(1)));
}

#[test]
fn what_the_runtime_cant_observe_through_a_param_is_a_build_error() {
    // The checker sees only reads written in the value; this one comes in through a param.
    let errs = build_errors(
        &map(
            "",
            BOSS,
            "<shown when_={party.any(near: boss, within: 5)}/>",
        )
        .replace(
            "component m()",
            "component shown(when_: bool) { {% if when_ %}<fox/>{% endif %} }\ncomponent m()",
        ),
    );
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(
        errs[0].contains(
            "this value depends on `party.any(near: ...)` (players moving), whose changes the runtime can't observe"
        ),
        "{}",
        errs[0]
    );
    // An entity's room, through a param.
    let errs = build_errors(
        &map("", BOSS, "<shown when_={boss.room == boss.room}/>").replace(
            "component m()",
            "component shown(when_: bool) { {% if when_ %}<fox/>{% endif %} }\ncomponent m()",
        ),
    );
    assert!(
        errs.iter()
            .any(|e| e.contains("`.room` of an entity element")),
        "{errs:?}"
    );
}

/// The "can't observe" error (message and notes) for `cond` read directly in a reactive
/// `{% if %}` (the checker) and through a param (the script compiler).
fn unobservable_both_ways(cond: &str) -> (Vec<String>, Vec<String>) {
    let said = |d: &crate::syntax::diag::Diagnostic| {
        let mut v = vec![d.message.clone()];
        v.extend(d.notes.iter().cloned());
        v
    };
    let direct = check_str(&map(
        "",
        BOSS,
        &format!("{{% if {cond} %}}<fox/>{{% endif %}}"),
    ));
    let checker: Vec<_> = direct
        .program
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .collect();
    assert_eq!(checker.len(), 1, "{}", direct.program.render_diagnostics());
    let src = map("", BOSS, &format!("<shown when_={{{cond}}}/>")).replace(
        "component m()",
        "component shown(when_: bool) { {% if when_ %}<fox/>{% endif %} }\ncomponent m()",
    );
    let checked = check_str(&src);
    assert_eq!(
        checked.errors(),
        0,
        "{}",
        checked.program.render_diagnostics()
    );
    let script = match compile(&checked, 0) {
        Ok(_) => panic!("`{cond}` through a param should be a build error"),
        Err(d) => d,
    };
    let script: Vec<_> = script.iter().filter(|d| d.is_error()).collect();
    assert_eq!(script.len(), 1, "{script:?}");
    (said(checker[0]), said(script[0]))
}

#[test]
fn the_checker_and_the_script_compiler_say_the_same_about_what_cant_be_observed() {
    use crate::check::fields::Unseen;
    for (cond, u) in [
        ("party.any(near: boss, within: 5)", Unseen::PartyAny),
        ("party.size() > 1", Unseen::PartySize),
        ("party.near(boss, 5).size() > 1", Unseen::PartyNear),
        ("boss.room == boss.room", Unseen::EntityRoom),
        ("party.take(emerald)", Unseen::Take),
    ] {
        let (checker, script) = unobservable_both_ways(cond);
        assert_eq!(checker, script, "`{cond}`");
        assert_eq!(
            checker[0],
            format!(
                "this value depends on {}, whose changes the runtime can't observe",
                u.what()
            ),
            "`{cond}`"
        );
    }
}

#[test]
fn party_inside_is_a_group_of_players_in_runtime_code() {
    let c = build(&map(
        "state seen: int = 0;
    fn go() {
        party.inside(yard).say(\"Welcome.\");
        seen = party.inside(yard).size();
    }",
        "<lever on:use={go}/>",
        "",
    ));
    let go = function(&c, "m/go").join("\n");
    assert!(go.contains("tellraw @a[tag=m.in.m.map.yard]"), "{go}");
    assert!(
        go.contains("execute if entity @a[tag=m.in.m.map.yard]"),
        "{go}"
    );
    // The yard's box is checked from then on (it has no handlers).
    assert!(
        function(&c, "sys/regions")
            .join("\n")
            .contains("m.in.m.map.yard")
    );
    let mut s = loaded(&c);
    s.call("m:m/map/yard.enter", Some(0));
    s.call("m:m/go", Some(0));
    assert_eq!(st(&s, "seen"), Some(1));
}

#[test]
fn a_players_room_is_a_score_kept_by_the_region_poll() {
    // docs/SCRIPT.md, "Room ids": `player.room == hall` and `by.room == hall` are score checks.
    let c = build(&map(
        "state here: int = 0;
    state hit_inside: int = 0;
    state nowhere: int = 0;
    fn where() {
        if player.room == hall { here = 1; } else if player.room == den { here = 2; } else { here = 0; }
        if player.room == none { nowhere += 1; }
    }
    fn hurt(by: ref Entity?) { if by.room == hall { hit_inside += 1; } }",
        "<building><floor><room ref=\"hall\"><lever on:use={where}/></room><room ref=\"den\"/></floor></building>
         <zombie ref=\"boss\" name=\"Boss\" ai={false} on:hurt={hurt}/>",
        "",
    ));
    // Every room has an id (tree order); compared rooms are in the region poll, which sets and
    // clears the player's `m.room` score.
    let enter = function(&c, "floor/hall.enter").join("\n");
    // `den` comes before `hall` in path order: the hall is room 2.
    assert!(
        enter.contains("scoreboard players set @s m.room 2"),
        "{enter}"
    );
    let leave = function(&c, "floor/hall.leave").join("\n");
    assert!(
        leave.contains("if score @s m.room matches 2 run scoreboard players reset @s m.room"),
        "{leave}"
    );
    let load = function(&c, "m:load").join("\n");
    assert!(
        load.contains("scoreboard objectives add m.room dummy"),
        "{load}"
    );
    let mut s = loaded(&c);
    let hall = "m:m/map/yard/building/floor/hall";
    let den = "m:m/map/yard/building/floor/den";
    let lever = "m:m/where";
    s.call(lever, Some(0));
    assert_eq!(st(&s, "here"), Some(0));
    assert_eq!(st(&s, "nowhere"), Some(1));
    s.call(&format!("{hall}.enter"), Some(0));
    s.call(lever, Some(0));
    assert_eq!(st(&s, "here"), Some(1), "{:?}", s.log);
    // Into the den before the poll notices leaving the hall: the den's id stays.
    s.call(&format!("{den}.enter"), Some(0));
    s.call(&format!("{hall}.leave"), Some(0));
    s.call(lever, Some(0));
    assert_eq!(st(&s, "here"), Some(2));
    s.call(&format!("{den}.leave"), Some(0));
    s.call(lever, Some(0));
    assert_eq!(st(&s, "here"), Some(0));
    assert_eq!(st(&s, "nowhere"), Some(2));
}

/// `a() && b(n)` in a value that follows the state: both sides are computed (a pure function may
/// be), and the left result survives a call of the same function on the right.
#[test]
fn pure_calls_on_the_right_of_and_and_or_are_followed() {
    let c = build(&map(
        "state n: int = 0;
    state rose: int = 0;
    fn a() -> int { return n; }
    fn b(k: int) -> bool { return k > 1; }
    fn up() { n += 1; }
    when twice(n) > 6 && twice(n + 1) < 12 { rose += 1; }
    fn twice(k: int) -> int { return k * 2; }
    fn both() { if a() == 5 && b(n) && twice(n) == 10 { rose += 10; } }",
        "",
        "{% if a() > 2 && b(n) %}<cow name=\"And\" ai={false}/>{% endif %}
         {% if a() > 3 || b(n) %}<pig name=\"Or\" ai={false}/>{% endif %}
         {% if twice(n) > 3 && twice(0 - n) > 0 - 9 %}<fox name=\"Same\" ai={false}/>{% endif %}",
    ));
    let mut s = loaded(&c);
    let shown = |s: &Sim| {
        [
            named(s, "minecraft:cow", "And"),
            named(s, "minecraft:pig", "Or"),
            named(s, "minecraft:fox", "Same"),
            st(s, "rose").unwrap_or(0) as usize,
        ]
    };
    for (n, want) in [
        (0, [0, 0, 0, 0]),
        (1, [0, 0, 0, 0]),
        (2, [0, 1, 1, 0]),
        (3, [1, 1, 1, 0]),
        (4, [1, 1, 1, 1]),
        (5, [1, 1, 0, 1]),
    ] {
        assert_eq!(st(&s, "n"), Some(n));
        assert_eq!(shown(&s), want, "n is {n}");
        s.call("m:m/up", None);
    }
    // In code that runs in the game, too.
    s.set("#m.n", "m.state", 5);
    s.call("m:m/both", None);
    assert_eq!(st(&s, "rose"), Some(11));
}

/// A call that does something runs only when the left side doesn't decide.
#[test]
fn a_call_with_a_side_effect_on_the_right_of_and_runs_only_when_needed() {
    let c = build(&map(
        "state n: int = 0;
    fn bump() -> int { n += 1; return n; }
    pub fn go() { if n > 3 && bump() > 1 { n = 100; } }",
        "<lever on:use={go}/>",
        "",
    ));
    let w: Vec<&String> = c.diagnostics.iter().map(|d| &d.message).collect();
    assert!(w.is_empty(), "{w:?}");
    let mut s = loaded(&c);
    s.call("m:m/go", None);
    assert_eq!(st(&s, "n"), Some(0), "not needed: not called");
    s.set("#m.n", "m.state", 4);
    s.call("m:m/go", None);
    assert_eq!(st(&s, "n"), Some(100), "needed: called (n is 5 then)");
}
