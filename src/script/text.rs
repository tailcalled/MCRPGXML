//! Runtime text: interpolated strings (`"{lamps_lit} of 4 lamps"`) as chat components.
//!
//! An `int` is shown with a score component. Values that print as words or need formatting
//! are split into cases, one command per combination, each under an `execute if score`
//! condition: a `bool` (`true`/`false`), an enum (its variant name) and a `real` (sign, whole
//! part, then two decimal digits from score components: `-1.05`, `0.40`, as the compiler's
//! own `Fixed` display prints them). At most [`MAX_CASES`] lines per piece of text.
//!
//! Styled text (`<text><gold>...</gold></text>`, `crate::syntax::rich`) is a
//! [`Piece::Styled`] around its pieces: everything inside gets its style (a score inside
//! `<b>...</b>` is bold); an inner style adds to the outer one.

use super::ir::{Emitter, Ir, Num, Opnd};
use crate::datapack::Function;
use crate::expand::value::Fixed;
use crate::syntax::rich::{Rich, Style};
use crate::version::commands::{self as cmd, TextPart};

/// `part` in `style`: a colour alone on plain text stays a coloured text part (what chat
/// lines always used); anything else is a styled part.
fn styled(part: TextPart, style: &Style) -> TextPart {
    if *style == Style::default() {
        return part;
    }
    match part {
        TextPart::Text { text, color: None } if style.is_color_only() => TextPart::Text {
            text,
            color: style.color.map(String::from),
        },
        p => TextPart::Styled(Box::new(p), style.clone()),
    }
}

/// Most command variants one text may need (product of its cases).
pub const MAX_CASES: usize = 16;

/// A piece of runtime text.
#[derive(Clone, PartialEq, Debug)]
pub enum Piece {
    Lit(String),
    /// An int score.
    Int(Ir),
    /// A real (hundredths).
    Real(Ir),
    /// A value shown as one of these words (bool: `false`/`true`; enum: its variants).
    Word(Ir, Vec<String>),
    /// One of these texts, by the value of `Ir` (0 is the first): a runtime `|` choice
    /// (`"Hello." | "Again?"`, drawn by `random value` each time the text is shown).
    Pick(Ir, Vec<Vec<Piece>>),
    /// These pieces in a style (a style element of `<text>`).
    Styled(Style, Vec<Piece>),
}

impl Piece {
    pub fn of_num(ir: Ir) -> Piece {
        match (ir.num(), ir.as_const()) {
            (Num::Int, Some(v)) => Piece::Lit(v.to_string()),
            (Num::Real, Some(v)) => Piece::Lit(Fixed(v).to_string()),
            (Num::Bool, Some(v)) => Piece::Lit((v != 0).to_string()),
            (Num::Int, None) => Piece::Int(ir),
            (Num::Real, None) => Piece::Real(ir),
            (Num::Bool, None) => Piece::Word(ir, vec!["false".into(), "true".into()]),
            // Enum names are filled in by the caller ([`Piece::enum_words`]).
            (Num::Enum(_), _) => Piece::Word(ir, Vec::new()),
        }
    }

    /// Styled text known when compiled, as pieces.
    pub fn of_rich(r: &[Rich]) -> Vec<Piece> {
        r.iter()
            .map(|x| match x {
                Rich::Text(t) => Piece::Lit(t.clone()),
                Rich::Span(st, xs) => Piece::Styled(st.clone(), Piece::of_rich(xs)),
            })
            .collect()
    }

    /// The styled text, if it has no runtime parts.
    pub fn rich(pieces: &[Piece]) -> Option<Vec<Rich>> {
        let mut out = Vec::new();
        for p in pieces {
            match p {
                Piece::Lit(t) => crate::syntax::rich::push(&mut out, [Rich::Text(t.clone())]),
                Piece::Styled(st, ps) => out.push(Rich::Span(st.clone(), Piece::rich(ps)?)),
                _ => return None,
            }
        }
        Some(out)
    }

    /// Joins adjacent literals.
    pub fn merge(pieces: Vec<Piece>) -> Vec<Piece> {
        let mut out: Vec<Piece> = Vec::new();
        for p in pieces {
            match (out.last_mut(), p) {
                (_, Piece::Lit(s)) if s.is_empty() => {}
                (Some(Piece::Lit(a)), Piece::Lit(b)) => a.push_str(&b),
                (_, p) => out.push(p),
            }
        }
        out
    }

    /// Whether computing the text calls a user function.
    pub fn has_call(pieces: &[Piece]) -> bool {
        pieces.iter().any(|p| match p {
            Piece::Lit(_) => false,
            Piece::Int(ir) | Piece::Real(ir) | Piece::Word(ir, _) => ir.has_call(),
            Piece::Pick(ir, alts) => ir.has_call() || alts.iter().any(|a| Piece::has_call(a)),
            Piece::Styled(_, ps) => Piece::has_call(ps),
        })
    }

    /// How many command variants the text needs (one per combination of its cases).
    fn cases(pieces: &[Piece]) -> usize {
        pieces.iter().fold(1usize, |n, p| {
            n.saturating_mul(match p {
                Piece::Real(_) => 2,
                Piece::Word(_, words) => words.len().max(1),
                Piece::Pick(_, alts) => alts
                    .iter()
                    .fold(0usize, |m, a| m.saturating_add(Piece::cases(a))),
                Piece::Styled(_, ps) => Piece::cases(ps),
                _ => 1,
            })
        })
    }

    /// The plain text, if it has no runtime parts.
    pub fn plain(pieces: &[Piece]) -> Option<String> {
        let mut s = String::new();
        for p in pieces {
            match p {
                Piece::Lit(t) => s.push_str(t),
                _ => return None,
            }
        }
        Some(s)
    }
}

/// One way the text can come out: the parts, under these conditions.
struct Variant {
    conds: Vec<String>,
    parts: Vec<TextPart>,
}

/// Emits `make(component)` for `pieces`, prefixed by `prefix` parts (a speaker's name...).
/// Returns `false` if the text needs more than [`MAX_CASES`] variants (nothing is emitted).
pub fn emit(
    e: &mut Emitter<'_>,
    f: &mut Function,
    prefix: &[TextPart],
    pieces: &[Piece],
    make: &dyn Fn(&str) -> String,
) -> bool {
    if Piece::cases(pieces) > MAX_CASES {
        return false;
    }
    let start = vec![Variant {
        conds: Vec::new(),
        parts: prefix.to_vec(),
    }];
    let variants = expand(e, f, start, pieces, &Style::default());
    for v in variants {
        let parts = merge_parts(v.parts);
        let line = make(&cmd::text_component(&parts));
        if v.conds.is_empty() {
            f.cmd(line);
        } else {
            f.cmd(cmd::when(&v.conds.join(" "), &line));
        }
    }
    true
}

/// Every way `pieces` can come out after each of `variants`.
fn expand(
    e: &mut Emitter<'_>,
    f: &mut Function,
    mut variants: Vec<Variant>,
    pieces: &[Piece],
    style: &Style,
) -> Vec<Variant> {
    let obj = e.names.var_obj.clone();
    let st = style.clone();
    for p in pieces {
        match p {
            Piece::Lit(t) => {
                for v in &mut variants {
                    v.parts.push(styled(TextPart::plain(t), &st));
                }
            }
            Piece::Styled(inner, ps) => {
                variants = expand(e, f, variants, ps, &st.within(inner));
            }
            Piece::Int(ir) => {
                let h = score(e, f, ir);
                for v in &mut variants {
                    v.parts.push(styled(
                        TextPart::Score {
                            holder: h.0.clone(),
                            objective: h.1.clone(),
                        },
                        &st,
                    ));
                }
            }
            Piece::Real(ir) => {
                // |x| split into whole part and two digits.
                let (xn, xo) = score(e, f, ir);
                let a = e.temp();
                f.cmd(cmd::score_op(&a.name, &a.obj, "=", &xn, &xo));
                let m1 = e.temp();
                f.cmd(cmd::score_set(&m1.name, &m1.obj, -1));
                f.cmd(cmd::when(
                    &cmd::matches(&xn, &xo, "..-1"),
                    &cmd::score_op(&a.name, &a.obj, "*=", &m1.name, &m1.obj),
                ));
                let c = e.temp();
                f.cmd(cmd::score_set(&c.name, &c.obj, 100));
                let whole = e.temp();
                f.cmd(cmd::score_op(&whole.name, &whole.obj, "=", &a.name, &a.obj));
                f.cmd(cmd::score_op(
                    &whole.name,
                    &whole.obj,
                    "/=",
                    &c.name,
                    &c.obj,
                ));
                f.cmd(cmd::score_op(&a.name, &a.obj, "%=", &c.name, &c.obj));
                f.cmd(cmd::score_set(&c.name, &c.obj, 10));
                let tens = e.temp();
                f.cmd(cmd::score_op(&tens.name, &tens.obj, "=", &a.name, &a.obj));
                f.cmd(cmd::score_op(&tens.name, &tens.obj, "/=", &c.name, &c.obj));
                f.cmd(cmd::score_op(&a.name, &a.obj, "%=", &c.name, &c.obj));
                let sc = |h: &crate::script::Holder| {
                    styled(
                        TextPart::Score {
                            holder: h.name.clone(),
                            objective: obj.clone(),
                        },
                        &st,
                    )
                };
                let mut next = Vec::new();
                for v in variants {
                    for neg in [true, false] {
                        let mut conds = v.conds.clone();
                        conds.push(if neg {
                            cmd::matches(&xn, &xo, "..-1")
                        } else {
                            cmd::not_matches(&xn, &xo, "..-1")
                        });
                        let mut parts = v.parts.clone();
                        if neg {
                            parts.push(styled(TextPart::plain("-"), &st));
                        }
                        parts.push(sc(&whole));
                        parts.push(styled(TextPart::plain("."), &st));
                        parts.push(sc(&tens));
                        parts.push(sc(&a));
                        next.push(Variant { conds, parts });
                    }
                }
                variants = next;
            }
            Piece::Word(ir, words) => {
                let (hn, ho) = score(e, f, ir);
                let mut next = Vec::new();
                for v in variants {
                    for (i, w) in words.iter().enumerate() {
                        let mut conds = v.conds.clone();
                        conds.push(cmd::matches(&hn, &ho, &i.to_string()));
                        let mut parts = v.parts.clone();
                        parts.push(styled(TextPart::plain(w), &st));
                        next.push(Variant { conds, parts });
                    }
                }
                variants = next;
            }
            Piece::Pick(ir, alts) => {
                // The draw is stored once; each alternative continues every variant so far.
                let (hn, ho) = score(e, f, ir);
                let mut next = Vec::new();
                for (i, alt) in alts.iter().enumerate() {
                    let under: Vec<Variant> = variants
                        .iter()
                        .map(|v| {
                            let mut conds = v.conds.clone();
                            conds.push(cmd::matches(&hn, &ho, &i.to_string()));
                            Variant {
                                conds,
                                parts: v.parts.clone(),
                            }
                        })
                        .collect();
                    next.extend(expand(e, f, under, alt, &st));
                }
                variants = next;
            }
        }
    }
    variants
}

/// The holder and objective of a score holding `ir`.
fn score(e: &mut Emitter<'_>, f: &mut Function, ir: &Ir) -> (String, String) {
    match e.eval(f, ir) {
        Opnd::Score(h) => (h.name, h.obj),
        Opnd::Const(c) => {
            let t = e.temp();
            f.cmd(cmd::score_set(&t.name, &t.obj, c));
            (t.name, t.obj)
        }
    }
}

/// Joins adjacent plain parts.
fn merge_parts(parts: Vec<TextPart>) -> Vec<TextPart> {
    let mut out: Vec<TextPart> = Vec::new();
    for p in parts {
        match (out.last_mut(), p) {
            (
                Some(TextPart::Text {
                    text: a,
                    color: None,
                }),
                TextPart::Text {
                    text: b,
                    color: None,
                },
            ) => a.push_str(&b),
            (_, p) => out.push(p),
        }
    }
    out
}
