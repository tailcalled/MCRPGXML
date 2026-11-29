//! Text markup (LANGUAGE.md §3, "Text markup"): inline tags in text values, compiled to JSON
//! text components where text is shown to players (chat, titles, the action bar, dialogue).
//!
//! `"<gold>[{title}]</gold> <green>Done:</green> {step}"`. The set is small and strict:
//!
//! | Tag | Effect |
//! |---|---|
//! | `<gold>`, `<red>`, ... | a colour: one of [`COLORS`] (Minecraft's sixteen named colours) |
//! | `<b>` `<i>` `<u>` `<s>` | bold, italic, underlined, struck through |
//! | `<hover text='...'>` | shows `text` when the pointer is over it |
//! | `<url href='...'>` | a click opens the web page (after the game asks) |
//! | `<copy text='...'>` | a click copies `text` to the clipboard |
//! | `<suggest command='...'>` | a click puts `command` in the chat box |
//! | `<run command='...'>` | a click runs `command` as the player (only `/trigger` works for players who aren't operators) |
//!
//! Tags nest and must be closed in order (`</gold>`) within the string that opens them; a
//! literal `<` is written `<<`. Attribute values are in single quotes (the string itself is in
//! double quotes) and are plain text. An unknown tag, a missing attribute, a tag closed out of
//! order or never closed is an error at the string. Text read from a value keeps its tags:
//! `{title}` shows the title's markup.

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

/// The tags that aren't colours, with the attribute each needs.
const TAGS: [(&str, Option<&str>); 9] = [
    ("b", None),
    ("i", None),
    ("u", None),
    ("s", None),
    ("hover", Some("text")),
    ("url", Some("href")),
    ("copy", Some("text")),
    ("suggest", Some("command")),
    ("run", Some("command")),
];

/// What a click on the text does.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Click {
    Url(String),
    Copy(String),
    Suggest(String),
    Run(String),
}

/// How a piece of text looks (and what pointing at or clicking it does).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Style {
    pub color: Option<&'static str>,
    pub bold: bool,
    pub italic: bool,
    pub underlined: bool,
    pub strikethrough: bool,
    pub hover: Option<String>,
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
}

/// One piece of a literal.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Tok {
    Text(String),
    /// An opening tag: its name and attribute value.
    Open(&'static str, Option<String>),
    Close(&'static str),
}

/// The tags, for messages.
pub fn tag_list() -> String {
    let mut v: Vec<String> = TAGS
        .iter()
        .map(|(n, a)| match a {
            Some(a) => format!("`<{n} {a}='...'>`"),
            None => format!("`<{n}>`"),
        })
        .collect();
    v.insert(0, "a colour (`<gold>`, `<red>`, `<gray>`...)".into());
    v.join(", ")
}

fn known(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    if let Some(c) = COLORS.iter().find(|c| **c == name) {
        return Some((c, None));
    }
    TAGS.iter().find(|(n, _)| *n == name).copied()
}

/// Splits one literal piece into text and tags. `Err` says what is wrong.
pub fn tokens(s: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        text.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("<<") {
            text.push('<');
            rest = r;
            continue;
        }
        let Some(end) = rest.find('>') else {
            return Err("a `<` that starts no tag (write `<<` for a `<`)".into());
        };
        let inner = &rest[1..end];
        rest = &rest[end + 1..];
        if !text.is_empty() {
            out.push(Tok::Text(std::mem::take(&mut text)));
        }
        if let Some(name) = inner.strip_prefix('/') {
            let Some((n, _)) = known(name.trim()) else {
                return Err(format!("unknown text tag `</{name}>`"));
            };
            out.push(Tok::Close(n));
            continue;
        }
        let (name, attrs) = match inner.split_once(' ') {
            Some((n, a)) => (n, a.trim()),
            None => (inner, ""),
        };
        let Some((n, want)) = known(name) else {
            return Err(format!("unknown text tag `<{inner}>`"));
        };
        let value = match want {
            None if attrs.is_empty() => None,
            None => return Err(format!("`<{n}>` takes no attributes")),
            Some(a) => {
                let v = attrs
                    .strip_prefix(a)
                    .and_then(|r| r.trim_start().strip_prefix('='))
                    .map(str::trim)
                    .and_then(|r| r.strip_prefix('\''))
                    .and_then(|r| r.strip_suffix('\''))
                    .filter(|v| !v.contains('\''));
                match v {
                    Some(v) => Some(v.to_string()),
                    None => return Err(format!("`<{n}>` needs `{a}='...'` (in single quotes)")),
                }
            }
        };
        out.push(Tok::Open(n, value));
    }
    text.push_str(rest);
    if !text.is_empty() {
        out.push(Tok::Text(text));
    }
    Ok(out)
}

/// Checks the literal pieces of one string: valid tags, closed in order.
pub fn check<'s>(lits: impl IntoIterator<Item = &'s str>) -> Result<(), String> {
    let mut open: Vec<&'static str> = Vec::new();
    for l in lits {
        for t in tokens(l)? {
            match t {
                Tok::Text(_) => {}
                Tok::Open(n, _) => open.push(n),
                Tok::Close(n) => match open.pop() {
                    Some(o) if o == n => {}
                    Some(o) => return Err(format!("`</{n}>` closes `<{o}>`")),
                    None => return Err(format!("`</{n}>` closes nothing")),
                },
            }
        }
    }
    match open.last() {
        Some(o) => Err(format!("`<{o}>` is never closed (write `</{o}>`)")),
        None => Ok(()),
    }
}

/// Applies tags to text as it comes, piece by piece: what is open carries over to the next
/// piece (a value interpolated inside `<gold>...</gold>` is gold too).
#[derive(Default)]
pub struct Styler {
    open: Vec<(&'static str, Style)>,
}

impl Styler {
    /// The style of text here.
    pub fn style(&self) -> Style {
        self.open.last().map(|(_, s)| s.clone()).unwrap_or_default()
    }

    /// A literal piece as styled text. Invalid tags (the checker reported them) are dropped.
    pub fn feed(&mut self, s: &str) -> Vec<(String, Style)> {
        let toks = tokens(s).unwrap_or_else(|_| vec![Tok::Text(s.to_string())]);
        let mut out = Vec::new();
        for t in toks {
            match t {
                Tok::Text(x) => out.push((x, self.style())),
                Tok::Open(n, v) => {
                    let mut st = self.style();
                    match (n, v) {
                        ("b", _) => st.bold = true,
                        ("i", _) => st.italic = true,
                        ("u", _) => st.underlined = true,
                        ("s", _) => st.strikethrough = true,
                        ("hover", v) => st.hover = v,
                        ("url", Some(v)) => st.click = Some(Click::Url(v)),
                        ("copy", Some(v)) => st.click = Some(Click::Copy(v)),
                        ("suggest", Some(v)) => st.click = Some(Click::Suggest(v)),
                        ("run", Some(v)) => st.click = Some(Click::Run(v)),
                        (c, _) => st.color = COLORS.iter().copied().find(|x| *x == c),
                    }
                    self.open.push((n, st));
                }
                Tok::Close(n) => {
                    if let Some(i) = self.open.iter().rposition(|(o, _)| *o == n) {
                        self.open.truncate(i);
                    }
                }
            }
        }
        out
    }
}

/// The text without its tags (`<<` as `<`), for places that show plain text.
pub fn plain(s: &str) -> String {
    let mut st = Styler::default();
    st.feed(s).into_iter().map(|(t, _)| t).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_split_text_and_nest() {
        let mut st = Styler::default();
        let out = st.feed("<gold>[Q] </gold><green>Done: <b>now</b></green> a << b");
        let gold = Style {
            color: Some("gold"),
            ..Style::default()
        };
        let green = Style {
            color: Some("green"),
            ..Style::default()
        };
        let bold_green = Style {
            bold: true,
            ..green.clone()
        };
        assert_eq!(
            out,
            vec![
                ("[Q] ".to_string(), gold),
                ("Done: ".to_string(), green),
                ("now".to_string(), bold_green),
                (" a < b".to_string(), Style::default()),
            ]
        );
    }

    #[test]
    fn what_is_open_carries_over_to_the_next_piece() {
        let mut st = Styler::default();
        st.feed("<gold>[");
        assert_eq!(st.style().color, Some("gold"));
        let out = st.feed("]</gold>");
        assert_eq!(out[0].1.color, Some("gold"));
        assert_eq!(st.style(), Style::default());
    }

    #[test]
    fn attributes_and_clicks() {
        let mut st = Styler::default();
        let out = st.feed(
            "<hover text='Opens the wiki'><url href='https://example.org'>wiki</url></hover>",
        );
        assert_eq!(out[0].1.hover.as_deref(), Some("Opens the wiki"));
        assert_eq!(
            out[0].1.click,
            Some(Click::Url("https://example.org".into()))
        );
        assert_eq!(
            tokens("<run command='/trigger quests'>log</run>").unwrap()[0],
            Tok::Open("run", Some("/trigger quests".into()))
        );
    }

    #[test]
    fn mistakes_are_reported() {
        assert_eq!(
            check(["<golden>x</golden>"]).unwrap_err(),
            "unknown text tag `<golden>`"
        );
        assert_eq!(
            check(["<b><i>x</b></i>"]).unwrap_err(),
            "`</b>` closes `<i>`"
        );
        assert_eq!(
            check(["<gold>x"]).unwrap_err(),
            "`<gold>` is never closed (write `</gold>`)"
        );
        assert_eq!(
            check(["<hover>x</hover>"]).unwrap_err(),
            "`<hover>` needs `text='...'` (in single quotes)"
        );
        assert_eq!(
            check(["a < b"]).unwrap_err(),
            "a `<` that starts no tag (write `<<` for a `<`)"
        );
        assert!(check(["<gold>[", "]</gold>"]).is_ok());
        assert!(check(["a << b, 3 > 2"]).is_ok());
        assert_eq!(plain("<b>Hi</b> <<3"), "Hi <3");
    }
}
