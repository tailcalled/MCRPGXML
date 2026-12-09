//! Styled text: the `<text>` element (LANGUAGE.md §3, "Text"; `crate::syntax::rich`).
//!
//! `<text>` is a value of type `text`, written wherever text goes: as an expression
//! (`party.say(<text><gold>"[Q] "</gold>{title}</text>)`), as an attribute value, or as the
//! text child of an element (`<step><text>...</text></step>`). Inside it: quoted strings
//! (which may interpolate), `{...}` values that print, and style elements, which nest: a
//! colour, `<b>`/`<i>`/`<u>`/`<s>`, `<hover text={...}>` and `<click run|url|copy|suggest=
//! "...">`, and `{% if %}`/`{% for %}`/`{% pick %}` blocks around any of these (decided when
//! the map is compiled). No other elements. A hover text may show runtime values (it is a
//! full text component); a click's value is a plain string, so a runtime value in it may only
//! be a word (`bool`, enum: one command per case), never a number. Where Minecraft needs a bare
//! string (a command, a book's title, a placement...), a `<text>` written there is an error
//! ([`Checker::plain_only`]); natives that show text to players take it ([`rich_param`]).

use super::Checker;
use super::expr::Scope;
use super::types::*;
use crate::syntax::ast::{self, AttrValue, Expr, ExprKind, Node};
use crate::syntax::diag::Diagnostic;
use crate::syntax::rich::{self, CLICKS};
use crate::syntax::source::FileId;

pub use crate::syntax::rich::is_text_element;

/// The `<text>` element an expression is, if it is one (through parentheses).
pub fn text_element(e: &Expr) -> Option<&ast::Element> {
    match &e.kind {
        ExprKind::Element(el) if is_text_element(el) => Some(el),
        ExprKind::Paren(x) => text_element(x),
        _ => None,
    }
}

/// Whether the native `owner`'s param `param` shows text to players and so takes styled text
/// (item and entity names, signs, chat, titles, the action bar). Every other
/// native text param is a bare string in the game.
pub fn rich_param(owner: &str, param: &str) -> bool {
    matches!(
        (owner, param),
        ("item" | "entity", "name")
            | ("entity", "text")
            | ("building", "sign")
            | ("Box.sign", "text")
            | (
                "Party.say" | "Party.title" | "Player.actionbar" | "Player.tell",
                _
            )
            | ("Entity.show_name", "name")
    )
}

impl<'a> Checker<'a> {
    /// A `<text>` element: no attributes; its content.
    pub(super) fn check_text_element(&mut self, sc: &mut Scope, el: &'a ast::Element) {
        if let Some(a) = el.attrs.first() {
            self.error(
                Diagnostic::error(a.span, "`<text>` takes no attributes")
                    .note(format!("style its parts with {}", rich::style_list())),
            );
        }
        self.check_text_content(sc, &el.children);
    }

    fn check_text_content(&mut self, sc: &mut Scope, nodes: &'a [Node]) {
        for n in nodes {
            match n {
                Node::Text(s) => self.check_interpolations(sc, s),
                Node::Expr(e) => self.check_printable(sc, e),
                Node::Element(c) if is_text_element(c) => self.check_text_element(sc, c),
                Node::Element(c) => {
                    let tag = c.name.text();
                    if !rich::is_style(&tag) {
                        self.error(
                            Diagnostic::error(c.name.span, format!("`<{tag}>` can't be inside `<text>`"))
                                .note(format!(
                                    "inside `<text>`: quoted strings, `{{...}}` values and style elements: {}",
                                    rich::style_list()
                                )),
                        );
                        continue;
                    }
                    self.check_style_attrs(sc, c, &tag);
                    self.check_text_content(sc, &c.children);
                }
                Node::For(f) => {
                    let it = self.loop_list(sc, f.ty.as_ref(), &f.iter);
                    self.for_at_runtime(sc, &f.iter);
                    let var_ty = match it {
                        Ty::Range => Ty::Int,
                        Ty::List(t) => *t,
                        t if t.is_lenient() => Ty::Unknown,
                        t => {
                            let shown = self.env.show(&t);
                            self.error(
                                Diagnostic::error(
                                    f.iter.span,
                                    format!(
                                        "`{{% for %}}` needs a range or a list, found `{shown}`"
                                    ),
                                )
                                .note("e.g. `{% for i in 0..3 %}` or `{% for s in children %}`"),
                            );
                            Ty::Error
                        }
                    };
                    sc.push();
                    sc.define(&f.var.name, var_ty, false);
                    self.check_text_content(sc, &f.body);
                    sc.pop();
                }
                Node::If(i) => {
                    for (cond, body) in &i.branches {
                        self.check_expr(sc, cond, Some(&Ty::Bool));
                        // In text written into the world once (an item's name...), a
                        // runtime condition can't follow the state.
                        if let Some((super::places::Sink::Fixed(f), what)) = self.text_place.clone()
                            && let Some(reads) = self.runtime_read(sc, cond)
                        {
                            self.error(super::places::fixed(f, &what, cond.span, &reads));
                        }
                        if self
                            .text_place
                            .as_ref()
                            .is_some_and(|(s, _)| s.is_watched())
                        {
                            self.watched_value(sc, cond);
                        }
                        self.check_text_content(sc, body);
                    }
                    if let Some(b) = &i.else_body {
                        self.check_text_content(sc, b);
                    }
                }
                Node::Pick(p) => {
                    for b in &p.branches {
                        self.check_text_content(sc, &b.body);
                    }
                }
            }
        }
    }

    /// The attributes of a style element: `<hover text={...}>` (text, styled or not), `<click
    /// run|url|copy|suggest="...">` (exactly one, a bare string), the others none.
    fn check_style_attrs(&mut self, sc: &mut Scope, c: &'a ast::Element, tag: &str) {
        let wants: &[&str] = match tag {
            "hover" => &["text"],
            "click" => &CLICKS,
            _ => &[],
        };
        let mut seen = 0;
        for a in &c.attrs {
            let name = a.name.text();
            if !wants.contains(&name.as_str()) {
                let allowed = match tag {
                    "hover" => "`<hover>` takes `text={...}`: what shows when the pointer is over it".to_string(),
                    "click" => "`<click>` takes one of `run`, `url`, `copy`, `suggest`: `<click url=\"https://...\">`".to_string(),
                    _ => format!("`<{tag}>` takes no attributes"),
                };
                self.error(
                    Diagnostic::error(
                        a.name.span,
                        format!("unknown attribute `{name}` on `<{tag}>`"),
                    )
                    .note(allowed),
                );
                continue;
            }
            seen += 1;
            match &a.value {
                AttrValue::Str(s) => {
                    self.check_interpolations(sc, s);
                    if tag == "click" {
                        for p in &s.parts {
                            if let ast::StrPart::Expr(x) = p {
                                self.click_number(sc, x, &name);
                            }
                        }
                    }
                }
                AttrValue::Expr(e) => {
                    self.check_expr(sc, e, Some(&Ty::Text));
                    if tag == "click" {
                        self.plain_only(e, &format!("`<click {name}=...>`"));
                        match &e.kind {
                            ExprKind::Str(s) => {
                                for p in &s.parts {
                                    if let ast::StrPart::Expr(x) = p {
                                        self.click_number(sc, x, &name);
                                    }
                                }
                            }
                            _ => self.click_number(sc, e, &name),
                        }
                    }
                }
                AttrValue::Flag => self.error(Diagnostic::error(
                    a.span,
                    format!("`{name}` needs a value: `{name}=\"...\"`"),
                )),
            }
        }
        if !wants.is_empty() && seen == 0 {
            let what = if tag == "hover" {
                "`<hover>` needs `text={...}`: what shows when the pointer is over it"
            } else {
                "`<click>` needs one of `run`, `url`, `copy`, `suggest`: `<click run=\"/trigger x\">`"
            };
            self.error(Diagnostic::error(c.name.span, what.to_string()));
        } else if tag == "click" && seen > 1 {
            self.error(Diagnostic::error(
                c.name.span,
                "`<click>` does one thing: write one of `run`, `url`, `copy`, `suggest`"
                    .to_string(),
            ));
        }
    }

    /// A number in a click action that may change at runtime: an error. A click's command is
    /// a plain string in the game (no score components), so a runtime value in it is shown by
    /// one command per value; a `bool` or an enum has a few, a number too many.
    fn click_number(&mut self, sc: &Scope, x: &Expr, attr: &str) {
        let ty = self.tables[sc.file.0 as usize]
            .expr_types
            .get(&x.id)
            .cloned();
        if !matches!(ty, Some(Ty::Int | Ty::Real)) {
            return;
        }
        if let Some(what) = self.runtime_read(sc, x) {
            self.error(
                Diagnostic::error(x.span, format!("`<click {attr}=...>` can't hold a number that changes at runtime: this reads {what}"))
                    .note("a click's command is a plain string in the game (it can't show a score), so a value that changes is written out once per possible value; a `bool` or an enum works, a number has too many")
                    .note("pass a `bool` or an enum, or a number known when the map is compiled (a param)"),
            );
        }
    }

    /// The first thing `e` reads that is only known at runtime (state, a `let` member, a
    /// built-in value, a function's call or, inside a function, a local), as words.
    pub(super) fn runtime_read(&self, sc: &Scope, e: &Expr) -> Option<String> {
        self.runtime_read_in(sc.file, sc.ret.is_some(), e)
    }

    /// [`Self::runtime_read`]; `locals`: whether a local counts (inside a function, a
    /// variable may hold anything; in markup, locals are template loop variables).
    pub(super) fn runtime_read_in(&self, file: FileId, locals: bool, e: &Expr) -> Option<String> {
        let names = &self.tables[file.0 as usize].names;
        let rec = |x: &Expr| self.runtime_read_in(file, locals, x);
        match &e.kind {
            ExprKind::Name(n) => match names.get(&e.id) {
                Some(super::NameRef::State(..)) => Some(format!("the state `{}`", n.name)),
                Some(super::NameRef::Let(..)) => Some(format!("the `let` `{}`", n.name)),
                Some(super::NameRef::Native(_)) => Some(format!("`{}`", n.name)),
                Some(super::NameRef::Local) if locals => Some(format!("the variable `{}`", n.name)),
                _ => None,
            },
            ExprKind::Member(b, m) => match names.get(&e.id) {
                Some(
                    super::NameRef::State(..) | super::NameRef::Let(..) | super::NameRef::Native(_),
                ) => Some(format!("`.{}`", m.name)),
                _ => rec(b),
            },
            ExprKind::Call(..) => Some("a call".to_string()),
            ExprKind::Paren(x) | ExprKind::Opt(x) | ExprKind::Unary(_, x) => rec(x),
            ExprKind::Binary(_, a, b) => rec(a).or_else(|| rec(b)),
            ExprKind::If(c, a, b) => rec(c).or_else(|| rec(a)).or_else(|| rec(b)),
            ExprKind::Choice(xs) => xs.iter().find_map(rec),
            ExprKind::Range { lo, hi, .. } => rec(lo).or_else(|| rec(hi)),
            _ => None,
        }
    }

    /// A `{% for %}` over `iter` that reads runtime state: an error (it is unrolled when
    /// the map is compiled, in markup and in `<text>` alike).
    pub(super) fn for_at_runtime(&mut self, sc: &Scope, iter: &Expr) {
        if let Some(what) = self.runtime_read_in(sc.file, false, iter) {
            self.error(
                Diagnostic::error(iter.span, format!("`{{% for %}}` is unrolled when the map is compiled, but this reads {what}, which changes at runtime"))
                    .note("make the count a param or a random range (`0..3~5`); to show a runtime value, write `{value}`; to show or hide something, use `{% if %}`"),
            );
        }
    }

    /// An `{% if %}` in markup whose condition reads runtime state: an error where what it
    /// chooses is written once (an item, a trade...; super::places). Among an entity's
    /// children it depends on what is in it: returns what it reads, and each element in its
    /// cases is judged by its own sink.
    pub(super) fn reactive_if_here(&mut self, sc: &Scope, cond: &Expr) -> Option<String> {
        let (ctx, tag) = self.places.last().cloned()?;
        let reads = self.runtime_read(sc, cond)?;
        if ctx == super::places::Ctx::Entity {
            return Some(reads);
        }
        if let super::places::Sink::Fixed(f) = ctx.content() {
            self.error(super::places::fixed(
                f,
                &format!("`<{tag}>`"),
                cond.span,
                &reads,
            ));
        }
        None
    }

    /// A `<text>` element written where the game needs a bare string: an error saying so.
    pub(super) fn plain_only(&mut self, e: &Expr, what: &str) {
        if let Some(el) = text_element(e) {
            self.error(
                Diagnostic::error(el.span, format!("{what} takes plain text, not styled text"))
                    .note("the game shows it unstyled (or it isn't shown at all): write a string, `\"...\"`"),
            );
        }
    }
}
