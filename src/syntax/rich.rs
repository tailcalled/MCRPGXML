//! Styled text (LANGUAGE.md §3, "Text"): the value of a `<text>` element.
//!
//! `<text><gold>"[{title}] "</gold>{step}</text>` holds literal strings, `{...}` values and
//! style elements, which nest. The style elements are a small, strict set:
//!
//! | Element | Effect |
//! |---|---|
//! | `<gold>`, `<red>`, ... | a colour: one of [`COLORS`] (Minecraft's sixteen named colours) |
//! | `<b>` `<i>` `<u>` `<s>` | bold, italic, underlined, struck through |
//! | `<hover text={...}>` | shows the text when the pointer is over it |
//! | `<click url="...">` | a click opens the web page (after the game asks) |
//! | `<click copy="...">` | a click copies the text to the clipboard |
//! | `<click suggest="...">` | a click puts the command in the chat box |
//! | `<click run="...">` | a click runs the command as the player (only `/trigger` works for players who aren't operators) |
//!
//! Plain string literals are plain: a `<` in them is a `<`. Styled and plain text are one
//! type, `text`; this module holds the compile-time form of styled text ([`Rich`]), which the
//! version layer writes as JSON (commands) or NBT (items, signs, books).

/// Minecraft's sixteen named text colours.
pub const COLORS: [&str; 16] = [
    "black",
    "dark_blue",
    "dark_green",
    "dark_aqua",
    "dark_red",
    "dark_purple",
    "gold",
    "gray",
    "dark_gray",
    "blue",
    "green",
    "aqua",
    "red",
    "light_purple",
    "yellow",
    "white",
];

/// The style elements that aren't colours: `b`, `i`, `u`, `s` take nothing; `hover` takes
/// `text`, `click` exactly one of [`CLICKS`].
pub const STYLES: [&str; 6] = ["b", "i", "u", "s", "hover", "click"];

/// The attributes of `<click>`: what a click does.
pub const CLICKS: [&str; 4] = ["run", "url", "copy", "suggest"];

/// Whether `tag` is a style element (only inside `<text>`).
pub fn is_style(tag: &str) -> bool {
    COLORS.contains(&tag) || STYLES.contains(&tag)
}

/// The style elements, for messages.
pub fn style_list() -> String {
    "a colour (`<gold>`, `<red>`, `<gray>`...), `<b>`, `<i>`, `<u>`, `<s>`, `<hover text={...}>`, `<click run|url|copy|suggest=\"...\">`".into()
}

/// Whether `el` is a `<text>` element (styled text, not an element of the world).
pub fn is_text_element(el: &super::ast::Element) -> bool {
    el.name.text() == "text"
}

/// What a click on the text does.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Click {
    Url(String),
    Copy(String),
    Suggest(String),
    Run(String),
}

impl Click {
    /// `<click run="...">` and the others, by attribute name.
    pub fn new(attr: &str, value: String) -> Option<Click> {
        Some(match attr {
            "run" => Click::Run(value),
            "url" => Click::Url(value),
            "copy" => Click::Copy(value),
            "suggest" => Click::Suggest(value),
            _ => return None,
        })
    }
}

/// How a piece of text looks (and what pointing at or clicking it does).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Style {
    pub color: Option<&'static str>,
    pub bold: bool,
    pub italic: bool,
    pub underlined: bool,
    pub strikethrough: bool,
    pub hover: Option<Vec<Rich>>,
    pub click: Option<Click>,
}

impl Style {
    /// Nothing but (maybe) a colour.
    pub fn is_color_only(&self) -> bool {
        *self
            == Style {
                color: self.color,
                ..Style::default()
            }
    }

    /// `inner` inside `self`: what `inner` sets wins, the rest carries over.
    pub fn within(&self, inner: &Style) -> Style {
        Style {
            color: inner.color.or(self.color),
            bold: self.bold || inner.bold,
            italic: self.italic || inner.italic,
            underlined: self.underlined || inner.underlined,
            strikethrough: self.strikethrough || inner.strikethrough,
            hover: inner.hover.clone().or_else(|| self.hover.clone()),
            click: inner.click.clone().or_else(|| self.click.clone()),
        }
    }

    /// The style of a style element (`gold`, `b`...); `hover` and `click` start empty (the
    /// caller fills them in from the attributes).
    pub fn of_tag(tag: &str) -> Style {
        let mut st = Style::default();
        match tag {
            "b" => st.bold = true,
            "i" => st.italic = true,
            "u" => st.underlined = true,
            "s" => st.strikethrough = true,
            c => st.color = COLORS.iter().copied().find(|x| *x == c),
        }
        st
    }
}

/// Styled text known when the map is compiled: strings and styled spans.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Rich {
    Text(String),
    Span(Style, Vec<Rich>),
}

/// The text without its styles.
pub fn plain(r: &[Rich]) -> String {
    let mut s = String::new();
    for x in r {
        match x {
            Rich::Text(t) => s.push_str(t),
            Rich::Span(_, xs) => s.push_str(&plain(xs)),
        }
    }
    s
}

/// Appends `more` to `r`, joining adjacent strings.
pub fn push(r: &mut Vec<Rich>, more: impl IntoIterator<Item = Rich>) {
    for x in more {
        match (r.last_mut(), x) {
            (_, Rich::Text(t)) if t.is_empty() => {}
            (Some(Rich::Text(a)), Rich::Text(b)) => a.push_str(&b),
            (_, x) => r.push(x),
        }
    }
}

/// `lines` (the plain text of `r`, wrapped: whitespace between words may be dropped or
/// joined) with `r`'s styles put back, character by character.
pub fn restyle(lines: &[String], r: &[Rich]) -> Vec<Vec<Rich>> {
    let chars: Vec<(char, Style)> = runs(r, &Style::default())
        .into_iter()
        .flat_map(|(t, st)| t.chars().map(move |c| (c, st.clone())).collect::<Vec<_>>())
        .collect();
    let mut at = 0;
    let mut out = Vec::new();
    for line in lines {
        let mut l: Vec<Rich> = Vec::new();
        let mut cur: Option<(String, Style)> = None;
        for c in line.chars() {
            // Find this character in the source (skipping whitespace the wrap dropped).
            let mut st = Style::default();
            while at < chars.len() {
                let (sc, s) = &chars[at];
                at += 1;
                if *sc == c {
                    st = s.clone();
                    break;
                }
                if !sc.is_whitespace() {
                    at -= 1;
                    break;
                }
            }
            match &mut cur {
                Some((t, s)) if *s == st => t.push(c),
                _ => {
                    if let Some((t, s)) = cur.take() {
                        l.push(run_of(t, s));
                    }
                    cur = Some((c.to_string(), st));
                }
            }
        }
        if let Some((t, s)) = cur {
            l.push(run_of(t, s));
        }
        out.push(l);
    }
    out
}

fn run_of(t: String, s: Style) -> Rich {
    if s == Style::default() {
        Rich::Text(t)
    } else {
        Rich::Span(s, vec![Rich::Text(t)])
    }
}

/// Every (text, style) run of `r` inside `outer`, in order.
pub fn runs(r: &[Rich], outer: &Style) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    for x in r {
        match x {
            Rich::Text(t) => out.push((t.clone(), outer.clone())),
            Rich::Span(st, xs) => out.extend(runs(xs, &outer.within(st))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_nest_and_carry_their_style() {
        let gold = Style::of_tag("gold");
        let r = vec![
            Rich::Span(
                gold.clone(),
                vec![
                    Rich::Text("[Q] ".into()),
                    Rich::Span(Style::of_tag("b"), vec![Rich::Text("now".into())]),
                ],
            ),
            Rich::Text(" a < b".into()),
        ];
        assert_eq!(plain(&r), "[Q] now a < b");
        let rs = runs(&r, &Style::default());
        assert_eq!(rs[0], ("[Q] ".to_string(), gold.clone()));
        assert_eq!(rs[1].1.color, Some("gold"));
        assert!(rs[1].1.bold);
        assert_eq!(rs[2], (" a < b".to_string(), Style::default()));
    }

    #[test]
    fn wrapped_lines_keep_their_styles() {
        let gold = Style::of_tag("gold");
        let r = vec![
            Rich::Text("The ".into()),
            Rich::Span(gold.clone(), vec![Rich::Text("Gold  Bell".into())]),
        ];
        let lines = vec!["The Gold".to_string(), "Bell".to_string()];
        assert_eq!(
            restyle(&lines, &r),
            vec![
                vec![
                    Rich::Text("The ".into()),
                    Rich::Span(gold.clone(), vec![Rich::Text("Gold".into())])
                ],
                vec![Rich::Span(gold, vec![Rich::Text("Bell".into())])],
            ]
        );
    }

    #[test]
    fn an_inner_colour_wins_and_push_joins_strings() {
        let s = Style::of_tag("gold").within(&Style::of_tag("red"));
        assert_eq!(s.color, Some("red"));
        let mut r = vec![Rich::Text("a".into())];
        push(&mut r, [Rich::Text("b".into()), Rich::Text(String::new())]);
        assert_eq!(r, vec![Rich::Text("ab".into())]);
        assert!(is_style("gold") && is_style("click") && !is_style("text"));
        assert_eq!(
            Click::new("url", "https://x".into()),
            Some(Click::Url("https://x".into()))
        );
    }
}
