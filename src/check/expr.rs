//! Expressions and statements: bidirectional checking with an expected type.
//!
//! `check_expr(e, Some(T))` checks `e` against `T` and reports a mismatch; the expected type
//! also flows into literals: a string literal becomes an enum value, a registry id or an event
//! name where one is expected (validated, recorded as a [`Conversion`]), `none` needs an
//! expected `T?`, `[]` takes its element type, and an element value (`<murk_shade/>`)
//! resolves its tag by it. Inside an operator the expected type is only a *hint* (`synth`),
//! so `choice == "bell"` adapts `"bell"` to `choice`'s enum without reporting anything twice.
//!
//! Names are looked up innermost first: locals, then the component's params, state, refs and
//! functions, then declarations (own file, plain imports, prelude), then built-in values. A
//! dotted name's first segment decides what it is (LANGUAGE.md §7): an import alias
//! (`lamp.hollowmere`), an enum (`Ending.bell`), a property namespace (`palette.wall`), or a
//! value whose member follows (`shrine.lamp`).

use std::collections::{BTreeMap, BTreeSet};

use super::env::{DeclRef, FnSig, Origin};
use super::flow::{self, Guard, Pos};
use super::suggest;
use super::types::*;
use super::{CallInfo, Checker, Conversion, NameRef, TagTarget};
use crate::syntax::ast::{
    self, AssignOp, BinOp, Expr, ExprKind, Ident, Item, Member, Node, Speaker, StmtKind, StrLit,
    StrPart, UnOp,
};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::{FileId, Span};
use crate::version::registries::RegistryKind;

#[derive(Clone, Debug)]
struct Local {
    ty: Ty,
    mutable: bool,
}

/// Where an expression is: whose script, which locals, what `return` expects.
pub(super) struct Scope {
    pub owner: Option<CompId>,
    pub file: FileId,
    pub in_test: bool,
    /// The enclosing function's return type (`None` outside functions).
    pub ret: Option<Ty>,
    frames: Vec<BTreeMap<String, Local>>,
    /// Names proven present here (narrowed by `if x != none` and the like), innermost last.
    narrow: Vec<BTreeSet<String>>,
    /// Element names proven to be of a type here (`if s is ref step`), alongside `narrow`.
    types: Vec<BTreeMap<String, Ty>>,
    /// Why `player` may be none here; `None` while it is the player who caused the event.
    pub player_none: Option<String>,
    /// Inside a `static` member (LANGUAGE.md §5): how it is written (`static on join`) and
    /// where its `static` is. It can't read an instance's params, state or refs.
    pub in_static: Option<(String, Span)>,
    /// The member whose body this is (a function, a `when` block), for what it calls and
    /// whether it writes the build's box ([`super::Checked::when_writes_box`]).
    pub body: Option<super::Body>,
    /// Checking a component's markup (its attributes and `{value}`s), where an element value is
    /// placed with the element it is given to, so it may carry an `#id`.
    pub in_markup: bool,
    /// Code that runs in the game (a handler, a `when` block, a `let` member, a test), named
    /// for errors: it works on elements in the world, not on markup to place.
    pub runtime: Option<&'static str>,
    /// A `build`, or a function it calls with its box: code that runs when the map is compiled.
    building: bool,
}

impl Scope {
    pub fn new(owner: Option<CompId>, file: FileId, in_test: bool) -> Scope {
        Scope {
            owner,
            file,
            in_test,
            ret: None,
            frames: vec![BTreeMap::new()],
            narrow: vec![BTreeSet::new()],
            types: vec![BTreeMap::new()],
            player_none: None,
            in_static: None,
            body: None,
            in_markup: false,
            runtime: None,
            building: false,
        }
    }

    /// Code that runs when the map is compiled: markup and `build`s.
    pub(super) fn compile_time(&self) -> bool {
        self.in_markup || self.building
    }

    /// Whether `name` (one that was checked) is the component's param or state, which others may
    /// change: a check on it holds until the next side effect ([`flow`]).
    pub(super) fn followed(&self, name: &str) -> bool {
        name != "player" && self.lookup(name).is_none() && !self.compile_time()
    }

    /// After a side effect: nothing is known about the names that others may change. Returns those
    /// something was known about.
    pub(super) fn unnarrow_followed(&mut self) -> Vec<String> {
        let names: BTreeSet<String> = self
            .narrow
            .iter()
            .flatten()
            .chain(self.types.iter().flat_map(|f| f.keys()))
            .filter(|n| self.followed(n))
            .cloned()
            .collect();
        for n in &names {
            self.unnarrow(n);
        }
        names.into_iter().collect()
    }

    pub fn push(&mut self) {
        self.frames.push(BTreeMap::new());
        self.narrow.push(BTreeSet::new());
        self.types.push(BTreeMap::new());
    }

    pub fn pop(&mut self) {
        self.frames.pop();
        self.narrow.pop();
        self.types.pop();
    }

    pub fn define(&mut self, name: &str, ty: Ty, mutable: bool) {
        // A new binding isn't the one that was checked (conservative: an outer narrowing of
        // the same name ends here too).
        self.unnarrow(name);
        if let Some(f) = self.frames.last_mut() {
            f.insert(name.to_string(), Local { ty, mutable });
        }
    }

    /// A region where `names` are present (a branch of `if x != none`).
    fn push_narrow(&mut self, names: Vec<String>) {
        self.push_narrow_typed(names, Vec::new());
    }

    /// A region where `names` are present and each of `types` has its type (`s is ref step`).
    pub(super) fn push_narrow_typed(&mut self, names: Vec<String>, types: Vec<(String, Ty)>) {
        self.narrow.push(names.into_iter().collect());
        self.types.push(types.into_iter().collect());
    }

    pub(super) fn pop_narrow(&mut self) {
        self.narrow.pop();
        self.types.pop();
    }

    /// `names` are present from here to the end of the block (after `if x == none { return; }`).
    fn add_facts(&mut self, names: Vec<String>) {
        if let Some(f) = self.narrow.last_mut() {
            f.extend(names);
        }
    }

    fn narrowed(&self, name: &str) -> bool {
        self.narrow.iter().any(|f| f.contains(name))
    }

    /// Whether anything was proven about `name`: that it is present, or its type.
    fn has_facts(&self, name: &str) -> bool {
        self.narrowed(name) || self.types.iter().any(|f| f.contains_key(name))
    }

    /// Assigned or rebound: no longer known to be present.
    fn unnarrow(&mut self, name: &str) {
        for f in &mut self.narrow {
            f.remove(name);
        }
        for f in &mut self.types {
            f.remove(name);
        }
    }

    /// After a statement that waits: the player may have left.
    fn after_wait(&mut self) {
        self.unnarrow("player");
        if self.player_none.is_none() {
            self.player_none = Some(flow::AFTER_WAIT.to_string());
        }
    }

    /// `t` as seen here: an optional name that is narrowed is present.
    fn seen(&self, name: &str, t: Ty) -> Ty {
        if let Some(n) = self.types.iter().rev().find_map(|f| f.get(name)) {
            return n.clone();
        }
        match t {
            Ty::Opt(inner) if self.narrowed(name) => *inner,
            t => t,
        }
    }

    fn lookup(&self, name: &str) -> Option<&Local> {
        self.frames.iter().rev().find_map(|f| f.get(name))
    }

    fn local_names(&self) -> Vec<String> {
        self.frames.iter().flat_map(|f| f.keys().cloned()).collect()
    }
}

/// The names of a dotted path `a.b.c` written as plain names (no calls, ids or indexing).
fn static_path(e: &Expr) -> Option<Vec<&Ident>> {
    match &e.kind {
        ExprKind::Name(n) => Some(vec![n]),
        ExprKind::Member(base, m) => {
            let mut p = static_path(base)?;
            p.push(m);
            Some(p)
        }
        _ => None,
    }
}

fn is_numeric(t: &Ty) -> bool {
    matches!(t, Ty::Int | Ty::Real)
}

/// Values that can be written into text (`"{lamps_lit} of 4"`).
fn printable(t: &Ty) -> bool {
    match t {
        Ty::Int | Ty::Real | Ty::Bool | Ty::Text | Ty::Duration | Ty::Enum(_) | Ty::Id(_) => true,
        t => t.is_lenient(),
    }
}

impl<'a> Checker<'a> {
    // ===================== entry: pass 4b =====================

    pub(super) fn check_all_scripts(&mut self) {
        let nfiles = self.prog.files.len();
        let mut prop_i = 0usize;
        for f in 0..nfiles {
            let file = FileId(f as u32);
            for item in &self.file(file).items {
                match item {
                    Item::Property(p) => {
                        let ty = self.env.props[prop_i].ty.clone();
                        prop_i += 1;
                        let mut sc = Scope::new(None, file, false);
                        self.check_expr(&mut sc, &p.default, Some(&ty));
                    }
                    Item::Style(s) => self.check_style(file, s),
                    _ => {}
                }
            }
        }
        for c in self.user_comps() {
            self.check_comp_script(c);
        }
        for n in &self.prog.files[self.prelude.0 as usize].items {
            // Defaults of native params (e.g. `difficulty: Difficulty = Difficulty.normal`).
            if let Item::Native(n) = n {
                let mut sc = Scope::new(None, self.prelude, false);
                for p in &n.params {
                    if let Some(d) = &p.default {
                        let ty = self.tables[self.prelude.0 as usize]
                            .types
                            .get(&p.ty.id)
                            .cloned()
                            .unwrap_or(Ty::Unknown);
                        self.check_expr(&mut sc, d, Some(&ty));
                    }
                }
            }
        }
    }

    fn check_style(&mut self, file: FileId, s: &'a ast::StyleDecl) {
        if let Some(base) = &s.extends {
            let parts = &base.parts;
            let found = if parts.len() == 1 {
                match self.lookup_decl(file, &parts[0].name, |d| matches!(d, DeclRef::Style(_))) {
                    Ok(d) => d,
                    Err(c) => {
                        self.report_ambiguous(base.span, &parts[0].name, &c);
                        return;
                    }
                }
            } else {
                self.env.scopes[file.0 as usize]
                    .aliases
                    .get(&parts[0].name)
                    .copied()
                    .and_then(|(t, _)| {
                        self.lookup_own(t, &parts[1].name, |d| matches!(d, DeclRef::Style(_)))
                    })
            };
            // For expansion: the base style, keyed by the style declaration's id.
            if let Some(DeclRef::Style(b)) = found {
                self.tab(file).names.insert(s.id, NameRef::Style(b));
            }
            if found.is_none() {
                let names = self.visible_names(file, |d| matches!(d, DeclRef::Style(_)));
                let mut d =
                    Diagnostic::error(base.span, format!("unknown style `{}`", base.text()));
                if let Some(x) =
                    suggest::did_you_mean(&base.text(), names.iter().map(String::as_str))
                {
                    d = d.note(x);
                }
                self.error(d.note(format!("styles here: {}", suggest::list(&names, 20))));
            }
        }
        let mut seen: BTreeMap<String, Span> = BTreeMap::new();
        for e in &s.entries {
            let key = e.key.text();
            if let Some(prev) = seen.get(&key) {
                let prev = *prev;
                self.error(
                    Diagnostic::error(
                        e.key.span,
                        format!("`{key}` is set twice in style `{}`", s.name.name),
                    )
                    .label(prev, "first set here"),
                );
            }
            seen.insert(key.clone(), e.key.span);
            let mut sc = Scope::new(None, file, false);
            // For expansion: the property each entry sets, keyed by the entry's id.
            if let Ok(Some(DeclRef::Prop(p))) =
                self.lookup_decl(file, &key, |d| matches!(d, DeclRef::Prop(_)))
            {
                self.tab(file).names.insert(e.id, NameRef::Property(p));
            }
            let ty = self.property_by_name(file, &key, e.key.span);
            self.check_expr(&mut sc, &e.value, Some(&ty));
            self.check_road_width(&key, &e.value);
        }
    }

    /// A `road.width` or `road.lanes` written as a number no road can have. (One worked out when the map is expanded
    /// is layout's to check.)
    pub(super) fn check_road_width(&mut self, property: &str, e: &Expr) {
        if (property == crate::layout::ROAD_WIDTH || property == crate::layout::ROAD_LANES)
            && let ExprKind::Int(n) = &e.kind
            && !crate::layout::ROAD_WIDTHS.contains(&(*n as i32))
        {
            self.error(crate::layout::road_width_error(property, *n, e.span));
        }
    }

    /// A property named in a style or read as `palette.wall`: its type, a placeholder warning
    /// for an undefined one, or an error for a near-miss.
    fn property_by_name(&mut self, file: FileId, key: &str, span: Span) -> Ty {
        match self.lookup_decl(file, key, |d| matches!(d, DeclRef::Prop(_))) {
            Ok(Some(DeclRef::Prop(p))) => return self.env.props[p.0 as usize].ty.clone(),
            Err(c) => {
                self.report_ambiguous(span, key, &c);
                return Ty::Error;
            }
            _ => {}
        }
        let names = self.visible_names(file, |d| matches!(d, DeclRef::Prop(_)));
        if let Some(near) = suggest::nearest(key, names.iter().map(String::as_str)) {
            self.error(
                Diagnostic::error(span, format!("unknown property `{key}`"))
                    .note(format!("did you mean `{near}`?")),
            );
            return Ty::Error;
        }
        self.placeholder(
            format!("property `{key}`"),
            span,
            format!("property `{key}`"),
        );
        Ty::Unknown
    }

    fn comp_ast(&self, c: CompId) -> Option<&'a ast::Item> {
        let comp = self.env.comp(c);
        comp.item.map(|i| &self.file(comp.file).items[i])
    }

    fn check_comp_script(&mut self, c: CompId) {
        let file = self.env.comp(c).file;
        match self.comp_ast(c) {
            Some(Item::Component(comp)) => {
                let player_none = self.player_entries(c);
                let mut sc = Scope::new(Some(c), file, false);
                // `when` blocks are numbered in member order, those in `for` members too
                // (`ast::whens`).
                let mut when_no = 0;
                for (i, p) in comp.params.iter().enumerate() {
                    if let Some(d) = &p.default {
                        let ty = self
                            .env
                            .comp(c)
                            .params
                            .get(i)
                            .map(|p| p.ty.clone())
                            .unwrap_or(Ty::Error);
                        self.check_expr(&mut sc, d, Some(&ty));
                    }
                }
                for m in &comp.members {
                    self.ended.clear();
                    match m {
                        Member::State(s) => {
                            let ty = self
                                .env
                                .comp(c)
                                .states
                                .get(&s.name.name)
                                .map(|s| s.ty.clone());
                            let ty = ty.unwrap_or(Ty::Error);
                            let mut ssc = Scope::new(Some(c), file, false);
                            ssc.in_static = static_ctx(m, &format!("static state {}", s.name.name));
                            let sc = if ssc.in_static.is_some() {
                                &mut ssc
                            } else {
                                &mut sc
                            };
                            self.check_expr(sc, &s.init, Some(&ty));
                        }
                        Member::Fn(f) => {
                            let Some(sig) = self
                                .env
                                .comp(c)
                                .fns
                                .get(&f.name.name)
                                .map(|f| f.sig.clone())
                            else {
                                continue;
                            };
                            let mut fsc = Scope::new(Some(c), file, false);
                            fsc.in_static = static_ctx(m, &format!("static fn {}", f.name.name));
                            fsc.body = Some(super::Body::Fn(f.name.name.clone()));
                            fsc.player_none = player_none.get(&f.name.name).cloned();
                            fsc.ret = Some(sig.ret.clone());
                            fsc.building = f.name.name == "build"
                                || sig.params.iter().any(|p| self.env.show(&p.ty) == "Box");
                            for p in &sig.params {
                                fsc.define(&p.name, p.ty.clone(), true);
                            }
                            for (i, p) in f.params.iter().enumerate() {
                                if let Some(d) = &p.default {
                                    let ty = sig
                                        .params
                                        .get(i)
                                        .map(|p| p.ty.clone())
                                        .unwrap_or(Ty::Error);
                                    self.check_expr(&mut fsc, d, Some(&ty));
                                }
                            }
                            self.check_block(&mut fsc, &f.body);
                        }
                        Member::On(o) => {
                            let params = self
                                .env
                                .comp(c)
                                .ons
                                .iter()
                                .find(|x| x.span == o.event.span)
                                .map(|x| x.params.clone())
                                .unwrap_or_default();
                            let mut fsc = Scope::new(Some(c), file, false);
                            fsc.in_static = static_ctx(m, &format!("static on {}", o.event.name));
                            fsc.runtime = Some("a handler");
                            fsc.player_none = flow::event_without_player(&o.event.name);
                            fsc.ret = Some(Ty::Unit);
                            for p in &params {
                                fsc.define(&p.name, p.ty.clone(), true);
                            }
                            self.check_block(&mut fsc, &o.body);
                        }
                        Member::When(w) => {
                            let mut fsc = Scope::new(Some(c), file, false);
                            fsc.in_static = static_ctx(m, "static when");
                            fsc.runtime = Some("a `when` block");
                            fsc.player_none = Some(flow::WHEN_NO_PLAYER.to_string());
                            fsc.ret = Some(Ty::Unit);
                            fsc.body = Some(super::Body::When(when_no));
                            when_no += 1;
                            self.check_when_value(&mut fsc, w);
                            self.reactive.push((file, &w.cond));
                            self.check_block(&mut fsc, &w.body);
                        }
                        Member::Let(l) => {
                            let ty = self
                                .env
                                .comp(c)
                                .lets
                                .get(&l.name.name)
                                .map(|l| l.ty.clone())
                                .unwrap_or(Ty::Error);
                            let mut lsc = Scope::new(Some(c), file, false);
                            lsc.in_static = static_ctx(m, &format!("static let {}", l.name.name));
                            lsc.runtime = Some("a `let` member");
                            lsc.player_none = Some(flow::LET_NO_PLAYER.to_string());
                            self.check_expr(&mut lsc, &l.value, Some(&ty));
                        }
                        Member::For(fw) => {
                            let mut isc = Scope::new(Some(c), file, false);
                            let it = self.synth(&mut isc, &fw.iter, None);
                            let markup = match &it {
                                Ty::List(t) => self.markup_loop(&fw.iter, t, "a `when` block"),
                                _ => false,
                            };
                            let elem = match &it {
                                _ if markup => Ty::Error,
                                Ty::List(t)
                                    if matches!(t.slot_elem(), Ty::Elem(_) | Ty::Union(_)) =>
                                {
                                    (**t).clone()
                                }
                                t if t.is_lenient() => Ty::Unknown,
                                t => {
                                    let shown = self.env.show(t);
                                    self.error(
                                        Diagnostic::error(fw.iter.span, format!("a `for` among a component's members runs over a list of elements, found `{shown}`"))
                                            .note("the elements are known when the map is compiled: an element's placed children (`steps.children`) or every record of a type (`step.all`)"),
                                    );
                                    Ty::Error
                                }
                            };
                            for w in &fw.whens {
                                let mut fsc = Scope::new(Some(c), file, false);
                                fsc.player_none = Some(flow::WHEN_NO_PLAYER.to_string());
                                fsc.ret = Some(Ty::Unit);
                                fsc.body = Some(super::Body::When(when_no));
                                fsc.runtime = Some("a `when` block");
                                when_no += 1;
                                fsc.define(&fw.var.name, elem.clone(), false);
                                self.check_when_value(&mut fsc, w);
                                self.reactive.push((file, &w.cond));
                                self.check_block(&mut fsc, &w.body);
                            }
                        }
                        Member::Bubble(_) => {}
                    }
                }
            }
            Some(Item::Test(t)) => {
                let mut sc = Scope::new(Some(c), file, true);
                sc.ret = Some(Ty::Unit);
                sc.runtime = Some("a test");
                self.check_block(&mut sc, &t.body);
            }
            _ => {}
        }
    }

    // ===================== statements =====================

    pub(super) fn check_block(&mut self, sc: &mut Scope, b: &'a ast::Block) {
        sc.push();
        for s in &b.stmts {
            self.check_stmt(sc, s);
            if self.stmt_waits(sc.owner, sc.file, s) {
                sc.after_wait();
            }
            // An `if` sees to its own: a branch that returns ends nothing here.
            if !matches!(s.kind, StmtKind::If { .. }) {
                let by = self.stmt_effect(sc.file, s);
                self.end_checks(sc, by, false);
            }
        }
        sc.pop();
    }

    /// A block in a region where `names` are present.
    fn check_block_narrowed(&mut self, sc: &mut Scope, b: &'a ast::Block, names: Vec<String>) {
        self.check_block_typed(sc, b, names, Vec::new());
    }

    fn check_block_typed(
        &mut self,
        sc: &mut Scope,
        b: &'a ast::Block,
        names: Vec<String>,
        types: Vec<(String, Ty)>,
    ) {
        let checked: Vec<String> = names
            .iter()
            .chain(types.iter().map(|(n, _)| n))
            .filter(|n| !self.ended.contains_key(*n))
            .cloned()
            .collect();
        sc.push_narrow_typed(names, types);
        self.check_block(sc, b);
        sc.pop_narrow();
        // What was checked for this block only is nothing to speak of after it.
        for n in &checked {
            self.ended.remove(n);
        }
    }

    /// A condition (`if`, `while`, `wait until`, `&&`/`||` operands, `choose` options): a
    /// `bool`, or a `bool?` read (`if by.alive`, `if player?.holds(x)`) where none counts as
    /// false.
    /// A `when` value: true/false, or for `when value changes` anything kept in a score (a
    /// number, true/false, an enum).
    fn check_when_value(&mut self, sc: &mut Scope, w: &'a ast::WhenDecl) {
        if w.changes.is_none() {
            return self.check_cond(sc, &w.cond);
        }
        let t = self.synth(sc, &w.cond, None);
        if !(t.is_lenient() || matches!(t, Ty::Int | Ty::Real | Ty::Bool | Ty::Enum(_))) {
            let shown = self.env.show(&t);
            self.error(
                Diagnostic::error(
                    w.cond.span,
                    format!("`when ... changes` watches a number, a true/false or an enum value, found `{shown}`"),
                )
                .note("the runtime keeps the last value in a score and compares: `when level changes { ... }` with `level: int`"),
            );
        }
        self.tab(sc.file).expr_types.insert(w.cond.id, t);
    }

    fn check_cond(&mut self, sc: &mut Scope, c: &'a Expr) {
        // A `bool?` is no condition (user, 2026-12-07): `x == true` says what none means.
        let t = self.synth(sc, c, Some(&Ty::Bool));
        self.report_mismatch(&t, &Ty::Bool, c.span, "this value");
        self.tab(sc.file).expr_types.insert(c.id, t);
    }

    /// `if`/`else if`/`else`, narrowing each branch by its condition and those before it,
    /// and the rest of the block when the other branches leave (`if x == none { return; }`).
    fn check_if(
        &mut self,
        sc: &mut Scope,
        branches: &'a [(Expr, ast::Block)],
        else_body: Option<&'a ast::Block>,
    ) {
        let player_before = sc.player_none.clone();
        // Only one branch runs: each starts from what is known here.
        let mut known = (sc.narrow.clone(), sc.types.clone());
        let mut failed: Vec<String> = Vec::new();
        let mut first_true: Vec<String> = Vec::new();
        for (i, (c, b)) in branches.iter().enumerate() {
            sc.player_none = player_before.clone();
            (sc.narrow, sc.types) = known.clone();
            sc.push_narrow(failed.clone());
            self.check_cond(sc, c);
            let (t, f) = self.facts(sc, c);
            if i == 0 {
                first_true = t.clone();
            }
            let types = self.type_facts(sc, c);
            self.check_block_typed(sc, b, t, types);
            sc.pop_narrow();
            // The other branches run after this condition, not after this branch.
            if let Some(by) = self.expr_effect(sc.file, c) {
                (sc.narrow, sc.types) = known;
                self.end_checks(sc, Some(by), false);
                known = (sc.narrow.clone(), sc.types.clone());
                failed.retain(|n| !sc.followed(n));
            }
            failed.extend(f);
        }
        if let Some(b) = else_body {
            sc.player_none = player_before.clone();
            (sc.narrow, sc.types) = known.clone();
            self.check_block_narrowed(sc, b, failed.clone());
        }
        // What a branch assigns isn't known after the `if`, unless the branch leaves.
        (sc.narrow, sc.types) = known;
        for b in branches.iter().map(|(_, b)| b).chain(else_body) {
            if let Some(by) = self.block_effect(sc.file, b) {
                self.end_checks(sc, Some(by), false);
                first_true.retain(|n| !sc.followed(n));
            }
            if !flow::exits(&b.stmts) {
                for n in flow::assigned(&b.stmts).into_keys() {
                    sc.unnarrow(&n);
                    first_true.retain(|f| *f != n);
                }
            }
        }
        // The statement as a whole: `check_block` marks it waiting if any branch waits.
        sc.player_none = player_before;
        let all_exit = branches.iter().all(|(_, b)| flow::exits(&b.stmts));
        match else_body {
            None if all_exit => sc.add_facts(failed),
            Some(e) if flow::exits(&e.stmts) && branches.len() == 1 && !all_exit => {
                sc.add_facts(first_true)
            }
            _ => {}
        }
    }

    /// Where a loop starts again: what its body assigns isn't what was checked before the
    /// loop, so it is no longer narrowed (nor after the loop). Returns what
    /// [`Checker::lost_in_loop`] was, to put back after the loop.
    fn enter_loop(
        &mut self,
        sc: &mut Scope,
        s: &'a ast::Stmt,
        body: &'a ast::Block,
    ) -> BTreeMap<String, Span> {
        let outer = self.lost_in_loop.clone();
        // A side effect in it ends the checks on what others may change.
        let by = self.stmt_effect(sc.file, s);
        self.end_checks(sc, by, true);
        for (n, at) in flow::assigned(&body.stmts) {
            if sc.has_facts(&n) {
                sc.unnarrow(&n);
                self.lost_in_loop.insert(n, at);
            }
        }
        outer
    }

    fn check_stmt(&mut self, sc: &mut Scope, s: &'a ast::Stmt) {
        match &s.kind {
            StmtKind::Let { name, ty, value } => {
                let t = match ty {
                    Some(t) => {
                        let t = self.resolve_type(t, sc.file);
                        self.check_expr(sc, value, Some(&t));
                        t
                    }
                    None => {
                        let t = self.check_expr(sc, value, None);
                        match t {
                            Ty::NoneLit => {
                                self.error(
                                    Diagnostic::error(value.span, "`none` needs a type here")
                                        .note(format!("write `let {}: T? = none;`", name.name)),
                                );
                                Ty::Error
                            }
                            Ty::Unit => {
                                self.error(Diagnostic::error(
                                    value.span,
                                    "this call returns nothing, so there is no value to bind",
                                ));
                                Ty::Error
                            }
                            t => t,
                        }
                    }
                };
                sc.define(&name.name, t, true);
            }
            StmtKind::Assign { target, op, value } => self.check_assign(sc, target, *op, value),
            StmtKind::If {
                branches,
                else_body,
            } => self.check_if(sc, branches, else_body.as_ref()),
            StmtKind::For {
                var,
                ty,
                iter,
                body,
            } => {
                let it = self.loop_list(sc, ty.as_ref(), iter);
                let in_build = sc.body == Some(super::Body::Fn("build".into()));
                // (Its own markup a `build` reaches where it was placed. What a record it holds says
                // is to be placed, `a.things`, is there to be given to `place`.)
                let own = matches!(
                    self.tables[sc.file.0 as usize].names.get(&iter.id),
                    Some(NameRef::Param(..))
                );
                let ctx = sc.runtime.or((in_build && own).then_some("a `build`"));
                let markup = match (&it, ctx) {
                    (Ty::List(t), Some(ctx)) => self.markup_loop(iter, t, ctx),
                    _ => false,
                };
                let vt = match it {
                    _ if markup => Ty::Error,
                    Ty::Range => Ty::Int,
                    Ty::List(t) => *t,
                    t if t.is_lenient() => Ty::Unknown,
                    t => {
                        let shown = self.env.show(&t);
                        self.error(
                            Diagnostic::error(
                                iter.span,
                                format!("`for` needs a range or a list, found `{shown}`"),
                            )
                            .note("e.g. `for i in 0..3 { }` or `for x in -w / 2 ..= w / 2 { }`"),
                        );
                        Ty::Error
                    }
                };
                let lost = self.enter_loop(sc, s, body);
                sc.push();
                sc.define(&var.name, vt, false);
                // A body that waits runs again after waiting.
                if body
                    .stmts
                    .iter()
                    .any(|s| self.stmt_waits(sc.owner, sc.file, s))
                {
                    sc.after_wait();
                }
                self.check_block(sc, body);
                sc.pop();
                self.lost_in_loop = lost;
            }
            StmtKind::While { cond, body } => {
                // The condition is checked again on every pass: it may narrow them again.
                let lost = self.enter_loop(sc, s, body);
                if body
                    .stmts
                    .iter()
                    .any(|s| self.stmt_waits(sc.owner, sc.file, s))
                {
                    sc.after_wait();
                }
                self.check_cond(sc, cond);
                let (t, _) = self.facts(sc, cond);
                let types = self.type_facts(sc, cond);
                self.check_block_typed(sc, body, t, types);
                self.lost_in_loop = lost;
            }
            StmtKind::Return(v) => {
                let ret = sc.ret.clone().unwrap_or(Ty::Unit);
                match (v, &ret) {
                    (None, Ty::Unit) => {}
                    (None, t) => {
                        let shown = self.env.show(t);
                        self.error(Diagnostic::error(
                            s.span,
                            format!("`return` needs a value (`{shown}`)"),
                        ));
                    }
                    (Some(v), Ty::Unit) => {
                        self.check_expr(sc, v, None);
                        self.error(
                            Diagnostic::error(
                                v.span,
                                "this function returns nothing, so `return` takes no value",
                            )
                            .note("declare the return type: `fn f() -> T { ... }`"),
                        );
                    }
                    (Some(v), t) => {
                        let t = t.clone();
                        self.check_expr(sc, v, Some(&t));
                    }
                }
            }
            StmtKind::Wait(e) => {
                self.check_expr(sc, e, Some(&Ty::Duration));
            }
            StmtKind::WaitUntil(e) => {
                // Checked again every tick while it waits.
                sc.after_wait();
                self.end_checks(sc, Some(s.span), false);
                self.check_cond(sc, e);
            }
            StmtKind::Fork(e) => {
                self.check_expr(sc, e, None);
            }
            StmtKind::Parallel(b) => {
                // Each branch has its own copy of the function's locals (docs/SCRIPT.md): a
                // change to one is lost when the branch ends.
                for (name, span) in flow::assigned(&b.stmts) {
                    if sc.lookup(&name).is_some() {
                        self.error(
                            Diagnostic::warning(
                                span,
                                format!("`{name}` is changed inside `parallel`, but the change is lost: each branch has its own copy of the function's locals"),
                            )
                            .note("keep what the branches must share in `state`, or compute it after the `parallel`"),
                        );
                    }
                }
                self.check_block(sc, b)
            }
            StmtKind::Cutscene(b) => self.check_block(sc, b),
            StmtKind::Emit { event, args } => {
                let mut tys = Vec::new();
                for a in args.iter().flatten() {
                    if let Some(n) = &a.name {
                        self.error(Diagnostic::error(
                            n.span,
                            "`emit` takes positional values only",
                        ));
                    }
                    let t = self.check_expr(sc, &a.value, None);
                    tys.push(t);
                }
                if let Some((what, kw)) = sc.in_static.clone() {
                    self.error(
                        Diagnostic::error(event.span, format!("`{what}` can't `emit`: an event leaves the component where one instance was placed, and a static member belongs to no instance"))
                            .label(kw, "static here")
                            .note("emit from a member that isn't `static`, or call a `pub fn` of the component that should hear it"),
                    );
                } else if let Some(c) = sc.owner {
                    if self.env.comp(c).origin == Origin::Test {
                        self.error(Diagnostic::error(
                            event.span,
                            "a test can't `emit`; fire events through `sim` and players",
                        ));
                    } else {
                        self.env.comps[c.0 as usize]
                            .emits
                            .push(super::env::EmitInfo {
                                event: event.name.clone(),
                                args: tys,
                                span: event.span,
                            });
                    }
                }
            }
            StmtKind::Say { speaker, line } => {
                match speaker {
                    Speaker::Ref(id) => {
                        let t = self.name(sc, id, None, None);
                        if let Some(c) = sc.owner
                            && sc.lookup(&id.name).is_none()
                            && self.env.comp(c).param(&id.name).is_some()
                        {
                            self.tab(sc.file).speakers.insert((c, id.name.clone()));
                        }
                        self.check_speaker(&t, id.span);
                    }
                    Speaker::Id(id) => {
                        let t = self.id_ref(sc, id, None);
                        self.check_speaker(&t, id.span);
                    }
                    Speaker::Name(s) => {
                        self.check_interpolations(sc, s);
                    }
                }
                self.check_expr(sc, line, Some(&Ty::Text));
            }
            StmtKind::Choose(opts) => {
                for o in opts {
                    self.check_interpolations(sc, &o.text);
                    if let Some(el) = &o.styled {
                        self.check_text_element(sc, el);
                    }
                    if let Some(c) = &o.cond {
                        // Also checked when the answer comes.
                        let known = (sc.narrow.clone(), sc.types.clone());
                        self.end_checks(sc, Some(s.span), false);
                        self.check_cond(sc, c);
                        (sc.narrow, sc.types) = known;
                    }
                }
                // The options run once one is chosen.
                sc.after_wait();
                self.end_checks(sc, Some(s.span), false);
                for o in opts {
                    self.check_block(sc, &o.body);
                }
            }
            StmtKind::Expr(e) => {
                self.check_expr(sc, e, None);
                if !matches!(e.kind, ExprKind::Call(..) | ExprKind::Error) {
                    self.error(
                        Diagnostic::error(e.span, "this expression does nothing as a statement")
                            .note("a statement is a call, an assignment (`x = v;`), `let`, `if`, `for`, `while`, `wait`, `emit`, a dialogue line..."),
                    );
                }
            }
            StmtKind::Error => {}
        }
    }

    fn check_speaker(&mut self, t: &Ty, span: Span) {
        let entity = with_refs(&self.env.kind_named("Entity"), true);
        if !self.env.fits(t, &entity) {
            let shown = self.env.show(t);
            let mut d = Diagnostic::error(span, format!("a speaker must be an entity, found `{shown}`"))
                .note("speakers are refs or ids of entities (`mira: \"...\"`, `#bram: \"...\"`), or a quoted name with no body (`\"Oswin's Echo\": \"...\"`)");
            let x = self.text_of(span);
            if matches!(t, Ty::Opt(_)) {
                d = d.note(format!(
                    "`{x}` may be none: check it first: `if {x} != none {{ ... }}`"
                ));
            }
            for n in self.ended_notes(&x) {
                d = d.note(n);
            }
            self.error(d);
        }
    }

    /// The type of what a loop runs over: with a type on the variable (`for b: Block in ["stone"]`),
    /// a list of those, checked as a `let` or a param of that type is; else whatever it is.
    pub(super) fn loop_list(
        &mut self,
        sc: &mut Scope,
        ty: Option<&'a ast::Type>,
        iter: &'a Expr,
    ) -> Ty {
        let Some(t) = ty else {
            return self.check_expr(sc, iter, None);
        };
        let want = self.resolve_type(t, sc.file);
        let mut e = iter;
        while let ExprKind::Paren(x) = &e.kind {
            e = x;
        }
        if !matches!(e.kind, ExprKind::Range { .. }) {
            let list = Ty::List(Box::new(want));
            self.check_expr(sc, iter, Some(&list));
            return list;
        }
        let it = self.check_expr(sc, iter, None);
        if want != Ty::Int && !want.is_lenient() {
            let shown = self.env.show(&want);
            self.error(Diagnostic::error(
                t.span,
                format!("a range gives `int`s, not `{shown}`s"),
            ));
        }
        it
    }

    fn check_assign(&mut self, sc: &mut Scope, target: &'a Expr, op: AssignOp, value: &'a Expr) {
        // The declared type is what may be assigned, and afterwards it isn't known. The value is
        // computed before that, from what is known now (`if x != none { x = x + 1; }`).
        let known = (sc.narrow.clone(), sc.types.clone());
        let name = flow::plain_name(target);
        if let Some(n) = name {
            sc.unnarrow(n);
        }
        let tt = self.check_expr(sc, target, None);
        let what = self.tables[sc.file.0 as usize]
            .names
            .get(&target.id)
            .cloned();
        let ok = match (&target.kind, &what) {
            (ExprKind::Name(n), Some(NameRef::Local)) => match sc.lookup(&n.name) {
                Some(l) if l.mutable => true,
                _ => {
                    self.error(Diagnostic::error(
                        target.span,
                        format!("`{}` is a loop variable and can't be assigned", n.name),
                    ));
                    return;
                }
            },
            // Another component's `pub state` is read-only outside it (tests may set it).
            (ExprKind::Member(..), Some(NameRef::State(c, n)))
                if Some(*c) != sc.owner && !sc.in_test =>
            {
                let comp = self.env.comp(*c).name.clone();
                self.error(
                    Diagnostic::error(target.span, format!("`{n}` is state of component `{comp}`: it can be read from outside but only assigned inside it"))
                        .note("call a `pub fn` of that component that assigns it"),
                );
                return;
            }
            (_, Some(NameRef::State(..))) => true,
            // A block's own state: `valve.powered = false;`.
            (ExprKind::Member(..), Some(NameRef::Native(n)))
                if super::fields::is_block_field(n) =>
            {
                true
            }
            (_, Some(NameRef::Let(_, n))) => {
                self.error(
                    Diagnostic::error(
                        target.span,
                        format!("`{n}` is a `let` member: it is computed, so it can't be assigned"),
                    )
                    .note("assign the state it is computed from"),
                );
                return;
            }
            (_, Some(NameRef::Placeholder)) => true,
            (_, Some(NameRef::Param(..))) => {
                self.error(
                    Diagnostic::error(target.span, "params can't be assigned")
                        .note("keep a changing value in `state x: T = param;`"),
                );
                return;
            }
            _ if tt.is_lenient() => true,
            _ => false,
        };
        if !ok {
            self.error(
                Diagnostic::error(target.span, "this can't be assigned")
                    .note("only `state`, `let` variables and a block's own state (`valve.powered`, `hatch.open`) can be assigned"),
            );
            return;
        }
        match op {
            AssignOp::Set => {
                (sc.narrow, sc.types) = known;
                self.check_expr(sc, value, Some(&tt));
                if let Some(n) = name {
                    sc.unnarrow(n);
                }
            }
            AssignOp::Add | AssignOp::Sub => {
                if !(is_numeric(&tt) || tt == Ty::Duration || tt.is_lenient()) {
                    let shown = self.env.show(&tt);
                    self.error(Diagnostic::error(
                        target.span,
                        format!("`+=`/`-=` need a number or a duration, found `{shown}`"),
                    ));
                    return;
                }
                self.check_expr(sc, value, Some(&tt));
            }
        }
    }

    // ===================== expressions =====================

    /// Checks `e`, against `exp` if given (reporting a mismatch). Records its type.
    pub(super) fn check_expr(&mut self, sc: &mut Scope, e: &'a Expr, exp: Option<&Ty>) -> Ty {
        self.check_at(sc, e, exp, Pos::Plain)
    }

    /// `check_expr` for an expression at `pos` (a call argument may be `x?`).
    fn check_at(&mut self, sc: &mut Scope, e: &'a Expr, exp: Option<&Ty>, pos: Pos) -> Ty {
        self.pos_next = pos;
        let t = self.synth(sc, e, exp);
        if let Some(x) = exp {
            self.report_mismatch_at(&t, x, e.span, "this value", pos == Pos::Arg);
            if t == Ty::Int
                && !x.alternatives().contains(&&Ty::Int)
                && x.alternatives().contains(&&Ty::Real)
            {
                self.tab(sc.file)
                    .conversions
                    .insert(e.id, Conversion::IntToReal);
            }
        }
        self.tab(sc.file).expr_types.insert(e.id, t.clone());
        t
    }

    /// Synthesises a type using `hint` for literals, without reporting a mismatch; records it.
    fn synth_rec(&mut self, sc: &mut Scope, e: &'a Expr, hint: Option<&Ty>) -> Ty {
        let t = self.synth(sc, e, hint);
        self.tab(sc.file).expr_types.insert(e.id, t.clone());
        t
    }

    /// `synth_rec` for the receiver of `.` or a callee: a link of a chain, whose own
    /// optional-ness belongs to the whole chain.
    fn synth_link(&mut self, sc: &mut Scope, e: &'a Expr) -> Ty {
        self.pos_next = Pos::Link;
        self.synth_rec(sc, e, None)
    }

    /// The source text of a span (for suggestions that quote the code).
    pub(super) fn text_of(&self, span: Span) -> String {
        let f = self.prog.sources.get(span.file);
        f.text
            .get(span.start as usize..span.end as usize)
            .unwrap_or("x")
            .to_string()
    }

    /// The notes for a value that may be none where it can't be: the ways to handle it.
    /// `arg`: it is a call argument, so `x?` works too.
    fn optional_notes(&self, span: Span, arg: bool) -> Vec<String> {
        let x = self.text_of(span);
        let simple = x
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.');
        let x = if simple { x } else { format!("({x})") };
        let check = format!("check it first: `if {x} != none {{ ... }}`");
        let mut notes = if arg {
            vec![
                format!("`{x}` may be none; there are three ways:"),
                format!("`{x}?` makes the whole call run only when it is there"),
                format!("`{x} ?? default` uses a fallback when it is none"),
                format!("or {check}"),
            ]
        } else {
            vec![format!(
                "`{x}` may be none: write `{x} ?? default` for a fallback, or {check}"
            )]
        };
        match self.loop_note(&x) {
            Some(n) => notes.push(n),
            None => notes.extend(self.ended_notes(&x)),
        }
        notes
    }

    /// The note for a name checked before a loop that assigns it.
    fn loop_note(&self, name: &str) -> Option<String> {
        let at = self.lost_in_loop.get(name)?;
        let f = self.prog.sources.get(at.file);
        let (line, _) = f.line_col(at.start as usize);
        Some(format!(
            "`{name}` was checked before the loop, but the loop assigns it (line {line}), so on the next pass it may be none: check it inside the loop, or in a `while` condition"
        ))
    }

    /// Reports `found` not fitting `expected`. Returns whether it fit.
    pub(super) fn report_mismatch(
        &mut self,
        found: &Ty,
        expected: &Ty,
        span: Span,
        what: &str,
    ) -> bool {
        self.report_mismatch_at(found, expected, span, what, false)
    }

    fn report_mismatch_at(
        &mut self,
        found: &Ty,
        expected: &Ty,
        span: Span,
        what: &str,
        arg: bool,
    ) -> bool {
        if self.env.fits(found, expected) {
            return true;
        }
        if let Some(d) = self.ref_mismatch(found, expected, span) {
            self.error(d);
            return false;
        }
        let mut d = Diagnostic::error(
            span,
            format!(
                "expected `{}`, found {what} of type `{}`",
                self.env.show(expected),
                self.env.show(found)
            ),
        );
        match (found, expected) {
            (Ty::Opt(inner), e) if self.env.fits(inner, e) => {
                // A `bool?` is no condition (user, 2026-12-07): say which answer none gives.
                if **inner == Ty::Bool && *e == Ty::Bool {
                    let x = self.text_of(span);
                    d = d.note(format!(
                        "a `bool?` isn't a `bool`: write `{x} == true` (false when it is none) or `{x} != false` (true when it is none)"
                    ));
                }
                for n in self.optional_notes(span, arg) {
                    d = d.note(n);
                }
            }
            (Ty::Real, Ty::Int) => d = d.note("a `real` never becomes an `int` implicitly"),
            (Ty::NoneLit, _) => d = d.note("`none` only fits an optional type (`T?`)"),
            (_, Ty::Enum(e)) => {
                let en = &self.env.enums[e.0 as usize];
                d = d.note(format!(
                    "write `{}.variant` or a string literal; variants: {}",
                    en.name,
                    suggest::list(&en.variants, 20)
                ));
            }
            (t @ Ty::Elem(_), Ty::Id(RegistryKind::Item)) if self.env.is_kind(t, "Item") =>
            {
                d = d.note("items are matched by identity, so `has`, `count`, `holds` and `take` take an item type: its bare name (`glowcap`), not an element (`<glowcap/>`), whose params would be ignored")
            }
            (_, Ty::Id(RegistryKind::Item)) => {
                d = d.note("an `ItemType` is the bare name of a vanilla item or an item component (`emerald`, `oswins_lantern`)")
            }
            (_, Ty::Id(r)) => {
                d = d.note(format!(
                    "a `{}` is a string literal naming a vanilla {} (`\"...\"`)",
                    super::env::id_type_name(*r),
                    r.noun()
                ))
            }
            _ => {
                for n in self.ended_notes(&self.text_of(span)) {
                    d = d.note(n);
                }
            }
        }
        self.error(d);
        false
    }

    /// An element in the world where markup is expected, or the reverse: the error for it
    /// (`None` if that isn't the mismatch).
    pub(super) fn ref_mismatch(&self, found: &Ty, expected: &Ty, span: Span) -> Option<Diagnostic> {
        let items = found.slot_elem();
        if !is_elements(&items) {
            return None;
        }
        let x = self.text_of(span);
        let (fs, es) = (self.env.show(found), self.env.show(expected));
        let Some(found_ref) = refs_of(&items) else {
            // It may be either, and only one goes here.
            let want = refs_of(&expected.slot_elem())?;
            if !self.env.fits(&with_refs(found, want), expected) {
                return None;
            }
            let d = Diagnostic::error(
                span,
                format!(
                    "`{x}` may be markup to place or an element in the world (`{fs}`); only {} goes here (`{es}`)",
                    if want {
                        "an element in the world"
                    } else {
                        "markup"
                    }
                ),
            );
            return Some(if *found == items {
                let t = self.env.show(&self.either(&items, want));
                d.note(format!("test which it is first: `{x} is {t}`"))
            } else {
                d
            });
        };
        let flipped = with_refs(found, !found_ref);
        if !self.env.fits(&flipped, expected) {
            return None;
        }
        if refs_of(&expected.slot_elem()).is_none() {
            // `ref Prop | Entity` given an entity in the world: each name has its own `ref`.
            let (what, meant) = if found_ref {
                ("an element in the world", self.written_ref(expected))
            } else {
                (
                    "markup to place",
                    self.env.show(&with_refs(expected, false)),
                )
            };
            return Some(
                Diagnostic::error(
                    span,
                    format!("`{x}` is {what} (`{fs}`), but `{es}` is expected here"),
                )
                .note(format!("`ref` goes with one name; did you mean `{meant}`?")),
            );
        }
        Some(if found_ref {
            Diagnostic::error(
                span,
                format!("`{x}` is an element in the world (`{fs}`); only markup to place goes here (`{es}`)"),
            )
            .note("only markup can be placed or passed on as markup; an element in the world stays where it is")
            .note(format!("a variable or param for an element in the world is declared `{}`", self.written_ref(expected)))
        } else {
            Diagnostic::error(
                span,
                format!("`{x}` is markup to place (`{fs}`), but an element in the world is expected here (`{es}`)"),
            )
            .note("name a placed element: a `ref`, an `#id`, `x.children`, `T.all`")
        })
    }

    /// The alternatives of a mixed type (`Item | ref Item`) that are elements in the world
    /// (`is_ref`) or markup (not); the first one, when there are several.
    pub(super) fn either(&self, t: &Ty, is_ref: bool) -> Ty {
        t.alternatives()
            .into_iter()
            .find(|a| may_be(a, is_ref))
            .cloned()
            .unwrap_or(Ty::Error)
    }

    /// `T` in `x is T` when it names a component that is no type of its own (not a record
    /// type): `x is lamppost`, `x is lib.lamppost`. Other types resolve as usual.
    fn component_type(&mut self, t: &ast::Type, file: FileId) -> Option<Ty> {
        if let ast::TypeKind::Ref(inner) = &t.kind {
            let ty = with_refs(&self.component_type(inner, file)?, true);
            self.tab(file).types.insert(inner.id, ty.clone());
            return Some(ty);
        }
        let ast::TypeKind::Named(name) = &t.kind else {
            return None;
        };
        let c = match name.parts.as_slice() {
            [n] => {
                let n = n.name.as_str();
                if self.env.kind_id(n).is_some()
                    || self.env.opaque.iter().any(|o| o == n)
                    || self.record_type(file, n).is_some()
                {
                    return None;
                }
                match self.lookup_decl(file, n, |d| matches!(d, DeclRef::Comp(_))) {
                    Ok(Some(DeclRef::Comp(c))) => c,
                    _ => return None,
                }
            }
            [a, n] => {
                let (target, _) = *self.env.scopes[file.0 as usize].aliases.get(&a.name)?;
                match self.lookup_own(target, &n.name, |d| matches!(d, DeclRef::Comp(_))) {
                    Some(DeclRef::Comp(c)) => c,
                    _ => return None,
                }
            }
            _ => return None,
        };
        if self.env.tests.contains(&c) {
            return None;
        }
        Some(match &self.env.comp(c).kind {
            Ty::Elem(e) => Ty::Elem(ElemTy {
                kind: e.kind,
                comp: Some(c),
                el: None,
                is_ref: false,
            }),
            t => t.clone(),
        })
    }

    /// `for x in xs` in code that reads elements in the world (`ctx`: runtime code, a
    /// `build`), where `xs` holds markup (`t`, its item type): an error saying how to reach
    /// the elements it is placed as (docs/proposals/blueprints-and-refs.md).
    /// Whether it reported one.
    pub(super) fn markup_loop(&mut self, iter: &Expr, t: &Ty, ctx: &str) -> bool {
        if !(is_elements(t) && refs_of(t) == Some(false)) {
            return false;
        }
        let shown = self.text_of(iter.span);
        let ts = self.env.show(t);
        self.error(
            Diagnostic::error(
                iter.span,
                format!("`{shown}` is markup to place (`[{ts}]`), but {ctx} works on elements in the world"),
            )
            .note(format!("put a `ref` on the element it is placed into and loop over that element's children: `<group ref=\"items\">{{{shown}}}</group>`, then `for x in items.children`"))
            .note("or put the `ref` on the component's root: `<record ref=\"steps\">{children}</record>`, then `steps.children`"),
        );
        true
    }

    /// How to write `t` (element types) as instances, for messages: `ref Prop`, `ref step`,
    /// `ref Prop | ref Entity` (a component's elements are written by their kind).
    pub(super) fn written_ref(&self, t: &Ty) -> String {
        match t {
            Ty::List(t) => return format!("[{}]", self.written_ref(t)),
            Ty::Opt(t) => return format!("{}?", self.written_ref(t)),
            _ => {}
        }
        let mut seen: Vec<String> = Vec::new();
        for a in t.alternatives() {
            let x = match a {
                Ty::Elem(e) => {
                    let keep = e
                        .comp
                        .filter(|_| self.env.kinds[e.kind.0 as usize] == "Record");
                    self.env.show(&Ty::Elem(ElemTy {
                        kind: e.kind,
                        comp: keep,
                        el: None,
                        is_ref: true,
                    }))
                }
                t => self.env.show(t),
            };
            if !seen.contains(&x) {
                seen.push(x);
            }
        }
        seen.join(" | ")
    }

    /// `x is T`: `x` an element, `T` a record type or an element kind it may be. `e_id`: the
    /// `is` expression's id, under which the narrowed type is recorded.
    fn is_expr(&mut self, sc: &mut Scope, e_id: ast::NodeId, x: &'a Expr, t: &'a ast::Type) -> Ty {
        let xt = self.synth_rec(sc, x, None);
        let tt = match self.component_type(t, sc.file) {
            Some(ty) => {
                self.tab(sc.file).types.insert(t.id, ty.clone());
                ty
            }
            None => self.resolve_type(t, sc.file),
        };
        if tt.is_lenient() || xt.is_lenient() {
            return Ty::Bool;
        }
        let shown = self.text_of(x.span);
        if !matches!(tt, Ty::Elem(_)) {
            let ts = self.env.show(&tt);
            self.error(
                Diagnostic::error(
                    t.span,
                    format!("`is` tests what an element is, but `{ts}` is not an element type"),
                )
                .note("write a component, a record type or an element kind: `s is ref step` for an element in the world, `x is Prop` for markup to place"),
            );
            return Ty::Error;
        }
        let is_elem = xt.alternatives().iter().all(|a| matches!(a, Ty::Elem(_)));
        if !is_elem {
            let xs = self.env.show(&xt);
            self.error(Diagnostic::error(
                x.span,
                format!("`is` tests what an element is, but `{shown}` is a `{xs}`"),
            ));
            return Ty::Error;
        }
        // `x is T` tests markup (by its tag, when the map is compiled), `x is ref T` an
        // element in the world; a value that may be either takes both.
        let (xr, tr) = (refs_of(&xt), refs_of(&tt));
        let ts = t.show();
        match (xr, tr) {
            (Some(true), Some(false)) => {
                let xs = self.env.show(&xt);
                self.error(
                    Diagnostic::error(
                        t.span,
                        format!("`{shown}` is an element in the world (`{xs}`), so test it with `{shown} is ref {ts}`"),
                    )
                    .note("`x is T` tests markup to place (a blueprint), `x is ref T` an element in the world"),
                );
                return Ty::Error;
            }
            (Some(false), Some(true)) => {
                let xs = self.env.show(&xt);
                let plain = match &t.kind {
                    ast::TypeKind::Ref(inner) => inner.show(),
                    _ => ts.clone(),
                };
                self.error(
                    Diagnostic::error(
                        t.span,
                        format!("`{shown}` is markup to place (`{xs}`), so test it with `{shown} is {plain}`"),
                    )
                    .note("`x is ref T` tests an element in the world; markup is tested by its tag, when the map is compiled"),
                );
                return Ty::Error;
            }
            (_, Some(false)) => {
                if let Some(ctx) = sc.runtime {
                    self.error(
                        Diagnostic::error(
                            x.span.to(t.span),
                            format!("`{shown} is {ts}` tests markup, which is decided when the map is compiled, but {ctx} runs in the game"),
                        )
                        .note("test it in markup (`{% if x is T %}`) or a function called there")
                        .note("in the game, test an element in the world: give it a `ref` and write `x is ref T`"),
                    );
                    return Ty::Error;
                }
            }
            _ => {}
        }
        // Valid when the types overlap, either way round: a `Region` may be an `Area`, and
        // an `lamp` (a `Prop`) is always a `Prop`, which is worth saying.
        let Some(narrowed) = self.meet(&xt, &tt) else {
            let (xs, ts) = (self.env.show(&xt), self.env.show(&tt));
            self.error(
                Diagnostic::error(
                    t.span,
                    format!("`{shown}` is a `{xs}`, so it is never a `{ts}`"),
                )
                .note("`x is T` tests one of the types `x` may have"),
            );
            return Ty::Error;
        };
        if self.env.fits(&xt, &tt) {
            let (xs, ts) = (self.env.show(&xt), self.env.show(&tt));
            self.diags.push(
                Diagnostic::warning(
                    x.span.to(t.span),
                    format!("`{shown}` is a `{xs}`, so it is always a `{ts}`"),
                )
                .note("this test is always true; leave it out"),
            );
        }
        self.tab(sc.file).narrowed.insert(e_id, narrowed);
        Ty::Bool
    }

    /// What `x is T` leaves `x` as when it holds: each alternative of `x`'s type that is a
    /// `T`, or `T` where it is narrower than that alternative (`Region` is `Area` after `is
    /// Area`; `Area` stays `Area` after `is Region`). `None`: no alternative can be a `T`.
    fn meet(&self, xt: &Ty, tt: &Ty) -> Option<Ty> {
        let mut out: Vec<Ty> = Vec::new();
        for a in xt.alternatives() {
            if self.env.fits(a, tt) {
                out.push(a.clone());
                continue;
            }
            for b in tt.alternatives() {
                if self.env.fits(b, a) {
                    out.push(b.clone());
                }
            }
        }
        self.env.kind_tree.union_of(&out)
    }

    fn synth(&mut self, sc: &mut Scope, e: &'a Expr, hint: Option<&Ty>) -> Ty {
        let pos = std::mem::replace(&mut self.pos_next, Pos::Plain);
        match &e.kind {
            ExprKind::Int(n) => {
                if *n > i32::MAX as i64 {
                    self.error(Diagnostic::error(
                        e.span,
                        format!("{n} is too large for an `int` (32-bit)"),
                    ));
                    return Ty::Error;
                }
                Ty::Int
            }
            ExprKind::Real(r) => {
                let decimals = r.split_once('.').map(|(_, f)| f.len()).unwrap_or(0);
                if decimals > 2 {
                    self.error(
                        Diagnostic::error(e.span, format!("`{r}` has more than two decimals"))
                            .note("`real` is fixed-point with two decimals (0.01 steps)"),
                    );
                    return Ty::Error;
                }
                let whole: f64 = r.parse().unwrap_or(0.0);
                if whole > 21_000_000.0 {
                    self.error(Diagnostic::error(
                        e.span,
                        format!("`{r}` is too large for a `real` (about ±21 million)"),
                    ));
                    return Ty::Error;
                }
                Ty::Real
            }
            ExprKind::Duration(_) => Ty::Duration,
            ExprKind::Size(..) => Ty::Size,
            ExprKind::Str(s) => self.check_str(sc, s, hint, e.id),
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::None => Ty::NoneLit,
            ExprKind::Name(n) => self.name(sc, n, Some(e.id), hint),
            ExprKind::Id(n) => self.id_ref(sc, n, Some(e.id)),
            ExprKind::List(xs) => {
                let hint = match hint {
                    Some(Ty::Opt(t)) => Some(&**t),
                    h => h,
                };
                let elem_hint = match hint {
                    Some(Ty::List(t)) => Some((**t).clone()),
                    Some(Ty::Union(ts)) => ts.iter().find_map(|t| match t {
                        Ty::List(t) => Some((**t).clone()),
                        _ => None,
                    }),
                    _ => None,
                };
                if let Some(h) = &elem_hint {
                    for x in xs {
                        self.check_expr(sc, x, Some(h));
                    }
                    return Ty::List(Box::new(h.clone()));
                }
                let mut t = Ty::Unknown;
                for x in xs {
                    let xt = self.synth_rec(sc, x, None);
                    match self.env.join(&t, &xt) {
                        Some(j) => t = j,
                        None => {
                            let (a, b) = (self.env.show(&t), self.env.show(&xt));
                            self.error(Diagnostic::error(
                                x.span,
                                format!("list items have different types: `{a}` and `{b}`"),
                            ));
                            return Ty::Error;
                        }
                    }
                }
                Ty::List(Box::new(t))
            }
            ExprKind::Paren(x) => self.synth_rec(sc, x, hint),
            ExprKind::Opt(x) => self.opt_expr(sc, e, x, hint, pos),
            ExprKind::Member(base, m) => {
                let t = self.member_expr(sc, e, base, m);
                self.chain_result(sc.file, e, t, pos)
            }
            ExprKind::Call(callee, args) => {
                let t = self.call(sc, e, callee, args);
                self.chain_result(sc.file, e, t, pos)
            }
            ExprKind::If(c, a, b) => {
                self.check_cond(sc, c);
                let ta = self.synth_rec(sc, a, hint);
                let tb = self.synth_rec(sc, b, hint);
                self.join_or_report(&ta, &tb, e.span, "the branches of this `if`")
            }
            ExprKind::Element(el) => self.element_value(sc, el, hint),
            ExprKind::Is(x, t) => self.is_expr(sc, e.id, x, t),
            ExprKind::Range { lo, hi, .. } => {
                self.check_expr(sc, lo, Some(&Ty::Int));
                self.check_expr(sc, hi, Some(&Ty::Int));
                Ty::Range
            }
            ExprKind::Unary(UnOp::Not, x) => {
                self.check_expr(sc, x, Some(&Ty::Bool));
                Ty::Bool
            }
            ExprKind::Unary(UnOp::Neg, x) => {
                let t = self.synth_rec(sc, x, hint);
                if !(is_numeric(&t) || t == Ty::Duration || t.is_lenient()) {
                    let shown = self.env.show(&t);
                    self.error(Diagnostic::error(
                        e.span,
                        format!("`-` needs a number, found `{shown}`"),
                    ));
                    return Ty::Error;
                }
                t
            }
            ExprKind::Binary(op, a, b) => self.binary(sc, e, *op, a, b, hint),
            ExprKind::Choice(xs) => {
                let mut t = Ty::Unknown;
                for x in xs {
                    let xt = self.synth_rec(sc, x, hint);
                    t = self.join_or_report(&t, &xt, x.span, "the alternatives of this `|`");
                }
                t
            }
            ExprKind::Error => Ty::Error,
        }
    }

    /// `x?`: `x`'s value without its optional, valid before `.` and as a call argument (the
    /// chain or call then runs only when `x` is there).
    fn opt_expr(
        &mut self,
        sc: &mut Scope,
        e: &'a Expr,
        x: &'a Expr,
        hint: Option<&Ty>,
        pos: Pos,
    ) -> Ty {
        let hint = hint.map(|h| Ty::opt(h.clone()));
        let t = self.synth_rec(sc, x, hint.as_ref());
        let shown = self.text_of(x.span);
        if pos == Pos::Plain {
            self.error(
                Diagnostic::error(e.span, format!("`{shown}?` can't go here"))
                    .note(format!("`?` goes before `.` (`{shown}?.effect(...)`: only if `{shown}` is there) or after a call argument (`f({shown}?)`: the call runs only if it is there)"))
                    .note(format!("for a value, write `{shown} ?? default`")),
            );
            return Ty::Error;
        }
        match t {
            Ty::Opt(inner) => *inner,
            Ty::NoneLit => {
                self.error(Diagnostic::error(e.span, "`none?` is never there"));
                Ty::Error
            }
            t if t.is_lenient() => t,
            t => {
                let why = match flow::plain_name(x) {
                    Some(n) if sc.narrowed(n) => " (it was checked above)",
                    _ => "",
                };
                self.diags.push(
                    Diagnostic::warning(
                        e.span,
                        format!("`{shown}` is never none here{why}, so `?` changes nothing"),
                    )
                    .note(format!("write `{shown}` without `?`")),
                );
                t
            }
        }
    }

    /// A member access or call after `member_expr`/`call`: marks it guarded when something in
    /// its chain may be none, and gives the outermost link an optional type (`by.health` is
    /// `int?`; an action like `by?.effect(...)` stays without a value).
    fn chain_result(&mut self, file: FileId, e: &'a Expr, t: Ty, pos: Pos) -> Ty {
        let kind = self.guard_of_chain(file, e);
        let Some(kind) = kind else { return t };
        self.guard_kind.insert((file, e.id), kind);
        self.tab(file).guarded.insert(e.id);
        if pos == Pos::Link || matches!(t, Ty::Unit | Ty::Fn(_)) || t.is_lenient() {
            return t;
        }
        Ty::opt(t)
    }

    /// Why a member access or call may not run: a `?` before it or in its arguments, a guarded
    /// link before it, or (recorded by `member_expr`) a read of an optional.
    fn guard_of_chain(&self, file: FileId, e: &Expr) -> Option<Guard> {
        let link = |x: &Expr| match &x.kind {
            ExprKind::Opt(_) => Some(Guard::Explicit),
            _ => self.guard_kind.get(&(file, x.id)).copied(),
        };
        let own = self.guard_kind.get(&(file, e.id)).copied();
        let from = match &e.kind {
            ExprKind::Member(base, _) => link(base),
            ExprKind::Call(callee, args) => {
                if args
                    .iter()
                    .any(|a| matches!(a.value.kind, ExprKind::Opt(_)))
                {
                    Some(Guard::Explicit)
                } else {
                    link(callee)
                }
            }
            _ => None,
        };
        match (own, from) {
            (Some(Guard::Explicit), _) | (_, Some(Guard::Explicit)) => Some(Guard::Explicit),
            (Some(g), _) | (None, Some(g)) => Some(g),
            (None, None) => None,
        }
    }

    fn join_or_report(&mut self, a: &Ty, b: &Ty, span: Span, what: &str) -> Ty {
        match self.env.join(a, b) {
            Some(t) => t,
            None => {
                let (x, y) = (self.env.show(a), self.env.show(b));
                self.error(Diagnostic::error(
                    span,
                    format!("{what} have different types: `{x}` and `{y}`"),
                ));
                Ty::Error
            }
        }
    }

    fn binary(
        &mut self,
        sc: &mut Scope,
        e: &'a Expr,
        op: BinOp,
        a: &'a Expr,
        b: &'a Expr,
        hint: Option<&Ty>,
    ) -> Ty {
        use BinOp::*;
        match op {
            And | Or => {
                // The right side runs only when the left decides nothing: narrowed by it.
                self.check_cond(sc, a);
                let (t, f) = self.facts(sc, a);
                let types = if op == And {
                    self.type_facts(sc, a)
                } else {
                    Vec::new()
                };
                sc.push_narrow_typed(if op == And { t } else { f }, types);
                self.check_cond(sc, b);
                sc.pop_narrow();
                Ty::Bool
            }
            Coalesce => {
                let opt_hint = hint.map(|h| Ty::opt(h.clone()));
                let ta = self.synth_rec(sc, a, opt_hint.as_ref());
                let inner = match ta {
                    Ty::Opt(t) => *t,
                    Ty::NoneLit => Ty::Unknown,
                    t if t.is_lenient() => t,
                    t => {
                        let shown = self.text_of(a.span);
                        self.diags.push(
                            Diagnostic::warning(
                                a.span,
                                format!("`{shown}` is never none here, so `??` changes nothing"),
                            )
                            .note(format!("write `{shown}` without `?? ...`")),
                        );
                        t
                    }
                };
                let hint_b = if inner.is_lenient() {
                    hint.cloned()
                } else {
                    Some(inner.clone())
                };
                let tb = self.synth_rec(sc, b, hint_b.as_ref());
                // Mixed `int`/`real` widens the int side, as in arithmetic.
                if inner == Ty::Real && tb == Ty::Int {
                    self.tab(sc.file)
                        .conversions
                        .insert(b.id, Conversion::IntToReal);
                }
                if inner == Ty::Int && tb == Ty::Real {
                    self.tab(sc.file)
                        .conversions
                        .insert(a.id, Conversion::IntToReal);
                    return Ty::Real;
                }
                if !inner.is_lenient() && !self.env.fits(&tb, &Ty::opt(inner.clone())) {
                    let (x, y) = (self.env.show(&inner), self.env.show(&tb));
                    self.error(
                        Diagnostic::error(
                            b.span,
                            format!("the fallback is a `{y}`, but the value it stands in for is a `{x}`"),
                        )
                        .note("`x ?? d` gives `x` when it is there, else `d`, so `d` must have `x`'s type"),
                    );
                    return Ty::Error;
                }
                if inner.is_lenient() {
                    return tb;
                }
                match tb {
                    // A fallback that may be none itself keeps the result optional.
                    Ty::Opt(_) => Ty::opt(inner),
                    _ => inner,
                }
            }
            Eq | Ne => {
                // A string literal on the left adapts to the right side's type, and vice versa.
                let (ta, tb) = if matches!(a.kind, ExprKind::Str(_)) {
                    let tb = self.synth_rec(sc, b, None);
                    (self.synth_rec(sc, a, Some(&tb)), tb)
                } else {
                    let ta = self.synth_rec(sc, a, None);
                    let tb = self.synth_rec(sc, b, Some(&ta));
                    (ta, tb)
                };
                if !(self.env.fits(&ta, &tb) || self.env.fits(&tb, &ta)) {
                    let (x, y) = (self.env.show(&ta), self.env.show(&tb));
                    self.error(Diagnostic::error(
                        e.span,
                        format!("can't compare `{x}` with `{y}`"),
                    ));
                }
                Ty::Bool
            }
            Lt | Le | Gt | Ge => {
                let ta = self.synth_rec(sc, a, None);
                let tb = self.synth_rec(sc, b, Some(&ta));
                let ok = (is_numeric(&ta) && is_numeric(&tb))
                    || (ta == Ty::Duration && tb == Ty::Duration)
                    || ta.is_lenient()
                    || tb.is_lenient();
                if !ok {
                    let (x, y) = (self.env.show(&ta), self.env.show(&tb));
                    let mut d = Diagnostic::error(
                        e.span,
                        format!(
                            "`{}` needs two numbers or two durations, found `{x}` and `{y}`",
                            op.text()
                        ),
                    );
                    d = self.optional_operands(d, &[(a, &ta), (b, &tb)]);
                    self.error(d);
                }
                self.widen(sc.file, a, &ta, b, &tb);
                Ty::Bool
            }
            Add | Sub | Mul | Div | Rem | Random => {
                let num_hint = hint.filter(|h| is_numeric(h) || **h == Ty::Duration);
                let ta = self.synth_rec(sc, a, num_hint);
                let tb = self.synth_rec(sc, b, num_hint);
                if ta.is_lenient() || tb.is_lenient() {
                    return if ta.is_lenient() { tb } else { ta };
                }
                let t = match (op, &ta, &tb) {
                    (_, Ty::Int, Ty::Int) => Some(Ty::Int),
                    (Rem, _, _) => None,
                    (_, x, y) if is_numeric(x) && is_numeric(y) => {
                        self.widen(sc.file, a, &ta, b, &tb);
                        Some(Ty::Real)
                    }
                    (Add | Sub | Random, Ty::Duration, Ty::Duration) => Some(Ty::Duration),
                    (Add, Ty::Text, Ty::Text) => Some(Ty::Text),
                    (Mul, x, Ty::Duration) if is_numeric(x) => Some(Ty::Duration),
                    (Mul | Div, Ty::Duration, y) if is_numeric(y) => Some(Ty::Duration),
                    _ => None,
                };
                match t {
                    Some(t) => t,
                    None => {
                        let (x, y) = (self.env.show(&ta), self.env.show(&tb));
                        let allowed = match op {
                            Rem => "`%` works on two ints",
                            Random => "`~` picks between two numbers or two durations",
                            Add => "`+` adds numbers or durations, or joins text",
                            Mul => "`*` multiplies numbers, or a duration by a number",
                            Div => "`/` divides numbers, or a duration by a number",
                            _ => "`-` subtracts numbers or durations",
                        };
                        let d = Diagnostic::error(
                            e.span,
                            format!("`{}` can't combine `{x}` and `{y}`", op.text()),
                        )
                        .note(allowed);
                        let d = self.optional_operands(d, &[(a, &ta), (b, &tb)]);
                        self.error(d);
                        Ty::Error
                    }
                }
            }
        }
    }

    /// The optional-value notes for the operands of an operator that may be none.
    fn optional_operands(&self, mut d: Diagnostic, ops: &[(&Expr, &Ty)]) -> Diagnostic {
        for (x, t) in ops {
            if matches!(t, Ty::Opt(_)) {
                for n in self.optional_notes(x.span, false) {
                    d = d.note(n);
                }
            }
        }
        d
    }

    /// In mixed `int`/`real` arithmetic the int side is widened: record it.
    fn widen(&mut self, file: FileId, a: &Expr, ta: &Ty, b: &Expr, tb: &Ty) {
        if *ta == Ty::Int && *tb == Ty::Real {
            self.tab(file)
                .conversions
                .insert(a.id, Conversion::IntToReal);
        }
        if *ta == Ty::Real && *tb == Ty::Int {
            self.tab(file)
                .conversions
                .insert(b.id, Conversion::IntToReal);
        }
    }

    // ===================== strings =====================

    pub(super) fn check_interpolations(&mut self, sc: &mut Scope, s: &'a StrLit) {
        for p in &s.parts {
            if let StrPart::Expr(x) = p {
                self.check_printable(sc, x);
            }
        }
    }

    /// A value written into text (`"{n} lamps"`, `{n}` in `<text>`): something that prints.
    pub(super) fn check_printable(&mut self, sc: &mut Scope, x: &'a Expr) {
        let t = self.check_expr(sc, x, None);
        // Written into the world once (an item's name...): it can't show runtime state.
        if let Some((super::places::Sink::Fixed(f), what)) = self.text_place.clone()
            && let Some(reads) = self.runtime_read(sc, x)
        {
            self.error(super::places::fixed(f, &what, x.span, &reads));
        }
        if self
            .text_place
            .as_ref()
            .is_some_and(|(s, _)| s.is_watched())
        {
            self.watched_value(sc, x);
        }
        if !printable(&t) {
            let shown = self.env.show(&t);
            let mut d =
                Diagnostic::error(x.span, format!("a `{shown}` can't be written into text"));
            if matches!(t, Ty::Opt(_)) {
                for n in self.optional_notes(x.span, false) {
                    d = d.note(n);
                }
            } else {
                d = d.note("interpolate numbers, durations, bools, text, enum values or ids");
            }
            self.error(d);
        }
    }

    /// A string literal: text, or (where expected) an enum value, a registry id or an event.
    /// `key` is the node the conversion is recorded under (the expression or attribute).
    pub(super) fn check_str(
        &mut self,
        sc: &mut Scope,
        s: &'a StrLit,
        hint: Option<&Ty>,
        key: ast::NodeId,
    ) -> Ty {
        self.check_interpolations(sc, s);
        let Some(hint) = hint else {
            return Ty::Text;
        };
        let alts = hint.alternatives();
        if alts.iter().any(|t| matches!(t, Ty::Text) || t.is_lenient()) {
            return Ty::Text;
        }
        let adaptable: Vec<Ty> = alts
            .iter()
            .filter(|t| matches!(t, Ty::Enum(_) | Ty::Id(_) | Ty::Event))
            .map(|t| (*t).clone())
            .collect();
        if adaptable.is_empty() {
            return Ty::Text;
        }
        let Some(text) = s.as_plain() else {
            let shown = self.env.show(&adaptable[0]);
            self.error(
                Diagnostic::error(
                    s.span,
                    format!("a `{shown}` must be a plain string, without `{{...}}`"),
                )
                .note("ids and enum values are checked at compile time, so they can't be computed"),
            );
            return Ty::Error;
        };
        // The first alternative the text is valid for wins; otherwise report against the first.
        for t in &adaptable {
            if let Some(conv) = self.adapt_str(&text, t, s.span, false) {
                self.tab(sc.file).conversions.insert(key, conv);
                return t.clone();
            }
        }
        self.adapt_str(&text, &adaptable[0], s.span, true);
        Ty::Error
    }

    fn adapt_str(&mut self, text: &str, t: &Ty, span: Span, report: bool) -> Option<Conversion> {
        match t {
            Ty::Enum(e) => {
                let en = &self.env.enums[e.0 as usize];
                if let Some(i) = en.variants.iter().position(|v| v == text) {
                    return Some(Conversion::Enum(*e, i));
                }
                if report {
                    let en = en.clone();
                    let mut d = Diagnostic::error(
                        span,
                        format!("`\"{text}\"` is not a variant of enum `{}`", en.name),
                    );
                    if let Some(s) =
                        suggest::did_you_mean(text, en.variants.iter().map(String::as_str))
                    {
                        d = d.note(s);
                    }
                    self.error(d.note(format!(
                        "variants of `{}`: {}",
                        en.name,
                        suggest::list(&en.variants, 30)
                    )));
                }
                None
            }
            Ty::Id(r) => {
                if r.contains(text) {
                    return Some(Conversion::Registry(*r, r.base_id(text).to_string()));
                }
                if report {
                    let base = r.base_id(text);
                    let mut d = Diagnostic::error(
                        span,
                        format!(
                            "unknown {} `{base}`: not in the {} `{}` registry",
                            r.noun(),
                            crate::version::MC_VERSION,
                            r.noun()
                        ),
                    );
                    if let Some(s) = suggest::did_you_mean(base, r.ids().iter().copied()) {
                        d = d.note(s);
                    }
                    if *r != RegistryKind::Block && RegistryKind::Block.contains(base) {
                        d = d.note(format!(
                            "`{base}` is a block; a `{}` is expected here",
                            super::env::id_type_name(*r)
                        ));
                    } else if *r == RegistryKind::Block && RegistryKind::Item.contains(base) {
                        d = d.note(format!("`{base}` is an item, not a block"));
                    }
                    if *r == RegistryKind::Item {
                        d = d.note(format!(
                            "a string names a vanilla item (`\"bread\"`); an item component is written by its name, without quotes (`{base}`)"
                        ));
                    }
                    self.error(d);
                }
                None
            }
            Ty::Event => {
                self.pending_events.push((text.to_string(), span));
                Some(Conversion::Event(text.to_string()))
            }
            _ => None,
        }
    }

    // ===================== names =====================

    /// Inside a `static` member, reading `id` (an instance's `what`: a param, state, ref,
    /// non-static function, `here`) is an error naming it (LANGUAGE.md §5, "Static members").
    fn static_reads(&mut self, sc: &Scope, id: &Ident, what: &str) {
        let (Some((member, kw)), Some(c)) = (sc.in_static.clone(), sc.owner) else {
            return;
        };
        let comp = self.env.comp(c).name.clone();
        let msg = if id.name == "here" {
            format!(
                "`{member}` can't read `here`: it belongs to the type `{comp}`, not to one placed `{comp}`"
            )
        } else {
            format!(
                "`{member}` can't read `{}`, {what} of each `{comp}`",
                id.name
            )
        };
        self.error(
            Diagnostic::error(id.span, msg)
                .label(kw, "static here")
                .note(format!("a static member belongs to the component type: one copy per map, run once, so no single `{comp}`'s params, state, refs or other members are in reach; it may use the type's `static` members, and `T.all` of a record type"))
                .note("drop `static` to run it per instance, or make what it reads `static` too"),
        );
    }

    /// Component `c` (declared in `file`) reads property `p` by name.
    fn note_prop(&mut self, file: FileId, c: CompId, p: PropId) {
        if self.env.comp(c).file == file {
            self.tab(file).prop_reads.entry(c).or_default().insert(p);
        }
    }

    fn record(&mut self, file: FileId, node: Option<ast::NodeId>, r: NameRef) {
        if let Some(n) = node {
            self.tab(file).names.insert(n, r);
        }
    }

    /// The type of a value naming an element (a ref, an `#id`): an instance (`ref T`). A user
    /// component whose root is a placeholder has no known kind, but it is still an element of
    /// that component, so its `pub fn`s can be called through it (`beacon.light()`).
    fn element_ty(&self, r: ElementRef) -> Ty {
        with_refs(&self.element_ty_as_written(r), true)
    }

    fn element_ty_as_written(&self, r: ElementRef) -> Ty {
        let Some(info) = self.tables[r.file.0 as usize].elements.get(&r.node) else {
            return Ty::Error;
        };
        match (&info.ty, &info.target) {
            (Ty::Unknown, TagTarget::Component(c)) if self.env.comp(*c).origin == Origin::User => {
                match self.env.kind_id("Element") {
                    Some(kind) => Ty::Elem(ElemTy {
                        kind,
                        comp: Some(*c),
                        el: Some(r),
                        is_ref: false,
                    }),
                    None => Ty::Unknown,
                }
            }
            (t, _) => t.clone(),
        }
    }

    /// A plain name in an expression. Where an `ItemType` is expected (`hint`), a vanilla item
    /// is its bare name (`p.count(emerald)`), like an item component; names in scope win.
    pub(super) fn name(
        &mut self,
        sc: &mut Scope,
        id: &Ident,
        node: Option<ast::NodeId>,
        hint: Option<&Ty>,
    ) -> Ty {
        let file = sc.file;
        let n = id.name.as_str();
        if let Some(l) = sc.lookup(n) {
            let t = sc.seen(n, l.ty.clone());
            self.record(file, node, NameRef::Local);
            return t;
        }
        if let Some(c) = sc.owner {
            let comp = self.env.comp(c);
            if let Some(p) = comp.param(n) {
                let t = sc.seen(n, p.ty.clone());
                self.record(file, node, NameRef::Param(c, n.to_string()));
                self.static_reads(sc, id, "a param");
                return t;
            }
            if let Some(s) = comp.states.get(n) {
                let (t, st) = (sc.seen(n, s.ty.clone()), s.is_static);
                self.record(file, node, NameRef::State(c, n.to_string()));
                if !st {
                    self.static_reads(sc, id, "state");
                }
                return t;
            }
            if let Some(l) = comp.lets.get(n) {
                let (t, st) = (l.ty.clone(), l.is_static);
                self.record(file, node, NameRef::Let(c, n.to_string()));
                if !st {
                    self.static_reads(sc, id, "a `let`");
                }
                return t;
            }
            if let Some(r) = comp.refs.get(n) {
                let t = self.element_ty(r.el);
                self.record(file, node, NameRef::Ref(c, n.to_string()));
                self.static_reads(sc, id, "a ref");
                return t;
            }
            if let Some(f) = comp.fns.get(n) {
                let st = f.is_static;
                self.record(file, node, NameRef::Fn(FnRef::User(c, n.to_string())));
                if !st {
                    self.static_reads(sc, id, "a function");
                }
                return Ty::Fn(FnRef::User(c, n.to_string()));
            }
            if comp.rest.as_ref().is_some_and(|r| r.name == n) {
                self.rest_as_value(n, id.span);
                return Ty::Error;
            }
            // The build's own box, in the component's runtime code (`box.set` in a handler;
            // docs/SCRIPT.md, "`box` at runtime"). Inside `build` it is the param (a local).
            let build_box = comp.fns.get("build").and_then(|f| {
                f.sig
                    .params
                    .iter()
                    .find(|p| p.name == n && self.env.show(&p.ty) == "Box")
                    .map(|p| p.ty.clone())
            });
            if let Some(t) = build_box {
                self.record(file, node, NameRef::BuildBox(c));
                self.static_reads(sc, id, "the build's box");
                return t;
            }
            // An attachment's shell, for naming a mark of `box.at(...)` at runtime.
            let build_shell = comp.fns.get("build").and_then(|f| {
                f.sig
                    .params
                    .iter()
                    .find(|p| p.name == n && self.env.show(&p.ty) == "Shell")
                    .map(|p| p.ty.clone())
            });
            if let Some(t) = build_shell {
                self.record(file, node, NameRef::BuildShell(c));
                self.static_reads(sc, id, "the build's shell");
                return t;
            }
        }
        // (`road` is std's component and the prelude's property: only the property is a value.)
        let thing = |d: &DeclRef| {
            matches!(d, DeclRef::Comp(c) if {
                let k = &self.env.comp(*c).kind;
                !k.is_lenient() && self.env.is_kind(k, "Road")
            })
        };
        let found = match self.lookup_decl(file, n, |d| !matches!(d, DeclRef::Enum(_))) {
            Ok(Some(d)) if thing(&d) => {
                match self.lookup_decl(file, n, |d| matches!(d, DeclRef::Prop(_))) {
                    Ok(Some(p)) => Ok(Some(p)),
                    _ => Ok(Some(d)),
                }
            }
            found => found,
        };
        match found {
            Ok(Some(d)) => {
                if let (DeclRef::Prop(p), Some(c)) = (d, sc.owner) {
                    self.note_prop(file, c, p);
                }
                return self.decl_value(file, d, id.span, node);
            }
            Err(c) => {
                self.report_ambiguous(id.span, n, &c);
                return Ty::Error;
            }
            Ok(None) => {}
        }
        if let Ok(Some(DeclRef::Enum(_))) =
            self.lookup_decl(file, n, |d| matches!(d, DeclRef::Enum(_)))
        {
            self.error(
                Diagnostic::error(id.span, format!("`{n}` is an enum type, not a value"))
                    .note(format!("write `{n}.variant`")),
            );
            return Ty::Error;
        }
        if hint.is_some_and(expects_item) && RegistryKind::Item.contains(n) {
            self.record(file, node, NameRef::VanillaItem(n.to_string()));
            return Ty::Id(RegistryKind::Item);
        }
        if n == "here" && self.env.native_let(n).is_some() {
            self.static_reads(sc, id, "a value");
        }
        if let Some(l) = self.env.native_let(n) {
            let mut t = l.ty.clone();
            // `player` where there may be none (docs/CHECKER.md, "Optional values").
            if n == "player" && sc.player_none.is_some() {
                t = sc.seen(n, Ty::opt(t));
            }
            if matches!(&t, Ty::Opaque(i) if self.env.opaque[*i as usize] == "Sim") && !sc.in_test {
                self.error(Diagnostic::error(
                    id.span,
                    format!("`{n}` (the simulator) is only available in tests"),
                ));
                return Ty::Error;
            }
            self.record(file, node, NameRef::Native(n.to_string()));
            return t;
        }
        if let Some(f) = self.env.native_fn(n) {
            self.record(file, node, NameRef::Fn(FnRef::Native(f)));
            return Ty::Fn(FnRef::Native(f));
        }
        if self.env.scopes[file.0 as usize].aliases.contains_key(n) {
            self.error(
                Diagnostic::error(id.span, format!("`{n}` is an import alias, not a value"))
                    .note(format!("write `{n}.name` for something that file declares")),
            );
            return Ty::Error;
        }
        // Unknown.
        let mut cands = sc.local_names();
        if let Some(c) = sc.owner {
            let comp = self.env.comp(c);
            cands.extend(comp.params.iter().map(|p| p.name.clone()));
            cands.extend(comp.states.keys().cloned());
            cands.extend(comp.refs.keys().cloned());
            cands.extend(comp.fns.keys().cloned());
        }
        cands.extend(self.visible_names(file, |_| true));
        cands.extend(
            self.env
                .native_lets
                .iter()
                .filter(|l| !l.name.contains('.'))
                .map(|l| l.name.clone()),
        );
        cands.extend(
            self.env
                .native_fns
                .iter()
                .filter(|f| !f.name.contains('.'))
                .map(|f| f.name.clone()),
        );
        let mut d = Diagnostic::error(id.span, format!("unknown name `{n}`"));
        if let Some(s) = suggest::did_you_mean(n, cands.iter().map(String::as_str)) {
            d = d.note(s);
        }
        if RegistryKind::Item.contains(n) {
            d = d.note(format!(
                "`{n}` is a vanilla item: its bare name is a value only where an `ItemType` is expected (`p.count({n})`)"
            ));
        }
        self.error(d);
        Ty::Error
    }

    /// A top-level declaration used as a value.
    fn decl_value(
        &mut self,
        file: FileId,
        d: DeclRef,
        span: Span,
        node: Option<ast::NodeId>,
    ) -> Ty {
        match d {
            DeclRef::Comp(c) => {
                let comp = self.env.comp(c);
                if comp.kind.is_lenient() {
                    self.record(file, node, NameRef::ItemComponent(c));
                    return Ty::Unknown;
                }
                if self.is_item_kind(&comp.kind) {
                    self.record(file, node, NameRef::ItemComponent(c));
                    return Ty::Id(RegistryKind::Item);
                }
                if self.is_record_kind(&comp.kind) {
                    self.record(file, node, NameRef::Records(c));
                    return Ty::Records(c);
                }
                let (name, kind) = (comp.name.clone(), self.env.show(&comp.kind));
                self.error(
                    Diagnostic::error(span, format!("component `{name}` ({kind}) is not a value"))
                        .note("only item components (as an `ItemType`) and record types (`quest.all`) are values; place other components in markup, or name a placed one with `ref`/`id`"),
                );
                Ty::Error
            }
            DeclRef::Style(s) => {
                self.record(file, node, NameRef::Style(s));
                Ty::Style
            }
            DeclRef::Prop(p) => {
                self.record(file, node, NameRef::Property(p));
                self.env.props[p.0 as usize].ty.clone()
            }
            DeclRef::Enum(e) => {
                self.record(file, node, NameRef::Enum(e));
                Ty::Error
            }
        }
    }

    /// `#id`: visible in the file that declares it and in files that import that file directly
    /// (like declarations; imports aren't re-exported). The use is recorded on the owner for the
    /// per-world check in `events`.
    pub(super) fn id_ref(&mut self, sc: &Scope, id: &Ident, node: Option<ast::NodeId>) -> Ty {
        let file = sc.file;
        let Some(&(r, decl_span)) = self.ids.get(&id.name) else {
            let names: Vec<&str> = self.ids.keys().map(String::as_str).collect();
            let mut d = Diagnostic::error(id.span, format!("unknown id `#{}`", id.name));
            if let Some(s) = suggest::nearest(&id.name, names.iter().copied()) {
                d = d.note(format!("did you mean `#{s}`?"));
            }
            self.error(
                d.note("an id is declared on an element in markup: `<cottage id=\"pips_house\"/>`"),
            );
            return Ty::Error;
        };
        if !self.id_visible(file, r.file) {
            let from = &self.prog.sources.get(file).path;
            let to = &self.prog.sources.get(r.file).path;
            let rel = relative_import(from, to);
            self.error(
                Diagnostic::error(
                    id.span,
                    format!(
                        "id `#{}` is declared in `{}`, which this file doesn't import",
                        id.name,
                        to.display()
                    ),
                )
                .label(decl_span, "declared here")
                .note(format!("add `import \"{rel}\";` to this file"))
                .note("an id is visible in the file that declares it and in files that import that file directly"),
            );
            return Ty::Error;
        }
        if let Some(n) = node {
            self.tab(file).names.insert(n, NameRef::Id(id.name.clone()));
        }
        if let Some(c) = sc.owner {
            self.env.comps[c.0 as usize]
                .id_uses
                .push((id.name.clone(), id.span));
        }
        self.element_ty(r)
    }

    /// Whether ids declared in `decl` are visible in `file`: the same file, or a direct import
    /// (with or without `as`: ids aren't qualified, so an alias doesn't hide them).
    fn id_visible(&self, file: FileId, decl: FileId) -> bool {
        let scope = &self.env.scopes[file.0 as usize];
        file == decl
            || scope.imports.contains(&decl)
            || scope.aliases.values().any(|(f, _)| *f == decl)
    }

    /// Whether a plain name is a value here (so a dotted path starting with it is a member).
    /// Whether a dotted name is a property of a namespace though its first segment names a
    /// property too: `road.width`, with a property `road`. The whole dotted name comes first;
    /// what is left is a member of `road`, unless that holds markup, which has none.
    fn dotted_property(&self, sc: &Scope, path: &[&Ident]) -> bool {
        let (file, root) = (sc.file, path[0].name.as_str());
        if self.is_own_name(sc, root) || !self.is_property_namespace(file, root) {
            return false;
        }
        let prop = |key: &str| match self.lookup_decl(file, key, |d| matches!(d, DeclRef::Prop(_)))
        {
            Ok(Some(DeclRef::Prop(p))) => Some(&self.env.props[p.0 as usize].ty),
            _ => None,
        };
        prop(root).is_some_and(is_elements)
            || prop(root).is_some()
                && (2..=path.len()).any(|k| {
                    let key: Vec<&str> = path[..k].iter().map(|p| p.name.as_str()).collect();
                    prop(&key.join(".")).is_some()
                })
    }

    /// Whether `n` is a local, or a member of the component the code is in.
    fn is_own_name(&self, sc: &Scope, n: &str) -> bool {
        if sc.lookup(n).is_some() {
            return true;
        }
        sc.owner.is_some_and(|c| {
            let comp = self.env.comp(c);
            comp.param(n).is_some()
                || comp.states.contains_key(n)
                || comp.refs.contains_key(n)
                || comp.fns.contains_key(n)
        })
    }

    fn is_value_name(&self, sc: &Scope, n: &str) -> bool {
        if self.is_own_name(sc, n) {
            return true;
        }
        if matches!(
            self.lookup_decl(sc.file, n, |d| matches!(
                d,
                DeclRef::Comp(_) | DeclRef::Style(_) | DeclRef::Prop(_)
            )),
            Ok(Some(_))
        ) {
            return true;
        }
        self.env.native_let(n).is_some() || self.env.native_fn(n).is_some()
    }

    /// `base` names a user component type (not a local or a member of the owner):
    /// `quest_journal` in `quest_journal.open()`.
    fn type_name(&self, sc: &Scope, base: &Expr) -> Option<CompId> {
        let ExprKind::Name(id) = &base.kind else {
            return None;
        };
        let n = id.name.as_str();
        if sc.lookup(n).is_some() {
            return None;
        }
        if let Some(c) = sc.owner {
            let comp = self.env.comp(c);
            if comp.param(n).is_some()
                || comp.states.contains_key(n)
                || comp.lets.contains_key(n)
                || comp.refs.contains_key(n)
                || comp.fns.contains_key(n)
            {
                return None;
            }
        }
        match self.lookup_decl(sc.file, n, |d| matches!(d, DeclRef::Comp(_))) {
            Ok(Some(DeclRef::Comp(c))) if self.env.comp(c).origin == Origin::User => Some(c),
            _ => None,
        }
    }

    /// `T.m` through a component type's name (LANGUAGE.md §5, "Static members"): a
    /// `pub static` member of `T`. `None` for `T.all` of a record type (handled as a value).
    fn type_member(
        &mut self,
        sc: &mut Scope,
        e: &Expr,
        base: &Expr,
        c: CompId,
        m: &Ident,
    ) -> Option<Ty> {
        let file = sc.file;
        let comp = self.env.comp(c).clone();
        let name = m.name.as_str();
        if name == "all" && self.is_record_kind(&comp.kind) {
            return None;
        }
        // (is static, is public, type, the member's name ref, what it is)
        let found = if let Some(f) = comp.fns.get(name) {
            let r = FnRef::User(c, name.to_string());
            Some((
                f.is_static,
                f.public,
                Ty::Fn(r.clone()),
                NameRef::Fn(r),
                "function",
            ))
        } else if let Some(s) = comp.states.get(name) {
            Some((
                s.is_static,
                s.public,
                s.ty.clone(),
                NameRef::State(c, name.to_string()),
                "state",
            ))
        } else if let Some(l) = comp.lets.get(name) {
            Some((
                l.is_static,
                l.public,
                l.ty.clone(),
                NameRef::Let(c, name.to_string()),
                "`let`",
            ))
        } else if comp.refs.contains_key(name) {
            Some((false, false, Ty::Error, NameRef::Placeholder, "ref"))
        } else if comp.param(name).is_some() {
            Some((false, false, Ty::Error, NameRef::Placeholder, "param"))
        } else {
            None
        };
        let cname = comp.name.clone();
        // A record type's other names are reported with the value `T` (its `all`).
        let has_static = comp.fns.values().any(|f| f.is_static)
            || comp.states.values().any(|s| s.is_static)
            || comp.lets.values().any(|l| l.is_static);
        if found.is_none() && !has_static && self.is_record_kind(&comp.kind) {
            return None;
        }
        self.record(file, Some(base.id), NameRef::Type(c));
        let Some((is_static, public, t, r, what)) = found else {
            let mut statics: Vec<String> = comp
                .fns
                .iter()
                .filter(|(_, f)| f.is_static && (f.public || sc.in_test))
                .map(|(n, _)| n.clone())
                .chain(
                    comp.states
                        .iter()
                        .filter(|(_, s)| s.is_static && (s.public || sc.in_test))
                        .map(|(n, _)| n.clone()),
                )
                .chain(
                    comp.lets
                        .iter()
                        .filter(|(_, l)| l.is_static && (l.public || sc.in_test))
                        .map(|(n, _)| n.clone()),
                )
                .collect();
            statics.sort();
            let mut d = Diagnostic::error(
                m.span,
                format!("component `{cname}` has no static member `{name}`"),
            );
            if let Some(s) = suggest::did_you_mean(name, statics.iter().map(String::as_str)) {
                d = d.note(s);
            }
            d = if statics.is_empty() {
                d.note(format!("through the type name `{cname}.x` reaches only `pub static` members, and `{cname}` has none"))
            } else {
                d.note(format!(
                    "its `pub static` members: {}",
                    suggest::list(&statics, 20)
                ))
            };
            self.error(d);
            return Some(Ty::Error);
        };
        if !is_static {
            let mut d = Diagnostic::error(
                m.span,
                format!("`{name}` belongs to each `{cname}`; reach it through an instance"),
            )
            .note(format!("`{cname}.{name}` names the component type, which has one copy of its `static` members only; this {what} has a copy in every placed `{cname}`"));
            d = if self.is_record_kind(&comp.kind) {
                d.note(format!("name one placed `{cname}` (`#its_id.{name}`, a ref), or go through every one: `for x in {cname}.all {{ ... x.{name} ... }}`"))
            } else {
                d.note(format!(
                    "name one placed `{cname}` (`#its_id.{name}`, or a ref), or make `{name}` `static`"
                ))
            };
            self.error(d);
            return Some(Ty::Error);
        }
        if !(public || sc.in_test || sc.owner == Some(c)) {
            self.error(
                Diagnostic::error(
                    m.span,
                    format!("`{name}` is not `pub` in component `{cname}`"),
                )
                .note(format!(
                    "write `pub static` on it to reach it from outside as `{cname}.{name}`"
                )),
            );
            return Some(Ty::Error);
        }
        self.record(file, Some(e.id), r);
        Some(t)
    }

    /// A member of an item type named by its bare name (`honey_bottle.vanilla`): a vanilla item's
    /// bare name is a value only where an `ItemType` is expected, so before a member `ItemType`
    /// has, the name is read as one. `None` when `base` isn't such a name.
    fn item_type_member(
        &mut self,
        sc: &mut Scope,
        e: &'a Expr,
        base: &'a Expr,
        m: &Ident,
    ) -> Option<Ty> {
        let ExprKind::Name(id) = &base.kind else {
            return None;
        };
        let n = id.name.as_str();
        if self
            .env
            .native_let(&format!("ItemType.{}", m.name))
            .is_none()
            || self.is_own_name(sc, n)
        {
            return None;
        }
        let component = match self.lookup_decl(sc.file, n, |d| matches!(d, DeclRef::Comp(_))) {
            Ok(Some(DeclRef::Comp(c))) => Some(c),
            _ => None,
        };
        let item = Ty::Id(RegistryKind::Item);
        match component {
            Some(c) if self.is_item_kind(&self.env.comp(c).kind) => {}
            Some(_) => return None,
            None if RegistryKind::Item.contains(n) => {}
            None => return None,
        }
        self.pos_next = Pos::Link;
        let bt = self.synth_rec(sc, base, Some(&item));
        let t = self.member_of(sc, &bt, m, Some(e.id));
        // `.vanilla` is a vanilla item without any item component's tag.
        if m.name == "vanilla"
            && let Some(c) = component
        {
            let name = self.env.comp(c).name.clone();
            self.error(
                Diagnostic::error(
                    m.span,
                    format!("`{name}` is an item component, which has no `.vanilla`"),
                )
                .note("`x.vanilla` is a vanilla item as the game makes it, without any item component's tag (`honey_bottle.vanilla`); an item component's own name counts its stacks and those of the items built on it"),
            );
            return Some(Ty::Error);
        }
        Some(t)
    }

    fn member_expr(&mut self, sc: &mut Scope, e: &'a Expr, base: &'a Expr, m: &Ident) -> Ty {
        if let Some(t) = self.item_type_member(sc, e, base, m) {
            return t;
        }
        let path = static_path(e);
        let dotted = path.as_ref().is_some_and(|p| self.dotted_property(sc, p));
        if !dotted
            && let Some(c) = self.type_name(sc, base)
            && let Some(t) = self.type_member(sc, e, base, c, m)
        {
            return t;
        }
        if let Some(path) = path
            && (dotted || !self.is_value_name(sc, &path[0].name))
            && let Some(t) = self.static_member(sc, e, &path)
        {
            return t;
        }
        let bt = self.synth_link(sc, base);
        let file = sc.file;
        let base_guard = match &base.kind {
            ExprKind::Opt(_) => Some(Guard::Explicit),
            _ => self.guard_kind.get(&(file, base.id)).copied(),
        };
        // Reading through a value that may be none: the read may be none too (`by.health`).
        let (bt, read_opt) = match bt {
            Ty::Opt(inner) => (*inner, true),
            t => (t, false),
        };
        // Markup to place has no members yet: they belong to the element it becomes.
        if refs_of(&bt) == Some(false) && is_elements(&bt) {
            let shown = self.text_of(base.span);
            let ts = self.env.show(&bt);
            self.error(
                Diagnostic::error(
                    m.span,
                    format!("`{shown}` is markup to place (`{ts}`), so it has no `{}` yet", m.name),
                )
                .note("give the element it is placed as a `ref` and read that: `<group ref=\"items\">{children}</group>`, then `items.children`")
                .note(format!("a function or handler taking an element in the world declares it `{}`", self.written_ref(&bt))),
            );
            return Ty::Error;
        }
        if is_elements(&bt) && refs_of(&bt).is_none() {
            let shown = self.text_of(base.span);
            let (ts, r) = (self.env.show(&bt), self.env.show(&self.either(&bt, true)));
            self.error(
                Diagnostic::error(
                    m.span,
                    format!(
                        "`{shown}` may be markup to place (`{ts}`), which has no `{}`",
                        m.name
                    ),
                )
                .note(format!(
                    "test that it is an element in the world first: `if {shown} is {r} {{ ... }}`"
                )),
            );
            return Ty::Error;
        }
        let errors = self.diags.len();
        let t = self.member_of(sc, &bt, m, Some(e.id));
        // A `<group>`'s type is its children's, so the element it is isn't in it: what the
        // name before the dot names is.
        if self.diags.len() == errors
            && matches!(
                self.tables[sc.file.0 as usize].names.get(&e.id),
                Some(NameRef::Native(n)) if super::fields::is_block_field(n)
            )
            && let Some(et) = one_element(&bt).filter(|et| et.el.is_none())
            && let Some(r) = self.named_element(sc.file, base)
        {
            self.has_block_state(&Ty::Elem(ElemTy { el: Some(r), ..et }), m);
        }
        if self.diags.len() > errors
            && let Some(n) = flow::plain_name(base)
        {
            // It may have been checked to be something that has the member.
            let notes = self.ended_notes(n);
            self.diags[errors].notes.extend(notes);
        }
        let implicit = read_opt || base_guard == Some(Guard::Implicit);
        if implicit && base_guard != Some(Guard::Explicit) && matches!(t, Ty::Fn(_)) {
            let shown = self.text_of(base.span);
            let simple = shown
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.');
            let recv = if simple {
                shown.clone()
            } else {
                format!("({shown})")
            };
            let mut d = Diagnostic::error(
                m.span,
                format!(
                    "`{shown}` may be none, so calling `{}` on it needs `?.`",
                    m.name
                ),
            )
            .note(format!(
                "write `{recv}?.{}(...)`: it runs only if `{shown}` is there",
                m.name
            ))
            .note(format!(
                "or check it first: `if {recv} != none {{ {recv}.{}(...); }}`",
                m.name
            ));
            if flow::plain_name(base) == Some("player")
                && let Some(why) = &sc.player_none
            {
                d = d.note(format!("`player` may be none here: {why}"));
            }
            if let Some(n) = flow::plain_name(base) {
                match self.loop_note(n) {
                    Some(n) => d = d.note(n),
                    None => {
                        for n in self.ended_notes(n) {
                            d = d.note(n);
                        }
                    }
                }
            }
            self.error(d);
            // The arguments are still checked against the function.
            return t;
        }
        if read_opt {
            let g = if base_guard == Some(Guard::Explicit) {
                Guard::Explicit
            } else {
                Guard::Implicit
            };
            self.guard_kind.insert((file, e.id), g);
        }
        t
    }

    /// `alias.x`, `Enum.variant` or `ns.property`, decided by the first segment. `None` if the
    /// first segment is none of those (then it's an unknown name, reported by the caller).
    fn static_member(&mut self, sc: &mut Scope, e: &Expr, path: &[&Ident]) -> Option<Ty> {
        let file = sc.file;
        let root = path[0].name.as_str();
        let alias = self.env.scopes[file.0 as usize].aliases.get(root).copied();
        let en = match self.lookup_decl(file, root, |d| matches!(d, DeclRef::Enum(_))) {
            Ok(Some(DeclRef::Enum(x))) => Some(x),
            _ => None,
        };
        let ns = self.is_property_namespace(file, root);
        let meanings: Vec<&str> = [
            alias.map(|_| "an import alias"),
            en.map(|_| "an enum"),
            ns.then_some("a property namespace"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if meanings.len() > 1 {
            self.error(
                Diagnostic::error(path[0].span, format!("`{root}` is ambiguous: it is {}", meanings.join(" and ")))
                    .note("a dotted name's first segment must mean one thing; rename the import alias (`import \"x.rml\" as other;`)"),
            );
            return Some(Ty::Error);
        }
        let (mut t, rest) = if let Some((target, _)) = alias {
            self.record(file, Some(e.id), NameRef::Alias(target));
            let seg = path[1];
            let d = self.lookup_own(target, &seg.name, |_| true);
            match d {
                Some(DeclRef::Enum(x)) => {
                    let Some(v) = path.get(2) else {
                        self.error(Diagnostic::error(
                            seg.span,
                            format!(
                                "`{}.{}` is an enum type; write `{0}.{1}.variant`",
                                root, seg.name
                            ),
                        ));
                        return Some(Ty::Error);
                    };
                    (self.variant(file, Some(e.id), x, v), &path[3..])
                }
                Some(d) => (self.decl_value(file, d, seg.span, Some(e.id)), &path[2..]),
                None => {
                    let names: Vec<String> = self.env.scopes[target.0 as usize]
                        .own
                        .keys()
                        .cloned()
                        .collect();
                    let mut d = Diagnostic::error(
                        seg.span,
                        format!(
                            "`{}` declares no `{}`",
                            self.prog.sources.get(target).path.display(),
                            seg.name
                        ),
                    );
                    if let Some(s) =
                        suggest::did_you_mean(&seg.name, names.iter().map(String::as_str))
                    {
                        d = d.note(s);
                    }
                    self.error(d);
                    return Some(Ty::Error);
                }
            }
        } else if let Some(x) = en {
            (self.variant(file, Some(e.id), x, path[1]), &path[2..])
        } else if ns {
            // The longest declared property that the path starts with.
            let mut found = None;
            for k in (2..=path.len()).rev() {
                let key = path[..k]
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if let Ok(Some(DeclRef::Prop(p))) =
                    self.lookup_decl(file, &key, |d| matches!(d, DeclRef::Prop(_)))
                {
                    found = Some((p, k));
                    break;
                }
            }
            match found {
                // A member of one (`road.things.len()`): the property is what is before it.
                Some((_, k)) if k < path.len() => return None,
                Some((p, k)) => {
                    self.record(file, Some(e.id), NameRef::Property(p));
                    if let Some(c) = sc.owner {
                        self.note_prop(file, c, p);
                    }
                    (self.env.props[p.0 as usize].ty.clone(), &path[k..])
                }
                None => {
                    let key = format!("{root}.{}", path[1].name);
                    let span = path[0].span.to(path[1].span);
                    (self.property_by_name(file, &key, span), &path[2..])
                }
            }
        } else {
            return None;
        };
        for m in rest {
            t = self.member_of(sc, &t, m, None);
        }
        Some(t)
    }

    fn variant(&mut self, file: FileId, node: Option<ast::NodeId>, en: EnumId, v: &Ident) -> Ty {
        let info = self.env.enums[en.0 as usize].clone();
        match info.variants.iter().position(|x| *x == v.name) {
            Some(i) => {
                self.record(file, node, NameRef::Variant(en, i));
                Ty::Enum(en)
            }
            None => {
                let mut d = Diagnostic::error(
                    v.span,
                    format!("`{}` is not a variant of enum `{}`", v.name, info.name),
                );
                if let Some(s) =
                    suggest::did_you_mean(&v.name, info.variants.iter().map(String::as_str))
                {
                    d = d.note(s);
                }
                self.error(d.note(format!(
                    "variants of `{}`: {}",
                    info.name,
                    suggest::list(&info.variants, 30)
                )));
                Ty::Error
            }
        }
    }

    /// `base.m` for a value of type `bt`.
    fn member_of(&mut self, sc: &mut Scope, bt: &Ty, m: &Ident, node: Option<ast::NodeId>) -> Ty {
        let file = sc.file;
        let name = m.name.as_str();
        if bt.is_lenient() {
            self.record(file, node, NameRef::Placeholder);
            return Ty::Unknown;
        }
        if let Ty::Records(c) = bt {
            if name == "all" {
                self.record(file, node, NameRef::RecordsAll(*c));
                let kind = self.env.kind_id("Record").unwrap_or(KindId::ELEMENT);
                return Ty::List(Box::new(Ty::Elem(ElemTy {
                    kind,
                    comp: Some(*c),
                    el: None,
                    is_ref: true,
                })));
            }
            let shown = self.env.show(bt);
            self.error(
                Diagnostic::error(m.span, format!("{shown} has no member `{name}`")).note(
                    "through its name, a record type has `all` (every record of that type in the map) and its `pub static` members",
                ),
            );
            return Ty::Error;
        }
        let mut cands: Vec<String> = Vec::new();
        let mut user_comp = None;
        if let Some(et) = one_element(bt) {
            // Its public members first (`pub fn`, `pub state`, `pub let`; a test reaches
            // every member), then the refs the author wrote inside its markup, which a
            // public member hides silently (user, 2026-11-30), then its private members,
            // which only say that they are private.
            let mut private = None;
            if let Some(c) = et.comp
                && self.env.comp(c).origin == Origin::User
            {
                user_comp = Some(c);
                let comp = self.env.comp(c).clone();
                if let Some(f) = comp.fns.get(name) {
                    if f.public || sc.in_test {
                        self.record(file, node, NameRef::Fn(FnRef::User(c, name.to_string())));
                        return Ty::Fn(FnRef::User(c, name.to_string()));
                    }
                    private = Some(
                        Diagnostic::error(m.span, format!("`{name}` is not `pub` in component `{}`", comp.name))
                            .label(f.span, "declared here")
                            .note("only `pub fn`s can be called from outside a component (tests may reach anything)"),
                    );
                }
                // `pub state` and `pub let` are readable from outside (LANGUAGE.md §5).
                let member = comp
                    .states
                    .get(name)
                    .map(|s| (s.public, s.ty.clone(), NameRef::State(c, name.to_string())))
                    .or_else(|| {
                        comp.lets
                            .get(name)
                            .map(|l| (l.public, l.ty.clone(), NameRef::Let(c, name.to_string())))
                    })
                    .or_else(|| {
                        comp.refs.get(name).map(|r| {
                            (
                                false,
                                self.element_ty(r.el),
                                NameRef::Ref(c, name.to_string()),
                            )
                        })
                    });
                if let Some((public, t, r)) = member {
                    if public || sc.in_test {
                        self.record(file, node, r);
                        return t;
                    }
                    private.get_or_insert_with(|| {
                        Diagnostic::error(m.span, format!("`{name}` is inside component `{}`; only tests can reach it", comp.name))
                            .note("make it public (`pub state`, `pub let x: T = ...;`) or expose a `pub fn`")
                    });
                }
            }
            // An element the author named inside this one's markup: `#biscuit.find`.
            if let Some(r) = et.el
                && let Some(t) = self.inner_ref(r, name)
            {
                self.record(file, node, NameRef::Inner(r, name.to_string()));
                return t;
            }
            if let Some(d) = private {
                self.error(d);
                return Ty::Error;
            }
            if let Some(c) = user_comp {
                let comp = self.env.comp(c).clone();
                // Its root is a placeholder: the members that root would have are unknown.
                if comp.kind.is_lenient() {
                    self.record(file, node, NameRef::Placeholder);
                    return Ty::Unknown;
                }
                cands.extend(
                    comp.fns
                        .iter()
                        .filter(|(_, f)| f.public || sc.in_test)
                        .map(|(n, _)| n.clone()),
                );
                cands.extend(
                    comp.states
                        .iter()
                        .filter(|(_, s)| s.public || sc.in_test)
                        .map(|(n, _)| n.clone()),
                );
                cands.extend(
                    comp.lets
                        .iter()
                        .filter(|(_, l)| l.public || sc.in_test)
                        .map(|(n, _)| n.clone()),
                );
                if sc.in_test {
                    cands.extend(comp.refs.keys().cloned());
                }
            }
            if let Some(r) = et.el {
                cands.extend(self.inner_refs(r).into_iter().map(|(k, _)| k));
            }
        }
        let mut receivers = self.env.receivers(bt);
        if matches!(bt, Ty::List(_)) {
            receivers.push("List".into());
        }
        for recv in &receivers {
            let full = format!("{recv}.{name}");
            if let Some(l) = self.env.native_let(&full) {
                let mut t = l.ty.clone();
                // An element's placed children: what was placed into it, typed by what it
                // holds when that is known (`steps.children` in a quest: `[ref step | ref reward]`).
                if full == "Element.children"
                    && let Some(et) = one_element(bt)
                    && let Some(r) = et.el
                    && let Some(ct) = self.children_type(r)
                {
                    t = Ty::List(Box::new(with_refs(&ct, true)));
                }
                if super::fields::is_block_field(&full) {
                    self.has_block_state(bt, m);
                }
                self.record(file, node, NameRef::Native(full));
                return t;
            }
            if let Some(f) = self.env.native_fn(&full) {
                self.record(file, node, NameRef::Fn(FnRef::Native(f)));
                return Ty::Fn(FnRef::Native(f));
            }
            let prefix = format!("{recv}.");
            cands.extend(
                self.env
                    .native_lets
                    .iter()
                    .filter_map(|l| l.name.strip_prefix(&prefix).map(String::from)),
            );
            cands.extend(
                self.env
                    .native_fns
                    .iter()
                    .filter_map(|f| f.name.strip_prefix(&prefix).map(String::from)),
            );
        }
        let shown = self.env.show(bt);
        if let Some(near) = suggest::nearest(name, cands.iter().map(String::as_str)) {
            self.error(
                Diagnostic::error(m.span, format!("`{shown}` has no member `{name}`"))
                    .note(format!("did you mean `{near}`?")),
            );
            return Ty::Error;
        }
        if receivers.is_empty() || user_comp.is_some() || matches!(bt, Ty::Union(_)) {
            cands.sort();
            let mut d = Diagnostic::error(m.span, format!("`{shown}` has no member `{name}`"));
            if !cands.is_empty() {
                d = d.note(format!("its members: {}", suggest::list(&cands, 20)));
            }
            // Params aren't members: an element is read through its `pub` members.
            if let Some(c) = user_comp
                && self.env.comp(c).param(name).is_some()
            {
                d = d.note(format!(
                    "`{name}` is a param of `<{}>`; an element is read through its `pub` members, not its params (expose it: `pub let {name}: T = {name};`)",
                    self.env.comp(c).name
                ));
            }
            self.error(d);
            return Ty::Error;
        }
        // A member of the built-in API that isn't defined yet.
        let recv = receivers[0].clone();
        self.placeholder(
            format!("API `{recv}.{name}`"),
            m.span,
            format!("built-in `{recv}.{name}`"),
        );
        self.record(file, node, NameRef::Placeholder);
        Ty::Unknown
    }

    /// The element written in markup that `base` names, already resolved: a `ref`, an `#id`,
    /// or an element named inside another (`#biscuit.find`). `None` for anything else.
    fn named_element(&self, file: FileId, base: &Expr) -> Option<ElementRef> {
        match self.tables[file.0 as usize].names.get(&base.id)? {
            NameRef::Ref(c, name) => Some(self.env.comp(*c).refs.get(name)?.el),
            NameRef::Id(id) => Some(self.ids.get(id)?.0),
            NameRef::Inner(r, name) => {
                let (_, el) = self.inner_refs(*r).into_iter().find(|(k, _)| k == name)?;
                Some(ElementRef {
                    file: r.file,
                    node: el.id,
                })
            }
            _ => None,
        }
    }

    /// The elements with a `ref` that the author wrote inside element `r`'s markup (its
    /// children, at any depth, through templates): `#biscuit.find` is the one with
    /// `ref="find"` written between `<quest id="biscuit">` and `</quest>`. What a component
    /// builds itself is never among them (LANGUAGE.md §7).
    fn inner_refs(&self, r: ElementRef) -> Vec<(String, &'a ast::Element)> {
        let Some(el) = self.elements.get(&r).copied() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut stack: Vec<&'a Node> = el.children.iter().collect();
        while let Some(n) = stack.pop() {
            match n {
                Node::Element(c) => {
                    if let Some(k) = c.attrs.iter().find(|a| a.name.text() == "ref")
                        && let ast::AttrValue::Str(s) = &k.value
                        && let Some(name) = s.as_plain()
                    {
                        out.push((name, c));
                    }
                    stack.extend(c.children.iter());
                }
                Node::For(f) => stack.extend(f.body.iter()),
                Node::If(i) => {
                    for (_, b) in &i.branches {
                        stack.extend(b.iter());
                    }
                    stack.extend(i.else_body.iter().flatten());
                }
                Node::Pick(p) => {
                    for b in &p.branches {
                        stack.extend(b.body.iter());
                    }
                }
                _ => {}
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn inner_ref(&self, r: ElementRef, name: &str) -> Option<Ty> {
        let (_, el) = self.inner_refs(r).into_iter().find(|(k, _)| k == name)?;
        Some(self.element_ty(ElementRef {
            file: r.file,
            node: el.id,
        }))
    }

    /// What element `r` holds as written, for `x.children` on it: the types of the elements
    /// between its tags and of the markup params placed there (`{children}`), through
    /// templates. `None` when that isn't known: a user component (its child in the world is
    /// its root), a `{value}` that isn't a param, nothing at all.
    fn children_type(&self, r: ElementRef) -> Option<Ty> {
        let el = self.elements.get(&r).copied()?;
        let info = self.tables[r.file.0 as usize].elements.get(&r.node)?;
        if matches!(info.target, TagTarget::Component(c) if self.env.comp(c).origin == Origin::User)
        {
            return None;
        }
        let owner = info.owner;
        let tab = &self.tables[r.file.0 as usize];
        let mut types: Vec<Ty> = Vec::new();
        let mut stack: Vec<&'a Node> = el.children.iter().rev().collect();
        while let Some(n) = stack.pop() {
            match n {
                Node::Element(c) if super::text::is_text_element(c) => {}
                Node::Element(c) => types.push(tab.elements.get(&c.id)?.ty.clone()),
                Node::For(f) => stack.extend(f.body.iter()),
                Node::If(i) => {
                    for (_, b) in &i.branches {
                        stack.extend(b.iter());
                    }
                    stack.extend(i.else_body.iter().flatten());
                }
                Node::Pick(p) => {
                    for b in &p.branches {
                        stack.extend(b.body.iter());
                    }
                }
                Node::Expr(x) => match &x.kind {
                    ExprKind::Name(id) => {
                        let p = self.env.comp(owner).param(&id.name)?;
                        types.push(p.ty.slot_elem());
                    }
                    _ => return None,
                },
                Node::Text(_) => {}
            }
        }
        // Every alternative is kept (no joining two components into their kind), so that a
        // member they don't all have is an error.
        let mut alts: Vec<Ty> = Vec::new();
        for t in &types {
            for a in t.alternatives() {
                let Ty::Elem(e) = a else {
                    return None;
                };
                let a = Ty::Elem(ElemTy {
                    el: None,
                    ..e.clone()
                });
                if !alts.contains(&a) {
                    alts.push(a);
                }
            }
        }
        match alts.len() {
            0 => None,
            1 => alts.pop(),
            _ => Some(Ty::Union(alts)),
        }
    }

    // ===================== calls =====================

    pub(super) fn sig_of(&self, f: &FnRef) -> Option<FnSig> {
        match f {
            FnRef::User(c, n) => self.env.comp(*c).fns.get(n).map(|f| f.sig.clone()),
            FnRef::Native(i) => Some(self.env.native_fns[i.0 as usize].sig.clone()),
            FnRef::Unknown => None,
        }
    }

    pub(super) fn fn_name(&self, f: &FnRef) -> String {
        match f {
            FnRef::User(_, n) => n.clone(),
            FnRef::Native(i) => self.env.native_fns[i.0 as usize].name.clone(),
            FnRef::Unknown => "?".into(),
        }
    }

    pub(super) fn show_sig(&self, name: &str, sig: &FnSig) -> String {
        let ps: Vec<String> = sig
            .params
            .iter()
            .map(|p| {
                format!(
                    "{}: {}{}",
                    p.name,
                    self.env.show(&p.ty),
                    if p.has_default { " = ..." } else { "" }
                )
            })
            .collect();
        let ret = match &sig.ret {
            Ty::Unit => String::new(),
            t => format!(" -> {}", self.env.show(t)),
        };
        format!("{name}({}){ret}", ps.join(", "))
    }

    fn call(&mut self, sc: &mut Scope, e: &'a Expr, callee: &'a Expr, args: &'a [ast::Arg]) -> Ty {
        let ct = self.synth_link(sc, callee);
        let f = match ct {
            Ty::Fn(f) => f,
            t => {
                if !t.is_lenient() {
                    let shown = self.env.show(&t);
                    self.error(Diagnostic::error(
                        callee.span,
                        format!("this is a `{shown}`, not a function"),
                    ));
                }
                for a in args {
                    self.check_at(sc, &a.value, None, Pos::Arg);
                }
                return if t.is_lenient() {
                    Ty::Unknown
                } else {
                    Ty::Error
                };
            }
        };
        let Some(sig) = self.sig_of(&f) else {
            for a in args {
                self.check_at(sc, &a.value, None, Pos::Arg);
            }
            return Ty::Unknown;
        };
        let name = self.fn_name(&f);
        let mut filled: Vec<Option<Span>> = vec![None; sig.params.len()];
        // What `place` is given: it gives back that element, in the world.
        let mut placed: Option<Ty> = None;
        let mut arg_params = Vec::new();
        let mut positional = 0usize;
        for a in args {
            let idx = match &a.name {
                None => {
                    let i = positional;
                    positional += 1;
                    if i >= sig.params.len() {
                        self.error(
                            Diagnostic::error(a.span, format!("too many arguments to `{name}`"))
                                .note(format!("it takes {}", self.show_sig(&name, &sig))),
                        );
                        self.check_expr(sc, &a.value, None);
                        continue;
                    }
                    i
                }
                Some(n) => match sig.params.iter().position(|p| p.name == n.name) {
                    Some(i) => i,
                    None => {
                        let mut d = Diagnostic::error(
                            n.span,
                            format!("`{name}` has no param `{}`", n.name),
                        );
                        if let Some(s) = suggest::did_you_mean(
                            &n.name,
                            sig.params.iter().map(|p| p.name.as_str()),
                        ) {
                            d = d.note(s);
                        }
                        self.error(d.note(format!("it takes {}", self.show_sig(&name, &sig))));
                        self.check_expr(sc, &a.value, None);
                        continue;
                    }
                },
            };
            if let Some(prev) = filled[idx] {
                self.error(
                    Diagnostic::error(a.span, format!("`{}` is given twice", sig.params[idx].name))
                        .label(prev, "first given here"),
                );
            }
            filled[idx] = Some(a.span);
            arg_params.push(idx);
            let pt = sig.params[idx].ty.clone();
            let at = self.check_at(sc, &a.value, Some(&pt), Pos::Arg);
            if idx == 0 {
                placed = Some(at);
            }
            if matches!(f, FnRef::Native(_))
                && !super::text::rich_param(&name, &sig.params[idx].name)
            {
                self.plain_only(&a.value, &format!("`{name}`'s `{}`", sig.params[idx].name));
            }
        }
        for (i, p) in sig.params.iter().enumerate() {
            if filled[i].is_none() && !p.has_default {
                self.error(
                    Diagnostic::error(
                        e.span,
                        format!(
                            "`{name}` is missing argument `{}` (`{}`)",
                            p.name,
                            self.env.show(&p.ty)
                        ),
                    )
                    .note(format!("it takes {}", self.show_sig(&name, &sig))),
                );
            }
        }
        // `box.set`/`fill`/`clear` on the build's box in runtime code: the component keeps
        // its own blocks up to date (docs/SCRIPT.md, "`box` at runtime").
        // So does one through `box.at(mark)` (an attachment's box at one of its marks).
        let own_box = |base: &Expr| match &base.kind {
            ExprKind::Call(at, _) => match &at.kind {
                ExprKind::Member(b, m) if m.name == "at" => b.id,
                _ => base.id,
            },
            _ => base.id,
        };
        if let (FnRef::Native(_), ExprKind::Member(base, _)) = (&f, &callee.kind)
            && matches!(name.as_str(), "Box.set" | "Box.fill" | "Box.clear")
            && let Some(NameRef::BuildBox(c)) = self.tab(sc.file).names.get(&own_box(base)).cloned()
            && sc.owner == Some(c)
            && let Some(body) = sc.body.clone()
        {
            self.tab(sc.file).box_writes.insert((c, body));
        }
        if matches!(f, FnRef::Native(_)) && name == "place" {
            self.place_call(sc, e);
            self.tab(sc.file).calls.insert(
                e.id,
                CallInfo {
                    target: f,
                    args: arg_params,
                },
            );
            return match placed {
                Some(t) => with_refs(&t, true),
                None => Ty::Error,
            };
        }
        // Calls between members, for what a `when` block reaches.
        if let (FnRef::User(to, n), Some(c), Some(body)) = (&f, sc.owner, sc.body.clone()) {
            self.tab(sc.file)
                .member_calls
                .insert(((c, body), (*to, super::Body::Fn(n.clone()))));
        }
        self.tab(sc.file).calls.insert(
            e.id,
            CallInfo {
                target: f,
                args: arg_params,
            },
        );
        // What was checked before the call and is read after it, in the same expression.
        if self.call_effect(sc.file, e) {
            self.end_checks(sc, Some(e.span), false);
        }
        sig.ret
    }

    /// `place(...)` asks for a placement when the map is compiled: only a `build` may.
    fn place_call(&mut self, sc: &Scope, e: &Expr) {
        if sc.body == Some(super::Body::Fn("build".into())) {
            return;
        }
        self.error(
            Diagnostic::error(e.span, "`place` is only for a `build`").note(
                "it places things when the map is compiled: call it in `fn build(box: Box)`, or in `fn build(box: Box, ground: Ground)` to see the ground first; in markup, write the element where it goes",
            ),
        );
    }

    // ===================== element values =====================

    fn element_value(&mut self, sc: &mut Scope, el: &'a ast::Element, hint: Option<&Ty>) -> Ty {
        // In a style or a property's default nobody writes it: it has no names of its own (no `ref`,
        // `id` or handlers), so a built-in element that has none either stands for its writer.
        let owner = sc.owner.or_else(|| self.env.native_comp("record"));
        let Some(owner) = owner else {
            return Ty::Error;
        };
        if super::text::is_text_element(el) {
            self.check_text_element(sc, el);
            return Ty::Text;
        }
        let errors_before = self.diags.iter().filter(|d| d.is_error()).count();
        // What a `build` writes is placed when the map is compiled, like an element value in
        // markup: it may have an `id`.
        let build = sc.body == Some(super::Body::Fn("build".into()));
        let was = std::mem::replace(&mut self.in_build, build);
        let t = self.resolve_element(owner, sc.file, el, hint, Some(sc.in_markup || build));
        self.in_build = was;
        let mismatch = hint.is_some_and(|h| !self.env.fits(&t, h));
        self.check_element(sc, el);
        if mismatch && self.diags.iter().filter(|d| d.is_error()).count() > errors_before {
            return Ty::Error; // already reported by resolve_element
        }
        t
    }
}

/// The import path from the file `from` to the file `to` (both as loaded): `../lib/quests.rml`.
pub(super) fn relative_import(from: &std::path::Path, to: &std::path::Path) -> String {
    use std::path::Component;
    let dir: Vec<Component> = from
        .parent()
        .map(|p| p.components().collect())
        .unwrap_or_default();
    let to: Vec<Component> = to.components().collect();
    let common = dir.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_string(); dir.len() - common];
    parts.extend(
        to[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

/// Whether `t` accepts an `ItemType` (alone, optional, or in a union).
fn expects_item(t: &Ty) -> bool {
    t.alternatives()
        .iter()
        .any(|a| matches!(a, Ty::Id(RegistryKind::Item)))
}

/// The `in_static` of a scope for member `m`: how it is written and where its `static` is.
fn static_ctx(m: &Member, what: &str) -> Option<(String, Span)> {
    m.static_kw().map(|kw| (what.to_string(), kw))
}

/// The element a value is, when it is one: an element type, or a union of them that are all
/// one component's element (a group-rooted `<hall>`: `Area | Prop | Entity`), whose members
/// it has.
pub(super) fn one_element(t: &Ty) -> Option<ElemTy> {
    match t {
        Ty::Elem(e) => Some(e.clone()),
        Ty::Union(ts) => {
            let first = match ts.first()? {
                Ty::Elem(e) => e.clone(),
                _ => return None,
            };
            let same = first.comp.is_some()
                && ts
                    .iter()
                    .all(|t| matches!(t, Ty::Elem(e) if e.comp == first.comp && e.el == first.el));
            same.then_some(first)
        }
        _ => None,
    }
}
