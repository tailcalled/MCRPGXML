//! Shuffle bags: compile-time randomness that doesn't clump (docs/EXPANSION.md, "Randomness").
//!
//! Every compile-time random *expression* (`x | y | z`, `a~b`, `{% pick %}`; two-outcome ones
//! are independent draws, below) has **one bag for the whole map**, shared by every evaluation
//! of it: loop iterations, every instance of a component, every area, every `build`. Draws
//! happen in expansion's traversal order, which is deterministic.
//!
//! - `x | y | z` draws its alternatives without replacement; when the bag is empty it refills,
//!   reshuffled.
//! - `a~b` over at most [`SMALL_RANGE`] integers (or durations, in ticks) bags its values the
//!   same way. A larger range, and any `real` range, is **stratified**: it is cut into at most
//!   [`BANDS`] equal bands, the bands are bagged, and each draw takes a uniform value inside
//!   the band it drew. A range is a bag per pair of bounds (`1~n` with different `n`s keeps one
//!   bag per `n`).
//! - `{% pick %}` draws a ticket in `0..total weight` like an integer range.
//!
//! **Two outcomes are never bagged** (a bag of two strictly alternates, which looks
//! mechanical): `chance(p)`, `x | y`, a two-branch `{% pick %}` and a range with two values
//! are **independent draws**. The n-th independent draw of an expression (n counted from 0 in
//! traversal order, over all its evaluations) uses the stream
//! `Rng::new(<identity key>).fork("draw#n")`, so it is still seeded only by the map seed, the
//! expression's identity and its own draw count.
//!
//! An expression's identity is its **place in the source**, not its byte offset: the file
//! (relative to the root file's folder), the top-level declaration, the structural path of
//! elements inside it (`name`, `name#2`, or the `id`/`ref`; `{% for %}`, `{% if %}` and
//! `{% pick %}` levels) and the root expression (`@attr`, `param:x`, a `fn` body), then the
//! operator's offset inside that root. Editing an unrelated element, even earlier in the same
//! file, keeps every bag's seed. Hand-written copies of an expression are separate bags.
//!
//! The seeds: `Rng::new(seed).fork("bag").fork(<identity>)`, then a label per bag kind and
//! bounds. **Changing the identity scheme or the draws rerolls every map**; the reference
//! values in the tests pin them.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path as FsPath, PathBuf};

use crate::check::{AttrTarget, Checked};
use crate::rng::Rng;
use crate::syntax::ast::{
    self, AttrValue, BinOp, Block, Element, Expr, ExprKind, Item, Member, Node, StmtKind, StrLit,
    StrPart,
};
use crate::syntax::source::{FileId, Span};

/// Integer ranges with at most this many values bag the values themselves.
pub const SMALL_RANGE: u64 = 32;
/// Larger and `real` ranges are cut into at most this many equal bands.
pub const BANDS: u64 = 16;

/// What one random expression is, for its bag key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Sub {
    /// `x | y | z` with `n` alternatives.
    Choice(u64),
    /// `a~b` (or a pick's tickets): inclusive bounds, and whether it is `real` (always banded).
    Range(i64, i64, bool),
}

/// One shuffle bag: the indices left in this round, drawn from the end.
#[derive(Clone, Debug)]
struct Bag {
    rng: Rng,
    left: Vec<u32>,
}

impl Bag {
    /// The next index in `0..k`: every index once per round, rounds in fresh shuffles.
    fn draw(&mut self, k: u64) -> u64 {
        if self.left.is_empty() {
            self.left = (0..k as u32).collect();
            self.rng.shuffle(&mut self.left);
        }
        u64::from(self.left.pop().unwrap_or(0))
    }
}

/// The map's bags. One per compilation, shared by expansion and the `build` stage
/// ([`super::Expansion::builder`]).
#[derive(Clone)]
pub struct Bags {
    root: Rng,
    /// Each random operator's identity key, by its file and node.
    ids: BTreeMap<(FileId, ast::NodeId), u64>,
    bags: BTreeMap<(FileId, ast::NodeId, Sub), Bag>,
    /// Independent (two-outcome) draws taken so far, per expression.
    draws: BTreeMap<(FileId, ast::NodeId), u64>,
    /// Where each random operator is written (for diagnostics about its draws).
    spans: BTreeMap<(FileId, ast::NodeId), Span>,
    /// While recording ([`Bags::record`]): every draw taken, in order.
    log: Option<Vec<Draw>>,
}

/// One draw taken from the bags, as [`Bags::record`] notes it: which operator, and from what
/// (its independent stream, or which bag). Two runs that take the same draws in the same
/// order per operator get the same values.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Draw {
    pub file: FileId,
    pub node: ast::NodeId,
    pub from: DrawFrom,
}

/// Where a [`Draw`] came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DrawFrom {
    /// The operator's independent stream (`chance`, two outcomes).
    Independent,
    /// A bag of `n` alternatives.
    Choice(u64),
    /// The bag of a range with these bounds.
    Range(i64, i64),
}

impl fmt::Debug for Bags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Bags({} expressions, {} bags drawn)",
            self.ids.len(),
            self.bags.len() + self.draws.len()
        )
    }
}

impl Bags {
    /// The bags of `ck`'s random expressions, all full, for `seed`.
    /// The map's seeded stream for things keyed by tree path rather than drawn from a bag
    /// (the weathering of the `Box` building helpers).
    pub fn root(&self) -> &Rng {
        &self.root
    }

    pub fn new(ck: &Checked, seed: u64) -> Bags {
        let root = Rng::new(seed).fork("bag");
        let mut ids = BTreeMap::new();
        let mut taken = BTreeMap::new();
        let mut spans = BTreeMap::new();
        let base_dir = ck
            .program
            .sources
            .get(FileId(0))
            .path
            .parent()
            .map(FsPath::to_path_buf)
            .unwrap_or_default();
        for (i, file) in ck.program.files.iter().enumerate() {
            let fid = FileId(i as u32);
            let rel = source_key(&ck.program.sources.get(fid).path, &base_dir);
            let mut w = Walker {
                ck,
                file: fid,
                found: Vec::new(),
            };
            w.file(&rel, &file.items);
            for (node, mut ident, span) in w.found {
                spans.insert((fid, node), span);
                // Two operators with one identity would be a walker bug; keep them apart.
                let n: &mut u32 = taken.entry(ident.clone()).or_insert(0);
                *n += 1;
                if *n > 1 {
                    ident = format!("{ident}~{n}");
                }
                ids.insert((fid, node), root.fork(&ident).key());
            }
        }
        Bags {
            root,
            ids,
            bags: BTreeMap::new(),
            draws: BTreeMap::new(),
            spans,
            log: None,
        }
    }

    /// Starts noting every draw (dropping any earlier notes): the `build` stage compares the
    /// draws of a reactive build's variants ([`crate::build`], "the draw check").
    pub fn record(&mut self) {
        self.log = Some(Vec::new());
    }

    /// Stops noting draws and returns what was noted since [`Bags::record`].
    pub fn take_record(&mut self) -> Vec<Draw> {
        self.log.take().unwrap_or_default()
    }

    /// Where the random operator `node` of `file` is written.
    pub fn span_of(&self, file: FileId, node: ast::NodeId) -> Option<Span> {
        self.spans.get(&(file, node)).copied()
    }

    fn note(&mut self, file: FileId, node: ast::NodeId, from: DrawFrom) {
        if let Some(log) = &mut self.log {
            log.push(Draw { file, node, from });
        }
    }

    /// The identity key of the operator `node` in `file` (an operator the walker didn't see,
    /// which shouldn't happen, is keyed by its node id).
    fn id(&self, file: FileId, node: ast::NodeId) -> u64 {
        // Tests compile the examples in debug builds, so a walker gap fails them.
        debug_assert!(
            self.ids.contains_key(&(file, node)),
            "random operator {file:?}/{} not found by the bag walker",
            node.0
        );
        match self.ids.get(&(file, node)) {
            Some(k) => *k,
            None => self
                .root
                .fork(&format!("unwalked:{}:{}", file.0, node.0))
                .key(),
        }
    }

    fn bag(&mut self, file: FileId, node: ast::NodeId, sub: Sub) -> &mut Bag {
        self.note(
            file,
            node,
            match sub {
                Sub::Choice(n) => DrawFrom::Choice(n),
                Sub::Range(lo, hi, _) => DrawFrom::Range(lo, hi),
            },
        );
        let id = self.id(file, node);
        self.bags.entry((file, node, sub)).or_insert_with(|| {
            let label = match sub {
                Sub::Choice(n) => format!("|{n}"),
                Sub::Range(lo, hi, real) => format!("~{lo}:{hi}:{}", u8::from(real)),
            };
            Bag {
                rng: Rng::new(id).fork(&label),
                left: Vec::new(),
            }
        })
    }

    /// The stream of the next independent draw of the operator `node`: keyed by its identity
    /// and how many independent draws it has taken before.
    fn independent(&mut self, file: FileId, node: ast::NodeId) -> Rng {
        self.note(file, node, DrawFrom::Independent);
        let id = self.id(file, node);
        let n = self.draws.entry((file, node)).or_insert(0);
        let rng = Rng::new(id).fork(&format!("draw#{n}"));
        *n += 1;
        rng
    }

    /// `x | y | ...` with `n > 0` alternatives: the index of the one drawn.
    pub fn choice(&mut self, file: FileId, node: ast::NodeId, n: usize) -> usize {
        let n = n.max(1) as u64;
        if n == 2 {
            return self.independent(file, node).below(2) as usize;
        }
        self.bag(file, node, Sub::Choice(n)).draw(n) as usize
    }

    /// `lo~hi` (`lo <= hi`, inclusive; reals in hundredths with `real`).
    pub fn range(&mut self, file: FileId, node: ast::NodeId, lo: i64, hi: i64, real: bool) -> i64 {
        let span = (hi - lo + 1).max(1) as u64;
        if span == 2 {
            return lo + self.independent(file, node).below(2) as i64;
        }
        let bag = self.bag(file, node, Sub::Range(lo, hi, real));
        if !real && span <= SMALL_RANGE {
            return lo + bag.draw(span) as i64;
        }
        let k = span.min(BANDS);
        let b = bag.draw(k);
        // Band b covers [span*b/k, span*(b+1)/k) of the offsets.
        let band = |i: u64| (u128::from(span) * u128::from(i) / u128::from(k)) as u64;
        let (from, to) = (band(b), band(b + 1));
        lo + (from + bag.rng.below((to - from).max(1))) as i64
    }

    /// `chance(p)`, `p` in hundredths: an independent draw (`p <= 0` never, `p >= 1` always,
    /// and neither takes a draw).
    pub fn chance(&mut self, file: FileId, node: ast::NodeId, p: i32) -> bool {
        if p <= 0 {
            return false;
        }
        if p >= 100 {
            return true;
        }
        self.independent(file, node).below(100) < p as u64
    }

    /// The draw `chance(p)` would compare `p` with, for a `p` known only at runtime
    /// (`chance(level)`): `u` in `0..100` (hundredths), from the same independent stream, so
    /// `chance(p)` is `p > u` either way. Also the fraction a range with runtime bounds takes.
    pub fn unit(&mut self, file: FileId, node: ast::NodeId) -> i32 {
        self.independent(file, node).below(100) as i32
    }

    /// `{% pick %}` over branches with these weights (their sum `> 0`): the chosen branch.
    /// Two branches are an independent weighted draw; more draw a bagged ticket.
    pub fn pick(&mut self, file: FileId, node: ast::NodeId, weights: &[u32]) -> usize {
        let total: u64 = weights.iter().map(|w| u64::from(*w)).sum();
        if total == 0 {
            return 0;
        }
        let mut roll = if weights.len() == 2 {
            self.independent(file, node).below(total)
        } else {
            self.range(file, node, 0, total as i64 - 1, false) as u64
        };
        for (i, w) in weights.iter().enumerate() {
            if roll < u64::from(*w) {
                return i;
            }
            roll -= u64::from(*w);
        }
        weights.len() - 1
    }
}

/// The identity of a source file in bag keys: `std/<file>` for the standard library (wherever
/// it is installed: the repository, a worktree, `RMLC_STD`), otherwise the path relative to the
/// root file's folder. Without the first rule, a relative root and the absolute `std/` folder
/// made every std draw depend on where the project sits on disk (found by terrain v3).
fn source_key(path: &FsPath, base: &FsPath) -> String {
    std_key(path, &crate::syntax::loader::std_dir()).unwrap_or_else(|| relative(path, base))
}

/// `std/<rest>` when `path` lies in `std_dir` (compared after normalising both).
fn std_key(path: &FsPath, std_dir: &FsPath) -> Option<String> {
    use crate::syntax::loader::normalize;
    let rest = normalize(path)
        .strip_prefix(normalize(std_dir))
        .ok()?
        .to_path_buf();
    Some(format!("std/{}", slashes(&rest)))
}

/// `path` relative to `base` (both as given; `..` where they part), with `/` separators, so
/// the same project gives the same identities wherever it is checked out.
fn relative(path: &FsPath, base: &FsPath) -> String {
    let p: Vec<Component> = path.components().collect();
    let b: Vec<Component> = base.components().collect();
    if path.is_absolute() != base.is_absolute() {
        return slashes(path);
    }
    let common = p.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in &p[common..] {
        out.push(c.as_os_str());
    }
    slashes(&out)
}

fn slashes(p: &FsPath) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Counts siblings: `name`, then `name#2`, ...
#[derive(Default)]
struct Sibs(BTreeMap<String, u32>);

impl Sibs {
    fn next(&mut self, name: &str) -> String {
        let n = self.0.entry(name.to_string()).or_insert(0);
        *n += 1;
        match *n {
            1 => name.to_string(),
            n => format!("{name}#{n}"),
        }
    }
}

/// Finds every random operator and names it by its place in the source.
struct Walker<'c> {
    ck: &'c Checked,
    file: FileId,
    found: Vec<(ast::NodeId, String, Span)>,
}

impl Walker<'_> {
    fn file(&mut self, rel: &str, items: &[Item]) {
        let mut sibs = Sibs::default();
        for item in items {
            match item {
                Item::Component(c) => {
                    let base =
                        format!("{rel}|{}", sibs.next(&format!("component {}", c.name.name)));
                    self.params(&base, &c.params);
                    if let Some(m) = &c.markup {
                        self.node(m, &format!("{base}/markup"), &mut Sibs::default());
                    }
                    let mut msibs = Sibs::default();
                    for m in &c.members {
                        match m {
                            Member::State(s) => {
                                let id = format!(
                                    "{base}/{}",
                                    msibs.next(&format!("state:{}", s.name.name))
                                );
                                self.expr(&s.init, &id, s.init.span.start);
                            }
                            Member::Fn(f) => {
                                let id = format!(
                                    "{base}/{}",
                                    msibs.next(&format!("fn {}", f.name.name))
                                );
                                self.params(&id, &f.params);
                                self.block(&f.body, &id, f.body.span.start);
                            }
                            Member::On(o) => {
                                let id = format!(
                                    "{base}/{}",
                                    msibs.next(&format!("on {}", o.event.name))
                                );
                                self.params(&id, &o.params);
                                self.block(&o.body, &id, o.body.span.start);
                            }
                            Member::When(w) => {
                                let id = format!("{base}/{}", msibs.next("when"));
                                self.expr(&w.cond, &id, w.cond.span.start);
                                self.block(&w.body, &id, w.body.span.start);
                            }
                            Member::Let(l) => {
                                let id = format!(
                                    "{base}/{}",
                                    msibs.next(&format!("let:{}", l.name.name))
                                );
                                self.expr(&l.value, &id, l.value.span.start);
                            }
                            Member::For(fw) => {
                                let id = format!("{base}/{}", msibs.next("for"));
                                self.expr(&fw.iter, &id, fw.iter.span.start);
                                for w in &fw.whens {
                                    self.expr(&w.cond, &id, fw.span.start);
                                    self.block(&w.body, &id, fw.span.start);
                                }
                            }
                            Member::Bubble(_) => {}
                        }
                    }
                }
                Item::Property(p) => {
                    let id = format!(
                        "{rel}|{}",
                        sibs.next(&format!("property {}", p.name.text()))
                    );
                    self.expr(&p.default, &id, p.default.span.start);
                }
                Item::Style(s) => {
                    let base = format!("{rel}|{}", sibs.next(&format!("style {}", s.name.name)));
                    let mut esibs = Sibs::default();
                    for e in &s.entries {
                        let id = format!("{base}/{}", esibs.next(&e.key.text()));
                        self.expr(&e.value, &id, e.value.span.start);
                    }
                }
                Item::Test(t) => {
                    let name = t.name.as_plain().unwrap_or_default();
                    let base = format!("{rel}|{}", sibs.next(&format!("test {name:?}")));
                    if let Some(m) = &t.markup {
                        self.node(m, &format!("{base}/markup"), &mut Sibs::default());
                    }
                    self.block(&t.body, &format!("{base}/body"), t.body.span.start);
                }
                Item::Native(n) => {
                    let base = format!("{rel}|{}", sibs.next(&format!("native {}", n.name.text())));
                    self.params(&base, &n.params);
                }
                Item::Import(_) | Item::Enum(_) => {}
            }
        }
    }

    fn params(&mut self, base: &str, params: &[ast::Param]) {
        for p in params {
            if let Some(d) = &p.default {
                self.expr(d, &format!("{base}/param:{}", p.name.name), d.span.start);
            }
        }
    }

    fn found(&mut self, node: ast::NodeId, ident: String, span: Span) {
        self.found.push((node, ident, span));
    }

    fn nodes(&mut self, nodes: &[Node], path: &str) {
        let mut sibs = Sibs::default();
        for n in nodes {
            self.node(n, path, &mut sibs);
        }
    }

    fn node(&mut self, n: &Node, path: &str, sibs: &mut Sibs) {
        match n {
            Node::Element(e) => self.element(e, path, sibs),
            Node::Text(s) => {
                let id = format!("{path}/{}", sibs.next("text"));
                self.str_lit(s, &id, s.span.start);
            }
            Node::Expr(x) => {
                let id = format!("{path}/{}", sibs.next("{}"));
                self.expr(x, &id, x.span.start);
            }
            Node::For(f) => {
                let id = format!("{path}/{}", sibs.next(&format!("for {}", f.var.name)));
                self.expr(&f.iter, &format!("{id}/iter"), f.iter.span.start);
                self.nodes(&f.body, &id);
            }
            Node::If(i) => {
                let id = format!("{path}/{}", sibs.next("if"));
                for (bi, (cond, body)) in i.branches.iter().enumerate() {
                    let b = format!("{id}/{bi}");
                    self.expr(cond, &format!("{b}/cond"), cond.span.start);
                    self.nodes(body, &b);
                }
                if let Some(body) = &i.else_body {
                    self.nodes(body, &format!("{id}/else"));
                }
            }
            Node::Pick(p) => {
                let id = format!("{path}/{}", sibs.next("pick"));
                self.found(p.id, id.clone(), p.span);
                for (bi, b) in p.branches.iter().enumerate() {
                    self.nodes(&b.body, &format!("{id}/{bi}"));
                }
            }
        }
    }

    fn element(&mut self, el: &Element, path: &str, sibs: &mut Sibs) {
        // The segment: the `id`, else the `ref`, else the tag (as expansion names paths).
        let table = self.ck.table(self.file);
        let named = |want_id: bool| {
            el.attrs.iter().find_map(|a| match table.attrs.get(&a.id) {
                Some(AttrTarget::Id(i)) if want_id => Some(i.clone()),
                Some(AttrTarget::Ref(r)) if !want_id => Some(r.clone()),
                _ => None,
            })
        };
        let seg = named(true)
            .or_else(|| named(false))
            .unwrap_or_else(|| el.name.text());
        let here = format!("{path}/{}", sibs.next(&seg));
        let mut asibs = Sibs::default();
        for a in &el.attrs {
            let id = format!("{here}/{}", asibs.next(&format!("@{}", a.name.text())));
            match &a.value {
                AttrValue::Str(s) => self.str_lit(s, &id, s.span.start),
                AttrValue::Expr(e) => self.expr(e, &id, e.span.start),
                AttrValue::Flag => {}
            }
        }
        self.nodes(&el.children, &here);
    }

    fn str_lit(&mut self, s: &StrLit, root: &str, start: u32) {
        for p in &s.parts {
            if let StrPart::Expr(e) = p {
                self.expr(e, root, start);
            }
        }
    }

    /// Every operator in `e`, named by `root` and its offset from `start`.
    fn expr(&mut self, e: &Expr, root: &str, start: u32) {
        let at = |what: &str| format!("{root}|{what}@{}", e.span.start.saturating_sub(start));
        match &e.kind {
            ExprKind::Choice(xs) => {
                self.found(e.id, at("|"), e.span);
                for x in xs {
                    self.expr(x, root, start);
                }
            }
            ExprKind::Binary(op, a, b) => {
                if *op == BinOp::Random {
                    self.found(e.id, at("~"), e.span);
                }
                self.expr(a, root, start);
                self.expr(b, root, start);
            }
            ExprKind::Call(callee, args) => {
                let last = match &callee.kind {
                    ExprKind::Name(n) => Some(&n.name),
                    ExprKind::Member(_, m) => Some(&m.name),
                    _ => None,
                };
                if last.is_some_and(|n| n == "chance") {
                    self.found(e.id, at("chance"), e.span);
                }
                self.expr(callee, root, start);
                for a in args {
                    self.expr(&a.value, root, start);
                }
            }
            ExprKind::Str(s) => self.str_lit(s, root, start),
            ExprKind::List(xs) => {
                for x in xs {
                    self.expr(x, root, start);
                }
            }
            ExprKind::Paren(x)
            | ExprKind::Opt(x)
            | ExprKind::Member(x, _)
            | ExprKind::Is(x, _)
            | ExprKind::Unary(_, x) => self.expr(x, root, start),
            ExprKind::If(c, a, b) => {
                self.expr(c, root, start);
                self.expr(a, root, start);
                self.expr(b, root, start);
            }
            ExprKind::Range { lo, hi, .. } => {
                self.expr(lo, root, start);
                self.expr(hi, root, start);
            }
            ExprKind::Element(el) => {
                self.element(el, &at("element"), &mut Sibs::default());
            }
            ExprKind::Int(_)
            | ExprKind::Real(_)
            | ExprKind::Duration(_)
            | ExprKind::Size(..)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Name(_)
            | ExprKind::Id(_)
            | ExprKind::Error => {}
        }
    }

    /// A script body: every expression is named by its offset from the body's start.
    fn block(&mut self, b: &Block, root: &str, start: u32) {
        for s in &b.stmts {
            match &s.kind {
                StmtKind::Let { value, .. } => self.expr(value, root, start),
                StmtKind::Assign { target, value, .. } => {
                    self.expr(target, root, start);
                    self.expr(value, root, start);
                }
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for (c, body) in branches {
                        self.expr(c, root, start);
                        self.block(body, root, start);
                    }
                    if let Some(e) = else_body {
                        self.block(e, root, start);
                    }
                }
                StmtKind::For { iter, body, .. } => {
                    self.expr(iter, root, start);
                    self.block(body, root, start);
                }
                StmtKind::While { cond, body } => {
                    self.expr(cond, root, start);
                    self.block(body, root, start);
                }
                StmtKind::Return(e) => {
                    if let Some(e) = e {
                        self.expr(e, root, start);
                    }
                }
                StmtKind::Wait(e)
                | StmtKind::WaitUntil(e)
                | StmtKind::Fork(e)
                | StmtKind::Expr(e) => self.expr(e, root, start),
                StmtKind::Parallel(b) | StmtKind::Cutscene(b) => self.block(b, root, start),
                StmtKind::Emit { args, .. } => {
                    for a in args.iter().flatten() {
                        self.expr(&a.value, root, start);
                    }
                }
                StmtKind::Say { line, .. } => self.expr(line, root, start),
                StmtKind::Choose(opts) => {
                    for o in opts {
                        self.str_lit(&o.text, root, start);
                        if let Some(c) = &o.cond {
                            self.expr(c, root, start);
                        }
                        self.block(&o.body, root, start);
                    }
                }
                StmtKind::Error => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn std_files_have_the_same_key_wherever_std_is() {
        // The standard library's files must be keyed the same in a checkout, a worktree or an
        // installed copy, whatever the root file's path looks like.
        for std in ["/home/a/repo/std", "/tmp/elsewhere/std", "rel/std"] {
            let f = std::path::Path::new(std).join("rooms.rml");
            assert_eq!(
                super::std_key(&f, std::path::Path::new(std)).as_deref(),
                Some("std/rooms.rml")
            );
        }
        assert_eq!(
            super::std_key(
                std::path::Path::new("/maps/x/lib/a.rml"),
                std::path::Path::new("/repo/std")
            ),
            None
        );
    }
    use super::*;

    fn bags(src: &str, seed: u64) -> (Checked, Bags) {
        let ck = crate::check::check_str(src);
        let b = Bags::new(&ck, seed);
        (ck, b)
    }

    /// The node ids of every operator the walker found, with their identities (sorted).
    fn identities(src: &str) -> Vec<String> {
        let ck = crate::check::check_str(src);
        let mut w = Walker {
            ck: &ck,
            file: FileId(0),
            found: Vec::new(),
        };
        w.file("main.rml", &ck.program.files[0].items);
        let mut v: Vec<String> = w.found.into_iter().map(|(_, s, _)| s).collect();
        v.sort();
        v
    }

    #[test]
    fn identities_are_structural() {
        let src = r#"
component rock(size: int = 1~3) -> Prop {
    <group><barrel amount={chance(0.5) | 2~4}/><barrel ref="b" amount={1~2}/></group>
    fn build(box: Box) { let h = 1~3; }
}
"#;
        assert_eq!(
            identities(src),
            [
                "main.rml|component rock/fn build|~@10",
                "main.rml|component rock/markup/group/b/@amount|~@0",
                "main.rml|component rock/markup/group/barrel/@amount|chance@0",
                "main.rml|component rock/markup/group/barrel/@amount||@0",
                "main.rml|component rock/markup/group/barrel/@amount|~@14",
                "main.rml|component rock/param:size|~@0",
            ]
        );
        // Editing an unrelated element (and moving every byte offset) keeps them.
        let edited = src.replace("<group>", "<group><chest amount={5}/>");
        assert_eq!(identities(src), identities(&edited));
    }

    #[test]
    fn choice_bags_never_repeat_within_a_round() {
        let (ck, mut b) = bags(
            "component m() -> Prop { <barrel amount={1 | 2 | 3 | 4 | 5}/> }",
            3,
        );
        let _ = ck;
        let node = *b.ids.keys().next().expect("one operator");
        for _ in 0..4 {
            let mut round: Vec<usize> = (0..5).map(|_| b.choice(node.0, node.1, 5)).collect();
            round.sort();
            assert_eq!(round, [0, 1, 2, 3, 4]);
        }
    }

    #[test]
    fn small_ranges_bag_values_and_large_ones_cover_every_band() {
        let (_ck, mut b) = bags("component m() -> Prop { <barrel amount={2~4}/> }", 1);
        let (f, n) = *b.ids.keys().next().expect("one operator");
        let mut round: Vec<i64> = (0..3).map(|_| b.range(f, n, 2, 4, false)).collect();
        round.sort();
        assert_eq!(round, [2, 3, 4]);
        // 1~1000: 16 bands, one value in each per round.
        let mut bands: Vec<i64> = (0..16)
            .map(|_| (b.range(f, n, 1, 1000, false) - 1) * 16 / 1000)
            .collect();
        bands.sort();
        assert_eq!(bands, (0..16).collect::<Vec<i64>>());
        // A real range (0.00..=1.00 in hundredths) is banded too, and stays in bounds.
        for _ in 0..100 {
            assert!((0..=100).contains(&b.range(f, n, 0, 100, true)));
        }
    }

    /// The one operator in `src`'s bags at `seed`.
    fn one(src: &str, seed: u64) -> (Bags, FileId, ast::NodeId) {
        let (_ck, b) = bags(src, seed);
        let (f, n) = *b.ids.keys().next().expect("one operator");
        (b, f, n)
    }

    /// The longest run of equal values in `xs`.
    fn longest_run<T: PartialEq>(xs: &[T]) -> usize {
        let mut best = 0;
        let mut run = 0;
        for (i, x) in xs.iter().enumerate() {
            run = if i > 0 && xs[i - 1] == *x { run + 1 } else { 1 };
            best = best.max(run);
        }
        best
    }

    #[test]
    fn chance_is_an_independent_draw() {
        let src = "component m() -> Prop { <barrel lit={chance(0.3)}/> }";
        let (mut b, f, n) = one(src, 9);
        let hits: Vec<bool> = (0..2000).map(|_| b.chance(f, n, 30)).collect();
        // Mean 600, sd 20.5: bounds over 4 sd wide.
        let k = hits.iter().filter(|h| **h).count();
        assert!((500..=700).contains(&k), "{k} hits of 2000");
        // Not error diffusion: hits sometimes come in a row.
        assert!(hits.windows(2).any(|w| w[0] && w[1]));
        assert!(!b.chance(f, n, 0));
        assert!(b.chance(f, n, 100));
        // Deterministic: the same seed draws the same sequence.
        let (mut b2, f2, n2) = one(src, 9);
        let again: Vec<bool> = (0..2000).map(|_| b2.chance(f2, n2, 30)).collect();
        assert_eq!(hits, again);
    }

    #[test]
    fn two_outcomes_are_independent_not_alternating() {
        // `x | y`: about half each, and runs longer than a bag of two allows (2).
        let (mut b, f, n) = one("component m() -> Prop { <barrel amount={1 | 2}/> }", 5);
        let v: Vec<usize> = (0..1000).map(|_| b.choice(f, n, 2)).collect();
        let ones = v.iter().filter(|x| **x == 1).count();
        assert!((400..=600).contains(&ones), "{ones} of 1000");
        assert!(longest_run(&v) > 2, "{v:?}");
        // A two-value range, the same.
        let (mut b, f, n) = one("component m() -> Prop { <barrel amount={0~1}/> }", 5);
        let v: Vec<i64> = (0..1000).map(|_| b.range(f, n, 0, 1, false)).collect();
        let ones = v.iter().filter(|x| **x == 1).count();
        assert!((400..=600).contains(&ones), "{ones} of 1000");
        assert!(longest_run(&v) > 2, "{v:?}");
        // A two-branch pick with weights 1 and 3: about a quarter, three quarters.
        let (mut b, f, n) = one("component m() -> Prop { <barrel amount={1 | 2}/> }", 5);
        let v: Vec<usize> = (0..1000).map(|_| b.pick(f, n, &[1, 3])).collect();
        let first = v.iter().filter(|x| **x == 0).count();
        assert!((170..=330).contains(&first), "{first} of 1000");
        assert!(longest_run(&v) > 2, "{v:?}");
        // Three branches are still bagged: each once per round.
        for _ in 0..4 {
            let mut round: Vec<usize> = (0..3).map(|_| b.pick(f, n, &[1, 1, 1])).collect();
            round.sort();
            assert_eq!(round, [0, 1, 2]);
        }
    }

    #[test]
    fn reference_draws() {
        // Pinned: changing the bags or the identities rerolls every map. (The identity
        // names the attribute: renamed from `count` to `amount` on 2026-11-30.)
        let (_ck, mut b) = bags(
            "component m() -> Prop { <barrel amount={1 | 2 | 3 | 4}/> }",
            42,
        );
        let (f, n) = *b.ids.keys().next().expect("one operator");
        let v: Vec<usize> = (0..8).map(|_| b.choice(f, n, 4)).collect();
        assert_eq!(v, [0, 2, 1, 3, 1, 3, 2, 0]);
        // Independent draws: `Rng::new(<identity key>).fork("draw#n")`.
        let (mut b, f, n) = one("component m() -> Prop { <barrel amount={1 | 2}/> }", 42);
        let v: Vec<usize> = (0..12).map(|_| b.choice(f, n, 2)).collect();
        assert_eq!(v, [0, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0]);
    }

    #[test]
    fn relative_paths() {
        assert_eq!(
            relative(FsPath::new("a/b/c.rml"), FsPath::new("a")),
            "b/c.rml"
        );
        assert_eq!(
            relative(FsPath::new("lib/x.rml"), FsPath::new("maps")),
            "../lib/x.rml"
        );
        assert_eq!(
            relative(FsPath::new("main.rml"), FsPath::new("")),
            "main.rml"
        );
        assert_eq!(
            relative(FsPath::new("/p/q.rml"), FsPath::new("/p")),
            "q.rml"
        );
    }
}
