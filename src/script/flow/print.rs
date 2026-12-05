//! IR to mcfunction.
//!
//! - **Blocks** are functions ending in `return`, so `return run function X` (a jump) ends the
//!   caller with X's result; a block reached by one plain jump is written into the block before
//!   it, and the `then` side of an `if` without `else` is run with `execute if ... run function`
//!   and falls through.
//! - **Registers** get scores: a local `#<fn>.<name>`, a temporary `#t<n>`, or `#<fn>.#t<n>` when
//!   it must outlive a call (another function may use the shared ones). A read of a state used
//!   once, with nothing in between that could change it, reads the state's score itself.
//! - **Conditions** are fused into the `execute` that uses them when they are computed right
//!   before it (`execute if score #x matches 4.. run ...`).
//! - **Calls that can come back** (to this function, or through the frame runtime, after which
//!   only what is saved survives) save the registers live over them on a stack in command storage
//!   (`<ns>:rt stack`), two commands per value each way.
//! - **Waits** end a piece: `#sys.pc`, `#sys.ticks`, `#sys.status` for the frame runtime
//!   ([`crate::script::frames`]), which saves the registers live where the call goes on.
//!
//! Numbers follow the evaluator exactly (docs/EXPANSION.md, "Numbers"): every operation computes
//! into a score that holds its left side first (so a division by zero leaves it); `real * real`
//! and `real / real` run the shared helpers `sys/math/rmul` and `sys/math/rdiv`.

use std::collections::{BTreeMap, BTreeSet};

use super::live::Live;
use super::text::{self, Scores};
use super::{Arg, Arith, Blk, Cmp, End, Func, Op, Part, Reg, RegKind, Wake, Who};
use crate::datapack::{Function, ResourceId};
use crate::script::frames::{self, UnitFrame};
use crate::script::names::Holder;
use crate::script::{Compiler, UnitKey};
use crate::version::commands as cmd;

/// What a function is printed as.
#[derive(Clone, Debug)]
pub enum Mode {
    /// A unit; `wrapped`: a policy wrapper is its public function, the body starts at a block.
    Unit { key: UnitKey, wrapped: bool },
    /// A value computed into `out` (a reactive condition, a `when` value): entry at `entry`.
    Value { out: Holder, entry: ResourceId },
}

/// What printing a function made.
pub struct Printed {
    pub fns: Vec<(ResourceId, Function)>,
    /// For a unit that waits: what the frame runtime needs.
    pub frame: UnitFrame,
    /// A value of a single block: its commands (to go into the function that needs it), and its
    /// result.
    pub inline: Option<(Function, Res)>,
}

/// Where a value ended up.
#[derive(Clone, Debug)]
pub enum Res {
    Const(i32),
    Score(Holder),
    /// An `execute` condition that holds when it is 1 (a bool computed right before).
    Cond(String),
}

impl Res {
    /// The condition "it is true" (`var`: the variables' objective).
    pub fn cond(&self, var: &str) -> String {
        match self {
            Res::Const(c) => const_cond(*c != 0, var),
            Res::Score(h) => cmd::matches(&h.name, &h.obj, "1"),
            Res::Cond(c) => c.clone(),
        }
    }
}

/// A condition that always holds, or never: a score nobody sets is never 0.
pub fn const_cond(holds: bool, var: &str) -> String {
    if holds {
        format!("unless score #sys.never {var} matches 0")
    } else {
        format!("if score #sys.never {var} matches 0")
    }
}

/// Ops after which nothing read before may be assumed unchanged: what writes state or runs
/// other functions.
fn barrier(op: &Op) -> bool {
    matches!(
        op,
        Op::Store(..)
            | Op::Call { .. }
            | Op::Start { .. }
            | Op::Run(..)
            | Op::Take { .. }
            | Op::Each(..)
    )
}

struct P<'f> {
    f: &'f Func,
    mode: Mode,
    names: crate::script::names::Names,
    /// Score per register (after aliasing).
    holders: Vec<Holder>,
    /// Registers that are a state's score read once, right where it is used.
    aliased: Vec<bool>,
    /// Ops not printed (fused into what uses them): (block, op index).
    fused: BTreeSet<(Blk, usize)>,
    /// The ops of the fused bools, by register.
    cond_ops: BTreeMap<Reg, Op>,
    preds: Vec<usize>,
    /// Resume points: pc per block.
    pcs: BTreeMap<Blk, i32>,
    /// Blocks run as sub-routines (`Each`), never written into another.
    subs: BTreeSet<Blk>,
    /// Then-blocks run with `execute if ... run function` (they fall through).
    falls: BTreeSet<Blk>,
    printed: BTreeSet<Blk>,
    out: Vec<(ResourceId, Function)>,
    /// Scratch temporaries' next number.
    scratch: usize,
    frame: UnitFrame,
    /// Per (block, op): the registers to save on the stack around it, and whether the cut
    /// checks follow it.
    saves: BTreeMap<(Blk, usize), (Vec<Reg>, bool)>,
    /// Lines run after each boundary in a chain that can be cut (`return 0` when it is).
    cut_check: Vec<String>,
    /// Watchers of each state stored.
    watchers: BTreeMap<Holder, Vec<ResourceId>>,
    /// Chain bookkeeping around starts (`Some`: the map has restarting units).
    chain: Option<String>,
    starts_chain: BTreeSet<(Blk, usize)>,
}

impl<'a> Compiler<'a> {
    /// Prints `f`. `base`: the first number for its shared temporaries (several values printed
    /// into one function don't share them).
    pub fn print(&mut self, f: &Func, mode: Mode, base: &mut usize) -> Printed {
        let threaded = f.threaded();
        let f = &threaded;
        let me = match &mode {
            Mode::Unit { key, .. } => Some(key.clone()),
            Mode::Value { .. } => None,
        };
        let reach = f.reachable();
        let live = Live::of(f);
        let n = f.regs.len();
        // Predecessors, resume points, sub-routines.
        let mut preds = vec![0; f.blocks.len()];
        let mut pcs = BTreeMap::new();
        let mut subs = BTreeSet::new();
        if f.waits {
            pcs.insert(f.entry, 1);
        }
        let mut resume = Vec::new();
        for (b, blk) in f.blocks.iter().enumerate() {
            if !reach[b] {
                continue;
            }
            for (op, _) in &blk.ops {
                if let Op::Each(_, body) = op {
                    subs.insert(*body);
                }
            }
            if let Some(e) = &blk.end {
                for s in Func::succs(e) {
                    preds[s] += 1;
                }
                match e {
                    End::Wait(Wake::Parallel(bs), next) => {
                        resume.extend(bs.iter().copied());
                        resume.push(*next);
                    }
                    End::Wait(_, next) => resume.push(*next),
                    _ => {}
                }
            }
        }
        resume.sort_unstable();
        resume.dedup();
        for b in resume {
            if !pcs.contains_key(&b) {
                let pc = pcs.len() as i32 + 1;
                pcs.insert(b, pc);
            }
        }
        // Uses per register.
        let mut uses = vec![0usize; n];
        let mut use_at: Vec<Option<(Blk, usize)>> = vec![None; n];
        for (b, blk) in f.blocks.iter().enumerate() {
            if !reach[b] {
                continue;
            }
            for (i, (op, _)) in blk.ops.iter().enumerate() {
                let mut u = Vec::new();
                Func::uses(op, &mut u);
                for r in u {
                    uses[r] += 1;
                    use_at[r] = Some((b, i));
                }
            }
            if let Some(e) = &blk.end {
                let mut u = Vec::new();
                end_regs(e, &mut u);
                for r in u {
                    uses[r] += 1;
                    use_at[r] = Some((b, blk.ops.len()));
                }
            }
        }
        // Boundaries: what must outlive them, and what goes on the stack.
        let mut crosses = vec![false; n];
        let mut saves = BTreeMap::new();
        let mut starts_chain = BTreeSet::new();
        let cuts = self.link.cuts;
        let in_chain = me.as_ref().is_some_and(|k| self.link.in_chain.contains(k));
        for (b, blk) in f.blocks.iter().enumerate() {
            if !reach[b] {
                continue;
            }
            let after = live.after_ops(f, b);
            for (i, (op, _)) in blk.ops.iter().enumerate() {
                let Some((targets, any)) = self.boundary(op) else {
                    continue;
                };
                let mut across: Vec<Reg> = (0..n)
                    .filter(|r| after[i][*r] && Func::def(op) != Some(*r))
                    .collect();
                for r in &across {
                    crosses[*r] = true;
                }
                let mut stack = any;
                for t in &targets {
                    let back = me.as_ref().is_some_and(|m| self.link.reaches(t, m));
                    if back || self.link.runs_frames(t) {
                        stack = true;
                    }
                }
                let may_cut = cuts && targets.iter().any(|t| self.link.to_restart.contains(t));
                let check = may_cut && in_chain;
                if !stack {
                    across.clear();
                }
                if cuts && matches!(op, Op::Start { .. }) && may_cut {
                    starts_chain.insert((b, i));
                }
                if !across.is_empty() || check {
                    saves.insert((b, i), (across, check));
                }
            }
        }
        // Live where a call goes on: kept on the frame.
        let mut frame_regs = BTreeSet::new();
        for (b, _) in pcs.iter() {
            for (r, l) in live.live_in[*b].iter().enumerate() {
                if *l {
                    frame_regs.insert(r);
                    crosses[r] = true;
                }
            }
        }
        for r in &f.pinned {
            crosses[*r] = true;
            if f.waits {
                frame_regs.insert(*r);
            }
        }
        let names = self.names.clone();
        let path = match &mode {
            Mode::Unit { .. } => f.path.clone(),
            Mode::Value { entry, .. } => entry.path.clone(),
        };
        let mut holders: Vec<Holder> = (0..n)
            .map(|r| match &f.regs[r].kind {
                RegKind::Fixed(h) => h.clone(),
                RegKind::Local(name) => names.var(&path, name),
                // A value of the runtime machinery keeps what outlives a call in a score of the
                // runtime (its function is no call of its own: `#sys.<function>.#t<n>`).
                RegKind::Temp if crosses[r] && matches!(mode, Mode::Value { .. }) => {
                    names.sys(&format!("{path}.#t{}", *base + r))
                }
                RegKind::Temp if crosses[r] => names.var(&path, &format!("#t{}", *base + r)),
                RegKind::Temp => names.temp(None, *base + r),
            })
            .collect();
        // Reads used once, right where they are read: the cell itself.
        let mut aliased = vec![false; n];
        for (b, blk) in f.blocks.iter().enumerate() {
            if !reach[b] {
                continue;
            }
            for (i, (op, _)) in blk.ops.iter().enumerate() {
                let (r, cell) = match op {
                    Op::Load(r, h) => (*r, h.clone()),
                    Op::Call {
                        ret: Some((r, h)), ..
                    } => (*r, h.clone()),
                    _ => continue,
                };
                if uses[r] != 1 || f.pinned.contains(&r) || crosses[r] {
                    continue;
                }
                let Some((ub, ui)) = use_at[r] else { continue };
                if ub != b || ui <= i {
                    continue;
                }
                if blk.ops[i + 1..ui].iter().any(|(o, _)| barrier(o)) {
                    continue;
                }
                aliased[r] = true;
                holders[r] = cell;
            }
        }
        // Bools used once, right where they are made: fused into the `execute` that uses them.
        let mut fused = BTreeSet::new();
        let mut cond_ops = BTreeMap::new();
        for (b, blk) in f.blocks.iter().enumerate() {
            if !reach[b] {
                continue;
            }
            let n = blk.ops.len();
            let mut user: BTreeMap<usize, usize> = BTreeMap::new();
            for (i, (op, _)) in blk.ops.iter().enumerate() {
                let Some(r) = Func::def(op) else { continue };
                let kind = matches!(op, Op::Cmp(..) | Op::Not(..) | Op::And(..))
                    || matches!(op, Op::Test(_, c, _) if super::expr::plain_test(c));
                if !kind || uses[r] != 1 || f.pinned.contains(&r) || crosses[r] {
                    continue;
                }
                let Some((ub, j)) = use_at[r] else { continue };
                if ub != b || j <= i {
                    continue;
                }
                let me = Arg::Reg(r);
                let ok = if j == n {
                    matches!(&blk.end, Some(End::Branch(x, ..)) if *x == me)
                } else {
                    match &blk.ops[j].0 {
                        Op::And(_, x, y) | Op::Or(_, x, y) => *x == me || *y == me,
                        Op::Not(_, x) => *x == me,
                        Op::Select(_, c, x, y) => *c == me && *x != me && *y != me,
                        _ => false,
                    }
                };
                if ok {
                    user.insert(i, j);
                }
            }
            for (&i, &j) in &user {
                // Where it is finally written: through the users fused in turn.
                let mut end = j;
                while let Some(&k) = user.get(&end) {
                    end = k;
                }
                if blk.ops[i + 1..end.min(n)].iter().any(|(o, _)| barrier(o)) {
                    continue;
                }
                let op = blk.ops[i].0.clone();
                if let Some(r) = Func::def(&op) {
                    fused.insert((b, i));
                    cond_ops.insert(r, op);
                }
            }
        }
        let watchers = self.watchers.clone();
        let mut p = P {
            f,
            mode: mode.clone(),
            names,
            holders,
            aliased,
            fused,
            cond_ops,
            preds,
            pcs: pcs.clone(),
            subs,
            falls: BTreeSet::new(),
            printed: BTreeSet::new(),
            out: Vec::new(),
            scratch: *base + n,
            frame: UnitFrame::default(),
            saves,
            cut_check: Vec::new(),
            watchers,
            chain: None,
            starts_chain,
        };
        if cuts && in_chain {
            p.cut_check = self.cut_lines(me.as_ref());
        }
        if cuts {
            p.chain = Some(self.names.ns.clone());
        }
        // Then-blocks that fall through (`if c { A }; REST`).
        let chain_mode = !p.cut_check.is_empty();
        for blk in &f.blocks {
            if let Some(End::Branch(Arg::Reg(_), t, e)) = &blk.end
                && p.preds[*t] == 1
                && !p.pcs.contains_key(t)
                && !p.subs.contains(t)
                && t != e
                && f.blocks[*t].end == Some(End::Jump(*e))
                && !chain_mode
                && !p.falls.contains(t)
            {
                p.falls.insert(*t);
                p.preds[*e] -= 1;
            }
        }
        // Single-block value: printed inline.
        if let Mode::Value { .. } = &mode
            && f.blocks[f.entry]
                .end
                .as_ref()
                .is_some_and(|e| matches!(e, End::Return(_)))
        {
            let mut g = Function::new();
            let res = p.inline_value(self, &mut g);
            *base = p.scratch;
            return Printed {
                fns: p.out,
                frame: p.frame,
                inline: Some((g, res)),
            };
        }
        // Every block that is a function of its own.
        let mut todo: Vec<Blk> = vec![f.entry];
        todo.extend(p.pcs.keys().copied());
        todo.extend(p.subs.iter().copied());
        let mut i = 0;
        while i < todo.len() {
            let b = todo[i];
            i += 1;
            if !p.printed.insert(b) {
                continue;
            }
            let mut g = Function::new();
            if b == f.entry {
                g.comment(&f.what);
            }
            let more = p.block(self, b, &mut g);
            todo.extend(more);
            let id = p.id(b);
            p.out.push((id, g));
        }
        if f.waits {
            p.frame.regs = frame_regs.iter().map(|r| p.holders[*r].clone()).collect();
            for (b, pc) in &pcs {
                p.frame.pcs.push((*pc, p.id(*b)));
            }
            p.frame.pcs.sort_by_key(|(pc, _)| *pc);
        }
        *base = p.scratch;
        Printed {
            fns: p.out,
            frame: p.frame,
            inline: None,
        }
    }

    /// The units an op runs in place, and whether it may run anything at all.
    fn boundary(&self, op: &Op) -> Option<(Vec<UnitKey>, bool)> {
        match op {
            Op::Call { key, .. } | Op::Start { key, .. } => Some((vec![key.clone()], false)),
            Op::Store(h, _) => {
                let w = self.watchers.get(h)?;
                if w.is_empty() {
                    return None;
                }
                Some((self.woken(h), false))
            }
            Op::Run(_, true) => Some((Vec::new(), true)),
            _ => None,
        }
    }

    /// The checks after something that can start a running `restarting` call over: stop when
    /// this chain is being cut (and, in the restarting function itself, end the cut there).
    fn cut_lines(&self, me: Option<&UnitKey>) -> Vec<String> {
        let var = &self.names.var_obj;
        let mut out = Vec::new();
        if let Some(k) = me
            && self.link.restarting.contains(k)
            && let Some(u) = self.units.get(k)
            && !u.is_async
        {
            let mine = self.names.var(&u.path, "#me");
            out.push(format!(
                "execute if score #sys.cut {var} = {} {} run return run function {}",
                mine.name,
                mine.obj,
                self.names.id(&format!("{}.cut", u.path))
            ));
        }
        out.push(format!(
            "execute unless score #sys.cut {var} matches 0 if score #sys.chain {var} = #sys.cutchain {var} run return 0"
        ));
        out
    }
}

/// Whether a condition is one `if`/`unless` test (it can be turned round).
fn single(cond: &str) -> bool {
    (cond.starts_with("if ") || cond.starts_with("unless "))
        && cond.matches(" if ").count() + cond.matches(" unless ").count() == 0
        && !cond.contains(" as ")
        && !cond.contains(" at ")
}

fn end_regs(e: &End, out: &mut Vec<Reg>) {
    let mut a = |x: &Arg| {
        if let Arg::Reg(r) = x {
            out.push(*r);
        }
    };
    match e {
        End::Branch(c, ..) => a(c),
        End::Return(Some(x)) => a(x),
        End::Wait(Wake::Ticks(x), _) => a(x),
        End::Wait(Wake::Call { args, .. }, _) => args.iter().for_each(|(_, x)| a(x)),
        _ => {}
    }
}

impl P<'_> {
    fn base(&self) -> String {
        match &self.mode {
            Mode::Unit { .. } => self.f.path.clone(),
            Mode::Value { entry, .. } => entry.path.clone(),
        }
    }

    /// The function a block is printed as.
    fn id(&self, b: Blk) -> ResourceId {
        if b == self.f.entry {
            match &self.mode {
                Mode::Unit { wrapped: false, .. } if !self.f.waits => {
                    return self.names.id(&self.f.path);
                }
                Mode::Value { entry, .. } => return entry.clone(),
                _ => {}
            }
        }
        self.names.id(&format!("{}.b{b}", self.base()))
    }

    fn var(&self) -> &str {
        &self.names.var_obj
    }

    fn scratch_h(&mut self) -> Holder {
        let h = self.names.temp(None, self.scratch);
        self.scratch += 1;
        h
    }

    /// `holder obj` of a register.
    fn h(&self, r: Reg) -> &Holder {
        &self.holders[r]
    }

    /// The score holding `a` (a scratch one for a constant).
    fn score(&mut self, g: &mut Function, a: Arg) -> Holder {
        match a {
            Arg::Reg(r) => self.holders[r].clone(),
            Arg::Const(c) => {
                let t = self.scratch_h();
                g.cmd(cmd::score_set(&t.name, &t.obj, c));
                t
            }
        }
    }

    /// `dst = a`.
    fn put(&self, g: &mut Function, dst: &Holder, a: Arg) {
        match a {
            Arg::Const(c) => {
                g.cmd(cmd::score_set(&dst.name, &dst.obj, c));
            }
            Arg::Reg(r) => {
                let s = &self.holders[r];
                if s != dst {
                    g.cmd(cmd::score_op(&dst.name, &dst.obj, "=", &s.name, &s.obj));
                }
            }
        }
    }

    /// The condition "`a` is true" (1): a bool fused into its use is its own condition.
    fn truth(&mut self, g: &mut Function, a: Arg) -> String {
        match a {
            Arg::Const(c) => const_cond(c != 0, &self.names.var_obj),
            Arg::Reg(r) => {
                if let Some(op) = self.cond_ops.get(&r).cloned()
                    && let Some(s) = self.fusable(g, &op)
                {
                    return s;
                }
                let h = &self.holders[r];
                cmd::matches(&h.name, &h.obj, "1")
            }
        }
    }

    /// `a op b` as a condition.
    fn compare(&mut self, g: &mut Function, op: Cmp, a: Arg, b: Arg) -> String {
        match (a, b) {
            (Arg::Reg(x), Arg::Const(c)) => self.range(g, x, op, c),
            (Arg::Const(c), Arg::Reg(x)) => self.range(g, x, op.flip(), c),
            (a, b) => {
                let (x, y) = (self.score(g, a), self.score(g, b));
                let (neg, sym) = match op {
                    Cmp::Eq => (false, "="),
                    Cmp::Ne => (true, "="),
                    Cmp::Lt => (false, "<"),
                    Cmp::Le => (false, "<="),
                    Cmp::Gt => (false, ">"),
                    Cmp::Ge => (false, ">="),
                };
                let c = cmd::compare(&x.name, &x.obj, sym, &y.name, &y.obj);
                if neg {
                    c.replacen("if ", "unless ", 1)
                } else {
                    c
                }
            }
        }
    }

    fn range(&mut self, g: &mut Function, x: Reg, op: Cmp, c: i32) -> String {
        let h = self.holders[x].clone();
        let range = match op {
            Cmp::Eq | Cmp::Ne => Some(c.to_string()),
            Cmp::Lt => c.checked_sub(1).map(|v| format!("..{v}")),
            Cmp::Le => Some(format!("..{c}")),
            Cmp::Gt => c.checked_add(1).map(|v| format!("{v}..")),
            Cmp::Ge => Some(format!("{c}..")),
        };
        match range {
            Some(r) if op == Cmp::Ne => cmd::not_matches(&h.name, &h.obj, &r),
            Some(r) => cmd::matches(&h.name, &h.obj, &r),
            // `< i32::MIN` or `> i32::MAX`: never true.
            None => {
                let t = self.scratch_h();
                g.cmd(cmd::score_set(&t.name, &t.obj, 0));
                cmd::matches(&t.name, &t.obj, "1")
            }
        }
    }

    /// The condition an op that makes a bool stands for (it is fused into its single use, with
    /// nothing in between that could change what it reads).
    fn fusable(&mut self, g: &mut Function, op: &Op) -> Option<String> {
        Some(match op {
            Op::Cmp(_, c, a, b) => self.compare(g, *c, *a, *b),
            Op::Test(_, conds, _) if super::expr::plain_test(conds) => conds.clone(),
            Op::Not(_, x) => {
                let inner = self.truth(g, *x);
                if single(&inner) {
                    match inner.strip_prefix("if ") {
                        Some(rest) => format!("unless {rest}"),
                        None => format!("if {}", inner.trim_start_matches("unless ")),
                    }
                } else {
                    // A chain of tests can't be turned round: its value, then.
                    let t = self.scratch_h();
                    g.cmd(cmd::score_set(&t.name, &t.obj, 0));
                    g.cmd(format!(
                        "execute {inner} run {}",
                        cmd::score_set(&t.name, &t.obj, 1)
                    ));
                    cmd::not_matches(&t.name, &t.obj, "1")
                }
            }
            Op::And(_, a, b) => {
                let (ta, tb) = (self.truth(g, *a), self.truth(g, *b));
                format!("{ta} {tb}")
            }
            _ => return None,
        })
    }

    /// The ops of block `b` and its end, written into `g`; the blocks it needs as functions.
    fn block(&mut self, c: &mut Compiler<'_>, b: Blk, g: &mut Function) -> Vec<Blk> {
        let blk = &self.f.blocks[b];
        let ops = blk.ops.clone();
        for (i, (op, _)) in ops.iter().enumerate() {
            if self.fused.contains(&(b, i)) {
                continue;
            }
            self.op(c, b, i, op, g);
        }
        let end = blk.end.clone().unwrap_or(End::Return(None));
        self.end(c, b, &end, g)
    }

    fn end(&mut self, c: &mut Compiler<'_>, b: Blk, e: &End, g: &mut Function) -> Vec<Blk> {
        let mut more = Vec::new();
        match e {
            // A then-block that falls through: it just ends.
            End::Jump(_) if self.falls.contains(&b) => {}
            End::Jump(t) => self.jump(c, *t, g, &mut more),
            End::JumpAs(ctx, t) => {
                let id = self.id(*t);
                let run = cmd::return_run(&cmd::call(&id.to_string()));
                g.cmd(format!("execute {ctx} run {run}"));
                g.cmd(run);
                more.push(*t);
            }
            End::Branch(Arg::Const(v), t, el) => {
                let to = if *v != 0 { *t } else { *el };
                self.jump(c, to, g, &mut more);
            }
            End::Branch(cond, t, el) => {
                let s = self.truth(g, *cond);
                if self.falls.contains(t) {
                    // `if c { A }; REST`: A runs and falls through to REST.
                    let mut a = Function::new();
                    let inner = self.block(c, *t, &mut a);
                    more.extend(inner);
                    self.printed.insert(*t);
                    let cmds: Vec<&String> = a
                        .lines()
                        .iter()
                        .filter(|l| !l.is_empty() && !l.starts_with('#'))
                        .collect();
                    if cmds.len() == 1 && !cmds[0].starts_with("return") {
                        let one = cmds[0].clone();
                        g.cmd(cmd::when(&s, &one));
                    } else {
                        a.cmd(cmd::return_value(1));
                        let id = self.id(*t);
                        g.cmd(cmd::when(&s, &cmd::call(&id.to_string())));
                        self.out.push((id, a));
                    }
                } else {
                    let id = self.id(*t);
                    g.cmd(cmd::when(&s, &cmd::return_run(&cmd::call(&id.to_string()))));
                    more.push(*t);
                }
                self.jump(c, *el, g, &mut more);
            }
            End::Return(v) => match &self.mode {
                Mode::Value { out, .. } => {
                    let out = out.clone();
                    if let Some(v) = v {
                        self.put(g, &out, *v);
                    }
                    g.cmd(cmd::return_value(1));
                }
                Mode::Unit { .. } if self.f.waits => {
                    self.status(g, frames::FINISHED);
                }
                Mode::Unit { .. } => {
                    if let (Some(v), Some(_)) = (v, self.f.ret) {
                        let ret = self.names.var(&self.f.path, "ret");
                        self.put(g, &ret, *v);
                    }
                    g.cmd(cmd::return_value(1));
                }
            },
            End::Leave => {
                g.cmd(cmd::return_value(1));
            }
            End::Wait(w, next) => {
                let pc = self.pcs.get(next).copied().unwrap_or(0);
                match w {
                    Wake::Ticks(t) => {
                        let ticks = self.names.sys("ticks");
                        let t = match t {
                            Arg::Const(v) => Arg::Const((*v).max(1)),
                            a => *a,
                        };
                        g.cmd(cmd::score_set(&self.names.sys("pc").name, self.var(), pc));
                        self.put(g, &ticks, t);
                        self.frame.sleeps = true;
                        self.status(g, frames::SLEEP);
                    }
                    Wake::Retry => {
                        self.frame.sleeps = true;
                        self.frame.polls = true;
                        self.status(g, frames::RETRY);
                    }
                    Wake::Call { key, args } => {
                        for (h, a) in args {
                            self.put(g, h, *a);
                        }
                        g.cmd(cmd::score_set(&self.names.sys("pc").name, self.var(), pc));
                        self.frame.calls.push((pc, key.clone()));
                        self.status(g, frames::CALL);
                    }
                    Wake::Parallel(bs) => {
                        let branches: Vec<i32> = bs
                            .iter()
                            .map(|x| self.pcs.get(x).copied().unwrap_or(0))
                            .collect();
                        g.cmd(cmd::score_set(&self.names.sys("pc").name, self.var(), pc));
                        self.frame.pars.push((pc, branches));
                        self.status(g, frames::PARALLEL);
                    }
                }
                more.push(*next);
                if let Wake::Parallel(bs) = w {
                    more.extend(bs.iter().copied());
                }
            }
        }
        more
    }

    fn status(&self, g: &mut Function, s: i32) {
        g.cmd(cmd::score_set(
            &self.names.sys("status").name,
            self.var(),
            s,
        ));
        g.cmd(cmd::return_value(1));
    }

    /// Goes on at `t`: written here if this is the only way there, else a jump.
    fn jump(&mut self, c: &mut Compiler<'_>, t: Blk, g: &mut Function, more: &mut Vec<Blk>) {
        let inline = self.preds[t] <= 1
            && !self.pcs.contains_key(&t)
            && !self.subs.contains(&t)
            && t != self.f.entry
            && !self.printed.contains(&t);
        if inline {
            self.printed.insert(t);
            more.extend(self.block(c, t, g));
        } else {
            let id = self.id(t);
            g.cmd(cmd::return_run(&cmd::call(&id.to_string())));
            more.push(t);
        }
    }

    /// A value of one block, inline: its ops, and where the result is.
    fn inline_value(&mut self, c: &mut Compiler<'_>, g: &mut Function) -> Res {
        let b = self.f.entry;
        let blk = self.f.blocks[b].clone();
        let Some(End::Return(v)) = blk.end else {
            return Res::Const(0);
        };
        let n = blk.ops.len();
        // A bool made by the last op: its condition.
        let mut fuse = None;
        if let (Some(Arg::Reg(r)), Some((last, _))) = (v, blk.ops.last())
            && Func::def(last) == Some(r)
            && matches!(last, Op::Cmp(..) | Op::Not(_, Arg::Reg(_)) | Op::And(..))
                | matches!(last, Op::Test(_, conds, _) if super::expr::plain_test(conds))
        {
            fuse = Some(last.clone());
        }
        for (i, (op, _)) in blk.ops.iter().enumerate() {
            if (fuse.is_some() && i + 1 == n) || self.fused.contains(&(b, i)) {
                continue;
            }
            self.op(c, b, i, op, g);
        }
        if let Some(op) = fuse
            && let Some(s) = self.fusable(g, &op)
        {
            return Res::Cond(s);
        }
        match v {
            None => Res::Const(0),
            Some(Arg::Const(x)) => Res::Const(x),
            Some(Arg::Reg(r)) => Res::Score(self.holders[r].clone()),
        }
    }

    // --- ops --------------------------------------------------------------------------------------

    fn op(&mut self, c: &mut Compiler<'_>, b: Blk, i: usize, op: &Op, g: &mut Function) {
        let save = self.saves.get(&(b, i)).cloned();
        let chain = self.starts_chain.contains(&(b, i));
        if let Some((regs, _)) = &save
            && (!regs.is_empty() || chain)
        {
            self.push(g, regs, chain);
        } else if chain {
            self.push(g, &[], true);
        }
        if chain {
            let v = self.var().to_string();
            g.cmd(cmd::score_add("#sys.chains", &v, 1));
            g.cmd(cmd::score_op("#sys.chain", &v, "=", "#sys.chains", &v));
        }
        self.op_inner(c, op, g);
        if let Some((regs, _)) = &save
            && (!regs.is_empty() || chain)
        {
            self.pop(g, regs, chain);
        } else if chain {
            self.pop(g, &[], true);
        }
        if let Some((_, true)) = save {
            for l in self.cut_check.clone() {
                g.cmd(l);
            }
        }
    }

    /// Puts the registers (and the chain) on the stack.
    fn push(&self, g: &mut Function, regs: &[Reg], chain: bool) {
        let st = format!("{}:rt", self.names.ns);
        g.cmd(cmd::storage_append(&st, "stack", "{}"));
        for (k, r) in regs.iter().enumerate() {
            let h = &self.holders[*r];
            g.cmd(cmd::store_in_storage(
                &st,
                &format!("stack[-1].r{k}"),
                &cmd::score_get(&h.name, &h.obj),
            ));
        }
        if chain {
            g.cmd(cmd::store_in_storage(
                &st,
                "stack[-1].chain",
                &cmd::score_get("#sys.chain", self.var()),
            ));
        }
    }

    fn pop(&self, g: &mut Function, regs: &[Reg], chain: bool) {
        let st = format!("{}:rt", self.names.ns);
        for (k, r) in regs.iter().enumerate() {
            let h = &self.holders[*r];
            g.cmd(cmd::store_result(
                &h.name,
                &h.obj,
                &format!("data get storage {st} stack[-1].r{k}"),
            ));
        }
        if chain {
            g.cmd(cmd::store_result(
                "#sys.chain",
                self.var(),
                &format!("data get storage {st} stack[-1].chain"),
            ));
        }
        g.cmd(cmd::storage_remove(&st, "stack[-1]"));
    }

    fn op_inner(&mut self, c: &mut Compiler<'_>, op: &Op, g: &mut Function) {
        match op {
            Op::Comment(t) => {
                g.comment(t);
            }
            Op::Set(r, a) => {
                let d = self.h(*r).clone();
                self.put(g, &d, *a);
            }
            Op::Math(r, ar, x, y) => {
                if matches!(ar, Arith::RealMul | Arith::RealDiv) {
                    c.value_count.insert("#math".into(), 1);
                }
                self.math(g, *r, *ar, *x, *y)
            }
            Op::Cmp(r, op, a, b) => {
                let s = self.compare(g, *op, *a, *b);
                let d = self.h(*r).clone();
                self.store_cond(g, &d, &s);
            }
            Op::Not(r, a) => {
                let d = self.h(*r).clone();
                match a {
                    Arg::Const(v) => {
                        g.cmd(cmd::score_set(&d.name, &d.obj, i32::from(*v == 0)));
                    }
                    Arg::Reg(x) if self.cond_ops.contains_key(x) => {
                        let s = self.fusable(g, op).unwrap_or_default();
                        self.store_cond(g, &d, &s);
                    }
                    Arg::Reg(x) => {
                        let s = self.holders[*x].clone();
                        // `unless ... matches 1`: a score nobody set yet (`#<element>.dead`
                        // before any death) counts as false.
                        g.cmd(cmd::store_success(
                            &d.name,
                            &d.obj,
                            &cmd::not_matches(&s.name, &s.obj, "1"),
                        ));
                    }
                }
            }
            Op::And(r, a, b) => {
                let s = {
                    let ta = self.truth(g, *a);
                    let tb = self.truth(g, *b);
                    format!("{ta} {tb}")
                };
                let d = self.h(*r).clone();
                self.store_cond(g, &d, &s);
            }
            Op::Or(r, a, b) => {
                let d = self.h(*r).clone();
                let (ta, tb) = (self.truth(g, *a), self.truth(g, *b));
                if [Some(*r)] == [a.reg()]
                    || [Some(*r)] == [b.reg()]
                    || self.same(*r, *a)
                    || self.same(*r, *b)
                {
                    let t = self.scratch_h();
                    g.cmd(cmd::score_set(&t.name, &t.obj, 0));
                    g.cmd(cmd::when(&ta, &cmd::score_set(&t.name, &t.obj, 1)));
                    g.cmd(cmd::when(&tb, &cmd::score_set(&t.name, &t.obj, 1)));
                    g.cmd(cmd::score_op(&d.name, &d.obj, "=", &t.name, &t.obj));
                } else {
                    g.cmd(cmd::score_set(&d.name, &d.obj, 0));
                    g.cmd(cmd::when(&ta, &cmd::score_set(&d.name, &d.obj, 1)));
                    g.cmd(cmd::when(&tb, &cmd::score_set(&d.name, &d.obj, 1)));
                }
            }
            Op::Select(r, cnd, x, y) => {
                let d = self.h(*r).clone();
                let tc = self.truth(g, *cnd);
                let then = |p: &Self, dst: &Holder| match x {
                    Arg::Const(v) => cmd::score_set(&dst.name, &dst.obj, *v),
                    Arg::Reg(xr) => {
                        let s = &p.holders[*xr];
                        cmd::score_op(&dst.name, &dst.obj, "=", &s.name, &s.obj)
                    }
                };
                if self.same(*r, *cnd) || self.same(*r, *x) {
                    let t = self.scratch_h();
                    self.put(g, &t, *y);
                    let l = then(self, &t);
                    g.cmd(cmd::when(&tc, &l));
                    g.cmd(cmd::score_op(&d.name, &d.obj, "=", &t.name, &t.obj));
                } else {
                    self.put(g, &d, *y);
                    let l = then(self, &d);
                    g.cmd(cmd::when(&tc, &l));
                }
            }
            Op::Load(r, h) => {
                if !self.aliased[*r] {
                    let d = self.h(*r).clone();
                    if &d != h {
                        g.cmd(cmd::score_op(&d.name, &d.obj, "=", &h.name, &h.obj));
                    }
                }
            }
            Op::Store(h, a) => {
                self.put(g, h, *a);
                if let Some(ws) = self.watchers.get(h) {
                    for w in ws {
                        g.cmd(cmd::call(&w.to_string()));
                    }
                }
            }
            Op::Draw(r, lo, hi) => {
                let d = self.h(*r).clone();
                g.cmd(cmd::store_result(
                    &d.name,
                    &d.obj,
                    &cmd::random_value(*lo, *hi),
                ));
            }
            Op::Chance(r, p) => {
                let t = self.scratch_h();
                g.cmd(cmd::store_result(
                    &t.name,
                    &t.obj,
                    &cmd::random_value(0, 99),
                ));
                let s = match p {
                    Arg::Const(v) => cmd::matches(&t.name, &t.obj, &format!("..{}", v - 1)),
                    Arg::Reg(x) => {
                        let ph = self.holders[*x].clone();
                        cmd::compare(&t.name, &t.obj, "<", &ph.name, &ph.obj)
                    }
                };
                let d = self.h(*r).clone();
                g.cmd(cmd::store_success(&d.name, &d.obj, &s));
            }
            Op::Test(r, conds, _) => {
                let d = self.h(*r).clone();
                self.store_cond(g, &d, conds);
            }
            Op::Query(r, ctx, command, _) => {
                let d = self.h(*r).clone();
                g.cmd(cmd::score_set(&d.name, &d.obj, 0));
                let ctx = if ctx.is_empty() {
                    String::new()
                } else {
                    format!("{ctx} ")
                };
                g.cmd(format!(
                    "execute {ctx}store result score {} {} run {command}",
                    d.name, d.obj
                ));
            }
            Op::Take {
                out,
                who,
                pred,
                n,
                helper,
            } => {
                // All or nothing: count first, take only if there are enough.
                let have = self.scratch_h();
                g.cmd(cmd::store_result(
                    &have.name,
                    &have.obj,
                    &cmd::count_items(who.selector(), pred),
                ));
                let ok = self.h(*out).clone();
                g.cmd(cmd::store_success(
                    &ok.name,
                    &ok.obj,
                    &cmd::matches(&have.name, &have.obj, &format!("{n}..")),
                ));
                let if_ok = cmd::matches(&ok.name, &ok.obj, "1");
                match (who, helper) {
                    (Who::Party, Some(h)) => {
                        let (rem, _) = super::take_holders(&self.names);
                        g.cmd(cmd::when(&if_ok, &cmd::score_set(&rem.name, &rem.obj, *n)));
                        let run = cmd::call(&h.to_string());
                        // The player who caused the event gives first, then everyone in turn.
                        for sel in [cmd::SELF_PLAYER, cmd::ALL_PLAYERS] {
                            g.cmd(cmd::when(&format!("{if_ok} {}", cmd::as_each(sel)), &run));
                        }
                    }
                    _ => {
                        g.cmd(cmd::when(&if_ok, &cmd::clear_items(cmd::SELF, pred, *n)));
                    }
                }
            }
            Op::Call {
                func, args, ret, ..
            } => {
                self.args(g, args);
                g.cmd(cmd::call(&func.to_string()));
                if let Some((r, h)) = ret
                    && !self.aliased[*r]
                {
                    let d = self.h(*r).clone();
                    g.cmd(cmd::score_op(&d.name, &d.obj, "=", &h.name, &h.obj));
                }
            }
            Op::Start {
                func,
                args,
                waits,
                key,
            } => {
                self.args(g, args);
                if *waits {
                    let path = c.units.get(key).map(|u| u.path.clone()).unwrap_or_default();
                    g.cmd(cmd::call(&self.names.id(frames::HERE).to_string()));
                    g.cmd(cmd::call(
                        &self.names.id(&format!("{path}.new")).to_string(),
                    ));
                } else {
                    g.cmd(cmd::call(&func.to_string()));
                }
            }
            Op::Run(lines, _) => {
                for l in lines {
                    let mut s = String::new();
                    for p in l {
                        match p {
                            Part::Lit(t) => s.push_str(t),
                            Part::Score(a) => {
                                let h = self.score(g, *a);
                                s.push_str(&format!("{} {}", h.name, h.obj));
                            }
                        }
                    }
                    g.cmd(s);
                }
            }
            Op::Text {
                template,
                prefix,
                pieces,
            } => {
                let t = template.clone();
                text::emit(self, g, prefix, pieces, &|comp| t.replace('\u{0}', comp));
            }
            Op::Each(ctx, body) => {
                let id = self.id(*body);
                let run = cmd::call(&id.to_string());
                if ctx.is_empty() {
                    g.cmd(run);
                } else {
                    g.cmd(format!("execute {ctx} run {run}"));
                }
            }
        }
    }

    /// Whether register `r` and operand `a` are the same score.
    fn same(&self, r: Reg, a: Arg) -> bool {
        match a {
            Arg::Reg(x) => self.holders[x] == self.holders[r],
            Arg::Const(_) => false,
        }
    }

    /// `dst = 1 if cond holds, else 0`. One test is stored directly; a chain of them can't be
    /// (a failing first test would store nothing at all).
    fn store_cond(&mut self, g: &mut Function, d: &Holder, cond: &str) {
        let single = cond.split(" if ").count() == 1
            && cond.split(" unless ").count() == 1
            && super::expr::plain_test(cond);
        if single {
            g.cmd(cmd::store_success(&d.name, &d.obj, cond));
        } else {
            let t = if cond.contains(&d.name) {
                self.scratch_h()
            } else {
                d.clone()
            };
            g.cmd(cmd::score_set(&t.name, &t.obj, 0));
            g.cmd(format!(
                "execute {cond} run {}",
                cmd::score_set(&t.name, &t.obj, 1)
            ));
            if &t != d {
                g.cmd(cmd::score_op(&d.name, &d.obj, "=", &t.name, &t.obj));
            }
        }
    }

    /// The arguments of a call into its params: every value is computed already; one read from
    /// a param another argument writes is copied first.
    fn args(&mut self, g: &mut Function, args: &[(Holder, Arg)]) {
        let mut moved: Vec<Option<Holder>> = Vec::new();
        for (k, (_, a)) in args.iter().enumerate() {
            if is_clash(&self.holders, args, k) {
                let t = self.scratch_h();
                self.put(g, &t, *a);
                moved.push(Some(t));
            } else {
                moved.push(None);
            }
        }
        for (k, (h, a)) in args.iter().enumerate() {
            match &moved[k] {
                Some(t) => {
                    g.cmd(cmd::score_op(&h.name, &h.obj, "=", &t.name, &t.obj));
                }
                // Written even when it is already there (a call of itself with its own
                // param): what goes in is written at the call.
                None => match a {
                    Arg::Reg(r) => {
                        let s = self.holders[*r].clone();
                        g.cmd(cmd::score_op(&h.name, &h.obj, "=", &s.name, &s.obj));
                    }
                    a => self.put(g, h, *a),
                },
            }
        }
    }

    fn math(&mut self, g: &mut Function, r: Reg, op: Arith, x: Arg, y: Arg) {
        let d = self.h(r).clone();
        match op {
            Arith::RealMul | Arith::RealDiv => {
                let var = self.var().to_string();
                let a = Holder {
                    name: "#sys.ma".into(),
                    obj: var.clone(),
                };
                let b = Holder {
                    name: "#sys.mb".into(),
                    obj: var.clone(),
                };
                self.put(g, &a, x);
                self.put(g, &b, y);
                let f = if op == Arith::RealMul {
                    "sys/math/rmul"
                } else {
                    "sys/math/rdiv"
                };
                g.cmd(cmd::call(&self.names.id(f).to_string()));
                g.cmd(cmd::score_op(&d.name, &d.obj, "=", "#sys.mr", &var));
                return;
            }
            _ => {}
        }
        // The right side is read after the left is copied into the result: use another score
        // when they are the same.
        let clash = matches!(y, Arg::Reg(_))
            && self.same(r, y)
            && !matches!(x, Arg::Reg(_) if self.same(r, x));
        let t = if clash { self.scratch_h() } else { d.clone() };
        self.put(g, &t, x);
        match (op, y) {
            (Arith::Add | Arith::Sub, Arg::Const(cv)) => {
                let cv = if op == Arith::Sub {
                    cv.wrapping_neg()
                } else {
                    cv
                };
                // `add`/`remove` wrap like `+=`; i32::MIN negated stays itself.
                if op == Arith::Sub && cv == i32::MIN {
                    g.cmd(cmd::score_add(&t.name, &t.obj, i32::MAX));
                    g.cmd(cmd::score_add(&t.name, &t.obj, 1));
                } else if cv != 0 {
                    g.cmd(cmd::score_add(&t.name, &t.obj, cv));
                }
            }
            _ => {
                let o = match op {
                    Arith::Add => "+=",
                    Arith::Sub => "-=",
                    Arith::Mul => "*=",
                    Arith::Div => "/=",
                    _ => "%=",
                };
                let yh = self.score(g, y);
                g.cmd(cmd::score_op(&t.name, &t.obj, o, &yh.name, &yh.obj));
            }
        }
        if clash {
            g.cmd(cmd::score_op(&d.name, &d.obj, "=", &t.name, &t.obj));
        }
    }
}

fn is_clash(holders: &[Holder], args: &[(Holder, Arg)], k: usize) -> bool {
    match args[k].1 {
        Arg::Reg(r) => {
            let s = &holders[r];
            args.iter().enumerate().any(|(j, (d, _))| j != k && d == s)
        }
        Arg::Const(_) => false,
    }
}

impl Scores for P<'_> {
    fn score(&mut self, f: &mut Function, a: Arg) -> (String, String) {
        let h = P::score(self, f, a);
        (h.name, h.obj)
    }

    fn scratch(&mut self) -> Holder {
        self.scratch_h()
    }
}

/// The shared runtime helpers of real arithmetic (docs/EXPANSION.md, "Numbers"), on `#sys.ma`
/// and `#sys.mb` into `#sys.mr`.
pub fn math_helpers(names: &crate::script::names::Names) -> Vec<(ResourceId, Function)> {
    let v = names.var_obj.clone();
    let s = |n: &str| format!("#sys.{n}");
    let op = |a: &str, o: &str, b: &str| cmd::score_op(&s(a), &v, o, &s(b), &v);
    let set = |a: &str, c: i32| cmd::score_set(&s(a), &v, c);
    let mut out = Vec::new();
    // real * real: x·yw + xw·yf + floor(xf·yf / 100), with x = 100·xw + xf.
    let mut f = Function::new();
    f.comment("real * real (docs/EXPANSION.md, \"Numbers\"): #sys.mr = #sys.ma * #sys.mb, floored to hundredths, wrapping like the evaluator.");
    f.cmd(set("m100", 100));
    for (w, fr, x) in [("mxw", "mxf", "ma"), ("myw", "myf", "mb")] {
        f.cmd(op(w, "=", x));
        f.cmd(op(w, "/=", "m100"));
        f.cmd(op(fr, "=", x));
        f.cmd(op(fr, "%=", "m100"));
    }
    f.cmd(op("mr", "=", "ma"));
    f.cmd(op("mr", "*=", "myw"));
    f.cmd(op("mxw", "*=", "myf"));
    f.cmd(op("mxf", "*=", "myf"));
    f.cmd(op("mxf", "/=", "m100"));
    f.cmd(op("mr", "+=", "mxw"));
    f.cmd(op("mr", "+=", "mxf"));
    f.cmd(cmd::return_value(1));
    out.push((names.id("sys/math/rmul"), f));
    // real / real: floor(100·x / y) = 100·q + floor(100·r / y), with q = x / y, r = x % y; by
    // zero, x. Two ×10 steps, each a long-division digit, so nothing overflows for any y.
    let mut f = Function::new();
    f.comment("real / real (docs/EXPANSION.md, \"Numbers\"): #sys.mr = floor(100 * #sys.ma / #sys.mb); by zero, #sys.ma.");
    f.cmd(cmd::when(
        &cmd::matches(&s("mb"), &v, "0"),
        &cmd::return_run(&op("mr", "=", "ma")),
    ));
    f.cmd(op("mq", "=", "ma"));
    f.cmd(op("mq", "/=", "mb"));
    f.cmd(op("mrem", "=", "ma"));
    f.cmd(op("mrem", "%=", "mb"));
    f.cmd(op("mr", "=", "mq"));
    f.cmd(set("m10", 10));
    for _ in 0..2 {
        f.cmd(op("mr", "*=", "m10"));
        f.cmd(cmd::call(&names.id("sys/math/digit").to_string()));
        f.cmd(op("mr", "+=", "md"));
    }
    f.cmd(cmd::return_value(1));
    out.push((names.id("sys/math/rdiv"), f));
    // One digit: md = floor(10·rem / mb), rem = 10·rem mod mb, without forming 10·rem (rem has
    // the sign of mb and |rem| < |mb|): add rem ten times, taking mb off whenever it would pass.
    let mut f = Function::new();
    f.comment("A digit of a long division: #sys.md = floor(10 * #sys.mrem / #sys.mb); #sys.mrem keeps the rest.");
    f.cmd(set("md", 0));
    f.cmd(set("macc", 0));
    f.cmd(op("mgap", "=", "mb"));
    f.cmd(op("mgap", "-=", "mrem"));
    for _ in 0..10 {
        f.cmd(cmd::call(&names.id("sys/math/step").to_string()));
    }
    f.cmd(op("mrem", "=", "macc"));
    f.cmd(cmd::return_value(1));
    out.push((names.id("sys/math/digit"), f));
    // One step: acc + rem, which reaches mb when acc >= mb - rem (mb > 0) or acc <= mb - rem
    // (mb < 0); then it is acc - (mb - rem) and the digit counts one more.
    let mut f = Function::new();
    f.comment("A step of a digit: #sys.macc += #sys.mrem, less #sys.mb when it gets there.");
    f.cmd(format!(
        "execute if score {} {v} matches 1.. if score {} {v} >= {} {v} run return run function {}",
        s("mb"),
        s("macc"),
        s("mgap"),
        names.id("sys/math/carry")
    ));
    f.cmd(format!(
        "execute if score {} {v} matches ..-1 if score {} {v} <= {} {v} run return run function {}",
        s("mb"),
        s("macc"),
        s("mgap"),
        names.id("sys/math/carry")
    ));
    f.cmd(op("macc", "+=", "mrem"));
    f.cmd(cmd::return_value(1));
    out.push((names.id("sys/math/step"), f));
    let mut f = Function::new();
    f.comment("A step of a digit that reaches the divisor.");
    f.cmd(op("macc", "-=", "mgap"));
    f.cmd(cmd::score_add(&s("md"), &v, 1));
    f.cmd(cmd::return_value(1));
    out.push((names.id("sys/math/carry"), f));
    out
}
