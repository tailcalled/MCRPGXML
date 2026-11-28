//! The lexer: source text to tokens, shared by the script and markup halves of the language.
//!
//! One token set serves both halves because markup has no free text: prose is always a quoted
//! string, so a tag like `<lamp_column height={5}/>` lexes into ordinary punctuation and words.
//! Keywords are not distinguished here; the parser recognises them by context, so words like
//! `style`, `on`, `test` or `choose` stay usable as attribute and member names.
//!
//! Strings are lexed with their `{expr}` interpolations already split out: each interpolation
//! becomes its own token list, which the parser parses as an expression.
//!
//! Each token records whether whitespace or a comment came right before it. The parser uses that
//! only for diagnostics (e.g. spotting the old `lamp:hollowmere` syntax in an expression).

use super::diag::Diagnostic;
use super::source::{FileId, Span};

#[derive(Clone, PartialEq, Debug)]
pub enum Tok {
    /// A word: identifier or (contextual) keyword.
    Ident(String),
    Int(i64),
    /// A decimal number, kept as written (`real` is fixed-point; the checker converts it).
    Real(String),
    /// `2s`, `1.5s`, `10t`: the number as written, and the unit.
    Duration(String, DurationUnit),
    /// `7x7`: width x depth.
    Size(i64, i64),
    Str(LexStr),
    /// `#name`, a global id reference.
    HashId(String),
    P(Punct),
    /// A malformed token; the lexer already reported it.
    Error,
    Eof,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DurationUnit {
    Seconds,
    Ticks,
}

#[derive(Clone, PartialEq, Debug)]
pub struct LexStr {
    pub raw: bool,
    pub parts: Vec<LexStrPart>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum LexStrPart {
    Lit(String, Span),
    /// The tokens between `{` and `}` (ending with an `Eof` token), and the span of the braces.
    Interp(Vec<Token>, Span),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Punct {
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    /// `{%`
    LTmpl,
    /// `%}`
    RTmpl,
    Lt,
    Gt,
    Le,
    Ge,
    EqEq,
    Ne,
    Eq,
    PlusEq,
    MinusEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Tilde,
    Pipe,
    OrOr,
    AndAnd,
    Bang,
    Dot,
    DotDot,
    DotDotEq,
    Comma,
    Semi,
    Colon,
    Arrow,
    FatArrow,
    Question,
}

impl Punct {
    pub fn text(self) -> &'static str {
        use Punct::*;
        match self {
            LBrace => "{",
            RBrace => "}",
            LParen => "(",
            RParen => ")",
            LBracket => "[",
            RBracket => "]",
            LTmpl => "{%",
            RTmpl => "%}",
            Lt => "<",
            Gt => ">",
            Le => "<=",
            Ge => ">=",
            EqEq => "==",
            Ne => "!=",
            Eq => "=",
            PlusEq => "+=",
            MinusEq => "-=",
            Plus => "+",
            Minus => "-",
            Star => "*",
            Slash => "/",
            Percent => "%",
            Tilde => "~",
            Pipe => "|",
            OrOr => "||",
            AndAnd => "&&",
            Bang => "!",
            Dot => ".",
            DotDot => "..",
            DotDotEq => "..=",
            Comma => ",",
            Semi => ";",
            Colon => ":",
            Arrow => "->",
            FatArrow => "=>",
            Question => "?",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    /// Whitespace or a comment directly precedes this token.
    pub space_before: bool,
    /// A line break comes before this token (used to recover from a missing `;`).
    pub line_break_before: bool,
}

/// How a token is named in "found ..." messages.
pub fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Ident(w) => format!("`{w}`"),
        Tok::Int(n) => format!("number `{n}`"),
        Tok::Real(r) => format!("number `{r}`"),
        Tok::Duration(n, DurationUnit::Seconds) => format!("duration `{n}s`"),
        Tok::Duration(n, DurationUnit::Ticks) => format!("duration `{n}t`"),
        Tok::Size(w, d) => format!("size `{w}x{d}`"),
        Tok::Str(_) => "a string".into(),
        Tok::HashId(id) => format!("`#{id}`"),
        Tok::P(p) => format!("`{}`", p.text()),
        Tok::Error => "an invalid token".into(),
        Tok::Eof => "the end of the file".into(),
    }
}

/// Lexes a whole file. The result always ends with an `Eof` token.
pub fn lex(file: FileId, text: &str, diags: &mut Vec<Diagnostic>) -> Vec<Token> {
    let mut lx = Lexer {
        file,
        src: text.as_bytes(),
        text,
        pos: 0,
        diags,
    };
    lx.tokens(None)
}

struct Lexer<'a, 'd> {
    file: FileId,
    src: &'a [u8],
    text: &'a str,
    pos: usize,
    diags: &'d mut Vec<Diagnostic>,
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

impl Lexer<'_, '_> {
    fn span(&self, start: usize) -> Span {
        Span::new(self.file, start, self.pos)
    }

    fn peek(&self, ahead: usize) -> u8 {
        self.src.get(self.pos + ahead).copied().unwrap_or(0)
    }

    fn error(&mut self, span: Span, msg: impl Into<String>) {
        self.diags.push(Diagnostic::error(span, msg));
    }

    /// Lexes tokens until the end of input, or, inside a string interpolation (`interp_open` is
    /// the span of its `{`), until the `}` that closes it (consumed, not returned).
    fn tokens(&mut self, interp_open: Option<Span>) -> Vec<Token> {
        let mut out = Vec::new();
        let mut depth = 0usize;
        loop {
            let trivia_start = self.pos;
            let space_before = self.skip_trivia();
            let line_break_before = self.text[trivia_start..self.pos].contains('\n');
            let start = self.pos;
            if self.pos >= self.src.len() {
                if let Some(open) = interp_open {
                    self.error(open, "unclosed `{` in a string interpolation")
                }
                out.push(Token {
                    tok: Tok::Eof,
                    span: self.span(start),
                    space_before,
                    line_break_before,
                });
                return out;
            }
            if interp_open.is_some() {
                match self.peek(0) {
                    b'{' => depth += 1,
                    b'}' if depth == 0 => {
                        out.push(Token {
                            tok: Tok::Eof,
                            span: Span::new(self.file, start, start),
                            space_before,
                            line_break_before,
                        });
                        self.pos += 1;
                        return out;
                    }
                    b'}' => depth -= 1,
                    _ => {}
                }
            }
            let tok = self.token();
            out.push(Token {
                tok,
                span: self.span(start),
                space_before,
                line_break_before,
            });
        }
    }

    /// Skips whitespace and comments; returns whether anything was skipped.
    fn skip_trivia(&mut self) -> bool {
        let begin = self.pos;
        loop {
            match (self.peek(0), self.peek(1)) {
                (b' ' | b'\t' | b'\n' | b'\r', _) => self.pos += 1,
                (b'/', b'/') => {
                    while self.pos < self.src.len() && self.src[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                }
                (b'/', b'*') => {
                    let start = self.pos;
                    self.pos += 2;
                    loop {
                        if self.pos >= self.src.len() {
                            let span = Span::new(self.file, start, start + 2);
                            self.error(span, "unclosed block comment: `/*` has no matching `*/`");
                            break;
                        }
                        if self.peek(0) == b'*' && self.peek(1) == b'/' {
                            self.pos += 2;
                            break;
                        }
                        self.pos += 1;
                    }
                }
                _ => return self.pos > begin,
            }
        }
    }

    fn token(&mut self) -> Tok {
        let c = self.peek(0);
        if c == b'r' && self.peek(1) == b'"' {
            self.pos += 1;
            return self.raw_string();
        }
        if is_ident_start(c) {
            let start = self.pos;
            while is_ident_continue(self.peek(0)) {
                self.pos += 1;
            }
            return Tok::Ident(self.text[start..self.pos].to_string());
        }
        if c.is_ascii_digit() {
            return self.number();
        }
        if c == b'"' {
            return self.string();
        }
        if c == b'#' {
            let start = self.pos;
            self.pos += 1;
            if is_ident_start(self.peek(0)) {
                let s = self.pos;
                while is_ident_continue(self.peek(0)) {
                    self.pos += 1;
                }
                return Tok::HashId(self.text[s..self.pos].to_string());
            }
            let span = self.span(start);
            self.error(
                span,
                "expected a name right after `#` (a global id, like `#mira`)",
            );
            return Tok::Error;
        }
        use Punct::*;
        let two = (c, self.peek(1));
        let (p, len) = match two {
            (b'.', b'.') if self.peek(2) == b'=' => (DotDotEq, 3),
            (b'.', b'.') => (DotDot, 2),
            (b'{', b'%') => (LTmpl, 2),
            (b'%', b'}') => (RTmpl, 2),
            (b'<', b'=') => (Le, 2),
            (b'>', b'=') => (Ge, 2),
            (b'=', b'=') => (EqEq, 2),
            (b'!', b'=') => (Ne, 2),
            (b'+', b'=') => (PlusEq, 2),
            (b'-', b'=') => (MinusEq, 2),
            (b'-', b'>') => (Arrow, 2),
            (b'=', b'>') => (FatArrow, 2),
            (b'|', b'|') => (OrOr, 2),
            (b'&', b'&') => (AndAnd, 2),
            (b'{', _) => (LBrace, 1),
            (b'}', _) => (RBrace, 1),
            (b'(', _) => (LParen, 1),
            (b')', _) => (RParen, 1),
            (b'[', _) => (LBracket, 1),
            (b']', _) => (RBracket, 1),
            (b'<', _) => (Lt, 1),
            (b'>', _) => (Gt, 1),
            (b'=', _) => (Eq, 1),
            (b'+', _) => (Plus, 1),
            (b'-', _) => (Minus, 1),
            (b'*', _) => (Star, 1),
            (b'/', _) => (Slash, 1),
            (b'%', _) => (Percent, 1),
            (b'~', _) => (Tilde, 1),
            (b'|', _) => (Pipe, 1),
            (b'!', _) => (Bang, 1),
            (b'.', _) => (Dot, 1),
            (b',', _) => (Comma, 1),
            (b';', _) => (Semi, 1),
            (b':', _) => (Colon, 1),
            (b'?', _) => (Question, 1),
            _ => {
                let start = self.pos;
                let ch = self.text[start..].chars().next().unwrap_or('\0');
                self.pos += ch.len_utf8().max(1);
                let span = self.span(start);
                let msg = if ch == '\'' {
                    "unexpected `'`: strings use double quotes (\"...\")".to_string()
                } else {
                    format!("unexpected character `{ch}`")
                };
                self.error(span, msg);
                return Tok::Error;
            }
        };
        self.pos += len;
        Tok::P(p)
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while self.peek(0).is_ascii_digit() {
            self.pos += 1;
        }
        start
    }

    fn int_value(&mut self, start: usize) -> Option<i64> {
        let text = &self.text[start..self.pos];
        match text.parse::<i64>() {
            Ok(n) => Some(n),
            Err(_) => {
                let span = self.span(start);
                self.error(span, format!("number `{text}` is too large"));
                None
            }
        }
    }

    fn number(&mut self) -> Tok {
        let start = self.digits();
        let mut is_real = false;
        // `1.5` is a real; `1..5` is a range, so a dot must be followed by a digit.
        if self.peek(0) == b'.' && self.peek(1).is_ascii_digit() {
            self.pos += 1;
            self.digits();
            is_real = true;
        }
        let num_end = self.pos;
        let num = self.text[start..num_end].to_string();
        // Size: `7x7`.
        if !is_real && self.peek(0) == b'x' && self.peek(1).is_ascii_digit() {
            let Some(w) = self.int_value(start) else {
                return Tok::Error;
            };
            self.pos += 1;
            let ds = self.digits();
            if is_ident_continue(self.peek(0)) {
                return self.bad_suffix(start, num_end);
            }
            let Some(d) = self.int_value(ds) else {
                return Tok::Error;
            };
            return Tok::Size(w, d);
        }
        if is_ident_start(self.peek(0)) {
            let unit = match self.peek(0) {
                b's' => Some(DurationUnit::Seconds),
                b't' => Some(DurationUnit::Ticks),
                _ => None,
            };
            if let Some(unit) = unit
                && !is_ident_continue(self.peek(1))
            {
                self.pos += 1;
                return Tok::Duration(num, unit);
            }
            return self.bad_suffix(start, num_end);
        }
        if is_real {
            Tok::Real(num)
        } else {
            match self.int_value(start) {
                Some(n) => Tok::Int(n),
                None => Tok::Error,
            }
        }
    }

    fn bad_suffix(&mut self, start: usize, num_end: usize) -> Tok {
        while is_ident_continue(self.peek(0)) {
            self.pos += 1;
        }
        let span = self.span(start);
        let suffix = self.text[num_end..self.pos].to_string();
        self.diags.push(
            Diagnostic::error(span, format!("unknown suffix `{suffix}` on a number"))
                .note("allowed: `s` (seconds, `2s`), `t` (ticks, `10t`), or a size like `7x7`"),
        );
        Tok::Error
    }

    fn raw_string(&mut self) -> Tok {
        // At the opening quote.
        let open = self.pos;
        self.pos += 1;
        let start = self.pos;
        while self.pos < self.src.len() && self.src[self.pos] != b'"' {
            self.pos += 1;
        }
        let lit_span = self.span(start);
        let value = self.text[start..self.pos].to_string();
        if self.pos >= self.src.len() {
            let span = Span::new(self.file, open - 1, open + 1);
            self.error(span, "unclosed raw string: `r\"` has no closing `\"`");
        } else {
            self.pos += 1;
        }
        Tok::Str(LexStr {
            raw: true,
            parts: vec![LexStrPart::Lit(value, lit_span)],
        })
    }

    fn string(&mut self) -> Tok {
        let open = self.pos;
        self.pos += 1;
        let mut parts = Vec::new();
        let mut lit = String::new();
        let mut lit_start = self.pos;
        let end;
        loop {
            if self.pos >= self.src.len() {
                let span = Span::new(self.file, open, open + 1);
                self.error(span, "unclosed string: this `\"` has no closing `\"`");
                end = self.pos;
                break;
            }
            match self.peek(0) {
                b'"' => {
                    end = self.pos;
                    self.pos += 1;
                    break;
                }
                b'\\' => {
                    let esc_start = self.pos;
                    self.pos += 1;
                    match self.peek(0) {
                        c @ (b'{' | b'}' | b'"' | b'\\') => {
                            lit.push(c as char);
                            self.pos += 1;
                        }
                        _ => {
                            let ch = self.text[self.pos..].chars().next().unwrap_or('\0');
                            self.pos += ch.len_utf8().max(1);
                            let span = self.span(esc_start);
                            self.diags.push(
                                Diagnostic::error(span, format!("unknown escape `\\{ch}`"))
                                    .note("allowed escapes: `\\{`, `\\}`, `\\\"`, `\\\\`"),
                            );
                        }
                    }
                }
                b'{' => {
                    if !lit.is_empty() || parts.is_empty() {
                        let span = Span::new(self.file, lit_start, self.pos);
                        parts.push(LexStrPart::Lit(std::mem::take(&mut lit), span));
                    }
                    let brace = self.pos;
                    self.pos += 1;
                    let open_span = Span::new(self.file, brace, brace + 1);
                    let toks = self.tokens(Some(open_span));
                    parts.push(LexStrPart::Interp(toks, self.span(brace)));
                    lit_start = self.pos;
                }
                _ => {
                    let ch = self.text[self.pos..].chars().next().unwrap_or('\0');
                    lit.push(ch);
                    self.pos += ch.len_utf8().max(1);
                }
            }
        }
        if !lit.is_empty() || parts.is_empty() {
            parts.push(LexStrPart::Lit(
                lit,
                Span::new(self.file, lit_start, end.max(lit_start)),
            ));
        }
        Tok::Str(LexStr { raw: false, parts })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(src: &str) -> (Vec<Tok>, Vec<Diagnostic>) {
        let mut d = Vec::new();
        let t = lex(FileId(0), src, &mut d);
        (t.into_iter().map(|t| t.tok).collect(), d)
    }

    #[test]
    fn numbers_ranges_durations_and_sizes() {
        let (t, d) = toks("0..2~4 1.25 2s 10t 7x7 1..=3");
        assert!(d.is_empty(), "{d:?}");
        use Punct::*;
        assert_eq!(
            t,
            vec![
                Tok::Int(0),
                Tok::P(DotDot),
                Tok::Int(2),
                Tok::P(Tilde),
                Tok::Int(4),
                Tok::Real("1.25".into()),
                Tok::Duration("2".into(), DurationUnit::Seconds),
                Tok::Duration("10".into(), DurationUnit::Ticks),
                Tok::Size(7, 7),
                Tok::Int(1),
                Tok::P(DotDotEq),
                Tok::Int(3),
                Tok::Eof,
            ]
        );
    }

    #[test]
    fn template_delimiters_and_comments() {
        let (t, d) = toks("{% if a %} /* x */ // y\n </b>");
        assert!(d.is_empty());
        use Punct::*;
        assert_eq!(
            t,
            vec![
                Tok::P(LTmpl),
                Tok::Ident("if".into()),
                Tok::Ident("a".into()),
                Tok::P(RTmpl),
                Tok::P(Lt),
                Tok::P(Slash),
                Tok::Ident("b".into()),
                Tok::P(Gt),
                Tok::Eof,
            ]
        );
    }

    #[test]
    fn string_interpolation_is_split_into_parts() {
        let (t, d) = toks(r#""a {n + 1} b \{c\}" r"raw {x}""#);
        assert!(d.is_empty(), "{d:?}");
        let Tok::Str(s) = &t[0] else { panic!() };
        assert!(!s.raw);
        assert_eq!(s.parts.len(), 3);
        assert!(matches!(&s.parts[0], LexStrPart::Lit(l, _) if l == "a "));
        let LexStrPart::Interp(inner, _) = &s.parts[1] else {
            panic!()
        };
        assert_eq!(inner.len(), 4); // n + 1 Eof
        assert!(matches!(&s.parts[2], LexStrPart::Lit(l, _) if l == " b {c}"));
        let Tok::Str(r) = &t[1] else { panic!() };
        assert!(r.raw);
        assert!(matches!(&r.parts[0], LexStrPart::Lit(l, _) if l == "raw {x}"));
    }

    #[test]
    fn nested_strings_inside_interpolation() {
        let (t, d) = toks(r#""x{if a { "}" } else { "b" }}y""#);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(t.len(), 2);
        let Tok::Str(s) = &t[0] else { panic!() };
        assert_eq!(s.parts.len(), 3);
    }

    #[test]
    fn errors_bad_suffix_and_unclosed_string() {
        let (_, d) = toks("5m \"open");
        assert_eq!(d.len(), 2);
        assert!(d[0].message.contains("unknown suffix `m`"));
        assert!(d[1].message.contains("unclosed string"));
    }

    #[test]
    fn space_before_is_recorded() {
        let mut d = Vec::new();
        let t = lex(FileId(0), "a:b c: d", &mut d);
        let spaces: Vec<bool> = t.iter().map(|t| t.space_before).collect();
        assert_eq!(spaces, vec![false, false, false, true, false, true, false]);
    }
}
