//! The flow IR (docs/proposals/script-ir.md; docs/SCRIPT.md, "Statements and continuations"): a
//! function of the runtime scripts as data, between the syntax tree and the mcfunction text.
//!
//! A [`Func`] has *registers* (compiler-internal variables, given a score name only when it is
//! printed) and *blocks*: steps that always run start to end, with a jump, a branch, a return or
//! a wait only at the end. Nothing in it is command text, except the opaque world commands of
//! the built-ins ([`Op::Run`]), so order, effects, waits and liveness are decided here:
//!
//! - [`stmt`] and [`expr`] build it from the source (and [`expr`] from the values expansion
//!   computed, "residuals"), strictly left to right: each thing is read when it is reached, and
//!   `&&`, `||`, `??` and `if` evaluate only the side they need (a side with effects gets blocks of
//!   its own; one without is computed as it stands).
//! - [`live`] finds which registers are live where: what a frame saves over a wait, what must be
//!   kept over a call (a score of the function's own), what is put on the stack around a call
//!   that can come back.
//! - [`link`] reads the call graph off the IR (calls, starts, the `when`s a store wakes): which
//!   calls can come back, which start a waiting call in place.
//! - [`print`] writes the commands: a block is a function ending in `return`, a jump is `return
//!   run function`, a comparison is fused into the `execute if` that uses it.
//!
//! Registers aren't SSA: scores are mutable, and leaving SSA would bring back the copies where the
//! old compiler's bugs lived. Blocks and temporaries are numbered by position in the function, so
//! the output is deterministic.

pub mod boxes;
pub mod choose;
pub mod expr;
pub mod link;
pub mod live;
pub mod native;
pub mod policy;
pub mod print;
pub mod stmt;
pub mod text;
pub mod value;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use super::UnitKey;
use super::names::{Holder, Names};
use crate::check::types::EnumId;
use crate::datapack::{Function, ResourceId};
use crate::expand::Path;
use crate::expand::value::Value;
use crate::syntax::source::{FileId, Span};
use crate::version::commands as cmd;

pub use text::Piece;

/// What a runtime number means: an `int` as is, a `real` in hundredths, a `bool` as 0/1, an
/// enum as its variant index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Num {
    Int,
    /// Hundredths.
    Real,
    Bool,
    Enum(EnumId),
}

pub type Reg = usize;
pub type Blk = usize;

/// A value the runtime machinery hands a handler (an event's values): a constant or a score.
#[derive(Clone, PartialEq, Debug)]
pub enum Opnd {
    Const(i32),
    Score(Holder),
}

impl Opnd {
    /// As a param of kind `to` holds it (an `int` constant widens to a `real`).
    pub fn coerce(&self, from: Num, to: Num) -> Opnd {
        match self {
            Opnd::Const(c) if from == Num::Int && to == Num::Real => {
                Opnd::Const(c.wrapping_mul(100))
            }
            o => o.clone(),
        }
    }
}

/// An operand: a constant or a register. A state is never an operand: reading one is an op.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arg {
    Const(i32),
    Reg(Reg),
}

impl Arg {
    pub fn konst(self) -> Option<i32> {
        match self {
            Arg::Const(c) => Some(c),
            Arg::Reg(_) => None,
        }
    }

    pub fn reg(self) -> Option<Reg> {
        match self {
            Arg::Reg(r) => Some(r),
            Arg::Const(_) => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arith {
    Add,
    Sub,
    /// int * int (wrapping).
    Mul,
    /// int / int, floored; by zero it leaves the left side.
    Div,
    Rem,
    /// real * real (the split contract, docs/EXPANSION.md "Numbers").
    RealMul,
    /// real / real (`floor(100·x / y)`; by zero `x`).
    RealDiv,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Cmp {
    /// The comparison with its sides swapped.
    pub fn flip(self) -> Cmp {
        match self {
            Cmp::Lt => Cmp::Gt,
            Cmp::Le => Cmp::Ge,
            Cmp::Gt => Cmp::Lt,
            Cmp::Ge => Cmp::Le,
            c => c,
        }
    }

    pub fn holds(self, a: i32, b: i32) -> bool {
        match self {
            Cmp::Eq => a == b,
            Cmp::Ne => a != b,
            Cmp::Lt => a < b,
            Cmp::Le => a <= b,
            Cmp::Gt => a > b,
            Cmp::Ge => a >= b,
        }
    }
}

/// Whose inventory an item check or change means (LANGUAGE.md §11).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Who {
    /// The player who caused the event (`@s`; nobody when the function runs as the server).
    Player,
    /// Every online player together.
    Party,
}

impl Who {
    pub fn selector(self) -> &'static str {
        match self {
            Who::Player => cmd::SELF,
            Who::Party => cmd::ALL_PLAYERS,
        }
    }
}

/// How a reactive value (docs/SCRIPT.md, "Reactive sources") notices that a check of the
/// world changed: through a source the runtime announces, or not at all (why, from the field
/// table: the checker's words).
#[derive(Clone, PartialEq, Debug)]
pub enum Seen {
    By(super::sources::Source),
    Not(crate::check::fields::Unseen),
}

/// A part of a command line: text, or the score holding an operand.
#[derive(Clone, PartialEq, Debug)]
pub enum Part {
    Lit(String),
    /// `<holder> <objective>` of the score holding it.
    Score(Arg),
}

/// What a register is, for its score's name.
#[derive(Clone, PartialEq, Debug)]
pub enum RegKind {
    /// A temporary: `#t<n>`, or `#<fn>.#t<n>` when it must outlive a call.
    Temp,
    /// A local: `#<fn>.<name>` (`x`, `x-2`...).
    Local(String),
    /// A score fixed by the calling convention (a param, its `.set`), or one that commands refer
    /// to by name (an entity id read by a selector): always live, never renamed.
    Fixed(Holder),
}

#[derive(Clone, PartialEq, Debug)]
pub struct RegInfo {
    pub num: Num,
    pub kind: RegKind,
}

/// One step. Each declares what it reads and writes; passes never reorder them.
#[derive(Clone, PartialEq, Debug)]
pub enum Op {
    Set(Reg, Arg),
    Math(Reg, Arith, Arg, Arg),
    Cmp(Reg, Cmp, Arg, Arg),
    Not(Reg, Arg),
    /// Bools of operands without effects (`a && b` where `b` has none): both are computed.
    And(Reg, Arg, Arg),
    Or(Reg, Arg, Arg),
    /// `if c { a } else { b }` of operands without effects.
    Select(Reg, Arg, Arg, Arg),
    /// Reads a score: a state, a score the runtime sets (`#<element>.dead`, `#sys.by`).
    Load(Reg, Holder),
    /// Writes a state. What watches it (`when` checks, reactive updates) runs right after: the
    /// link pass adds the calls when it is printed.
    Store(Holder, Arg),
    /// A uniform draw in `lo..=hi`.
    Draw(Reg, i32, i32),
    /// `chance(p)`: a draw below `p` hundredths.
    Chance(Reg, Arg),
    /// A check of the world: 1 when `execute <conds>` finds something, else 0.
    Test(Reg, String, Seen),
    /// A number from the world: the result of `<command>` run under `execute <context>`; 0 when
    /// the context finds nothing.
    Query(Reg, String, String, Seen),
    /// Takes `n` matching items, all or nothing; whether it took them. The party's take runs
    /// `helper` as the player who caused the event, then as each player.
    Take {
        out: Reg,
        who: Who,
        pred: String,
        n: i32,
        helper: Option<ResourceId>,
    },
    /// Calls a function that never waits, to its end: the arguments go into its params' scores.
    Call {
        key: UnitKey,
        func: ResourceId,
        args: Vec<(Holder, Arg)>,
        ret: Option<(Reg, Holder)>,
    },
    /// Starts a call without waiting for it (`fork`, `emit`, a handler): it runs at once, up to its
    /// first wait. `waits`: it gets a frame of its own.
    Start {
        key: UnitKey,
        func: ResourceId,
        args: Vec<(Holder, Arg)>,
        waits: bool,
    },
    /// World commands (a built-in): lines with operands in them. `calls_out`: they may run any
    /// function (spawning runs `spawn` handlers), so nothing is kept over them but what is saved.
    Run(Vec<Vec<Part>>, bool),
    /// A chat line, title or other text: `template` with `\u{0}` where the text component goes.
    Text {
        template: String,
        prefix: Vec<cmd::TextPart>,
        pieces: Vec<Piece>,
    },
    /// Runs block `body` (a sub-routine ending in [`End::Leave`]) under `execute <context>`: once
    /// per entity it finds, as it.
    Each(String, Blk),
    Comment(String),
}

/// How a call that waits goes on.
#[derive(Clone, PartialEq, Debug)]
pub enum Wake {
    /// After this many ticks.
    Ticks(Arg),
    /// Next tick, at the same block, keeping what it saved (a `wait until` that doesn't hold).
    Retry,
    /// When this call of a function that waits has ended.
    Call {
        key: UnitKey,
        args: Vec<(Holder, Arg)>,
    },
    /// When each of these blocks, run on a frame of its own, has ended.
    Parallel(Vec<Blk>),
}

/// How a block ends.
#[derive(Clone, PartialEq, Debug)]
pub enum End {
    Jump(Blk),
    Branch(Arg, Blk, Blk),
    /// The function ends (with its result).
    Return(Option<Arg>),
    /// The call waits, and goes on at the block.
    Wait(Wake, Blk),
    /// A sub-routine ([`Op::Each`]) ends; the code that ran it goes on.
    Leave,
    /// Goes on at the block as whoever `execute <context>` finds (the player who answered a
    /// question), or as before if it finds nobody.
    JumpAs(String, Blk),
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Block {
    pub ops: Vec<(Op, Span)>,
    /// `None` while it is built.
    pub end: Option<End>,
}

/// One function of the runtime scripts.
#[derive(Clone, PartialEq, Debug)]
pub struct Func {
    /// The function path: its scores are `#<path>.<name>`, its pieces `<path>.b<n>`.
    pub path: String,
    pub what: String,
    pub waits: bool,
    pub ret: Option<Num>,
    pub regs: Vec<RegInfo>,
    /// Registers live everywhere (scores commands name directly).
    pub pinned: Vec<Reg>,
    pub blocks: Vec<Block>,
    /// The entry block.
    pub entry: Blk,
}

impl Func {
    pub fn new(path: &str, what: &str, waits: bool, ret: Option<Num>) -> Func {
        Func {
            path: path.to_string(),
            what: what.to_string(),
            waits,
            ret,
            regs: Vec::new(),
            pinned: Vec::new(),
            blocks: vec![Block::default()],
            entry: 0,
        }
    }

    /// The registers an op reads.
    pub fn uses(op: &Op, out: &mut Vec<Reg>) {
        let mut a = |x: &Arg| {
            if let Arg::Reg(r) = x {
                out.push(*r);
            }
        };
        match op {
            Op::Set(_, x) | Op::Not(_, x) | Op::Store(_, x) | Op::Chance(_, x) => a(x),
            Op::Math(_, _, x, y) | Op::Cmp(_, _, x, y) | Op::And(_, x, y) | Op::Or(_, x, y) => {
                a(x);
                a(y);
            }
            Op::Select(_, c, x, y) => {
                a(c);
                a(x);
                a(y);
            }
            Op::Call { args, .. } | Op::Start { args, .. } => args.iter().for_each(|(_, x)| a(x)),
            Op::Run(lines, _) => {
                for p in lines.iter().flatten() {
                    if let Part::Score(x) = p {
                        a(x);
                    }
                }
            }
            Op::Text { pieces, .. } => text::args(pieces, &mut a),
            Op::Load(..)
            | Op::Draw(..)
            | Op::Test(..)
            | Op::Query(..)
            | Op::Take { .. }
            | Op::Each(..)
            | Op::Comment(_) => {}
        }
    }

    /// The register an op writes.
    pub fn def(op: &Op) -> Option<Reg> {
        match op {
            Op::Set(r, _)
            | Op::Math(r, ..)
            | Op::Cmp(r, ..)
            | Op::Not(r, _)
            | Op::And(r, ..)
            | Op::Or(r, ..)
            | Op::Select(r, ..)
            | Op::Load(r, _)
            | Op::Draw(r, ..)
            | Op::Chance(r, _)
            | Op::Test(r, ..)
            | Op::Query(r, ..) => Some(*r),
            Op::Take { out, .. } => Some(*out),
            Op::Call { ret, .. } => ret.as_ref().map(|(r, _)| *r),
            Op::Store(..)
            | Op::Start { .. }
            | Op::Run(..)
            | Op::Text { .. }
            | Op::Each(..)
            | Op::Comment(_) => None,
        }
    }

    /// Whether an op has no effect besides writing its register (it may be left out when that
    /// isn't read, and computed where its value is needed).
    pub fn pure(op: &Op) -> bool {
        matches!(
            op,
            Op::Set(..)
                | Op::Math(..)
                | Op::Cmp(..)
                | Op::Not(..)
                | Op::And(..)
                | Op::Or(..)
                | Op::Select(..)
                | Op::Load(..)
                | Op::Test(..)
                | Op::Query(..)
                | Op::Comment(_)
        )
    }

    /// The blocks an end goes on to (a wait's resume point and branches included).
    pub fn succs(end: &End) -> Vec<Blk> {
        match end {
            End::Jump(b) | End::JumpAs(_, b) => vec![*b],
            End::Branch(_, t, e) => vec![*t, *e],
            End::Wait(Wake::Parallel(bs), next) => {
                let mut v = bs.clone();
                v.push(*next);
                v
            }
            End::Wait(_, next) => vec![*next],
            End::Return(_) | End::Leave => Vec::new(),
        }
    }

    /// The same function with every jump to an empty block that only jumps on going straight to
    /// where that one goes.
    pub fn threaded(&self) -> Func {
        let mut f = self.clone();
        for _ in 0..f.blocks.len() {
            let mut changed = false;
            for b in 0..f.blocks.len() {
                let Some(End::Jump(x)) = f.blocks[b].end.clone() else {
                    continue;
                };
                if b == f.entry || x == b || !f.blocks[b].ops.is_empty() {
                    continue;
                }
                let to = |y: &mut Blk, changed: &mut bool| {
                    if *y == b {
                        *y = x;
                        *changed = true;
                    }
                };
                for blk in &mut f.blocks {
                    for (op, _) in &mut blk.ops {
                        if let Op::Each(_, y) = op {
                            to(y, &mut changed);
                        }
                    }
                    match &mut blk.end {
                        Some(End::Jump(y) | End::JumpAs(_, y)) => to(y, &mut changed),
                        Some(End::Branch(_, t, e)) => {
                            to(t, &mut changed);
                            to(e, &mut changed);
                        }
                        Some(End::Wait(w, next)) => {
                            to(next, &mut changed);
                            if let Wake::Parallel(bs) = w {
                                bs.iter_mut().for_each(|y| to(y, &mut changed));
                            }
                        }
                        _ => {}
                    }
                }
            }
            if !changed {
                break;
            }
        }
        f
    }

    /// The blocks reachable from the entry (sub-routines of [`Op::Each`] included), in order.
    pub fn reachable(&self) -> Vec<bool> {
        let mut seen = vec![false; self.blocks.len()];
        let mut todo = vec![self.entry];
        while let Some(b) = todo.pop() {
            if std::mem::replace(&mut seen[b], true) {
                continue;
            }
            for (op, _) in &self.blocks[b].ops {
                if let Op::Each(_, body) = op {
                    todo.push(*body);
                }
            }
            if let Some(e) = &self.blocks[b].end {
                todo.extend(Func::succs(e));
            }
        }
        seen
    }
}

/// A name in a function's scope.
#[derive(Clone, PartialEq, Debug)]
pub enum Local {
    /// An element (an element param, fixed per unit; a `for` over elements).
    Elem(Path),
    /// A number in a register.
    Var(Reg),
    /// A number that may be none: its value, and a bool that is 1 while it is set.
    Opt(Reg, Reg),
    /// Text known at compile time (a `let` of a constant string).
    Text(String),
    /// One entity of an element with many (a spawner's mob, in its handler): the element, and
    /// the score holding which one (its `<ns>.eid`).
    Ent(Path, Holder),
    /// Any entity or none (`by` in a `hurt` handler): the score holding its `<ns>.eid` (0: none).
    AnyEnt(Holder),
    /// A `Player` param: the player the call runs as.
    Player,
    /// A player chosen at runtime (`let p = party.random();`).
    Picked(Picked),
    /// A value known when the map is compiled (a `{% for %}`'s variable inside `<text>`).
    Const(Value),
}

/// A player other than the one a call runs as: `party.random()` (LANGUAGE.md §11).
#[derive(Clone, PartialEq, Debug)]
pub enum Picked {
    /// Any one online player, chosen where it is used (`execute as @r`).
    Random,
    /// The player holding this tag (a `party.random()` kept in a `let` and used more than once:
    /// chosen once, then tagged).
    Tag(String),
}

/// The scope a lookup sees (for helpers outside the builder: entities, places).
pub struct Lx<'s> {
    pub inst: &'s Path,
    pub file: FileId,
    pub scope: &'s [(String, Local)],
}

impl Lx<'_> {
    pub fn local(&self, name: &str) -> Option<&Local> {
        self.scope
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, l)| l)
    }
}

/// Where the builder is, to go back to if a statement turns out unsupported.
#[derive(Clone, Copy)]
pub struct Mark {
    cur: Blk,
    ops: usize,
    blocks: usize,
    regs: usize,
    scope: usize,
}

/// Builds one [`Func`]: the block being filled, the scope, the names of locals.
pub struct Fb {
    pub f: Func,
    pub cur: Blk,
    pub inst: Path,
    pub file: FileId,
    pub scope: Vec<(String, Local)>,
    /// The unit being compiled (`None` for a value).
    pub unit: Option<UnitKey>,
    /// How many locals of each name there are ([`Fb::local_name`]).
    pub lets: BTreeMap<String, usize>,
    /// Inside a `parallel` branch: the scope length where it starts.
    pub par_mark: Option<usize>,
    /// The last dialogue line (speaker, and its text when plain): a `choose` dialog's title.
    pub last_line: Option<(String, Option<String>)>,
    /// Counters for names of extra functions (`spawn`, `wave`).
    pub counters: BTreeMap<&'static str, usize>,
    /// The span of the statement being built (for the ops' spans).
    pub at: Span,
    /// The frame's id, once a `choose` needed it.
    pub fid: Option<Reg>,
}

impl Fb {
    pub fn new(f: Func, inst: &Path, file: FileId, unit: Option<UnitKey>, at: Span) -> Fb {
        Fb {
            f,
            cur: 0,
            inst: inst.clone(),
            file,
            scope: Vec::new(),
            unit,
            lets: BTreeMap::new(),
            par_mark: None,
            last_line: None,
            counters: BTreeMap::new(),
            at,
            fid: None,
        }
    }

    pub fn lx(&self) -> Lx<'_> {
        Lx {
            inst: &self.inst,
            file: self.file,
            scope: &self.scope,
        }
    }

    pub fn local(&self, name: &str) -> Option<&Local> {
        self.scope
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, l)| l)
    }

    pub fn reg(&mut self, num: Num) -> Reg {
        self.f.regs.push(RegInfo {
            num,
            kind: RegKind::Temp,
        });
        self.f.regs.len() - 1
    }

    /// A register for a new local called `name`: its score is `x`, then `x-2`... for further
    /// locals called `x`, so an inner block's `x` never writes over an outer one.
    pub fn local_reg(&mut self, name: &str, num: Num) -> Reg {
        let n = self.local_name(name);
        self.f.regs.push(RegInfo {
            num,
            kind: RegKind::Local(n),
        });
        self.f.regs.len() - 1
    }

    pub fn local_name(&mut self, name: &str) -> String {
        let n = self.lets.entry(name.to_string()).or_insert(0);
        *n += 1;
        if *n == 1 {
            name.to_string()
        } else {
            format!("{name}-{n}")
        }
    }

    /// A register with a fixed score (a param); `pinned`: live everywhere.
    pub fn fixed_reg(&mut self, h: Holder, num: Num, pinned: bool) -> Reg {
        self.f.regs.push(RegInfo {
            num,
            kind: RegKind::Fixed(h),
        });
        let r = self.f.regs.len() - 1;
        if pinned {
            self.f.pinned.push(r);
        }
        r
    }

    pub fn num_of(&self, a: Arg, or: Num) -> Num {
        match a {
            Arg::Reg(r) => self.f.regs[r].num,
            Arg::Const(_) => or,
        }
    }

    pub fn new_block(&mut self) -> Blk {
        self.f.blocks.push(Block::default());
        self.f.blocks.len() - 1
    }

    pub fn op(&mut self, op: Op) {
        let at = self.at;
        self.f.blocks[self.cur].ops.push((op, at));
    }

    /// Ends the current block. Code after it (unreachable: after a `return`) goes into a block
    /// nothing reaches, left out when printed.
    pub fn end(&mut self, e: End) {
        if self.f.blocks[self.cur].end.is_none() {
            self.f.blocks[self.cur].end = Some(e);
        }
        let dead = self.new_block();
        self.cur = dead;
    }

    /// Ends the current block with `e` and goes on in `next`.
    pub fn end_to(&mut self, e: End, next: Blk) {
        if self.f.blocks[self.cur].end.is_none() {
            self.f.blocks[self.cur].end = Some(e);
        }
        self.cur = next;
    }

    pub fn jump_to(&mut self, next: Blk) {
        self.end_to(End::Jump(next), next);
    }

    pub fn mark(&self) -> Mark {
        Mark {
            cur: self.cur,
            ops: self.f.blocks[self.cur].ops.len(),
            blocks: self.f.blocks.len(),
            regs: self.f.regs.len(),
            scope: self.scope.len(),
        }
    }

    /// Back to `m`: what was built since is gone.
    pub fn rollback(&mut self, m: Mark) {
        self.f.blocks.truncate(m.blocks);
        self.cur = m.cur;
        self.f.blocks[m.cur].ops.truncate(m.ops);
        self.f.blocks[m.cur].end = None;
        self.f.regs.truncate(m.regs);
        self.f.pinned.retain(|r| *r < m.regs);
        self.scope.truncate(m.scope);
    }

    /// Whether everything built since `m` is ops without effects in the same block.
    pub fn quiet_since(&self, m: Mark) -> bool {
        self.cur == m.cur
            && self.f.blocks.len() == m.blocks
            && self.f.blocks[m.cur].ops[m.ops..]
                .iter()
                .all(|(op, _)| Func::pure(op))
    }

    /// The function, with every block that was left open returning.
    pub fn finish(mut self) -> Func {
        for b in &mut self.f.blocks {
            if b.end.is_none() {
                b.end = Some(End::Return(None));
            }
        }
        self.f
    }
}

/// Score holders the party's take hands to its helper: how many are still to take, and how
/// many this player gives. (`.` can't be in a function path or a name, so a holder with two
/// dots can't collide with a generated one.)
pub fn take_holders(names: &Names) -> (Holder, Holder) {
    (
        Holder {
            name: "#rml.take.rem".into(),
            obj: names.var_obj.clone(),
        },
        Holder {
            name: "#rml.take.got".into(),
            obj: names.var_obj.clone(),
        },
    )
}

/// The body of a party take's helper: run as one player, it takes `min(rem, what they carry)`
/// of `pred` and lowers `rem` by that. `clear` takes a literal count, so the amount is removed
/// in powers of two (`n` is the most a take asks for).
pub fn take_helper(names: &Names, pred: &str, n: i32) -> Function {
    let (rem, got) = take_holders(names);
    let mut f = Function::new();
    f.comment("party.take: take what this player can of what is still to take.");
    f.cmd(cmd::when(
        &cmd::matches(&rem.name, &rem.obj, "..0"),
        &cmd::return_value(0),
    ));
    f.cmd(cmd::store_result(
        &got.name,
        &got.obj,
        &cmd::count_items(cmd::SELF, pred),
    ));
    f.cmd(cmd::score_op(&got.name, &got.obj, "<", &rem.name, &rem.obj));
    f.cmd(cmd::score_op(
        &rem.name, &rem.obj, "-=", &got.name, &got.obj,
    ));
    let mut p = 1;
    while p <= n / 2 {
        p *= 2;
    }
    while p >= 1 {
        let at_least = cmd::matches(&got.name, &got.obj, &format!("{p}.."));
        f.cmd(cmd::when(&at_least, &cmd::clear_items(cmd::SELF, pred, p)));
        f.cmd(cmd::when(
            &at_least,
            &cmd::score_add(&got.name, &got.obj, -p),
        ));
        p /= 2;
    }
    f.cmd(cmd::return_value(1));
    f
}
