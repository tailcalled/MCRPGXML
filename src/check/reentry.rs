//! Which functions, handlers and `when` blocks can come back to themselves while they run
//! (docs/proposals/script-ir.md, "Decisions"): their calls can overlap even when they never
//! wait. They need no policy for that (no word means `concurrent`), but a function with a result
//! can only be `concurrent` there, and a policy on them is no "changes nothing" warning
//! ([`super::policy`]).
//!
//! The same notion as the script compiler's call graph (`script::flow::link`): an edge goes from
//! a piece of code to what it runs *in place*:
//!
//! - a call (anywhere in an expression) and a `fork`;
//! - an `emit`: the handlers it reaches (the `on:x={f}` bindings on the way out through the
//!   markup of the component that placed the emitter, that component's `on x` members, and on
//!   outward where it says `bubble x;`);
//! - an assignment to state: the `when` blocks whose value reads that state (directly, or through
//!   a `let`, a param given it in markup, or a pure function).
//!
//! The compiler reads its graph off the IR of each placed instance, after expansion; the checker
//! runs before both, so this is the same graph per component: a function comes back to itself
//! here if it can in some placement. Instances of one component are not told apart (a store to
//! one lamp's state wakes every lamp's `when` here), which may forbid a policy on a function
//! with a result where a particular map never overlaps; it never misses a placement where one does.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::types::{CompId, FnRef};
use super::{AttrTarget, Checker, NameRef, TagTarget, flow};
use crate::syntax::ast::{self, Expr, ExprKind, Member, Node, Stmt, StmtKind};
use crate::syntax::source::{FileId, Span};

/// A function, handler or `when` block of a component.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum UnitRef {
    Fn(String),
    /// An `on` or `when` member by its index; the second index is the `when` of a `for`.
    Member(usize, usize),
}

pub(super) type UnitId = (CompId, UnitRef);

/// One step of a chain: from, to, and how.
pub(super) type Step = (UnitId, UnitId, Via);

/// How a unit runs another in place.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Via {
    Call(Span),
    Fork(Span),
    Emit(String, Span),
    Store(String, Span),
}

impl Via {
    fn span(&self) -> Span {
        match self {
            Via::Call(s) | Via::Fork(s) | Via::Emit(_, s) | Via::Store(_, s) => *s,
        }
    }
}

struct UnitInfo<'a> {
    file: FileId,
    body: &'a ast::Block,
    /// `when` blocks: their value.
    cond: Option<&'a Expr>,
    /// How messages name it: `` `rec` ``, `` `on opened` ``, `` `when lit` ``.
    name: String,
    /// Its component's name.
    comp: String,
}

/// One placement of a component: who placed it, and the `on:x={f}` bindings an event it sends
/// passes on its way out (on the element itself and the elements around it).
struct Placement {
    owner: CompId,
    bindings: Vec<(String, FnRef)>,
}

/// The re-entry graph of every user component.
pub(super) struct Reentry<'a> {
    units: BTreeMap<UnitId, UnitInfo<'a>>,
    edges: BTreeMap<UnitId, Vec<(UnitId, Via)>>,
}

/// What the markup says: placements and the arguments given to params.
#[derive(Default)]
struct Markup<'a> {
    placed: BTreeMap<CompId, Vec<Placement>>,
    /// Every binding in a component's markup, for placements the walk didn't reach.
    all_bindings: BTreeMap<CompId, Vec<(String, FnRef)>>,
    seen: BTreeSet<ast::NodeId>,
    /// `(component, param)`: the expressions given to it, and the file they are in.
    args: BTreeMap<(CompId, String), Vec<(FileId, &'a Expr)>>,
}

impl<'a> Reentry<'a> {
    /// The chain by which `u` comes back to itself, if it can: each step and how.
    pub(super) fn chain(&self, u: &UnitId) -> Option<Vec<Step>> {
        let mut from: BTreeMap<&UnitId, (&UnitId, &Via)> = BTreeMap::new();
        let mut todo: VecDeque<&UnitId> = VecDeque::from([u]);
        while let Some(k) = todo.pop_front() {
            for (t, via) in self.edges.get(k).into_iter().flatten() {
                if from.contains_key(t) {
                    continue;
                }
                from.insert(t, (k, via));
                if t == u {
                    let mut steps = Vec::new();
                    let mut at = t;
                    loop {
                        let (prev, via) = from[at];
                        steps.push((prev.clone(), at.clone(), via.clone()));
                        if prev == u {
                            break;
                        }
                        at = prev;
                    }
                    steps.reverse();
                    return Some(steps);
                }
                todo.push_back(t);
            }
        }
        None
    }

    /// The chain in words: "`a` calls `b`, which emits `x`, handled by `on x`, which calls `a`".
    pub(super) fn describe(&self, steps: &[Step]) -> String {
        let mut out = String::new();
        let Some(here) = steps.first().map(|s| s.0.0) else {
            return out;
        };
        for (i, (from, to, via)) in steps.iter().enumerate() {
            if i == 0 {
                out.push_str(&self.name(from, here));
                out.push(' ');
            } else {
                out.push_str(", which ");
            }
            let to = self.name(to, here);
            match via {
                Via::Call(_) => out.push_str(&format!("calls {to}")),
                Via::Fork(_) => out.push_str(&format!("starts {to} with `fork`")),
                Via::Emit(e, _) => out.push_str(&format!("emits `{e}`, handled by {to}")),
                Via::Store(s, _) => out.push_str(&format!("sets `{s}`, which wakes {to}")),
            }
        }
        out
    }

    /// Labels for each step of a chain.
    pub(super) fn labels(&self, steps: &[Step]) -> Vec<(Span, String)> {
        let Some(here) = steps.first().map(|s| s.0.0) else {
            return Vec::new();
        };
        steps
            .iter()
            .map(|(_, to, via)| {
                let to = self.name(to, here);
                let text = match via {
                    Via::Call(_) => format!("calls {to}"),
                    Via::Fork(_) => format!("starts {to}"),
                    Via::Emit(..) => format!("handled by {to}"),
                    Via::Store(..) => format!("wakes {to}"),
                };
                (via.span(), text)
            })
            .collect()
    }

    /// How messages name `u`, said about code of component `here`: another component's member
    /// says whose it is.
    fn name(&self, u: &UnitId, here: CompId) -> String {
        let Some(i) = self.units.get(u) else {
            return "?".into();
        };
        if u.0 == here {
            i.name.clone()
        } else {
            format!("{} of `{}`", i.name, i.comp)
        }
    }
}

impl<'a> Checker<'a> {
    /// The re-entry graph of every user component (see the module doc).
    pub(super) fn reentry(&self) -> Reentry<'a> {
        let mut units: BTreeMap<UnitId, UnitInfo<'a>> = BTreeMap::new();
        let mut markup = Markup::default();
        for c in self.user_comps() {
            let Some((file, comp)) = self.comp_decl(c) else {
                continue;
            };
            let comp_name = self.env.comp(c).name.clone();
            for (i, m) in comp.members.iter().enumerate() {
                let when = |w: &'a ast::WhenDecl| {
                    let what = self.src_of(w.cond.span);
                    let what = match what.char_indices().nth(30) {
                        Some((cut, _)) => format!("{}...", &what[..cut]),
                        None => what,
                    };
                    let changes = if w.changes.is_some() { " changes" } else { "" };
                    UnitInfo {
                        file,
                        body: &w.body,
                        cond: Some(&w.cond),
                        name: format!("`when {what}{changes}`"),
                        comp: comp_name.clone(),
                    }
                };
                match m {
                    Member::Fn(f) => {
                        let info = UnitInfo {
                            file,
                            body: &f.body,
                            cond: None,
                            name: format!("`{}`", f.name.name),
                            comp: comp_name.clone(),
                        };
                        units.insert((c, UnitRef::Fn(f.name.name.clone())), info);
                    }
                    Member::On(o) => {
                        let info = UnitInfo {
                            file,
                            body: &o.body,
                            cond: None,
                            name: format!("`on {}`", o.event.name),
                            comp: comp_name.clone(),
                        };
                        units.insert((c, UnitRef::Member(i, 0)), info);
                    }
                    Member::When(w) => {
                        units.insert((c, UnitRef::Member(i, 0)), when(w));
                    }
                    Member::For(fw) => {
                        for (k, w) in fw.whens.iter().enumerate() {
                            units.insert((c, UnitRef::Member(i, k)), when(w));
                        }
                    }
                    Member::State(_) | Member::Bubble(_) | Member::Let(_) => {}
                }
            }
            if let Some(n) = &comp.markup {
                self.walk_markup(file, n, &mut Vec::new(), &mut markup);
            }
        }
        // Placements the walk didn't reach (in a `build`, say): every binding of their owner.
        for t in &self.tables {
            for (id, info) in &t.elements {
                let TagTarget::Component(d) = info.target else {
                    continue;
                };
                if markup.seen.contains(id) {
                    continue;
                }
                let bindings = markup
                    .all_bindings
                    .get(&info.owner)
                    .cloned()
                    .unwrap_or_default();
                markup.placed.entry(d).or_default().push(Placement {
                    owner: info.owner,
                    bindings,
                });
            }
        }

        // What each `when` reads.
        let mut reads: BTreeMap<UnitId, BTreeSet<(CompId, String)>> = BTreeMap::new();
        for (u, info) in &units {
            if let Some(cond) = info.cond {
                let mut out = BTreeSet::new();
                let mut seen = BTreeSet::new();
                self.state_reads(&markup, info.file, cond, &mut out, &mut seen);
                reads.insert(u.clone(), out);
            }
        }
        let mut edges: BTreeMap<UnitId, Vec<(UnitId, Via)>> = BTreeMap::new();
        for (u, info) in &units {
            let mut out: Vec<(UnitId, Via)> = Vec::new();
            each_expr(&info.body.stmts, &mut |s, e| {
                if let (None, StmtKind::Emit { event, .. }) = (e, &s.kind) {
                    let mut seen = BTreeSet::new();
                    for t in self.emit_targets(&markup, &units, u.0, &event.name, &mut seen) {
                        out.push((t, Via::Emit(event.name.clone(), s.span)));
                    }
                }
                let Some(e) = e else { return };
                if let StmtKind::Assign { target, .. } = &s.kind
                    && std::ptr::eq(target, e)
                    && let Some(NameRef::State(c, n)) =
                        self.tables[info.file.0 as usize].names.get(&target.id)
                {
                    for (w, r) in &reads {
                        if r.contains(&(*c, n.clone())) {
                            out.push((w.clone(), Via::Store(n.clone(), s.span)));
                        }
                    }
                }
                let forked = matches!(&s.kind, StmtKind::Fork(f) if std::ptr::eq(f, e));
                flow::walk(e, &mut |x| {
                    if let Some((c, n)) = self.user_callee(u.0, info.file, x) {
                        let key = (c, UnitRef::Fn(n));
                        if units.contains_key(&key) {
                            let via = if forked && std::ptr::eq(x, e) {
                                Via::Fork(x.span)
                            } else {
                                Via::Call(x.span)
                            };
                            out.push((key, via));
                        }
                    }
                });
            });
            edges.insert(u.clone(), out);
        }
        Reentry { units, edges }
    }

    /// The user component `c`'s declaration.
    pub(super) fn comp_decl(&self, c: CompId) -> Option<(FileId, &'a ast::Component)> {
        let comp = self.env.comp(c);
        match self
            .prog
            .files
            .get(comp.file.0 as usize)?
            .items
            .get(comp.item?)?
        {
            ast::Item::Component(ac) => Some((comp.file, ac)),
            _ => None,
        }
    }

    /// The user function a call expression calls: from the tables, else (a call not checked)
    /// the component's own function of that name.
    fn user_callee(&self, c: CompId, file: FileId, e: &Expr) -> Option<(CompId, String)> {
        let ExprKind::Call(callee, _) = &e.kind else {
            return None;
        };
        match self.tables[file.0 as usize]
            .calls
            .get(&e.id)
            .map(|i| &i.target)
        {
            Some(FnRef::User(cc, n)) => Some((*cc, n.clone())),
            Some(_) => None,
            None => {
                let n = flow::plain_name(callee)?;
                self.env
                    .comp(c)
                    .fns
                    .contains_key(n)
                    .then(|| (c, n.to_string()))
            }
        }
    }

    /// Walks markup, keeping the `on:x={f}` bindings of the elements around.
    fn walk_markup(
        &self,
        file: FileId,
        n: &'a Node,
        around: &mut Vec<(String, FnRef)>,
        out: &mut Markup<'a>,
    ) {
        match n {
            Node::Element(el) => self.walk_element(file, el, around, out),
            Node::Expr(e) => self.walk_markup_expr(file, e, around, out),
            Node::Text(_) => {}
            Node::For(f) => {
                for n in &f.body {
                    self.walk_markup(file, n, around, out);
                }
            }
            Node::If(i) => {
                for n in i
                    .branches
                    .iter()
                    .flat_map(|(_, b)| b)
                    .chain(i.else_body.iter().flatten())
                {
                    self.walk_markup(file, n, around, out);
                }
            }
            Node::Pick(p) => {
                for n in p.branches.iter().flat_map(|b| &b.body) {
                    self.walk_markup(file, n, around, out);
                }
            }
        }
    }

    /// Elements written as values inside markup (`slot={<x/>}`).
    fn walk_markup_expr(
        &self,
        file: FileId,
        e: &'a Expr,
        around: &mut Vec<(String, FnRef)>,
        out: &mut Markup<'a>,
    ) {
        let mut found: Vec<&'a ast::Element> = Vec::new();
        flow::walk(e, &mut |x| {
            if let ExprKind::Element(el) = &x.kind {
                found.push(el);
            }
        });
        for el in found {
            self.walk_element(file, el, around, out);
        }
    }

    fn walk_element(
        &self,
        file: FileId,
        el: &'a ast::Element,
        around: &mut Vec<(String, FnRef)>,
        out: &mut Markup<'a>,
    ) {
        let t = &self.tables[file.0 as usize];
        let info = t.elements.get(&el.id);
        let before = around.len();
        for a in &el.attrs {
            if let Some(h) = t.handlers.get(&a.id) {
                around.push((h.event.clone(), h.func.clone()));
                if let Some(i) = info {
                    out.all_bindings
                        .entry(i.owner)
                        .or_default()
                        .push((h.event.clone(), h.func.clone()));
                }
            }
        }
        if let Some(i) = info {
            out.seen.insert(el.id);
            if let TagTarget::Component(d) = i.target {
                out.placed.entry(d).or_default().push(Placement {
                    owner: i.owner,
                    bindings: around.clone(),
                });
                for a in &el.attrs {
                    if let (Some(AttrTarget::Param(p)), ast::AttrValue::Expr(x)) =
                        (t.attrs.get(&a.id), &a.value)
                    {
                        out.args.entry((d, p.clone())).or_default().push((file, x));
                    }
                }
            }
        }
        for a in &el.attrs {
            if let ast::AttrValue::Expr(x) = &a.value {
                self.walk_markup_expr(file, x, around, out);
            }
        }
        for n in &el.children {
            self.walk_markup(file, n, around, out);
        }
        around.truncate(before);
    }

    /// The handlers an `emit event` in a placed `d` starts.
    fn emit_targets(
        &self,
        markup: &Markup<'a>,
        units: &BTreeMap<UnitId, UnitInfo<'a>>,
        d: CompId,
        event: &str,
        seen: &mut BTreeSet<CompId>,
    ) -> Vec<UnitId> {
        let mut out = Vec::new();
        let owners: BTreeSet<CompId> = markup
            .placed
            .get(&d)
            .into_iter()
            .flatten()
            .map(|p| p.owner)
            .collect();
        for p in markup.placed.get(&d).into_iter().flatten() {
            for (e, f) in &p.bindings {
                if let (true, FnRef::User(c, n)) = (e == event, f) {
                    let key = (*c, UnitRef::Fn(n.clone()));
                    if units.contains_key(&key) && !out.contains(&key) {
                        out.push(key);
                    }
                }
            }
        }
        for owner in owners {
            if !seen.insert(owner) {
                continue;
            }
            let Some((_, comp)) = self.comp_decl(owner) else {
                continue;
            };
            let mut bubbles = false;
            for (i, m) in comp.members.iter().enumerate() {
                match m {
                    Member::On(o) if o.event.name == event => {
                        out.push((owner, UnitRef::Member(i, 0)));
                    }
                    Member::Bubble(b) if b.event.name == event => bubbles = true,
                    _ => {}
                }
            }
            if bubbles {
                for t in self.emit_targets(markup, units, owner, event, seen) {
                    if !out.contains(&t) {
                        out.push(t);
                    }
                }
            }
        }
        out
    }

    /// The state `e` reads: directly, through `let`s, the params it is given in markup, and the
    /// functions it calls.
    fn state_reads(
        &self,
        markup: &Markup<'a>,
        file: FileId,
        e: &Expr,
        out: &mut BTreeSet<(CompId, String)>,
        seen: &mut BTreeSet<(CompId, String, u8)>,
    ) {
        let t = &self.tables[file.0 as usize];
        let mut follow: Vec<(FileId, &'a Expr)> = Vec::new();
        let mut fns: Vec<(CompId, String)> = Vec::new();
        flow::walk(e, &mut |x| {
            match t.names.get(&x.id) {
                Some(NameRef::State(c, n)) => {
                    out.insert((*c, n.clone()));
                }
                Some(NameRef::Let(c, n)) if seen.insert((*c, n.clone(), 0)) => {
                    if let Some(l) = self.let_ast(*c, n) {
                        follow.push((self.env.comp(*c).file, &l.value));
                    }
                }
                Some(NameRef::Param(c, n)) if seen.insert((*c, n.clone(), 1)) => {
                    follow.extend(markup.args.get(&(*c, n.clone())).into_iter().flatten());
                }
                _ => {}
            }
            if let Some(FnRef::User(c, n)) = t.calls.get(&x.id).map(|i| &i.target)
                && seen.insert((*c, n.clone(), 2))
            {
                fns.push((*c, n.clone()));
            }
        });
        for (f, x) in follow {
            self.state_reads(markup, f, x, out, seen);
        }
        for (c, n) in fns {
            let Some((file, comp)) = self.comp_decl(c) else {
                continue;
            };
            let Some(body) = comp.members.iter().find_map(|m| match m {
                Member::Fn(f) if f.name.name == n => Some(&f.body),
                _ => None,
            }) else {
                continue;
            };
            let mut all: Vec<&'a Expr> = Vec::new();
            each_expr(&body.stmts, &mut |_, e| all.extend(e));
            for x in all {
                self.state_reads(markup, file, x, out, seen);
            }
        }
    }

    fn let_ast(&self, c: CompId, name: &str) -> Option<&'a ast::LetDecl> {
        let (_, comp) = self.comp_decl(c)?;
        comp.members.iter().find_map(|m| match m {
            Member::Let(l) if l.name.name == name => Some(l),
            _ => None,
        })
    }
}

/// Every statement in `stmts` at any depth with each expression written directly in it (`None`
/// once for a statement without one, so `emit` is seen too).
fn each_expr<'s>(stmts: &'s [Stmt], f: &mut dyn FnMut(&'s Stmt, Option<&'s Expr>)) {
    for s in stmts {
        let mut blocks: Vec<&'s ast::Block> = Vec::new();
        let mut exprs: Vec<&'s Expr> = Vec::new();
        match &s.kind {
            StmtKind::Let { value, .. } => exprs.push(value),
            StmtKind::Assign { target, value, .. } => exprs.extend([target, value]),
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (c, b) in branches {
                    exprs.push(c);
                    blocks.push(b);
                }
                blocks.extend(else_body);
            }
            StmtKind::For { iter, body, .. } => {
                exprs.push(iter);
                blocks.push(body);
            }
            StmtKind::While { cond, body } => {
                exprs.push(cond);
                blocks.push(body);
            }
            StmtKind::Return(e) => exprs.extend(e),
            StmtKind::Wait(e) | StmtKind::WaitUntil(e) | StmtKind::Fork(e) | StmtKind::Expr(e) => {
                exprs.push(e)
            }
            StmtKind::Parallel(b) | StmtKind::Cutscene(b) => blocks.push(b),
            StmtKind::Emit { args, .. } => {
                exprs.extend(args.iter().flatten().map(|a| &a.value));
            }
            StmtKind::Say { line, .. } => exprs.push(line),
            StmtKind::Choose(opts) => {
                for o in opts {
                    exprs.extend(&o.cond);
                    for p in &o.text.parts {
                        if let ast::StrPart::Expr(x) = p {
                            exprs.push(x);
                        }
                    }
                    blocks.push(&o.body);
                }
            }
            StmtKind::Error => {}
        }
        f(s, None);
        for e in exprs {
            f(s, Some(e));
        }
        for b in blocks {
            each_expr(&b.stmts, f);
        }
    }
}
