//! Expressions: a Pratt parser. Precedence, loosest first (see docs/GRAMMAR.md):
//!
//! | level | operators | assoc |
//! |---|---|---|
//! | 1 | `\|` (random choice) | flattened into one list |
//! | 2 | `..` `..=` | none |
//! | 3 | `\|\|` | left |
//! | 4 | `&&` | left |
//! | 5 | `==` `!=` `<` `<=` `>` `>=`, `is T` | none |
//! | 6 | `??` (fallback) | right |
//! | 7 | `+` `-` | left |
//! | 8 | `*` `/` `%` | left |
//! | 9 | `~` (random range) | none |
//! | 10 | prefix `!` `-` | |
//! | 11 | postfix `.name`, `(args)`, `?` | |

use super::super::ast::*;
use super::super::diag::Diagnostic;
use super::super::lexer::{Punct, Tok};
use super::{PResult, Parser, Reported};

const CHOICE: u8 = 1;
const RANGE: u8 = 2;
const OR: u8 = 3;
const AND: u8 = 4;
const CMP: u8 = 5;
const COALESCE: u8 = 6;
const ADD: u8 = 7;
const MUL: u8 = 8;
const RANDOM: u8 = 9;

enum Infix {
    Choice,
    Range(bool),
    Bin(BinOp),
}

/// The infix operator a token starts, with its level.
fn infix(tok: &Tok) -> Option<(Infix, u8)> {
    use Punct::*;
    let Tok::P(p) = tok else { return None };
    Some(match p {
        Pipe => (Infix::Choice, CHOICE),
        DotDot => (Infix::Range(false), RANGE),
        DotDotEq => (Infix::Range(true), RANGE),
        OrOr => (Infix::Bin(BinOp::Or), OR),
        AndAnd => (Infix::Bin(BinOp::And), AND),
        EqEq => (Infix::Bin(BinOp::Eq), CMP),
        Ne => (Infix::Bin(BinOp::Ne), CMP),
        Lt => (Infix::Bin(BinOp::Lt), CMP),
        Le => (Infix::Bin(BinOp::Le), CMP),
        Gt => (Infix::Bin(BinOp::Gt), CMP),
        Ge => (Infix::Bin(BinOp::Ge), CMP),
        Plus => (Infix::Bin(BinOp::Add), ADD),
        Minus => (Infix::Bin(BinOp::Sub), ADD),
        Star => (Infix::Bin(BinOp::Mul), MUL),
        Slash => (Infix::Bin(BinOp::Div), MUL),
        Percent => (Infix::Bin(BinOp::Rem), MUL),
        Tilde => (Infix::Bin(BinOp::Random), RANDOM),
        QuestionQuestion => (Infix::Bin(BinOp::Coalesce), COALESCE),
        _ => return None,
    })
}

/// Levels whose operators don't chain (`a..b..c`, `a < b < c`, `1~2~3` are errors).
fn non_assoc(level: u8) -> bool {
    matches!(level, RANGE | CMP | RANDOM)
}

const EXPR_HELP: &str = "an expression is a number, string, duration (`2s`), size (`7x7`), name, `#id`, `[list]`, `(expr)`, `if c { a } else { b }`, or an element like `<x/>`";

impl Parser<'_, '_> {
    pub(crate) fn expr(&mut self) -> PResult<Expr> {
        self.expr_bp(CHOICE)
    }

    /// Parses an expression whose operators are all at `min` or tighter.
    fn expr_bp(&mut self, min: u8) -> PResult<Expr> {
        let mut lhs = self.unary()?;
        // `x is T`: at the level of comparisons, and like them not chained.
        if CMP >= min && self.at_word("is") {
            self.bump();
            let ty = self.ty()?;
            let span = lhs.span.to(ty.span);
            lhs = Expr {
                id: self.id(),
                kind: ExprKind::Is(Box::new(lhs), ty),
                span,
            };
            if let Some((_, CMP)) = infix(self.peek()) {
                self.error(
                    Diagnostic::error(self.span(), "comparisons can't be chained")
                        .note("add parentheses, or combine conditions with `&&`"),
                );
                return Err(Reported);
            }
        }
        while let Some((op, level)) = infix(self.peek()) {
            if level < min {
                break;
            }
            let op_span = self.bump().span;
            match op {
                Infix::Choice => {
                    let mut alts = vec![lhs];
                    loop {
                        alts.push(self.expr_bp(CHOICE + 1)?);
                        if !self.eat(Punct::Pipe) {
                            break;
                        }
                    }
                    let span = alts[0].span.to(alts[alts.len() - 1].span);
                    lhs = Expr {
                        id: self.id(),
                        kind: ExprKind::Choice(alts),
                        span,
                    };
                }
                Infix::Range(inclusive) => {
                    let hi = self.expr_bp(level + 1)?;
                    let span = lhs.span.to(hi.span);
                    lhs = Expr {
                        id: self.id(),
                        kind: ExprKind::Range {
                            lo: Box::new(lhs),
                            hi: Box::new(hi),
                            inclusive,
                        },
                        span,
                    };
                }
                Infix::Bin(op) => {
                    // `??` groups to the right: `a ?? b ?? c` is `a ?? (b ?? c)`.
                    let next = if level == COALESCE { level } else { level + 1 };
                    let rhs = self.expr_bp(next)?;
                    let span = lhs.span.to(rhs.span);
                    lhs = Expr {
                        id: self.id(),
                        kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
                        span,
                    };
                }
            }
            if non_assoc(level)
                && let Some((_, next)) = infix(self.peek())
                && next == level
            {
                let what = match level {
                    RANGE => "ranges",
                    CMP => "comparisons",
                    _ => "`~` ranges",
                };
                self.error(
                    Diagnostic::error(self.span(), format!("{what} can't be chained"))
                        .label(op_span, "the previous operator")
                        .note("add parentheses, or combine comparisons with `&&`"),
                );
                return Err(Reported);
            }
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> PResult<Expr> {
        let op = match self.peek() {
            Tok::P(Punct::Bang) => UnOp::Not,
            Tok::P(Punct::Minus) => UnOp::Neg,
            _ => return self.postfix(),
        };
        let start = self.bump().span;
        let operand = self.unary()?;
        let span = start.to(operand.span);
        Ok(Expr {
            id: self.id(),
            kind: ExprKind::Unary(op, Box::new(operand)),
            span,
        })
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        loop {
            if self.at(Punct::Dot) {
                self.bump();
                let name = self.field_ident("a member name after `.`")?;
                let span = e.span.to(name.span);
                e = Expr {
                    id: self.id(),
                    kind: ExprKind::Member(Box::new(e), name),
                    span,
                };
            } else if self.at(Punct::Question) {
                // `x?`: only meaningful before `.` or as a call argument; the checker says so
                // anywhere else.
                let q = self.bump().span;
                let span = e.span.to(q);
                e = Expr {
                    id: self.id(),
                    kind: ExprKind::Opt(Box::new(e)),
                    span,
                };
            } else if self.at(Punct::LParen) {
                let args = self.call_args()?;
                let span = e.span.to(self.prev_span());
                e = Expr {
                    id: self.id(),
                    kind: ExprKind::Call(Box::new(e), args),
                    span,
                };
            } else {
                return Ok(e);
            }
        }
    }

    /// `( [arg {, arg} [,]] )`: positional arguments, then named ones (`volume: 6.0`).
    pub(crate) fn call_args(&mut self) -> PResult<Vec<Arg>> {
        self.expect(Punct::LParen, "to start the arguments")?;
        let mut args: Vec<Arg> = Vec::new();
        loop {
            if self.eat(Punct::RParen) {
                return Ok(args);
            }
            let named = self.is_ident_at(0) && self.at_p(1, Punct::Colon);
            let arg = if named {
                let name = self.ident("an argument name")?;
                self.bump(); // `:`
                let value = self.expr()?;
                Arg {
                    span: name.span.to(value.span),
                    name: Some(name),
                    value,
                }
            } else {
                let value = self.expr()?;
                if let Some(prev) = args.iter().rev().find(|a| a.name.is_some()) {
                    let prev_name = prev
                        .name
                        .as_ref()
                        .map(|n| n.name.clone())
                        .unwrap_or_default();
                    let prev_span = prev.span;
                    self.error(
                        Diagnostic::error(
                            value.span,
                            "positional argument after a named one",
                        )
                        .label(prev_span, format!("named argument `{prev_name}` comes first"))
                        .note("write positional arguments first, then named ones (`f(a, b, name: c)`)"),
                    );
                }
                Arg {
                    span: value.span,
                    name: None,
                    value,
                }
            };
            args.push(arg);
            if !self.eat(Punct::Comma) && !self.at(Punct::RParen) {
                return Err(self.expected("`,` or `)` in the argument list"));
            }
        }
    }

    fn primary(&mut self) -> PResult<Expr> {
        let tok = self.token(0);
        let span = tok.span;
        let kind = match &tok.tok {
            Tok::Int(n) => {
                self.bump();
                ExprKind::Int(*n)
            }
            Tok::Real(r) => {
                self.bump();
                ExprKind::Real(r.clone())
            }
            Tok::Duration(d) => {
                self.bump();
                ExprKind::Duration(d.clone())
            }
            Tok::Size(w, d) => {
                self.bump();
                ExprKind::Size(*w, *d)
            }
            Tok::Str(s) => {
                self.bump();
                ExprKind::Str(self.str_lit(s, span))
            }
            Tok::HashId(name) => {
                self.bump();
                ExprKind::Id(Ident {
                    name: name.clone(),
                    span,
                })
            }
            Tok::Ident(w) => match w.as_str() {
                "true" | "false" => {
                    self.bump();
                    ExprKind::Bool(w == "true")
                }
                "none" => {
                    self.bump();
                    ExprKind::None
                }
                "if" => return self.if_expr(),
                _ => return self.name_expr(),
            },
            Tok::P(Punct::LParen) => {
                self.bump();
                let inner = self.expr()?;
                let end = self.expect(Punct::RParen, "to close the parenthesis")?;
                return Ok(Expr {
                    id: self.id(),
                    kind: ExprKind::Paren(Box::new(inner)),
                    span: span.to(end),
                });
            }
            Tok::P(Punct::LBracket) => {
                self.bump();
                let mut items = Vec::new();
                while !self.at(Punct::RBracket) {
                    items.push(self.expr()?);
                    if !self.eat(Punct::Comma) && !self.at(Punct::RBracket) {
                        return Err(self.expected("`,` or `]` in the list"));
                    }
                }
                let end = self.bump().span;
                return Ok(Expr {
                    id: self.id(),
                    kind: ExprKind::List(items),
                    span: span.to(end),
                });
            }
            Tok::P(Punct::Lt) => {
                let el = self.element()?;
                return Ok(Expr {
                    id: self.id(),
                    span: el.span,
                    kind: ExprKind::Element(Box::new(el)),
                });
            }
            Tok::Error => {
                self.bump();
                return Err(Reported);
            }
            _ => return Err(self.expected_with("an expression", &[EXPR_HELP])),
        };
        let span = span.to(self.prev_span());
        Ok(Expr {
            id: self.id(),
            kind,
            span,
        })
    }

    /// A bare name. Named arguments and dialogue lines (`volume: 6.0`, `mira: "..."`) are
    /// recognised before getting here, so a name followed by a touching `:` and another name
    /// (`lamp:hollowmere`) is the old qualified-name syntax: report it and read it as
    /// `lamp.hollowmere`, which is what it means now.
    fn name_expr(&mut self) -> PResult<Expr> {
        let first = self.ident("a name")?;
        let mut e = Expr {
            id: self.id(),
            span: first.span,
            kind: ExprKind::Name(first),
        };
        if self.at(Punct::Colon)
            && self.is_ident_at(1)
            && !self.token(0).space_before
            && self.adjacent(0)
        {
            self.bump();
            let member = self.ident("a name")?;
            let ExprKind::Name(alias) = &e.kind else {
                unreachable!()
            };
            let (alias, span) = (alias.name.clone(), e.span.to(member.span));
            self.error(
                Diagnostic::error(span, format!("`{alias}:{}` uses `:` in an expression", member.name))
                    .note(format!(
                        "import aliases use a dot: `{alias}.{}`; a colon only marks a Minecraft registry in a tag name (`<item:armor_stand/>`)",
                        member.name
                    )),
            );
            e = Expr {
                id: self.id(),
                kind: ExprKind::Member(Box::new(e), member),
                span,
            };
        }
        Ok(e)
    }

    /// `if c { a } else { b }`, with `else if` chains.
    fn if_expr(&mut self) -> PResult<Expr> {
        let start = self.bump().span;
        let cond = self.expr()?;
        let then = self.braced_expr("after the `if` condition")?;
        if !self.at_word("else") {
            self.error(
                Diagnostic::error(
                    self.span(),
                    format!("expected `else`, found {}", self.found()),
                )
                .label(start, "this `if` is used as a value")
                .note("an `if` used as a value needs both branches: `if c { a } else { b }`"),
            );
            return Err(Reported);
        }
        self.bump();
        let other = if self.at_word("if") {
            self.if_expr()?
        } else {
            self.braced_expr("after `else`")?
        };
        let span = start.to(other.span);
        Ok(Expr {
            id: self.id(),
            kind: ExprKind::If(Box::new(cond), Box::new(then), Box::new(other)),
            span,
        })
    }

    fn braced_expr(&mut self, context: &str) -> PResult<Expr> {
        self.expect(Punct::LBrace, context)?;
        let e = self.expr()?;
        self.expect(
            Punct::RBrace,
            "to close the branch (a value branch holds one expression)",
        )?;
        Ok(e)
    }
}
