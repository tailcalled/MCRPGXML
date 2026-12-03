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
//! `<b>...</b>` is bold); an inner style adds to the outer one. A hover text that shows
//! runtime values is a [`Piece::Hover`]: a full text component (scores as score components,
//! the game fills them in when the line is sent [JAR `ComponentUtils.resolveStyle` resolves a
//! `show_text` hover's component]); a click action with a runtime `bool` or enum is a
//! [`Piece::Click`], one command per case, since a click's command is a plain string.

use super::ir::{Emitter, Ir, Num, Opnd};
use crate::datapack::Function;
use crate::expand::value::Fixed;
use crate::syntax::rich::{Rich, Style};
use crate::version::commands::{self as cmd, TextPart};

/// The style text is shown in: a compile-time [`Style`], and a hover text with runtime parts
/// (one variant of it), which wins over the style's own hover.
#[derive(Clone, Default)]
struct Ctx {
    style: Style,
    hover: Option<Vec<TextPart>>,
}

/// `part` in `cx`: a colour alone on plain text stays a coloured text part (what chat
/// lines always used); anything else is a styled part.
fn styled(part: TextPart, cx: &Ctx) -> TextPart {
    let style = &cx.style;
    let part = if *style == Style::default() {
        part
    } else {
        match part {
            TextPart::Text { text, color: None } if style.is_color_only() => TextPart::Text {
                text,
                color: style.color.map(String::from),
            },
            p => TextPart::Styled(Box::new(p), style.clone()),
        }
    };
    match &cx.hover {
        Some(h) => TextPart::Hovered(Box::new(part), h.clone()),
        None => part,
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
    /// These pieces (the second) with a hover text that shows runtime values (the first).
    Hover(Vec<Piece>, Vec<Piece>),
    /// These pieces (the last) with a click action (`run`, `url`, `copy`, `suggest`) whose
    /// value has runtime words in it (a `bool`, an enum): one command per case.
    Click(String, Vec<Piece>, Vec<Piece>),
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
            Piece::Hover(h, ps) | Piece::Click(_, h, ps) => {
                Piece::has_call(h) || Piece::has_call(ps)
            }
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
                Piece::Hover(h, ps) | Piece::Click(_, h, ps) => {
                    Piece::cases(h).saturating_mul(Piece::cases(ps))
                }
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
    let variants = expand(e, f, start, pieces, &Ctx::default());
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
    cx: &Ctx,
) -> Vec<Variant> {
    let obj = e.names.var_obj.clone();
    let st = cx.clone();
    for p in pieces {
        match p {
            Piece::Lit(t) => {
                for v in &mut variants {
                    v.parts.push(styled(TextPart::plain(t), &st));
                }
            }
            Piece::Styled(inner, ps) => {
                let mut inner_cx = Ctx {
                    style: st.style.within(inner),
                    hover: st.hover.clone(),
                };
                // An inner hover known when compiled wins over an outer runtime one.
                if inner.hover.is_some() {
                    inner_cx.hover = None;
                }
                variants = expand(e, f, variants, ps, &inner_cx);
            }
            Piece::Hover(h, ps) => {
                // Each way the hover text can come out continues every variant so far.
                let start = vec![Variant {
                    conds: Vec::new(),
                    parts: Vec::new(),
                }];
                let hovers = expand(e, f, start, h, &Ctx::default());
                let mut next = Vec::new();
                for hv in hovers {
                    let under = with_conds(&variants, &hv.conds);
                    let inner_cx = Ctx {
                        style: Style {
                            hover: None,
                            ..st.style.clone()
                        },
                        hover: Some(merge_parts(hv.parts)),
                    };
                    next.extend(expand(e, f, under, ps, &inner_cx));
                }
                variants = next;
            }
            Piece::Click(attr, v, ps) => {
                // A click's value is a plain string: one variant per way it comes out.
                let start = vec![Variant {
                    conds: Vec::new(),
                    parts: Vec::new(),
                }];
                let values = expand(e, f, start, v, &Ctx::default());
                let mut next = Vec::new();
                for cv in values {
                    let text: String = cv
                        .parts
                        .iter()
                        .map(|p| match p {
                            TextPart::Text { text, .. } => text.as_str(),
                            // A score can't be a click's string (the checker rejects it).
                            _ => "",
                        })
                        .collect();
                    let under = with_conds(&variants, &cv.conds);
                    let mut inner_cx = st.clone();
                    inner_cx.style.click = crate::syntax::rich::Click::new(attr, text);
                    next.extend(expand(e, f, under, ps, &inner_cx));
                }
                variants = next;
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

/// `variants` with `conds` added to each.
fn with_conds(variants: &[Variant], conds: &[String]) -> Vec<Variant> {
    variants
        .iter()
        .map(|v| Variant {
            conds: v.conds.iter().chain(conds).cloned().collect(),
            parts: v.parts.clone(),
        })
        .collect()
}

/// The holder and objective of a score holding `ir`.
fn score(e: &mut Emitter<'_>, f: &mut Function, ir: &Ir) -> (String, String) {
    // The text is shown after every piece is computed: a second call of the same function would
    // replace this one's result.
    if let Ir::Call(..) = ir {
        let t = e.fresh(f, ir);
        return (t.name, t.obj);
    }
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
