//! Locked doors ([`super::doors`]): which doorways a room, a floor and a building lock, the
//! iron door and the restore written from the built world, the wait for an unloaded chunk, and
//! the error for a doorway without a door.

use super::doors::{DoorSink, door_functions};
use super::names::Names;
use super::reactive::RETRY_TICKS;
use super::sim::Sim;
use crate::check::check_str;
use crate::compile::{Compiled, compile};
use crate::world::{BlockPos, BlockState, World};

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

fn loaded(c: &Compiled) -> Sim {
    let mut s = Sim::new(&c.pack);
    s.join("alex");
    s.call("m:load", None);
    s
}

/// A house of two floors: two rooms below (a hall with the front door, a den behind it), one
/// above; `members` lock them.
fn house(members: &str) -> String {
    format!(
        "component m() {{
    <map title=\"T\">
        <area length={{32}}>
            <building ref=\"house\">
                <floor ref=\"ground\"><room ref=\"hall\" door=\"street\"/><room ref=\"den\"/></floor>
                <floor ref=\"upper\"><room ref=\"attic\"/></floor>
            </building>
        </area>
    </map>
    {members}
}}
"
    )
}

/// The `.set` function of each doorway, with the doorway's built lower half.
fn sets(c: &Compiled) -> Vec<(BlockPos, String, Vec<String>)> {
    let mut out = Vec::new();
    for i in 0.. {
        let Some((_, f)) = c
            .pack
            .functions()
            .find(|(id, _)| id.to_string() == format!("m:sys/doors/{i}.set"))
        else {
            break;
        };
        let lines = f.lines().to_vec();
        let at = lines
            .iter()
            .find_map(|l| l.strip_prefix("# The doorway at "))
            .and_then(|r| {
                let v: Vec<i32> = r
                    .split(':')
                    .next()?
                    .split(' ')
                    .filter_map(|n| n.parse().ok())
                    .collect();
                (v.len() == 3).then(|| BlockPos::new(v[0], v[1], v[2]))
            })
            .expect("a position");
        let built = c.world.block_state(c.world.get_block(at)).to_string();
        out.push((at, built, lines));
    }
    out
}

#[test]
fn a_room_a_floor_and_a_building_lock_their_own_doorways() {
    let c = build(&house(
        "pub fn shut_hall() { hall.lock_doors(); }
    pub fn open_hall() { hall.unlock_doors(); }
    pub fn shut_floor() { ground.lock_doors(); }
    pub fn shut_house() { house.lock_doors(); }",
    ));
    let doors = sets(&c);
    // The hall: its front door and the door to the den. The ground floor and the house add
    // nothing new (their only way out is the front door; the hall-den door is inside them).
    assert_eq!(doors.len(), 2, "{doors:#?}");
    for (at, built, lines) in &doors {
        // Every doorway is a door as built, both halves.
        assert!(
            built.ends_with("_door") || built.contains("_door["),
            "{at}: {built}"
        );
        let upper = c.world.block_state(c.world.get_block(at.offset(0, 1, 0)));
        assert!(upper.to_string().contains("half=upper"), "{upper}");
        let st = BlockState::parse(built).unwrap();
        let prop = |k: &str| {
            st.properties()
                .iter()
                .find(|(q, _)| q == k)
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        // Locked: an iron door in the same place; unlocked: the door as built.
        let iron = format!(
            "setblock {} {} {} minecraft:iron_door[facing={},half=lower,hinge={},open=false,powered=false] strict",
            at.x,
            at.y,
            at.z,
            prop("facing"),
            prop("hinge")
        );
        assert!(lines.iter().any(|l| l.ends_with(&iron)), "{lines:#?}");
        let back = format!("setblock {} {} {} {built} strict", at.x, at.y, at.z);
        assert!(lines.iter().any(|l| l.ends_with(&back)), "{lines:#?}");
    }
    let fns = |name: &str| -> Vec<String> {
        c.pack
            .functions()
            .find(|(id, _)| id.to_string() == format!("m:m/{name}"))
            .map(|(_, f)| f.lines().to_vec())
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let calls = |name: &str| {
        fns(name)
            .iter()
            .filter(|l| l.starts_with("function m:sys/doors/"))
            .count()
    };
    assert_eq!(calls("shut_hall"), 2);
    assert_eq!(calls("shut_floor"), 1);
    assert_eq!(calls("shut_house"), 1);
    // In the interpreter: locking writes the iron door, unlocking the built one.
    let mut s = loaded(&c);
    s.call("m:m/shut_hall", None);
    assert_eq!(s.score("#door0.lock", "m.state"), Some(1));
    let setblocks = |s: &Sim| -> Vec<String> {
        s.log
            .iter()
            .filter_map(|l| l.split_once(": setblock ").map(|(_, r)| r.to_string()))
            .collect()
    };
    assert!(
        setblocks(&s).iter().all(|l| l.contains("iron_door")),
        "{:?}",
        s.log
    );
    assert_eq!(setblocks(&s).len(), 4);
    s.log.clear();
    s.call("m:m/open_hall", None);
    assert_eq!(s.score("#door0.lock", "m.state"), Some(0));
    assert!(
        setblocks(&s).iter().all(|l| !l.contains("iron_door")),
        "{:?}",
        s.log
    );
    // A chunk that isn't loaded: written once it loads.
    for (at, ..) in &doors {
        s.unloaded_chunks.insert((at.x >> 4, at.z >> 4));
    }
    s.log.clear();
    s.call("m:m/shut_hall", None);
    assert!(
        setblocks(&s).is_empty(),
        "nothing while unloaded: {:?}",
        s.log
    );
    s.unloaded_chunks.clear();
    s.run_ticks(u64::from(RETRY_TICKS) + 1);
    assert_eq!(setblocks(&s).len(), 4, "{:?}", s.log);
}

#[test]
fn a_place_with_no_doorways_of_its_own_warns() {
    // The upper floor is reached by stairs: nothing to lock.
    let c = build(&house("pub fn shut() { upper.lock_doors(); }"));
    assert!(
        c.diagnostics
            .iter()
            .any(|d| d.message.contains("has no doorways to lock")),
        "{:?}",
        c.diagnostics
    );
    assert!(sets(&c).is_empty());
}

#[test]
fn a_doorway_without_a_door_is_an_error_naming_the_room() {
    let names = Names::new("m");
    let mut w = World::new("plains");
    let door = |half: &str| {
        BlockState::parse(&format!(
            "oak_door[facing=north,half={half},hinge=left,open=false,powered=false]"
        ))
        .unwrap()
    };
    let (a, b) = (BlockPos::new(0, 64, 0), BlockPos::new(5, 64, 0));
    let id = w.block(&door("lower"));
    w.set_block(a, id).unwrap();
    let id = w.block(&door("upper"));
    w.set_block(a.offset(0, 1, 0), id).unwrap();
    let sink = |lower: BlockPos, i: usize| DoorSink {
        lower,
        room: crate::expand::Path(vec!["m".into(), "office".into()]),
        side: "east",
        span: crate::syntax::source::Span::new(crate::syntax::source::FileId(0), 0, 0),
        place: crate::expand::Path(vec!["m".into(), "office".into()]),
        lock: names.global(&format!("door{i}.lock")),
        set: names.id(&format!("sys/doors/{i}.set")),
    };
    let (fns, errs) = door_functions(&names, &[sink(a, 0), sink(b, 1)], &w, |_| String::new());
    assert_eq!(fns.len(), 1);
    assert_eq!(errs.len(), 1);
    assert!(
        errs[0]
            .message
            .contains("the doorway in the east wall of <office> (m/office) has no door to lock"),
        "{}",
        errs[0].message
    );
    assert!(errs[0].notes[0].contains("5 64 0"), "{:?}", errs[0].notes);
}
