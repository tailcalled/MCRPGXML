//! The keys of a styled text component, shared by the two writers of text components: the NBT
//! one (`chunk::rich_text`: signs, books, item names in the world) and the command one
//! (`commands::text_component`: `tellraw`, `title`, names set at runtime). The writers stay
//! separate (a command's text embeds runtime parts, scores and selectors, that NBT can't hold),
//! but what Minecraft calls each style and click action is written once, here.
//!
//! [JAR `Style$Serializer`: `bold click_event color hover_event italic strikethrough
//! underlined`; `ClickEvent$OpenUrl` (`url`), `$CopyToClipboard` (`value`), `$SuggestCommand`
//! and `$RunCommand` (`command`); `HoverEvent$ShowText` (`show_text`, `value`: a component)].

use crate::syntax::rich::{Click, Style};

/// The text colour's key.
pub const COLOR: &str = "color";
/// The hover event's key, its action for a text tooltip, and the key of that text.
pub const HOVER_EVENT: &str = "hover_event";
pub const SHOW_TEXT: &str = "show_text";
pub const HOVER_VALUE: &str = "value";
/// The click event's key.
pub const CLICK_EVENT: &str = "click_event";
/// The key of an event's action.
pub const ACTION: &str = "action";

/// The style's on/off flags, each with its key, in the order the writers emit them.
pub fn flags(s: &Style) -> [(bool, &'static str); 4] {
    [
        (s.bold, "bold"),
        (s.italic, "italic"),
        (s.underlined, "underlined"),
        (s.strikethrough, "strikethrough"),
    ]
}

/// A click: its action, the key of its argument, and the argument.
pub fn click(c: &Click) -> (&'static str, &'static str, &str) {
    match c {
        Click::Url(v) => ("open_url", "url", v),
        Click::Copy(v) => ("copy_to_clipboard", "value", v),
        Click::Suggest(v) => ("suggest_command", "command", v),
        Click::Run(v) => ("run_command", "command", v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_keys_and_click_actions_are_the_games() {
        let s = Style {
            bold: true,
            strikethrough: true,
            ..Style::default()
        };
        let on: Vec<&str> = flags(&s).iter().filter(|f| f.0).map(|f| f.1).collect();
        assert_eq!(on, ["bold", "strikethrough"]);
        assert_eq!(
            click(&Click::Url("https://x".into())),
            ("open_url", "url", "https://x")
        );
        assert_eq!(
            click(&Click::Copy("a".into())),
            ("copy_to_clipboard", "value", "a")
        );
        assert_eq!(click(&Click::Suggest("/b".into())).0, "suggest_command");
        assert_eq!(
            click(&Click::Run("/c".into())),
            ("run_command", "command", "/c")
        );
    }
}
