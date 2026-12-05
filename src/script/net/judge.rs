//! The comparison: what a program means (`crate::reference`) against what its compiled code does in
//! the simulator, with poison. Both are played the same way ([`Case`]); after every tick every
//! state has to be the same, and at the end every chat line, who got it and in what order.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::poison::Poison;
use super::program::{Act, MOOD, PLAYERS, Program, Run};
use crate::check::{Checked, check_str};
use crate::compile::{Compiled, compile_flat};
use crate::expand::{Expansion, Kind};
use crate::reactive::Index;
use crate::reference::{Halt, Machine, Rolls, as_score};
use crate::script::names::fn_path;
use crate::script::sim::Sim;
use crate::syntax::diag::{Diagnostic, Severity};

/// What one program turned out to be.
#[derive(Clone, PartialEq, Debug)]
pub enum Verdict {
    Same,
    /// Compiled code does something else (what, in words).
    Different(String),
    /// The compiler leaves something out (its warning).
    Unsupported(String),
    /// The simulator stopped: a runaway, a command it doesn't know, a missing function.
    Crashed(String),
    /// Nothing to judge: it depends on an order nobody promises, or runs for too long.
    Skipped(&'static str),
    /// It isn't a program at all: the checker or the reference rejects it.
    Invalid(String),
}

impl Verdict {
    /// The compiled code is wrong, or missing.
    pub fn fails(&self) -> bool {
        matches!(
            self,
            Verdict::Different(_) | Verdict::Unsupported(_) | Verdict::Crashed(_)
        )
    }

    /// The kind of failure, without its details.
    pub fn kind(&self) -> &'static str {
        match self {
            Verdict::Same => "same",
            Verdict::Different(_) => "different",
            Verdict::Unsupported(_) => "left out",
            Verdict::Crashed(_) => "crashed",
            Verdict::Skipped(_) => "skipped",
            Verdict::Invalid(_) => "invalid",
        }
    }
}

/// How an instance in a compiled map is played.
#[derive(Clone, Debug)]
pub struct Case {
    /// Its tree path.
    pub inst: String,
    pub runs: Vec<Run>,
    pub ticks: u64,
    /// The states compared: instance and name.
    pub states: Vec<(String, String)>,
    /// Only the chat lines that begin with this are its own.
    pub says: String,
}

impl Case {
    /// The instance of the only component called `name`, with every state in and under it.
    pub fn new(ex: &Expansion<'_>, name: &str, runs: &[Run], ticks: u64) -> Case {
        let root = ex.root.as_ref().unwrap();
        let is = |k: &Kind| matches!(k, Kind::Component { name: n, .. } if n == name);
        let n = root.walk().into_iter().find(|n| is(&n.kind)).unwrap();
        let states = n.walk().into_iter().flat_map(|n| {
            let at = n.path.to_string();
            n.states.iter().map(move |s| (at.clone(), s.name.clone()))
        });
        Case {
            inst: n.path.to_string(),
            runs: runs.to_vec(),
            ticks,
            states: states.collect(),
            says: String::new(),
        }
    }
}

/// What happened: the states after the load (or rather after what happened before tick 1) and after
/// every tick, and the chat.
#[derive(Clone, PartialEq, Debug)]
pub struct Story {
    pub states: Vec<Vec<i32>>,
    pub chat: Vec<(usize, String)>,
}

impl Story {
    /// The first difference, in words; `other` is what the compiled code did.
    fn differs(&self, other: &Story, case: &Case) -> Option<String> {
        for (tick, (a, b)) in self.states.iter().zip(&other.states).enumerate() {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                if x != y {
                    let (_, name) = &case.states[i];
                    return Some(format!("tick {tick}: `{name}` should be {x}, is {y}"));
                }
            }
        }
        for i in 0..self.chat.len().max(other.chat.len()) {
            let (a, b) = (self.chat.get(i), other.chat.get(i));
            if a != b {
                let show = |l: Option<&(usize, String)>| match l {
                    Some((p, t)) => format!("{}: \"{t}\"", PLAYERS[*p]),
                    None => "nothing".into(),
                };
                return Some(format!(
                    "chat line {i} should be {}, is {}",
                    show(a),
                    show(b)
                ));
            }
        }
        None
    }
}

/// Plays a case on the reference.
pub fn meant(
    ck: &Checked,
    ex: &Expansion<'_>,
    case: &Case,
    rolls: Rolls,
    newest_first: bool,
) -> Result<Story, Halt> {
    let index: &Index = &ex.initial.index;
    let mut m = Machine::new(ck, ex.root.as_ref().unwrap(), index).only(&case.inst);
    m.rolls = rolls;
    m.newest_first = newest_first;
    for p in PLAYERS {
        m.join(p);
    }
    m.load()?;
    let before = m.chat().len();
    let mut out = Story {
        states: Vec::new(),
        chat: Vec::new(),
    };
    for tick in 0..=case.ticks {
        if tick > 0 {
            m.tick()?;
        }
        for r in case.runs.iter().filter(|r| r.tick == tick) {
            match &r.what {
                Act::Call(f) => m.call(&case.inst, f, r.who)?,
                Act::Leave => m.leave(r.who.unwrap()),
                Act::Answer(a) => {
                    m.answer(r.who.unwrap(), a);
                }
            }
        }
        let of = |(i, n): &(String, String)| m.state(i, n).and_then(|v| as_score(ck, v));
        out.states.push(
            case.states
                .iter()
                .map(|s| of(s).unwrap_or(i32::MIN))
                .collect(),
        );
    }
    out.chat = m.chat().split_off(before);
    out.chat.retain(|(_, t)| t.starts_with(&case.says));
    Ok(out)
}

/// How the compiled map is loaded. The reference has one load; the compiled map has to agree
/// with it both ways.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Load {
    /// With its chunks there, as `/reload` does.
    Reload,
    /// A world's very first load (or a server start): the chunks come [`FIRST_LOAD_TICKS`] later,
    /// and what the load starts waits for them (docs/SCRIPT.md, "The first load"). The case is
    /// played from the tick that has run: "on load" means once the world is there.
    First,
}

/// The two ways every map is loaded.
pub const LOADS: [Load; 2] = [Load::Reload, Load::First];

/// How many ticks the chunks take to come on a first load, in the simulator (the 26.3 server took
/// 13 or 14: minecraft-tech.md, "A world's very first load").
pub const FIRST_LOAD_TICKS: u64 = 3;

/// The compiled map, loaded with these rolls, with everybody in the game.
pub fn loaded(ck: &Checked, ex: &Expansion<'_>, c: &Compiled, rolls: Rolls, how: Load) -> Sim {
    let mut s = Sim::new(&c.pack);
    s.poison = Some(Poison::new(ck, ex.root.as_ref().unwrap(), rolls as usize));
    s.cuts_off = true;
    s.roll_high = rolls == Rolls::High;
    for p in PLAYERS {
        s.join(p);
    }
    match how {
        Load::Reload => {
            s.call("m:load", None);
        }
        Load::First => {
            s.first_load("m:load", FIRST_LOAD_TICKS);
            // Until what the load starts has run (a map without frames runs it on load).
            let waits = |s: &Sim| s.score("#sys.boot", "m.var") == Some(1);
            for _ in 0..FIRST_LOAD_TICKS + 2 {
                if !waits(&s) {
                    break;
                }
                s.run_ticks(1);
            }
            assert!(!waits(&s), "the first load never ran what it starts");
        }
    }
    s
}

/// The map loaded each way, for each of [`ROLLS`]: what [`compare`] takes.
pub fn bases(ck: &Checked, ex: &Expansion<'_>, c: &Compiled) -> Vec<Sim> {
    ROLLS
        .into_iter()
        .flat_map(|r| LOADS.map(|l| loaded(ck, ex, c, r, l)))
        .collect()
}

/// Plays a case on a copy of the loaded map; the story, and how it left the map.
pub fn done(base: &Sim, case: &Case) -> (Story, Sim) {
    let mut s = base.clone();
    let mut out = Story {
        states: Vec::new(),
        chat: Vec::new(),
    };
    for tick in 0..=case.ticks {
        if tick > 0 {
            s.run_ticks(1);
        }
        for r in case.runs.iter().filter(|r| r.tick == tick) {
            match &r.what {
                Act::Call(f) => {
                    let at = fn_path(&crate::reference::path(&case.inst));
                    let who = r.who.filter(|p| !s.left.contains(p));
                    s.call(&format!("m:{at}/{f}"), who);
                    // A call from outside (a click, a handler) runs the calls that became ready
                    // once it is done, as the reference's `call` does; the function itself
                    // doesn't, since it is also called from inside other calls.
                    if s.functions.contains_key("m:sys/frame/drain") {
                        s.call("m:sys/frame/drain", None);
                    }
                }
                Act::Leave => s.leave(r.who.unwrap()),
                Act::Answer(a) => {
                    s.answer(r.who.unwrap(), a);
                }
            }
        }
        let of = |(i, n): &(String, String)| s.score(&format!("#{i}.{n}"), "m.state");
        out.states.push(
            case.states
                .iter()
                .map(|x| of(x).unwrap_or(i32::MIN))
                .collect(),
        );
        if s.cut_off {
            break;
        }
    }
    out.chat = s.chat.split_off(base.chat.len());
    out.chat.retain(|(_, t)| t.starts_with(&case.says));
    (out, s)
}

/// The two ways every program is played.
pub const ROLLS: [Rolls; 2] = [Rolls::Low, Rolls::High];

/// Judges one case of a compiled map; `bases` is the map loaded each way ([`bases`]).
pub fn compare(ck: &Checked, ex: &Expansion<'_>, bases: &[Sim], case: &Case) -> Verdict {
    for (rolls, bases) in ROLLS.into_iter().zip(bases.chunks(LOADS.len())) {
        let m = match meant(ck, ex, case, rolls, false) {
            Ok(m) => m,
            Err(Halt::Unsupported(_, w)) => return Verdict::Invalid(format!("the reference: {w}")),
            Err(_) => return Verdict::Skipped("too long"),
        };
        if meant(ck, ex, case, rolls, true).as_ref() != Ok(&m) {
            return Verdict::Skipped("calls due in the same tick");
        }
        for (how, base) in LOADS.into_iter().zip(bases) {
            let first = if how == Load::First {
                "after a first load, "
            } else {
                ""
            };
            match catch_unwind(AssertUnwindSafe(|| done(base, case))) {
                Ok((_, s)) if s.cut_off => {
                    return Verdict::Crashed(format!("{first}too many commands"));
                }
                Ok((d, _)) => {
                    if let Some(x) = m.differs(&d, case) {
                        return Verdict::Different(format!("{first}{x}"));
                    }
                }
                Err(e) => return Verdict::Crashed(format!("{first}{}", panic_text(e))),
            }
        }
    }
    Verdict::Same
}

fn panic_text(e: Box<dyn std::any::Any + Send>) -> String {
    let t = e.downcast_ref::<String>().cloned();
    let t = t.or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
    t.unwrap_or_else(|| "a panic".into())
}

/// The map all of `programs` are in: `p0`, `p1`... (those still in), and where each stands in the
/// source.
pub fn one_map(programs: &[Option<&Program>]) -> (String, Vec<std::ops::Range<usize>>) {
    let mut src = MOOD.to_string();
    let mut at = Vec::new();
    let mut uses = String::new();
    for (i, p) in programs.iter().enumerate() {
        let start = src.len();
        if let Some(p) = p {
            src.push_str(&p.source(&format!("p{i}")));
            uses.push_str(&format!("<p{i}/>"));
        }
        at.push(start..src.len());
    }
    src.push_str(&format!(
        "component m() {{\n    <map title=\"T\"><area length={{20}}>{uses}</area></map>\n}}\n"
    ));
    (src, at)
}

/// A compile-time warning that says something was left out of the compiled map.
pub fn left_out(d: &Diagnostic) -> bool {
    d.severity == Severity::Warning
        && (d.message.contains("isn't supported") || d.message.contains("never run"))
}

/// Compiles the programs in one map and calls `then` with it and which programs are in it. The
/// others are in the verdicts already: what doesn't check or compile is taken out, and the rest
/// tried again.
pub fn with_map<T>(
    programs: &[Program],
    seed: u64,
    then: impl FnOnce(&Checked, &Expansion<'_>, &Compiled, &mut Vec<Option<Verdict>>) -> T,
) -> (T, Vec<Option<Verdict>>) {
    let mut out: Vec<Option<Verdict>> = vec![None; programs.len()];
    for _ in 0..20 {
        let pick = |(p, v): (_, &Option<Verdict>)| v.is_none().then_some(p);
        let still: Vec<Option<&Program>> = programs.iter().zip(&out).map(pick).collect();
        let (src, at) = one_map(&still);
        let whose = |d: &Diagnostic| {
            let s = d.span.filter(|s| s.file.0 == 0)?;
            at.iter().position(|r| r.contains(&(s.start as usize)))
        };
        let ck = check_str(&src);
        let blame = |d: &Diagnostic, out: &mut Vec<Option<Verdict>>, invalid: bool| {
            let text = d.render(&ck.program.sources);
            let Some(i) = whose(d) else {
                panic!("a problem that belongs to no program:\n{text}");
            };
            out[i].get_or_insert(match invalid {
                true => Verdict::Invalid(text),
                // What a `when` reads is computed when the map is compiled, as far as it is known then.
                false if text.contains("division by zero") => Verdict::Skipped("a known zero"),
                false => Verdict::Unsupported(text),
            });
        };
        if ck.errors() > 0 {
            let ds = ck.program.diagnostics.iter().filter(|d| d.is_error());
            ds.for_each(|d| blame(d, &mut out, true));
            continue;
        }
        let c = match compile_flat(&ck, seed) {
            Ok(c) => c,
            Err(ds) => {
                ds.iter()
                    .filter(|d| d.is_error())
                    .for_each(|d| blame(d, &mut out, false));
                continue;
            }
        };
        for d in c.diagnostics.iter().filter(|d| left_out(d)) {
            if let Some(i) = whose(d) {
                out[i].get_or_insert(Verdict::Unsupported(d.render(&ck.program.sources)));
            }
        }
        let ex = crate::expand::expand_map(&ck, seed);
        let t = then(&ck, &ex, &c, &mut out);
        return (t, out);
    }
    panic!("too many programs the compiler rejects");
}

/// Judges programs, compiled together in one map.
pub fn judge(programs: &[Program]) -> Vec<Verdict> {
    let (_, out) = with_map(programs, 0, |ck, ex, c, out| {
        // A program alone that can't even be loaded: is it one?
        if let [p] = programs
            && let Some(case) = out[0]
                .is_none()
                .then(|| Case::new(ex, "p0", &p.runs, p.ticks))
        {
            match meant(ck, ex, &case, Rolls::Low, false) {
                Ok(_) => {}
                Err(Halt::Unsupported(_, w)) => out[0] = Some(Verdict::Invalid(w)),
                Err(_) => out[0] = Some(Verdict::Skipped("too long")),
            }
            if out[0].is_some() {
                return;
            }
        }
        let load = || bases(ck, ex, c);
        let bases = match catch_unwind(AssertUnwindSafe(load)) {
            Ok(b) if b.iter().all(|b| !b.cut_off) => b,
            Ok(_) if programs.len() == 1 => {
                out[0] = Some(Verdict::Crashed("too many commands on load".into()));
                return;
            }
            Err(e) if programs.len() == 1 => {
                out[0] = Some(Verdict::Crashed(panic_text(e)));
                return;
            }
            // One of them does that: half of them at a time.
            _ => {
                let (a, b) = programs.split_at(programs.len() / 2);
                let each = judge(a).into_iter().chain(judge(b));
                out.iter_mut().zip(each).for_each(|(o, v)| *o = Some(v));
                return;
            }
        };
        for (i, p) in programs.iter().enumerate() {
            if out[i].is_none() {
                let mut case = Case::new(ex, &format!("p{i}"), &p.runs, p.ticks);
                case.says = format!("p{i}: ");
                out[i] = Some(compare(ck, ex, &bases, &case));
            }
        }
    });
    out.into_iter().map(Option::unwrap).collect()
}
