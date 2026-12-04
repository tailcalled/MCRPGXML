//! The parser: a hand-written recursive-descent parser over the lexer's tokens, with a small
//! Pratt parser for expressions (`expr.rs`), statements in `stmt.rs` and markup in `markup.rs`.
//! The grammar it implements is written down in `docs/GRAMMAR.md`.
//!
//! Errors are pushed to a shared list and the parser recovers, so one run reports several
//! independent problems. A function that cannot go on returns `Err(Reported)` after reporting;
//! the nearest enclosing list (statements of a block, members of a component, declarations of a
//! file, children of an element) skips ahead to a likely restart point and carries on.

mod expr;
mod markup;
mod stmt;

#[cfg(test)]
mod tests;

use super::ast::*;
use super::diag::Diagnostic;
use super::lexer::{LexStr, LexStrPart, Punct, Tok, Token, describe, is_script_keyword};
use super::source::{FileId, Span};

/// An error was already reported; the caller should recover.
#[derive(Debug)]
pub(crate) struct Reported;

pub(crate) type PResult<T> = Result<T, Reported>;

/// Parses a file's tokens (which must end with `Eof`) into its declarations.
pub fn parse_tokens(file: FileId, toks: &[Token], diags: &mut Vec<Diagnostic>) -> File {
    let mut next_id = 0;
    let items = {
        let mut p = Parser {
            toks,
            pos: 0,
            diags,
            next_id: &mut next_id,
            open_tags: Vec::new(),
            in_native: false,
        };
        p.file()
    };
    File {
        file,
        items,
        node_count: next_id,
    }
}

pub(crate) struct Parser<'t, 'd> {
    toks: &'t [Token],
    pos: usize,
    diags: &'d mut Vec<Diagnostic>,
    /// Shared with sub-parsers for string interpolations, so ids stay unique in the file.
    next_id: &'d mut u32,
    /// Names of the elements currently open, outermost first. A closing tag that names an outer
    /// element closes the inner ones too (error recovery for a forgotten close tag).
    open_tags: Vec<String>,
    /// In a native declaration's params.
    in_native: bool,
}

const ITEM_HELP: &str =
    "allowed at the top level: `import`, `component`, `inherit property`, `style`, `enum`, `test`";
const MEMBER_HELP: &str = "allowed in a component after its markup: `state x: T = v;`, `pub state x: T = v;`, `pub let x: T = value;`, `fn f() { }`, `pub fn f() { }`, `on event { }`, `when value { }`, `for x in list { when ... { } }`, `bubble event;`, with `exclusive`, `queued`, `restarting` or `concurrent` before an `fn`, `on` or `when` that waits, and `static` (after `pub`) before `fn`, `on`, `when`, `state` or `let` for a member of the component type";

impl<'t, 'd> Parser<'t, 'd> {
    // ---------- token access ----------

    fn token(&self, ahead: usize) -> &'t Token {
        let toks = self.toks;
        let i = (self.pos + ahead).min(toks.len() - 1);
        &toks[i]
    }

    fn peek(&self) -> &'t Tok {
        &self.token(0).tok
    }

    fn peek_at(&self, ahead: usize) -> &'t Tok {
        &self.token(ahead).tok
    }

    fn span(&self) -> Span {
        self.token(0).span
    }

    /// The span of the last consumed token.
    fn prev_span(&self) -> Span {
        if self.pos == 0 {
            return self.span();
        }
        self.toks[(self.pos - 1).min(self.toks.len() - 1)].span
    }

    fn bump(&mut self) -> &'t Token {
        let t = self.token(0);
        if !matches!(t.tok, Tok::Eof) {
            self.pos += 1;
        }
        t
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), Tok::Eof)
    }

    fn at(&self, p: Punct) -> bool {
        self.peek() == &Tok::P(p)
    }

    fn at_p(&self, ahead: usize, p: Punct) -> bool {
        self.peek_at(ahead) == &Tok::P(p)
    }

    fn eat(&mut self, p: Punct) -> bool {
        if self.at(p) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn word_at(&self, ahead: usize, w: &str) -> bool {
        matches!(self.peek_at(ahead), Tok::Ident(x) if x == w)
    }

    fn at_word(&self, w: &str) -> bool {
        self.word_at(0, w)
    }

    /// The word `ahead` tokens on, or `""` when it isn't a word.
    fn word_ahead(&self, ahead: usize) -> &'t str {
        match self.peek_at(ahead) {
            Tok::Ident(x) => x,
            _ => "",
        }
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if self.at_word(w) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn is_ident_at(&self, ahead: usize) -> bool {
        matches!(self.peek_at(ahead), Tok::Ident(_))
    }

    /// Tokens `ahead` and `ahead + 1` touch (no space or comment between them).
    fn adjacent(&self, ahead: usize) -> bool {
        !self.token(ahead + 1).space_before
    }

    fn id(&mut self) -> NodeId {
        let id = NodeId(*self.next_id);
        *self.next_id += 1;
        id
    }

    // ---------- errors ----------

    fn found(&self) -> String {
        describe(self.peek())
    }

    /// Reports "expected {what}, found {current token}" (unless the current token is a lexer
    /// error, which was already reported) and returns `Reported`.
    fn expected(&mut self, what: &str) -> Reported {
        self.expected_with(what, &[])
    }

    fn expected_with(&mut self, what: &str, notes: &[&str]) -> Reported {
        if !matches!(self.peek(), Tok::Error) {
            let mut d = Diagnostic::error(
                self.span(),
                format!("expected {what}, found {}", self.found()),
            );
            for n in notes {
                d = d.note(*n);
            }
            self.diags.push(d);
        }
        Reported
    }

    fn error(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    fn expect(&mut self, p: Punct, context: &str) -> PResult<Span> {
        if self.at(p) {
            Ok(self.bump().span)
        } else {
            Err(self.expected(&format!("`{}` {context}", p.text())))
        }
    }

    /// An identifier in a script position: script keywords are reserved there (LANGUAGE.md §2).
    /// A keyword is reported and still returned, so parsing goes on.
    fn ident(&mut self, what: &str) -> PResult<Ident> {
        let id = self.markup_ident(what)?;
        self.check_not_keyword(&id);
        Ok(id)
    }

    /// The name of a field: an identifier, or `on`, which is a keyword only where a member of a
    /// component starts (`valve.on`).
    fn field_ident(&mut self, what: &str) -> PResult<Ident> {
        if self.at_word("on") {
            return self.markup_ident(what);
        }
        self.ident(what)
    }

    /// A loop variable, its type if written (`b: Block`), and the `in` after them.
    fn loop_var(&mut self, what: &str) -> PResult<(Ident, Option<Type>)> {
        let var = self.ident(what)?;
        let ty = if self.eat(Punct::Colon) {
            Some(self.ty()?)
        } else {
            None
        };
        if !self.eat_word("in") {
            return Err(self.expected(if ty.is_some() {
                "`in` after the loop variable's type"
            } else {
                "`in` after the loop variable (its type goes before that: `b: Block in ...`)"
            }));
        }
        Ok((var, ty))
    }

    /// Reports a script keyword used as a name.
    fn check_not_keyword(&mut self, id: &Ident) {
        if is_script_keyword(&id.name) {
            self.error(
                Diagnostic::error(
                    id.span,
                    format!("`{}` is a keyword and can't be used as a name", id.name),
                )
                .note(format!(
                    "script keywords are reserved; rename it, e.g. `{}_`",
                    id.name
                )),
            );
        }
    }

    /// A word in a markup position (tag or attribute name), where script keywords are allowed.
    fn markup_ident(&mut self, what: &str) -> PResult<Ident> {
        match self.peek() {
            Tok::Ident(name) => {
                let span = self.bump().span;
                Ok(Ident {
                    name: name.clone(),
                    span,
                })
            }
            _ => Err(self.expected(what)),
        }
    }

    // ---------- recovery ----------

    /// Skips tokens until `stop` says to stop at depth 0, keeping `{ }`, `( )`, `[ ]` and
    /// `{% %}` balanced. Stops before an unbalanced closing `}` or at the end of the file.
    fn skip_until(&mut self, stop: impl Fn(&Self) -> bool) {
        let mut depth = 0usize;
        loop {
            if self.at_eof() {
                return;
            }
            if depth == 0 && stop(self) {
                return;
            }
            match self.peek() {
                Tok::P(Punct::LBrace | Punct::LParen | Punct::LBracket | Punct::LTmpl) => {
                    depth += 1
                }
                Tok::P(Punct::RBrace) if depth == 0 => return,
                Tok::P(Punct::RBrace | Punct::RParen | Punct::RBracket | Punct::RTmpl) => {
                    depth = depth.saturating_sub(1)
                }
                _ => {}
            }
            self.bump();
        }
    }

    /// A declaration starts here: `component name`, `import "..."`, `style name`, `enum Name`,
    /// `inherit property`, `test "..."`. Checked by shape, so the words stay usable as names.
    fn at_item_start(&self) -> bool {
        let Tok::Ident(w) = self.peek() else {
            return false;
        };
        match w.as_str() {
            "component" | "style" | "enum" => self.is_ident_at(1),
            "inherit" => self.word_at(1, "property"),
            "import" | "test" => matches!(self.peek_at(1), Tok::Str(_)),
            "native" => self.is_ident_at(1) && self.is_ident_at(2),
            _ => false,
        }
    }

    /// A component member starts here, inside a block: `let` and `for` are statements
    /// there, so they don't end it.
    fn at_member_start_in_block(&self) -> bool {
        !(self.at_word("let") || self.at_word("for")) && self.at_member_start()
    }

    /// A component member starts here (checked by shape).
    fn at_member_start(&self) -> bool {
        let Tok::Ident(w) = self.peek() else {
            return false;
        };
        match w.as_str() {
            "state" => self.is_ident_at(1) && self.at_p(2, Punct::Colon),
            "fn" => self.is_ident_at(1) && self.at_p(2, Punct::LParen),
            "pub" => {
                self.word_at(1, "fn")
                    || self.word_at(1, "state")
                    || self.word_at(1, "let")
                    || self.word_at(1, "static")
                    || (Policy::from_word(self.word_ahead(1)).is_some() && self.word_at(2, "fn"))
            }
            "static" => true,
            "let" => self.is_ident_at(1) && self.at_p(2, Punct::Colon),
            "for" => self.is_ident_at(1) && self.word_at(2, "in"),
            w if Policy::from_word(w).is_some() => {
                self.word_at(1, "fn") || self.word_at(1, "on") || self.word_at(1, "when")
            }
            "when" => true,
            "on" => {
                self.is_ident_at(1) && (self.at_p(2, Punct::LBrace) || self.at_p(2, Punct::LParen))
            }
            "bubble" => self.is_ident_at(1) && self.at_p(2, Punct::Semi),
            _ => false,
        }
    }

    // ---------- shared pieces ----------

    /// Turns a lexed string into a `StrLit`, parsing each interpolation as an expression.
    fn str_lit(&mut self, s: &'t LexStr, span: Span) -> StrLit {
        let mut parts = Vec::new();
        for part in &s.parts {
            match part {
                LexStrPart::Lit(text, sp) => parts.push(StrPart::Lit(text.clone(), *sp)),
                LexStrPart::Interp(toks, sp) => {
                    let res = {
                        let mut sub = Parser {
                            toks,
                            pos: 0,
                            diags: &mut *self.diags,
                            next_id: &mut *self.next_id,
                            open_tags: Vec::new(),
                            in_native: false,
                        };
                        if sub.at_eof() {
                            sub.error(Diagnostic::error(*sp, "empty `{}` in a string").note(
                                "write `\\{` for a literal brace, or put an expression inside",
                            ));
                            Err(Reported)
                        } else {
                            sub.expr().and_then(|e| {
                                if sub.at_eof() {
                                    Ok(e)
                                } else {
                                    Err(sub.expected("`}` to end the interpolation"))
                                }
                            })
                        }
                    };
                    let e = res.unwrap_or_else(|_| Expr {
                        id: self.id(),
                        kind: ExprKind::Error,
                        span: *sp,
                    });
                    parts.push(StrPart::Expr(e));
                }
            }
        }
        StrLit {
            raw: s.raw,
            parts,
            span,
        }
    }

    /// A string literal token.
    fn string(&mut self, what: &str) -> PResult<StrLit> {
        match self.peek() {
            Tok::Str(s) => {
                let span = self.bump().span;
                Ok(self.str_lit(s, span))
            }
            _ => Err(self.expected(what)),
        }
    }

    fn dotted_name(&mut self, what: &str) -> PResult<DottedName> {
        let mut parts = vec![self.ident(what)?];
        while self.at(Punct::Dot) && self.is_ident_at(1) {
            self.bump();
            parts.push(self.field_ident(what)?);
        }
        let span = parts[0].span.to(parts[parts.len() - 1].span);
        Ok(DottedName { parts, span })
    }

    // ---------- types ----------

    const TYPE_HELP: &'static str = "a type is `int`, `real`, `bool`, `text`, `duration`, a type name like `Prop`, `ref T` (an element in the world), `[T]` (list), `T?` (optional) or `A | B` (union)";

    fn ty(&mut self) -> PResult<Type> {
        let first = self.ty_postfix()?;
        if !self.at(Punct::Pipe) {
            return Ok(first);
        }
        let mut alts = vec![first];
        while self.eat(Punct::Pipe) {
            alts.push(self.ty_postfix()?);
        }
        let span = alts[0].span.to(alts[alts.len() - 1].span);
        Ok(Type {
            id: self.id(),
            kind: TypeKind::Union(alts),
            span,
        })
    }

    fn ty_postfix(&mut self) -> PResult<Type> {
        let mut t = self.ty_atom()?;
        // `T??` lexes as one `??` token: it is two `?`s here.
        while self.at(Punct::Question) || self.at(Punct::QuestionQuestion) {
            let layers = if self.at(Punct::Question) { 1 } else { 2 };
            let end = self.bump().span;
            let span = t.span.to(end);
            for _ in 0..layers {
                t = Type {
                    id: self.id(),
                    kind: TypeKind::Optional(Box::new(t)),
                    span,
                };
            }
        }
        Ok(t)
    }

    fn ty_atom(&mut self) -> PResult<Type> {
        if self.at(Punct::LBracket) {
            let start = self.bump().span;
            let inner = self.ty()?;
            let end = self.expect(Punct::RBracket, "to close the list type")?;
            return Ok(Type {
                id: self.id(),
                kind: TypeKind::List(Box::new(inner)),
                span: start.to(end),
            });
        }
        if !self.is_ident_at(0) {
            return Err(self.expected_with("a type", &[Self::TYPE_HELP]));
        }
        // `ref T`: an element in the world (an instance), not markup to place. `ref` is a
        // word only here (`ref="x"` stays an attribute), so a type named `ref` can't exist.
        if self.at_word("ref") && self.is_ident_at(1) {
            let start = self.bump().span;
            let inner = self.ty_atom()?;
            return Ok(Type {
                id: self.id(),
                span: start.to(inner.span),
                kind: TypeKind::Ref(Box::new(inner)),
            });
        }
        let name = self.dotted_name("a type")?;
        Ok(Type {
            id: self.id(),
            span: name.span,
            kind: TypeKind::Named(name),
        })
    }

    /// `( [param {, param} [,]] )` where param is `name: Type [= default]`.
    fn params(&mut self, context: &str) -> PResult<Vec<Param>> {
        let (params, rest) = self.params_rest(context)?;
        if let Some(r) = rest {
            self.error(
                Diagnostic::error(r.span, format!("only a component can take `..{}`", r.name.name))
                    .note("`..rest` forwards a component's extra attributes to elements of its markup; functions, handlers and natives take named params only"),
            );
        }
        Ok(params)
    }

    /// Params, possibly ending with `..rest` (components only; `params` rejects it).
    fn params_rest(&mut self, context: &str) -> PResult<(Vec<Param>, Option<RestParam>)> {
        self.expect(Punct::LParen, context)?;
        let mut params = Vec::new();
        let mut rest: Option<RestParam> = None;
        loop {
            if self.eat(Punct::RParen) {
                return Ok((params, rest));
            }
            if self.at(Punct::DotDot) {
                let start = self.bump().span;
                let name = self.ident("a name after `..` (`..rest`)")?;
                let r = RestParam {
                    id: self.id(),
                    span: start.to(name.span),
                    name,
                };
                if self.at(Punct::Colon) {
                    self.error(
                        Diagnostic::error(self.span(), format!("`..{}` has no type", r.name.name))
                            .note("its type is the params of the element it is spread onto (`{..rest}`), minus this component's own"),
                    );
                    self.skip_until(|p| {
                        p.at(Punct::Comma) || p.at(Punct::RParen) || p.at(Punct::LBrace)
                    });
                }
                if let Some(prev) = &rest {
                    self.error(
                        Diagnostic::error(r.span, "a component takes at most one `..rest`")
                            .label(prev.span, "the first one"),
                    );
                } else {
                    rest = Some(r);
                }
                if !self.eat(Punct::Comma) && !self.at(Punct::RParen) {
                    let e = self.expected("`)` after the `..rest` parameter");
                    if self.at(Punct::LBrace) || self.at(Punct::Arrow) {
                        return Ok((params, rest));
                    }
                    return Err(e);
                }
                continue;
            }
            // A native element may have an attribute `on` (a lever).
            let name = if self.in_native {
                self.field_ident("a parameter name or `)`")?
            } else {
                self.ident("a parameter name or `)`")?
            };
            if let Some(r) = &rest {
                self.error(
                    Diagnostic::error(
                        name.span,
                        format!("`..{}` must be the last parameter", r.name.name),
                    )
                    .label(r.span, "the rest param"),
                );
            }
            if !self.at(Punct::Colon) {
                return Err(self.expected_with(
                    &format!("`:` and a type after parameter `{}`", name.name),
                    &["parameters are written `name: Type` or `name: Type = default`"],
                ));
            }
            self.bump();
            let ty = self.ty()?;
            let default = if self.eat(Punct::Eq) {
                Some(self.expr()?)
            } else {
                None
            };
            let end = self.prev_span();
            params.push(Param {
                id: self.id(),
                span: name.span.to(end),
                name,
                ty,
                default,
            });
            if !self.eat(Punct::Comma) && !self.at(Punct::RParen) {
                let e = self.expected("`,` or `)` after the parameter");
                // A forgotten `)` before the body: keep going so the body is still checked.
                if self.at(Punct::LBrace) || self.at(Punct::Arrow) {
                    return Ok((params, rest));
                }
                return Err(e);
            }
        }
    }

    // ---------- declarations ----------

    fn file(&mut self) -> Vec<Item> {
        let mut items = Vec::new();
        while !self.at_eof() {
            let before = self.pos;
            if self.at_item_start() {
                match self.item() {
                    Ok(item) => items.push(item),
                    Err(Reported) => self.recover_item(),
                }
            } else if self.at(Punct::Semi) {
                let span = self.bump().span;
                self.error(Diagnostic::error(
                    span,
                    "unexpected `;`: declarations ending in `}` take no `;`",
                ));
            } else {
                let note = if self.at_word("fn") || self.at_word("state") || self.at_word("on") {
                    format!(
                        "{ITEM_HELP}; `{}` belongs inside a component",
                        match self.peek() {
                            Tok::Ident(w) => w.as_str(),
                            _ => "",
                        }
                    )
                } else {
                    ITEM_HELP.to_string()
                };
                self.expected_with("a declaration", &[&note]);
                self.bump();
                self.recover_item();
            }
            if self.pos == before {
                self.bump();
            }
        }
        items
    }

    fn recover_item(&mut self) {
        // Stop at the next declaration, even inside unbalanced braces (a missing `}` shouldn't
        // swallow the rest of the file).
        while !self.at_eof() && !self.at_item_start() {
            self.bump();
        }
    }

    fn item(&mut self) -> PResult<Item> {
        let Tok::Ident(w) = self.peek() else {
            return Err(self.expected("a declaration"));
        };
        match w.as_str() {
            "import" => self.import().map(Item::Import),
            "component" => self.component().map(Item::Component),
            "inherit" => self.property().map(Item::Property),
            "style" => self.style().map(Item::Style),
            "enum" => self.enum_decl().map(Item::Enum),
            "test" => self.test().map(Item::Test),
            "native" => self.native().map(Item::Native),
            _ => Err(self.expected("a declaration")),
        }
    }

    /// `native component|vanilla|fn|let|placement|kind|type ...;` (the checker's prelude).
    fn native(&mut self) -> PResult<NativeDecl> {
        let start = self.bump().span; // native
        let what = match self.peek() {
            Tok::Ident(w) => match w.as_str() {
                "component" => NativeKind::Component,
                "vanilla" => NativeKind::Vanilla,
                "fn" => NativeKind::Fn,
                "let" => NativeKind::Let,
                "placement" => NativeKind::Placement,
                "kind" => NativeKind::ElementKind,
                "type" => NativeKind::Type,
                _ => {
                    return Err(self.expected(
                        "`component`, `vanilla`, `fn`, `let`, `placement`, `kind` or `type` after `native`",
                    ));
                }
            },
            _ => return Err(self.expected("a word after `native`")),
        };
        self.bump();
        let name = self.dotted_name("a name")?;
        let mut params = Vec::new();
        let mut ty = None;
        match what {
            NativeKind::Component | NativeKind::Vanilla | NativeKind::Fn => {
                self.in_native = true;
                let ps = self.params("after the name");
                self.in_native = false;
                params = ps?;
                if self.eat(Punct::Arrow) {
                    ty = Some(self.ty()?);
                }
            }
            NativeKind::Let | NativeKind::Placement => {
                self.expect(Punct::Colon, "and a type")?;
                ty = Some(self.ty()?);
            }
            // `native kind Area: Region;`: one parent kind.
            NativeKind::ElementKind => {
                if self.eat(Punct::Colon) {
                    ty = Some(self.ty()?);
                }
            }
            NativeKind::Type => {}
        }
        let end = self.expect(Punct::Semi, "after the native declaration")?;
        Ok(NativeDecl {
            id: self.id(),
            what,
            name,
            params,
            ty,
            span: start.to(end),
        })
    }

    fn import(&mut self) -> PResult<Import> {
        let start = self.bump().span;
        let path_span = self.span();
        let lit = self.string("a quoted path after `import`")?;
        let path = match lit.as_plain() {
            Some(p) if !lit.raw || !p.is_empty() => p,
            _ => {
                self.error(Diagnostic::error(
                    path_span,
                    "an import path must be a plain string, without `{...}`",
                ));
                String::new()
            }
        };
        let alias = if self.eat_word("as") {
            Some(self.ident("a namespace name after `as`")?)
        } else {
            None
        };
        let end = self.expect(Punct::Semi, "after the import")?;
        Ok(Import {
            id: self.id(),
            path,
            path_span,
            alias,
            span: start.to(end),
        })
    }

    fn property(&mut self) -> PResult<PropertyDecl> {
        let start = self.bump().span; // inherit
        self.bump(); // property
        let name = self.dotted_name("a property name (like `gloom` or `palette.lamp`)")?;
        if !self.at(Punct::Colon) {
            return Err(self.expected_with(
                &format!("`:` and a type after property `{}`", name.text()),
                &["written `inherit property name: Type = default;`"],
            ));
        }
        self.bump();
        let ty = self.ty()?;
        if !self.at(Punct::Eq) {
            return Err(self.expected_with(
                "`=` and a default value",
                &["an inherited property needs a default: `inherit property name: Type = default;`"],
            ));
        }
        self.bump();
        let default = self.expr()?;
        let end = self.expect(Punct::Semi, "after the property declaration")?;
        Ok(PropertyDecl {
            id: self.id(),
            name,
            ty,
            default,
            span: start.to(end),
        })
    }

    fn style(&mut self) -> PResult<StyleDecl> {
        let start = self.bump().span;
        let name = self.ident("a style name")?;
        let extends = if self.eat_word("extends") {
            Some(self.dotted_name("the name of the style to extend")?)
        } else {
            None
        };
        self.expect(Punct::LBrace, "to start the style's entries")?;
        let mut entries = Vec::new();
        loop {
            if self.at(Punct::RBrace) || self.at_eof() || self.at_item_start() {
                break;
            }
            match self.style_entry() {
                Ok(e) => entries.push(e),
                Err(Reported) => {
                    self.skip_until(|p| p.at(Punct::Comma) || p.at_item_start());
                    self.eat(Punct::Comma);
                    continue;
                }
            }
            if self.eat(Punct::Comma) {
                continue;
            }
            if self.at(Punct::Semi) {
                let span = self.bump().span;
                self.error(Diagnostic::error(
                    span,
                    "style entries are separated by `,`, not `;`",
                ));
                continue;
            }
            if !self.at(Punct::RBrace) {
                self.expected("`,` or `}` after the style entry");
                self.skip_until(|p| p.at(Punct::Comma) || p.at_item_start());
                self.eat(Punct::Comma);
            }
        }
        let end = self.expect(Punct::RBrace, &format!("to close style `{}`", name.name))?;
        Ok(StyleDecl {
            id: self.id(),
            name,
            extends,
            entries,
            span: start.to(end),
        })
    }

    fn style_entry(&mut self) -> PResult<StyleEntry> {
        let key = self.dotted_name("a property name (like `wear` or `palette.roof`)")?;
        if !self.at(Punct::Colon) {
            return Err(self.expected_with(
                &format!("`:` after `{}`", key.text()),
                &["style entries are written `property: value`"],
            ));
        }
        self.bump();
        let value = self.expr()?;
        Ok(StyleEntry {
            id: self.id(),
            span: key.span.to(value.span),
            key,
            value,
        })
    }

    fn enum_decl(&mut self) -> PResult<EnumDecl> {
        let start = self.bump().span;
        let name = self.ident("an enum name")?;
        self.expect(Punct::LBrace, "to start the enum's variants")?;
        let mut variants = Vec::new();
        while !self.at(Punct::RBrace) {
            // A variant may be called `none` (`stairs="none"`: it is written as a string,
            // never as the keyword); other keywords are reserved as everywhere.
            let v = self.markup_ident("a variant name or `}`")?;
            if v.name != "none" {
                self.check_not_keyword(&v);
            }
            variants.push(v);
            if !self.eat(Punct::Comma) && !self.at(Punct::RBrace) {
                return Err(self.expected("`,` or `}` after the variant"));
            }
        }
        let end = self.bump().span;
        Ok(EnumDecl {
            id: self.id(),
            name,
            variants,
            span: start.to(end),
        })
    }

    fn component(&mut self) -> PResult<Component> {
        let start = self.bump().span;
        let name = self.ident("a component name")?;
        let (params, rest) = self.params_rest(&format!("after `component {}`", name.name))?;
        let kind = if self.eat(Punct::Arrow) {
            Some(self.ty()?)
        } else {
            None
        };
        let open = self.expect(Punct::LBrace, "to start the component body")?;
        let markup = self.markup_root("component")?;
        let mut members = Vec::new();
        loop {
            if self.at(Punct::RBrace) {
                break;
            }
            // A `test` here is reported by `member` (tests used to be members).
            if self.at_eof() || (self.at_item_start() && !self.at_word("test")) {
                self.error(
                    Diagnostic::error(
                        self.span(),
                        format!(
                            "expected `}}` to close component `{}`, found {}",
                            name.name,
                            self.found()
                        ),
                    )
                    .label(open, "the component body starts here"),
                );
                return Ok(Component {
                    id: self.id(),
                    span: start.to(self.prev_span()),
                    name,
                    params,
                    rest,
                    kind,
                    markup,
                    members,
                });
            }
            let before = self.pos;
            match self.member() {
                Ok(Some(m)) => members.push(m),
                Ok(None) => {}
                Err(Reported) => {
                    self.skip_until(|p| p.at_member_start() || p.at_item_start());
                }
            }
            if self.pos == before {
                self.bump();
            }
        }
        let end = self.bump().span;
        Ok(Component {
            id: self.id(),
            name,
            params,
            rest,
            kind,
            markup,
            members,
            span: start.to(end),
        })
    }

    /// The optional markup root of a component or test: an element, or an `{% if %}` around one.
    fn markup_root(&mut self, owner: &str) -> PResult<Option<Node>> {
        if !(self.at(Punct::Lt) || self.at(Punct::LTmpl)) {
            return Ok(None);
        }
        let start = self.span();
        let node = self.markup_node()?;
        if let Some(n @ (Node::For(_) | Node::Pick(_))) = &node {
            let what = if matches!(n, Node::For(_)) {
                "for"
            } else {
                "pick"
            };
            self.error(
                Diagnostic::error(
                    start,
                    format!("a {owner}'s markup root can't be a `{{% {what} %}}`"),
                )
                .note(format!("the root is one element, or an `{{% if %}}` around one; put the `{{% {what} %}}` inside an element")),
            );
        }
        // A second root right after the first.
        while self.at(Punct::Lt) || (self.at(Punct::LTmpl) && !self.at_tmpl_closer()) {
            let extra = self.span();
            self.error(
                Diagnostic::error(extra, format!("a {owner} has exactly one markup root"))
                    .note("wrap several elements in one container, e.g. `<group>...</group>`"),
            );
            self.markup_node()?;
        }
        Ok(node)
    }

    /// Returns `Ok(None)` for a member that was parsed only to recover (already reported).
    fn member(&mut self) -> PResult<Option<Member>> {
        let start = self.span();
        if self.at(Punct::Lt) || self.at(Punct::LTmpl) {
            self.error(
                Diagnostic::error(
                    start,
                    "markup must come first in a component, before its members",
                )
                .note("a component has one markup root, written right after `{`"),
            );
            self.markup_node()?;
            return Ok(None);
        }
        if self.at_word("test") && matches!(self.peek_at(1), Tok::Str(_)) {
            self.error(
                Diagnostic::error(start, "`test` is a top-level declaration, not a component member")
                    .note("move it out of the component: `test \"name\" { <component_to_test/> statements }`"),
            );
            self.test()?;
            return Ok(None);
        }
        let public = self.at_word("pub")
            && (self.word_at(1, "fn")
                || self.word_at(1, "state")
                || self.word_at(1, "let")
                || self.word_at(1, "static")
                || (Policy::from_word(self.word_ahead(1)).is_some() && self.word_at(2, "fn")));
        if public {
            self.bump();
        }
        // `static fn`, `static on join { }`: a member of the component type (LANGUAGE.md §5).
        let static_kw = if self.at_word("static") {
            let span = self.bump().span;
            let next = self.word_ahead(0);
            let ok = matches!(next, "fn" | "state" | "let")
                || (!public && matches!(next, "on" | "when"))
                || Policy::from_word(next).is_some();
            if !public && next == "for" {
                // No `static for` (user, 2026-11-30): a `for` member's list is usually
                // `children`, which belongs to an instance.
                self.error(
                    Diagnostic::error(self.span(), "there is no `static for`")
                        .label(span, "`static` here")
                        .note("a `for` member makes `when` blocks per element of a list known when the map is compiled, usually `children`, which belongs to each placed instance, not to the type")
                        .note("drop `static` (its `when`s run per instance), or write one `static when` whose value reads the type's static members or `T.all`"),
                );
                return Err(Reported);
            }
            if !ok {
                let what = if public {
                    "`fn`, `state` or `let` after `pub static`"
                } else {
                    "`fn`, `on`, `when`, `state` or `let` after `static`"
                };
                return Err(self.expected_with(
                    what,
                    &["`static` goes on functions, handlers, state and `let`s that belong to the component type: `static on join(first: bool) { }`, `pub static fn f() { }`, `static state given: bool = false;`, `static when all_done { }` (not on `for` or `bubble`)"],
                ));
            }
            Some(span)
        } else {
            None
        };
        // `exclusive fn`, `queued on lit { }`: what overlapping calls do.
        let policy = match Policy::from_word(self.word_ahead(0)) {
            Some(p) => {
                let span = self.bump().span;
                let other = self.at_word("on") || self.at_word("when");
                if !(self.at_word("fn") || (!public && other)) {
                    let what = if public {
                        "`fn`"
                    } else {
                        "`fn`, `on` or `when`"
                    };
                    return Err(self.expected_with(
                        &format!("{what} after `{}`", p.word()),
                        &["a policy goes right before `fn`, `on` or `when`: `exclusive fn f() { }`, `exclusive on talk { }`, `pub restarting fn f() { }`, `queued when lit { }`"],
                    ));
                }
                Some((p, span))
            }
            None => None,
        };
        let Tok::Ident(w) = self.peek() else {
            return Err(self.expected_with("a component member", &[MEMBER_HELP]));
        };
        if public && policy.is_none() && !matches!(w.as_str(), "fn" | "state" | "let") {
            return Err(self.expected_with("`fn`, `state` or `let` after `pub`", &[MEMBER_HELP]));
        }
        match w.as_str() {
            "state" if policy.is_none() => {
                self.bump();
                let name = self.ident("a state name")?;
                if !self.at(Punct::Colon) {
                    return Err(self.expected_with(
                        &format!("`:` and a type after state `{}`", name.name),
                        &["written `state name: Type = initial;`"],
                    ));
                }
                self.bump();
                let ty = self.ty()?;
                if !self.at(Punct::Eq) {
                    return Err(self.expected_with(
                        "`=` and an initial value",
                        &["written `state name: Type = initial;`"],
                    ));
                }
                self.bump();
                let init = self.expr()?;
                let end = self.expect(Punct::Semi, "after the state declaration")?;
                Ok(Some(Member::State(StateDecl {
                    id: self.id(),
                    public,
                    static_kw,
                    name,
                    ty,
                    init,
                    span: start.to(end),
                })))
            }
            "fn" => {
                self.bump();
                let name = self.ident("a function name")?;
                let params = self.params(&format!("after `fn {}`", name.name))?;
                let ret = if self.eat(Punct::Arrow) {
                    Some(self.ty()?)
                } else {
                    None
                };
                let body = self.block("the function body")?;
                Ok(Some(Member::Fn(FnDecl {
                    id: self.id(),
                    public,
                    static_kw,
                    policy,
                    name,
                    params,
                    ret,
                    span: start.to(body.span),
                    body,
                })))
            }
            "on" => {
                self.bump();
                let event = self.ident("an event name after `on`")?;
                let params = if self.at(Punct::LParen) {
                    self.params("for the event's parameters")?
                } else {
                    Vec::new()
                };
                let body = self.block("the handler body")?;
                Ok(Some(Member::On(OnDecl {
                    id: self.id(),
                    static_kw,
                    policy,
                    event,
                    params,
                    span: start.to(body.span),
                    body,
                })))
            }
            "when" if !public => {
                let mut w = self.when_decl()?;
                w.static_kw = static_kw;
                w.policy = policy;
                Ok(Some(Member::When(w)))
            }
            "let" if policy.is_none() => {
                self.bump();
                let name = self.ident("a name after `let`")?;
                if !self.at(Punct::Colon) {
                    return Err(self.expected_with(
                        &format!("`:` and a type after `let {}`", name.name),
                        &["a member `let` is written `pub let name: Type = value;`"],
                    ));
                }
                self.bump();
                let ty = self.ty()?;
                if !self.at(Punct::Eq) {
                    return Err(self.expected_with(
                        "`=` and a value",
                        &["a member `let` is written `pub let name: Type = value;`"],
                    ));
                }
                self.bump();
                let value = self.expr()?;
                let end = self.expect(Punct::Semi, "after the `let` member")?;
                Ok(Some(Member::Let(LetDecl {
                    id: self.id(),
                    public,
                    static_kw,
                    name,
                    ty,
                    value,
                    span: start.to(end),
                })))
            }
            "for" if policy.is_none() && !public && static_kw.is_none() => {
                self.bump();
                let var = self.ident("a loop variable after `for`")?;
                if !self.eat_word("in") {
                    return Err(self.expected("`in` after the loop variable"));
                }
                let iter = self.expr()?;
                let open = self.expect(Punct::LBrace, "to start the `for` member's body")?;
                let mut whens = Vec::new();
                while !self.at(Punct::RBrace) {
                    // `exclusive when s.ready { }`
                    let policy = Policy::from_word(self.word_ahead(0))
                        .filter(|_| self.word_at(1, "when"))
                        .map(|p| (p, self.bump().span));
                    if !self.at_word("when") {
                        self.error(
                            Diagnostic::error(self.span(), format!("expected `when` or `}}` in a `for` member, found {}", self.found()))
                                .label(open, "the `for` member starts here")
                                .note("a `for` among a component's members holds only `when` blocks: `for s in parts.children { when s.ready { ... } }`"),
                        );
                        return Err(Reported);
                    }
                    let mut w = self.when_decl()?;
                    w.policy = policy;
                    whens.push(w);
                }
                let end = self.bump().span;
                Ok(Some(Member::For(ForWhens {
                    id: self.id(),
                    var,
                    iter,
                    whens,
                    span: start.to(end),
                })))
            }
            "bubble" if static_kw.is_none() => {
                self.bump();
                let event = self.ident("an event name after `bubble`")?;
                let end = self.expect(Punct::Semi, "after `bubble`")?;
                Ok(Some(Member::Bubble(BubbleDecl {
                    id: self.id(),
                    event,
                    span: start.to(end),
                })))
            }
            _ => Err(self.expected_with("a component member", &[MEMBER_HELP])),
        }
    }

    /// `when value { body }` or `when value changes { body }` (at `when`).
    fn when_decl(&mut self) -> PResult<WhenDecl> {
        let start = self.span();
        let kw = self.bump().span;
        let cond = self.expr()?;
        // `changes` is a word only here, after the value (not a keyword).
        let changes = if self.at_word("changes") {
            Some(self.bump().span)
        } else {
            None
        };
        let body = self.block("the `when` body")?;
        Ok(WhenDecl {
            id: self.id(),
            static_kw: None,
            policy: None,
            cond,
            changes,
            kw,
            span: start.to(body.span),
            body,
        })
    }

    fn test(&mut self) -> PResult<TestDecl> {
        let start = self.bump().span;
        let name = self.string("the test's name as a string")?;
        let open = self.expect(Punct::LBrace, "to start the test body")?;
        let markup = self.markup_root("test")?;
        let stmts = self.stmts_until_close(open, "test")?;
        let end = self.prev_span();
        Ok(TestDecl {
            id: self.id(),
            name,
            markup,
            body: Block {
                stmts,
                span: open.to(end),
            },
            span: start.to(end),
        })
    }
}
