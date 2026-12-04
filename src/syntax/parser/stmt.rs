//! Statements and blocks: `let`, assignment, `if`, `for`, `while`, `return`, `wait`, `fork`,
//! `parallel`, `cutscene`, `emit`, dialogue lines (`speaker: "line";`), `choose`, and
//! expression statements.
//!
//! Statement keywords are recognised only at the start of a statement, and `parallel`,
//! `cutscene` and `choose` only when a `{` follows, so they stay usable as names elsewhere.

use super::super::ast::*;
use super::super::diag::Diagnostic;
use super::super::lexer::{Punct, Tok};
use super::super::source::Span;
use super::{PResult, Parser, Reported};

impl Parser<'_, '_> {
    /// `{ stmt* }`
    pub(crate) fn block(&mut self, what: &str) -> PResult<Block> {
        let open = self.expect(Punct::LBrace, &format!("to start {what}"))?;
        let stmts = self.stmts_until_close(open, "block")?;
        Ok(Block {
            stmts,
            span: open.to(self.prev_span()),
        })
    }

    /// Statements up to and including the `}` matching `open`. A missing `}` is reported (and
    /// the statements kept) when the next member or declaration starts or the file ends.
    pub(crate) fn stmts_until_close(&mut self, open: Span, what: &str) -> PResult<Vec<Stmt>> {
        let mut stmts = Vec::new();
        loop {
            if self.eat(Punct::RBrace) {
                return Ok(stmts);
            }
            if self.at_eof() || self.at_member_start_in_block() || self.at_item_start() {
                self.error(
                    Diagnostic::error(
                        self.span(),
                        format!("expected `}}` to close the {what}, found {}", self.found()),
                    )
                    .label(open, format!("the {what} starts here")),
                );
                return Ok(stmts);
            }
            if self.eat(Punct::Semi) {
                continue; // an empty statement
            }
            let before = self.pos;
            match self.stmt(true) {
                Ok(s) => stmts.push(s),
                Err(Reported) => {
                    let span = self.span();
                    self.recover_stmt();
                    stmts.push(Stmt {
                        id: self.id(),
                        kind: StmtKind::Error,
                        span,
                    });
                }
            }
            if self.pos == before {
                self.bump();
            }
        }
    }

    /// Skips past the next `;` at this nesting level, or up to a closing `}`.
    fn recover_stmt(&mut self) {
        self.skip_until(|p| p.at(Punct::Semi) || p.at_member_start_in_block() || p.at_item_start());
        self.eat(Punct::Semi);
    }

    /// Ends a simple statement: requires `;`, or (inside `choose`) allows leaving it out.
    fn end_stmt(&mut self, require_semi: bool) -> PResult<()> {
        if self.eat(Punct::Semi) || !require_semi {
            return Ok(());
        }
        let prev = self.prev_span();
        let mut d = Diagnostic::error(
            self.span(),
            format!("expected `;` after the statement, found {}", self.found()),
        );
        if self.token(0).span.start > prev.end {
            d = d.label(prev, "the statement ends here");
        }
        self.error(d);
        // The usual case is a forgotten `;` at the end of a line: carry on as if it were there,
        // so the next statement is still checked.
        if self.token(0).line_break_before || self.at(Punct::RBrace) {
            Ok(())
        } else {
            Err(Reported)
        }
    }

    fn mk(&mut self, kind: StmtKind, start: Span) -> Stmt {
        Stmt {
            id: self.id(),
            kind,
            span: start.to(self.prev_span()),
        }
    }

    pub(crate) fn stmt(&mut self, require_semi: bool) -> PResult<Stmt> {
        let start = self.span();
        let word = match self.peek() {
            Tok::Ident(w) => Some(w.as_str()),
            _ => None,
        };
        match word {
            Some("let") => {
                self.bump();
                let name = self.ident("a name after `let`")?;
                let ty = if self.eat(Punct::Colon) {
                    Some(self.ty()?)
                } else {
                    None
                };
                if !self.at(Punct::Eq) {
                    return Err(self.expected_with(
                        "`=` and a value",
                        &["written `let name = value;` or `let name: Type = value;`"],
                    ));
                }
                self.bump();
                let value = self.expr()?;
                self.end_stmt(require_semi)?;
                return Ok(self.mk(StmtKind::Let { name, ty, value }, start));
            }
            Some("if") => return self.if_stmt(),
            Some("for") => {
                self.bump();
                let (var, ty) = self.loop_var("a loop variable after `for`")?;
                let iter = self.expr()?;
                let body = self.block("the loop body")?;
                let kind = StmtKind::For {
                    var,
                    ty,
                    iter,
                    body,
                };
                return Ok(self.mk(kind, start));
            }
            Some("while") => {
                self.bump();
                let cond = self.expr()?;
                let body = self.block("the loop body")?;
                return Ok(self.mk(StmtKind::While { cond, body }, start));
            }
            Some("return") => {
                self.bump();
                let value = if self.at(Punct::Semi) || self.at(Punct::RBrace) {
                    None
                } else {
                    Some(self.expr()?)
                };
                self.end_stmt(require_semi)?;
                return Ok(self.mk(StmtKind::Return(value), start));
            }
            Some("wait") => {
                self.bump();
                let until = self.at_word("until");
                if until {
                    self.bump();
                }
                let e = self.expr()?;
                self.end_stmt(require_semi)?;
                let kind = if until {
                    StmtKind::WaitUntil(e)
                } else {
                    StmtKind::Wait(e)
                };
                return Ok(self.mk(kind, start));
            }
            Some("fork") => {
                self.bump();
                let e = self.expr()?;
                if !matches!(e.kind, ExprKind::Call(..)) {
                    self.error(
                        Diagnostic::error(e.span, "`fork` needs a function call")
                            .note("written `fork f(args);`: it starts `f` without waiting for it"),
                    );
                }
                self.end_stmt(require_semi)?;
                return Ok(self.mk(StmtKind::Fork(e), start));
            }
            Some("parallel") => {
                self.bump();
                let b = self.block("the `parallel` block")?;
                return Ok(self.mk(StmtKind::Parallel(b), start));
            }
            Some("cutscene") => {
                self.bump();
                let b = self.block("the `cutscene` block")?;
                return Ok(self.mk(StmtKind::Cutscene(b), start));
            }
            Some("choose") => {
                self.bump();
                return self.choose(start);
            }
            Some("emit") => {
                self.bump();
                let event = self.ident("an event name after `emit`")?;
                let args = if self.at(Punct::LParen) {
                    Some(self.call_args()?)
                } else {
                    None
                };
                self.end_stmt(require_semi)?;
                return Ok(self.mk(StmtKind::Emit { event, args }, start));
            }
            _ => {}
        }

        // Dialogue line: `mira: "..."`, `#bram: "..."`, `"Oswin's Echo": "..."`.
        if self.at_p(1, Punct::Colon) {
            let speaker = match self.peek() {
                Tok::Ident(name) => {
                    let span = self.bump().span;
                    let id = Ident {
                        name: name.clone(),
                        span,
                    };
                    self.check_not_keyword(&id);
                    Some(Speaker::Ref(id))
                }
                Tok::HashId(name) => {
                    let span = self.bump().span;
                    Some(Speaker::Id(Ident {
                        name: name.clone(),
                        span,
                    }))
                }
                Tok::Str(_) => Some(Speaker::Name(self.string("a speaker name")?)),
                _ => None,
            };
            if let Some(speaker) = speaker {
                self.bump(); // `:`
                let line = self.expr()?;
                self.end_stmt(require_semi)?;
                return Ok(self.mk(StmtKind::Say { speaker, line }, start));
            }
        }

        // Expression statement or assignment.
        let e = self.expr()?;
        let op = match self.peek() {
            Tok::P(Punct::Eq) => Some(AssignOp::Set),
            Tok::P(Punct::PlusEq) => Some(AssignOp::Add),
            Tok::P(Punct::MinusEq) => Some(AssignOp::Sub),
            _ => None,
        };
        if let Some(op) = op {
            self.bump();
            let value = self.expr()?;
            self.end_stmt(require_semi)?;
            return Ok(self.mk(
                StmtKind::Assign {
                    target: e,
                    op,
                    value,
                },
                start,
            ));
        }
        self.end_stmt(require_semi)?;
        Ok(self.mk(StmtKind::Expr(e), start))
    }

    fn if_stmt(&mut self) -> PResult<Stmt> {
        let start = self.bump().span;
        let mut branches = Vec::new();
        let cond = self.expr()?;
        let body = self.block("the `if` body")?;
        branches.push((cond, body));
        let mut else_body = None;
        while self.at_word("else") {
            self.bump();
            if self.eat_word("if") {
                let cond = self.expr()?;
                let body = self.block("the `else if` body")?;
                branches.push((cond, body));
            } else {
                else_body = Some(self.block("the `else` body")?);
                break;
            }
        }
        Ok(self.mk(
            StmtKind::If {
                branches,
                else_body,
            },
            start,
        ))
    }

    /// `choose { "text" [if cond] => body, ... }` (after `choose`).
    fn choose(&mut self, start: Span) -> PResult<Stmt> {
        let open = self.expect(Punct::LBrace, "after `choose`")?;
        let mut options = Vec::new();
        loop {
            if self.eat(Punct::RBrace) {
                break;
            }
            if self.at_eof() || self.at_member_start_in_block() || self.at_item_start() {
                self.error(
                    Diagnostic::error(
                        self.span(),
                        format!("expected `}}` to close `choose`, found {}", self.found()),
                    )
                    .label(open, "`choose` starts here"),
                );
                break;
            }
            let before = self.pos;
            match self.choose_option() {
                Ok(o) => {
                    options.push(o);
                    if !self.eat(Punct::Comma) && !self.at(Punct::RBrace) {
                        self.expected_with(
                            "`,` or `}` after the option",
                            &["options are written `\"text\" => { ... },` or `\"text\" if cond => stmt,`"],
                        );
                        self.skip_until(|p| p.at(Punct::Comma));
                        self.eat(Punct::Comma);
                    }
                }
                Err(Reported) => {
                    self.skip_until(|p| p.at(Punct::Comma));
                    self.eat(Punct::Comma);
                }
            }
            if self.pos == before {
                self.bump();
            }
        }
        Ok(self.mk(StmtKind::Choose(options), start))
    }

    fn choose_option(&mut self) -> PResult<ChooseOption> {
        let start = self.span();
        let mut styled = None;
        let text = if self.at(Punct::Lt) {
            // A styled label: `<text>...</text> => ...`.
            let el = self.element()?;
            if el.name.text() != "text" {
                self.error(
                    Diagnostic::error(el.span, "an option text is a string or `<text>...</text>`")
                        .note("options are written `\"text\" => { ... },` or `<text><b>\"text\"</b></text> => { ... },`"),
                );
            }
            let text = StrLit {
                raw: false,
                parts: Vec::new(),
                span: el.span,
            };
            styled = Some(Box::new(el));
            text
        } else {
            if !matches!(self.peek(), Tok::Str(_)) {
                return Err(self.expected_with(
                    "an option text (a string)",
                    &["options are written `\"text\" => { ... },` or `\"text\" if cond => stmt,`"],
                ));
            }
            self.string("an option text")?
        };
        let cond = if self.eat_word("if") {
            Some(self.expr()?)
        } else {
            None
        };
        if !self.at(Punct::FatArrow) {
            return Err(self.expected("`=>` after the option text"));
        }
        self.bump();
        let body = if self.at(Punct::LBrace) {
            self.block("the option body")?
        } else {
            let s = self.stmt(false)?;
            Block {
                span: s.span,
                stmts: vec![s],
            }
        };
        Ok(ChooseOption {
            text,
            styled,
            cond,
            span: start.to(body.span),
            body,
        })
    }
}
