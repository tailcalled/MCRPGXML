//! The reference interpreter: what a map's runtime scripts *mean*, run from the checked syntax
//! tree (LANGUAGE.md §9–§11; docs/SCRIPT.md, "The safety net").
//!
//! It shares nothing with the script compiler but the checker's tables, the expanded tree (which
//! instances exist, their params and initial states) and the evaluator's operators
//! ([`crate::expand::value`]), so it can judge compiled code. It is also meant to become the
//! basis of `rmlc test` (LANGUAGE.md, "Tests").
//!
//! - [`Machine::new`] takes a checked program and its expanded map; [`Machine::load`] sets the
//!   states and runs the `when` checks of a first load; then players [`join`](Machine::join),
//!   functions are [`call`](Machine::call)ed, and [`tick`](Machine::tick) lets time pass.
//! - What scripts show or do to the world is written down in order in [`Machine::trace`].
//! - Something it doesn't cover is [`Halt::Unsupported`] at the source, never a guess. World
//!   reads (inventories, entities) are the next thing `rmlc test` will need.
//!
//! **Order** is the language's: strictly left to right, each thing read when it is reached;
//! `&&`, `||`, `??` and `if` evaluate only the side they need; `x += f()` is `x = x + f()`.
//!
//! **Calls.** A function that never waits runs where it is called or started. One that can wait
//! (decided from its source, like the checker's policies) runs in *pieces*, each up to the next
//! wait:
//!
//! 1. A started call (`fork`, an event, a `when`, a call statement) runs at once, up to its first
//!    wait, whether or not it waits; then the starter goes on.
//! 2. Of the calls that can go on at once, the one that was started first goes first.
//! 3. Calls whose time has come are resumed one after another, oldest first; whatever such a
//!    piece starts or lets go on runs before the next of them.
//!
//! **Overlapping calls** (policies) are in `calls.rs`, questions (`choose`) in `choose.rs`.

mod calls;
mod choose;
mod eval;
mod reads;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::check::Checked;
use crate::check::types::{CompId, Ty};
use crate::expand::value::{Fixed, Read, Value};
use crate::expand::{Instance, Kind, Path};
use crate::reactive::Index;
use crate::syntax::ast::{self, Member, Policy};
use crate::syntax::source::Span;

pub use choose::AGAIN;

/// Why the interpreter stopped.
#[derive(Clone, PartialEq, Debug)]
pub enum Halt {
    /// Something the reference doesn't cover (what, in words).
    Unsupported(Span, String),
    /// More than [`Limits::steps`] statements and calls at once: it would never end.
    Steps,
    /// Calls nested deeper than [`Limits::depth`].
    Depth,
    /// Internal: the call being run was cancelled (`restarting`); caught where it was made.
    Cancelled,
}

/// Hang guards.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Statements and calls per [`Machine::call`], [`Machine::tick`] or [`Machine::load`].
    pub steps: usize,
    pub depth: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            steps: 20_000,
            depth: 60,
        }
    }
}

/// How `a~b`, `chance(p)` and `a | b` come out.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Rolls {
    /// Always the low end of the range, the first alternative, `chance` true (unless 0).
    #[default]
    Low,
    /// The high end, the last alternative, `chance` false (unless 1).
    High,
}

/// Something a script showed or did.
#[derive(Clone, PartialEq, Debug)]
pub struct Event {
    pub tick: u64,
    pub what: What,
}

#[derive(Clone, PartialEq, Debug)]
pub enum What {
    /// A chat line one player got.
    Chat { to: usize, text: String },
    /// A built-in that changes the world, as called, with its values: `sound(lamp, 0.50)`.
    World(String),
}

/// A component member with a body.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Body {
    /// `fn name`.
    Fn(String),
    /// The n-th `on event` of that event.
    On(String, usize),
    /// The n-th `when` (`ast::whens`).
    When(usize),
}

/// A function of one component instance: what a policy holds for.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Unit {
    pub inst: Path,
    pub body: Body,
}

/// The source of a [`Unit`].
#[derive(Clone, Copy)]
struct Source<'a> {
    policy: Option<Policy>,
    params: &'a [ast::Param],
    ret: Option<&'a ast::Type>,
    block: &'a ast::Block,
}

struct Player {
    name: String,
    online: bool,
}

/// A `when` block of one instance.
struct Watch<'a> {
    unit: Unit,
    decl: &'a ast::WhenDecl,
    reads: BTreeSet<(Path, String)>,
    /// The value the last check saw (`when x`: whether it held).
    last: Value,
}

pub struct Machine<'a> {
    ck: &'a Checked,
    root: &'a Instance,
    nodes: BTreeMap<Path, &'a Instance>,
    parent: BTreeMap<Path, Path>,
    index: &'a Index,
    states: BTreeMap<(Path, String), Value>,
    /// In the order they are checked: tree order, then the order they are written in.
    watches: Vec<Watch<'a>>,
    players: Vec<Player>,
    pub now: u64,
    pub trace: Vec<Event>,
    pub rolls: Rolls,
    pub limits: Limits,
    /// Resume calls whose time has come newest first instead of oldest first. The game doesn't
    /// promise that order, so a program should give the same either way: run it both ways to see.
    pub newest_first: bool,
    steps: usize,
    /// Every call that hasn't ended, by its number (they are numbered as they start).
    calls: BTreeMap<u32, calls::Call<'a>>,
    made: u32,
    /// The calls being run right now, outermost first.
    stack: Vec<u32>,
    /// Calls that wait and can go on at once.
    ready: BTreeSet<u32>,
    /// `queued` calls of functions that never wait, made while one runs.
    line: BTreeMap<Unit, VecDeque<calls::Start>>,
    waits: BTreeMap<(CompId, Body), bool>,
    started: bool,
}

impl<'a> Machine<'a> {
    /// The scripts of a map: `root` is its expanded tree, `index` its names
    /// (`crate::expand::Expansion`: `root`, `initial.index`).
    pub fn new(ck: &'a Checked, root: &'a Instance, index: &'a Index) -> Machine<'a> {
        let mut m = Machine {
            ck,
            root,
            nodes: BTreeMap::new(),
            parent: BTreeMap::new(),
            index,
            states: BTreeMap::new(),
            watches: Vec::new(),
            players: Vec::new(),
            now: 0,
            trace: Vec::new(),
            rolls: Rolls::Low,
            limits: Limits::default(),
            newest_first: false,
            steps: 0,
            calls: BTreeMap::new(),
            made: 0,
            stack: Vec::new(),
            ready: BTreeSet::new(),
            line: BTreeMap::new(),
            waits: BTreeMap::new(),
            started: false,
        };
        m.add(root, None);
        m
    }

    /// Only the scripts in and under the instance at `at` (one of many programs in a map): the
    /// rest of the map stays as it is.
    pub fn only(mut self, at: &str) -> Machine<'a> {
        if let Some(n) = self.nodes.get(&path(at)) {
            self.root = n;
        }
        self
    }

    fn add(&mut self, n: &'a Instance, parent: Option<&Path>) {
        self.nodes.entry(n.path.clone()).or_insert(n);
        if let Some(p) = parent {
            self.parent.insert(n.path.clone(), p.clone());
        }
        for c in &n.children {
            self.add(c, Some(&n.path));
        }
    }

    // --- driving it ---------------------------------------------------------------------------

    /// The map's first load: every state gets its initial value, then every `when` is checked
    /// once. A value that holds already counts as turning true; a `when ... changes` starts from
    /// what the value is now. Calls this starts that can wait begin in the first tick.
    pub fn load(&mut self) -> Result<(), Halt> {
        self.steps = 0;
        let insts: Vec<&'a Instance> = self.root.walk();
        for n in &insts {
            for s in &n.states {
                if s.static_at.is_some() {
                    return Err(Halt::Unsupported(n.span, "`static` state".into()));
                }
                let v = match &s.init {
                    Value::Runtime(r) => r.eval(&|r| self.known(r)).ok_or_else(|| {
                        Halt::Unsupported(n.span, format!("the initial value `{r}`"))
                    })?,
                    v => v.clone(),
                };
                let v = match self.state_type(n, &s.name) {
                    Some(t) => fit(v, &t),
                    None => v,
                };
                self.states.insert((n.path.clone(), s.name.clone()), v);
            }
        }
        for n in insts {
            let Some(members) = self.comp(&n.path).and_then(|c| self.ck.members(c)) else {
                continue;
            };
            for (i, (w, each)) in ast::whens(members).into_iter().enumerate() {
                if each.is_some() || w.static_kw.is_some() {
                    return Err(Halt::Unsupported(w.kw, "this kind of `when`".into()));
                }
                let reads = self.reads_of(&n.path, &w.cond)?;
                self.watches.push(Watch {
                    unit: Unit {
                        inst: n.path.clone(),
                        body: Body::When(i),
                    },
                    decl: w,
                    reads,
                    last: Value::Bool(false),
                });
            }
        }
        for i in 0..self.watches.len() {
            if self.watches[i].decl.changes.is_some() {
                self.watches[i].last = self.watched(i)?;
            }
        }
        for i in 0..self.watches.len() {
            self.check(i, None)?;
        }
        Ok(())
    }

    /// A runtime read whose value is a state's, now.
    fn known(&self, r: &Read) -> Option<Value> {
        match r {
            Read::State { owner, name } => self.states.get(&(path(owner), name.clone())).cloned(),
            Read::Field { of, field } => {
                let p = self.index.target(of)?;
                self.states.get(&(p, field.clone())).cloned()
            }
            _ => None,
        }
    }

    pub fn join(&mut self, name: &str) -> usize {
        self.players.push(Player {
            name: name.into(),
            online: true,
        });
        self.players.len() - 1
    }

    /// A player leaves the game: their calls go on without them.
    pub fn leave(&mut self, player: usize) {
        self.players[player].online = false;
    }

    /// The function `name` of the instance at `inst` is called from outside (a click, the
    /// console) by `player`, or by the server.
    pub fn call(&mut self, inst: &str, name: &str, player: Option<usize>) -> Result<(), Halt> {
        self.steps = 0;
        self.start(calls::Start {
            unit: Unit {
                inst: path(inst),
                body: Body::Fn(name.into()),
            },
            args: Vec::new(),
            player,
            waiter: None,
        })?;
        self.drain()
    }

    /// One game tick: `on start` once somebody is there, then the calls whose time has come; then
    /// the clock goes on. What is called between two ticks is that much later: if it waits one tick
    /// it goes on in the second tick from there, as the game has it.
    pub fn tick(&mut self) -> Result<(), Halt> {
        self.steps = 0;
        if !self.started && self.players.iter().any(|p| p.online) {
            self.started = true;
            self.start_event()?;
            self.drain()?;
        }
        let mut due: Vec<u32> = self.calls.keys().copied().collect();
        due.retain(|id| self.is_due(*id));
        if self.newest_first {
            due.reverse();
        }
        for id in due {
            if self.is_due(id) {
                self.resume(id)?;
                self.drain()?;
            }
        }
        self.now += 1;
        Ok(())
    }

    fn is_due(&self, id: u32) -> bool {
        self.ready.contains(&id)
            || self
                .calls
                .get(&id)
                .is_some_and(|c| c.due.is_some_and(|d| d <= self.now))
    }

    /// Whether no call is left waiting.
    pub fn idle(&self) -> bool {
        self.calls.is_empty()
    }

    /// The value of a component instance's state.
    pub fn state(&self, inst: &str, name: &str) -> Option<&Value> {
        self.states.get(&(path(inst), name.to_string()))
    }

    /// The chat lines so far: who got each, and its text.
    pub fn chat(&self) -> Vec<(usize, String)> {
        self.trace
            .iter()
            .filter_map(|e| match &e.what {
                What::Chat { to, text } => Some((*to, text.clone())),
                What::World(_) => None,
            })
            .collect()
    }

    // --- shared helpers -----------------------------------------------------------------------

    fn step(&mut self) -> Result<(), Halt> {
        self.steps += 1;
        if self.steps > self.limits.steps {
            return Err(Halt::Steps);
        }
        Ok(())
    }

    fn event(&mut self, what: What) {
        self.trace.push(Event {
            tick: self.now,
            what,
        });
    }

    fn chat_to(&mut self, to: usize, text: &str) {
        self.event(What::Chat {
            to,
            text: text.to_string(),
        });
    }

    /// A line for everyone.
    fn chat_all(&mut self, text: &str) {
        for p in 0..self.players.len() {
            if self.players[p].online {
                self.chat_to(p, text);
            }
        }
    }

    /// `p`, if they are still in the game.
    fn present(&self, p: Option<usize>) -> Option<usize> {
        p.filter(|p| self.players[*p].online)
    }

    /// The component instance at `p`.
    fn comp(&self, p: &Path) -> Option<CompId> {
        match &self.nodes.get(p)?.kind {
            Kind::Component { comp, .. } => Some(*comp),
            _ => None,
        }
    }

    fn source_of(&self, comp: CompId, body: &Body) -> Option<Source<'a>> {
        let members = self.ck.members(comp)?;
        let plain = |policy: Option<(Policy, Span)>, block: &'a ast::Block| Source {
            policy: policy.map(|p| p.0),
            params: &[],
            ret: None,
            block,
        };
        match body {
            Body::Fn(name) => members.iter().find_map(|m| match m {
                Member::Fn(f) if f.name.name == *name => Some(Source {
                    params: &f.params,
                    ret: f.ret.as_ref(),
                    ..plain(f.policy, &f.body)
                }),
                _ => None,
            }),
            Body::On(ev, n) => members
                .iter()
                .filter_map(|m| match m {
                    Member::On(o) if o.event.name == *ev => Some(o),
                    _ => None,
                })
                .nth(*n)
                .map(|o| Source {
                    params: &o.params,
                    ..plain(o.policy, &o.body)
                }),
            Body::When(n) => ast::whens(members)
                .get(*n)
                .map(|(w, _)| plain(w.policy, &w.body)),
        }
    }

    fn type_of(&self, t: &ast::Type) -> Option<Ty> {
        self.ck.table(t.span.file).types.get(&t.id).cloned()
    }

    fn state_type(&self, n: &Instance, name: &str) -> Option<Ty> {
        self.ck
            .members(self.comp(&n.path)?)?
            .iter()
            .find_map(|m| match m {
                Member::State(s) if s.name.name == name => self.type_of(&s.ty),
                _ => None,
            })
    }

    /// A piece of the source, for messages.
    fn text_of(&self, s: Span) -> &'a str {
        &self.ck.program.sources.get(s.file).text[s.start as usize..s.end as usize]
    }
}

/// A tree path as printed.
pub fn path(s: &str) -> Path {
    Path(s.split('/').map(String::from).collect())
}

/// A value as a place of type `t` holds it: an `int` widens to a `real`.
fn fit(v: Value, t: &Ty) -> Value {
    let real = match t {
        Ty::Real => true,
        Ty::Opt(t) => **t == Ty::Real,
        _ => false,
    };
    match v {
        Value::Int(n) if real => Value::Real(Fixed::from_int(n)),
        v => v,
    }
}

/// The value as the game keeps it in a score: an int, hundredths, 0 or 1, the place in the enum.
/// `None` for what has no score (text, `none`).
pub fn as_score(ck: &Checked, v: &Value) -> Option<i32> {
    match v {
        Value::Int(n) => Some(*n),
        Value::Real(f) => Some(f.0),
        Value::Bool(b) => Some(i32::from(*b)),
        Value::Enum { ty, variant } => {
            let e = ck.env.enums.iter().find(|e| e.name == *ty)?;
            Some(e.variants.iter().position(|x| x == variant)? as i32)
        }
        _ => None,
    }
}
