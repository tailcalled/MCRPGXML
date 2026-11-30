//! Styled text: the `<text>` element (LANGUAGE.md §3, "Text"; `crate::syntax::rich`).
//!
//! `<text>` is a value of type `text`, written wherever text goes: as an expression
//! (`party.say(<text><gold>"[Q] "</gold>{title}</text>)`), as an attribute value, or as the
//! text child of an element (`<step><text>...</text></step>`). Inside it: quoted strings
//! (which may interpolate), `{...}` values that print, and style elements, which nest: a
//! colour, `<b>`/`<i>`/`<u>`/`<s>`, `<hover text={...}>` and `<click run|url|copy|suggest=
//! "...">`. Nothing else (no other elements, no `{% %}` blocks). Where Minecraft needs a bare
//! string (a command, a book's title, a placement...), a `<text>` written there is an error
//! ([`Checker::plain_only`]); natives that show text to players take it ([`rich_param`]).

use super::Checker;
use super::expr::Scope;
use super::types::*;
use crate::syntax::ast::{self, AttrValue, Expr, ExprKind, Node};
use crate::syntax::diag::Diagnostic;
use crate::syntax::rich::{self, CLICKS};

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
                Node::For(_) | Node::If(_) | Node::Pick(_) => {
                    self.error(
                        Diagnostic::error(n.span(), "`{% %}` blocks can't be inside `<text>`")
                            .note("choose the text in code (`if`, or `a | b` for a random line), or pass it in a param"),
                    );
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
                AttrValue::Str(s) => self.check_interpolations(sc, s),
                AttrValue::Expr(e) => {
                    self.check_expr(sc, e, Some(&Ty::Text));
                    if tag == "click" {
                        self.plain_only(e, &format!("`<click {name}=...>`"));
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
