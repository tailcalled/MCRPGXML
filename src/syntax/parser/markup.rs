//! Markup: elements, attributes, children, and `{% for %}` / `{% if %}` template blocks.
//!
//! Children are elements, quoted strings (the only text), `{expr}`, and template blocks. There
//! is no free text, so a bare word between tags is an error that says to quote it.

use super::super::ast::*;
use super::super::diag::Diagnostic;
use super::super::lexer::{Punct, Tok};
use super::super::source::Span;
use super::{PResult, Parser, Reported};

const CHILD_HELP: &str = "children are elements (`<x/>`), quoted text (`\"...\"`), `{expression}`, and `{% for %}`, `{% if %}` and `{% pick %}` blocks";
const TEMPLATE_HELP: &str = "template blocks are `{% for x in e %}...{% endfor %}`, `{% if c %}...{% endif %}` and `{% pick %}...{% or %}...{% endpick %}`";

impl Parser<'_, '_> {
    /// At `{%` followed by `elif`, `else`, `endif`, `endfor`, `or` or `endpick`.
    pub(crate) fn at_tmpl_closer(&self) -> bool {
        self.at(Punct::LTmpl)
            && ["elif", "else", "endif", "endfor", "or", "endpick"]
                .iter()
                .any(|w| self.word_at(1, w))
    }

    fn at_closing_tag(&self) -> bool {
        self.at(Punct::Lt) && self.at_p(1, Punct::Slash)
    }

    /// At a closing tag (`</name`) that isn't this element's (`tag`) but matches an element
    /// open further out. A tag matching the current element always closes the current element,
    /// so `<area><area></area></area>` nests as written.
    fn closes_outer_element(&self, tag: &str) -> bool {
        let mut look = self.pos + 2;
        let mut name = String::new();
        // Rebuild the tag name as written (`lamp.x`, `item:x`) from the tokens.
        while let Some(t) = self.toks.get(look) {
            match &t.tok {
                Tok::Ident(s) => name.push_str(s),
                Tok::P(Punct::Colon) => name.push(':'),
                Tok::P(Punct::Dot) => name.push('.'),
                _ => break,
            }
            look += 1;
        }
        !name.is_empty() && name != tag && self.open_tags.contains(&name)
    }

    /// One markup node starting at `<` or `{%`. Returns `None` only for a stray template closer.
    pub(crate) fn markup_node(&mut self) -> PResult<Option<Node>> {
        if self.at(Punct::Lt) {
            return Ok(Some(Node::Element(self.element()?)));
        }
        self.template()
    }

    /// `<name attrs.../>` or `<name attrs...> children </name>`.
    pub(crate) fn element(&mut self) -> PResult<Element> {
        let start = self.expect(Punct::Lt, "to start an element")?;
        let (name, tag) = self.tag_name("a tag name after `<`", true)?;
        if tag == "pick" {
            self.error(
                Diagnostic::error(name.span, "`<pick>` is a template block, not an element")
                    .note("write `{% pick %} <a/> {% or %} <b/> {% or weight 3 %} <c/> {% endpick %}`: one branch is chosen; `weight N` makes a branch N times as likely"),
            );
        }
        let mut attrs = Vec::new();
        let mut spreads = Vec::new();
        // Attributes (and `{..rest}`s), up to `>` or `/>`.
        let self_closing = loop {
            if self.at(Punct::Slash) && self.at_p(1, Punct::Gt) {
                self.bump();
                self.bump();
                break true;
            }
            if self.eat(Punct::Gt) {
                break false;
            }
            if self.at(Punct::LBrace) && self.at_p(1, Punct::DotDot) {
                match self.spread(&tag) {
                    Ok(sp) => spreads.push(sp),
                    Err(Reported) => {
                        if let Some(done) = self.skip_to_tag_end() {
                            break done;
                        }
                        return Err(Reported);
                    }
                }
                continue;
            }
            if self.is_ident_at(0) {
                match self.attr(&tag) {
                    Ok(a) => attrs.push(a),
                    Err(Reported) => {
                        if let Some(done) = self.skip_to_tag_end() {
                            break done;
                        }
                        return Err(Reported);
                    }
                }
                continue;
            }
            self.expected_with(
                &format!("an attribute, `>` or `/>` in <{tag}>"),
                &["attributes are written `name=\"text\"`, `name={expression}`, or a bare `name` (true); `{..rest}` forwards a component's `..rest`"],
            );
            match self.skip_to_tag_end() {
                Some(done) => break done,
                None => return Err(Reported),
            }
        };
        let mut children = Vec::new();
        if !self_closing {
            self.open_tags.push(tag.clone());
            children = self.children();
            self.open_tags.pop();
            if self.at_closing_tag() && self.closes_outer_element(&tag) {
                // `<plaza><bench></plaza>`: the bench was never closed. Leave `</plaza>` for the
                // plaza, so the rest of the file isn't swallowed as the bench's children.
                self.error(
                    Diagnostic::error(name.span, format!("<{tag}> is never closed")).note(format!(
                        "close it with </{tag}>, or write <{tag} .../> if it has no children"
                    )),
                );
            } else if self.at_closing_tag() {
                let close_start = self.bump().span;
                self.bump(); // `/`
                // A bad prefix was already reported on the opening tag; a mismatch still is.
                let close = self.tag_name(&format!("`{tag}` in the closing tag"), false);
                if let Ok((close, written)) = &close
                    && *written != tag
                {
                    self.error(
                        Diagnostic::error(
                            close.span,
                            format!("closing tag </{written}> doesn't match <{tag}>"),
                        )
                        .label(name.span, format!("<{tag}> is opened here")),
                    );
                }
                if !self.eat(Punct::Gt) {
                    self.expected("`>` to end the closing tag");
                    self.skip_until(|p| p.at(Punct::Gt) || p.at(Punct::Lt));
                    self.eat(Punct::Gt);
                }
                let _ = close_start;
            } else {
                self.error(
                    Diagnostic::error(
                        self.span(),
                        format!("expected </{tag}>, found {}", self.found()),
                    )
                    .label(name.span, format!("<{tag}> is opened here"))
                    .note(format!(
                        "close it with </{tag}>, or write <{tag} .../> if it has no children"
                    )),
                );
            }
        }
        Ok(Element {
            id: self.id(),
            name,
            attrs,
            spreads,
            children,
            self_closing,
            span: start.to(self.prev_span()),
        })
    }

    /// `chest`, `lamp.wayshrine` or `item:armor_stand` (spaces around `:` and `.` are allowed).
    /// Returns the name and its text as written. A colon prefix other than a registry
    /// (`<lamp:wayshrine/>`) is an error, reported if `report`, and read as `lamp.wayshrine`.
    fn tag_name(&mut self, what: &str, report: bool) -> PResult<(TagName, String)> {
        let first = self.markup_ident(what)?;
        if !(self.at(Punct::Colon) && self.is_ident_at(1)) {
            let path = self.dotted_rest(first)?;
            let written = path.text();
            let span = path.span;
            return Ok((
                TagName {
                    registry: None,
                    path,
                    span,
                },
                written,
            ));
        }
        self.bump(); // `:`
        let second = self.markup_ident(what)?;
        let path = self.dotted_rest(second)?;
        let span = first.span.to(path.span);
        let written = format!("{}:{}", first.name, path.text());
        let Some(registry) = Registry::from_prefix(&first.name) else {
            if report {
                let dotted = format!("{}.{}", first.name, path.text());
                self.error(
                    Diagnostic::error(
                        first.span,
                        format!("`{}:` is not a registry prefix", first.name),
                    )
                    .note(format!(
                        "import aliases use a dot: <{dotted}/>; a colon only marks a Minecraft registry (`item:`, `block:`, `entity:`)"
                    )),
                );
            }
            let mut parts = vec![first];
            parts.extend(path.parts);
            return Ok((
                TagName {
                    registry: None,
                    path: DottedName { parts, span },
                    span,
                },
                written,
            ));
        };
        if report && path.parts.len() > 1 {
            self.error(
                Diagnostic::error(path.span, format!("`{written}` is not a vanilla id")).note(
                    format!(
                        "after `{}:` comes one vanilla id, like `{}:{}`",
                        first.name, first.name, path.parts[0].name
                    ),
                ),
            );
        }
        Ok((
            TagName {
                registry: Some(RegistryPrefix {
                    registry,
                    span: first.span,
                }),
                path,
                span,
            },
            written,
        ))
    }

    /// `.b.c` after an already-parsed `a`.
    fn dotted_rest(&mut self, first: Ident) -> PResult<DottedName> {
        let mut parts = vec![first];
        while self.at(Punct::Dot) && self.is_ident_at(1) {
            self.bump();
            parts.push(self.markup_ident("a name after `.`")?);
        }
        let span = parts[0].span.to(parts[parts.len() - 1].span);
        Ok(DottedName { parts, span })
    }

    /// After a broken attribute: skips to the tag's `>` or `/>`. Returns whether the element
    /// was self-closing, or `None` if no tag end was found before the next element or block.
    fn skip_to_tag_end(&mut self) -> Option<bool> {
        self.skip_until(|p| {
            p.at(Punct::Gt) || (p.at(Punct::Slash) && p.at_p(1, Punct::Gt)) || p.at(Punct::Lt)
        });
        if self.eat(Punct::Gt) {
            return Some(false);
        }
        if self.at(Punct::Slash) {
            self.bump();
            self.bump();
            return Some(true);
        }
        None
    }

    /// `name`, `palette.roof` or `on:use`, then `="text"`, `={expr}` or nothing (a flag).
    /// `{..name}` among the attributes of `<tag>`.
    fn spread(&mut self, tag: &str) -> PResult<Spread> {
        let start = self.bump().span; // `{`
        self.bump(); // `..`
        let name = self.ident(&format!("a name after `{{..` in <{tag}> (`{{..rest}}`)"))?;
        if !self.at(Punct::RBrace) {
            return Err(self.expected_with(
                &format!("`}}` after `{{..{}`", name.name),
                &["a spread is only a name: `{..rest}`"],
            ));
        }
        let end = self.bump().span;
        Ok(Spread {
            id: self.id(),
            name,
            span: start.to(end),
        })
    }

    fn attr(&mut self, tag: &str) -> PResult<Attr> {
        let first = self.markup_ident("an attribute name")?;
        let mut prefix = None;
        let mut path = vec![first];
        loop {
            if self.at(Punct::Colon) && prefix.is_none() && path.len() == 1 && self.is_ident_at(1) {
                self.bump();
                prefix = path.pop();
                path.push(self.markup_ident("an attribute name after `:`")?);
            } else if self.at(Punct::Dot) && self.is_ident_at(1) {
                self.bump();
                path.push(self.markup_ident("an attribute name after `.`")?);
            } else {
                break;
            }
        }
        let first_span = prefix.as_ref().map(|p| p.span).unwrap_or(path[0].span);
        let name = AttrName {
            span: first_span.to(path[path.len() - 1].span),
            prefix,
            path,
        };
        let value = if self.eat(Punct::Eq) {
            match self.peek() {
                Tok::Str(_) => AttrValue::Str(self.string("an attribute value")?),
                Tok::P(Punct::LBrace) => {
                    self.bump();
                    let e = self.expr()?;
                    if !self.eat(Punct::RBrace) {
                        return Err(self.expected("`}` to end the attribute expression"));
                    }
                    AttrValue::Expr(e)
                }
                Tok::Int(_)
                | Tok::Real(_)
                | Tok::Duration(..)
                | Tok::Size(..)
                | Tok::Ident(_)
                | Tok::HashId(_) => {
                    let n = name.text();
                    let found = self.found();
                    let span = self.bump().span;
                    self.error(
                        Diagnostic::error(
                            span,
                            format!("unquoted value for attribute `{n}` on <{tag}>: found {found}"),
                        )
                        .note(format!(
                            "attribute values are \"text\" or {{expression}}: write `{n}={{...}}` or `{n}=\"...\"`"
                        )),
                    );
                    AttrValue::Flag
                }
                _ => {
                    return Err(self.expected_with(
                        &format!("a value for attribute `{}`", name.text()),
                        &["attribute values are \"text\" or {expression}"],
                    ));
                }
            }
        } else {
            AttrValue::Flag
        };
        Ok(Attr {
            id: self.id(),
            span: name.span.to(self.prev_span()),
            name,
            value,
        })
    }

    /// Children up to (not including) a closing tag, a template closer, an unmatched `}` or the
    /// end of the file.
    fn children(&mut self) -> Vec<Node> {
        let mut out = Vec::new();
        loop {
            if self.at_closing_tag() || self.at_tmpl_closer() || self.at_eof() {
                return out;
            }
            match self.peek() {
                Tok::P(Punct::Lt) | Tok::P(Punct::LTmpl) => {
                    let before = self.pos;
                    match self.markup_node() {
                        Ok(Some(n)) => out.push(n),
                        Ok(None) => {}
                        Err(Reported) => {
                            // Resume at the next child.
                            self.skip_until(|p| {
                                p.at(Punct::Lt)
                                    || p.at(Punct::LTmpl)
                                    || matches!(p.peek(), Tok::Str(_))
                            });
                        }
                    }
                    if self.pos == before {
                        self.bump();
                    }
                }
                Tok::Str(s) => {
                    let span = self.bump().span;
                    out.push(Node::Text(self.str_lit(s, span)));
                }
                Tok::P(Punct::LBrace) if self.at_p(1, Punct::DotDot) => {
                    let start = self.bump().span;
                    self.skip_until(|p| p.at(Punct::RBrace) || p.at(Punct::Lt));
                    let end = self.span();
                    self.eat(Punct::RBrace);
                    self.error(
                        Diagnostic::error(
                            start.to(end),
                            "`{..rest}` goes among an element's attributes, not its children",
                        )
                        .note("write it inside the tag: `<room weight={weight} {..rest}>`"),
                    );
                }
                Tok::P(Punct::LBrace) => {
                    self.bump();
                    match self.expr() {
                        Ok(e) => {
                            if self.eat(Punct::RBrace) {
                                out.push(Node::Expr(e));
                            } else {
                                self.expected("`}` to end the `{expression}` child");
                                self.skip_until(|_| false);
                                self.eat(Punct::RBrace);
                            }
                        }
                        Err(Reported) => {
                            self.skip_until(|_| false);
                            self.eat(Punct::RBrace);
                        }
                    }
                }
                Tok::P(Punct::RBrace) => return out,
                _ => {
                    let span = self.span();
                    let msg = if self.is_ident_at(0) {
                        format!(
                            "unquoted text in markup: found {}; text must be a quoted string (\"...\")",
                            self.found()
                        )
                    } else {
                        format!("unexpected {} in markup", self.found())
                    };
                    if !matches!(self.peek(), Tok::Error) {
                        self.error(Diagnostic::error(span, msg).note(CHILD_HELP));
                    }
                    // Skip the whole run of junk with one error.
                    while !self.at_eof()
                        && !matches!(
                            self.peek(),
                            Tok::P(Punct::Lt | Punct::LTmpl | Punct::LBrace | Punct::RBrace)
                                | Tok::Str(_)
                        )
                    {
                        self.bump();
                    }
                }
            }
        }
    }

    /// `{% for %}` or `{% if %}` (at `{%`). A stray closer is reported and consumed.
    fn template(&mut self) -> PResult<Option<Node>> {
        let open = self.expect(Punct::LTmpl, "to start a template block")?;
        let word = match self.peek() {
            Tok::Ident(w) => w.clone(),
            _ => {
                return Err(
                    self.expected_with("`for`, `if` or `pick` after `{%`", &[TEMPLATE_HELP])
                );
            }
        };
        match word.as_str() {
            "for" => {
                self.bump();
                let var = self.ident("a loop variable after `{% for`")?;
                if !self.eat_word("in") {
                    return Err(self.expected("`in` after the loop variable"));
                }
                let iter = self.expr()?;
                self.expect(Punct::RTmpl, "to end `{% for ... %}`")?;
                let body = self.children();
                self.tmpl_close(open, "endfor", "{% for %}");
                Ok(Some(Node::For(ForNode {
                    id: self.id(),
                    var,
                    iter,
                    body,
                    span: open.to(self.prev_span()),
                })))
            }
            "if" => {
                self.bump();
                let cond = self.expr()?;
                self.expect(Punct::RTmpl, "to end `{% if ... %}`")?;
                let mut branches = vec![(cond, self.children())];
                let mut else_body = None;
                loop {
                    if self.at(Punct::LTmpl) && self.word_at(1, "elif") && else_body.is_none() {
                        self.bump();
                        self.bump();
                        let cond = self.expr()?;
                        self.expect(Punct::RTmpl, "to end `{% elif ... %}`")?;
                        branches.push((cond, self.children()));
                    } else if self.at(Punct::LTmpl)
                        && self.word_at(1, "else")
                        && else_body.is_none()
                    {
                        self.bump();
                        self.bump();
                        self.expect(Punct::RTmpl, "after `{% else`")?;
                        else_body = Some(self.children());
                    } else {
                        break;
                    }
                }
                self.tmpl_close(open, "endif", "{% if %}");
                Ok(Some(Node::If(IfNode {
                    id: self.id(),
                    branches,
                    else_body,
                    span: open.to(self.prev_span()),
                })))
            }
            "pick" => {
                let mut branches = Vec::new();
                let mut opener = open;
                loop {
                    self.bump(); // `pick` or `or`
                    let word = if branches.is_empty() { "pick" } else { "or" };
                    let weight = self.pick_weight(word);
                    self.expect(Punct::RTmpl, &format!("to end `{{% {word} ... %}}`"))?;
                    let span = opener.to(self.prev_span());
                    branches.push(PickBranch {
                        weight,
                        body: self.children(),
                        span,
                    });
                    if self.at(Punct::LTmpl) && self.word_at(1, "or") {
                        opener = self.bump().span;
                    } else {
                        break;
                    }
                }
                self.tmpl_close(open, "endpick", "{% pick %}");
                Ok(Some(Node::Pick(PickNode {
                    id: self.id(),
                    branches,
                    span: open.to(self.prev_span()),
                })))
            }
            "elif" | "else" | "endif" | "endfor" | "or" | "endpick" => {
                self.error(Diagnostic::error(
                    open.to(self.span()),
                    format!("`{{% {word} %}}` without a matching opening block"),
                ));
                self.bump();
                self.eat(Punct::RTmpl);
                Ok(None)
            }
            _ => Err(self.expected_with("`for`, `if` or `pick` after `{%`", &[TEMPLATE_HELP])),
        }
    }

    /// The optional `weight N` of a `{% pick %}` / `{% or %}` branch (a positive int literal;
    /// default 1). Problems are reported and give weight 1.
    fn pick_weight(&mut self, word: &str) -> u32 {
        if !self.at_word("weight") {
            if !self.at(Punct::RTmpl) {
                self.expected_with(
                    &format!("`%}}` or `weight N` after `{{% {word}`"),
                    &["a branch may give its weight, a positive whole number: `{% or weight 3 %}` (the default is 1)"],
                );
                self.skip_until(|p| p.at(Punct::RTmpl));
            }
            return 1;
        }
        self.bump();
        let tok = self.token(0);
        match &tok.tok {
            Tok::Int(n) if (1..=1_000_000).contains(n) => {
                let n = *n as u32;
                self.bump();
                n
            }
            _ => {
                let found = self.found();
                self.error(
                    Diagnostic::error(
                        tok.span,
                        format!("a pick weight is a positive whole number, found {found}"),
                    )
                    .note("e.g. `{% or weight 3 %}`: that branch is 3 times as likely as a branch of weight 1 (at most 1000000)"),
                );
                if !self.at(Punct::RTmpl) {
                    self.bump();
                }
                1
            }
        }
    }

    /// Expects `{% word %}`; if something else is there, reports it and leaves it for the parent.
    fn tmpl_close(&mut self, open: Span, word: &str, block: &str) {
        if self.at(Punct::LTmpl) && self.word_at(1, word) {
            self.bump();
            self.bump();
            if !self.eat(Punct::RTmpl) {
                self.expected(&format!("`%}}` after `{{% {word}`"));
            }
            return;
        }
        let other = ["endif", "endfor", "endpick"]
            .into_iter()
            .find(|w| *w != word && self.at(Punct::LTmpl) && self.word_at(1, w));
        if let Some(other) = other {
            // The wrong closer: report it, and let it close this block anyway.
            self.error(
                Diagnostic::error(
                    self.span().to(self.token(1).span),
                    format!("expected `{{% {word} %}}`, found `{{% {other} %}}`"),
                )
                .label(open, format!("the {block} starts here")),
            );
            self.bump();
            self.bump();
            self.eat(Punct::RTmpl);
            return;
        }
        self.error(
            Diagnostic::error(
                self.span(),
                format!("expected `{{% {word} %}}`, found {}", self.found()),
            )
            .label(open, format!("the {block} starts here")),
        );
    }
}
