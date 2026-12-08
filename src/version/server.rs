//! The recommended `server.properties` for hosting a map on a 26.4 dedicated server.
//!
//! A dedicated server ignores `level.dat`'s game mode and difficulty and uses its own
//! `server.properties` (research section 8, [SERVER]). We can't write that file for the host:
//! it lives next to `server.jar`, not in the world folder, and also holds host-only settings
//! (port, online mode, whitelist). So the world folder gets [`SERVER_PROPERTIES_EXAMPLE_FILE`],
//! which the game never reads, with the lines the map needs; the host copies it next to
//! `server.jar` (or merges the lines into an existing `server.properties`).
//!
//! Every key below is read by `DedicatedServerProperties` [JAR 26.3, rechecked in the 26.4 jar].

use crate::world::level::{Difficulty, GameMode, LevelSettings};

/// Written into the world folder. The game doesn't read unknown files there, and the
/// `.example` suffix keeps a server from using it until the host copies it on purpose.
pub const SERVER_PROPERTIES_EXAMPLE_FILE: &str = "server.properties.example";

fn gamemode_name(m: GameMode) -> &'static str {
    match m {
        GameMode::Survival => "survival",
        GameMode::Creative => "creative",
        GameMode::Adventure => "adventure",
        GameMode::Spectator => "spectator",
    }
}

fn difficulty_name(d: Difficulty) -> &'static str {
    match d {
        Difficulty::Peaceful => "peaceful",
        Difficulty::Easy => "easy",
        Difficulty::Normal => "normal",
        Difficulty::Hard => "hard",
    }
}

/// A value in Java `.properties` syntax: `\` doubled, a leading space and anything outside
/// printable ASCII as `\uXXXX`, so the file reads the same whatever encoding the server assumes.
fn escape_value(v: &str) -> String {
    let mut out = String::new();
    for (i, c) in v.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            ' ' if i == 0 => out.push_str("\\u0020"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
        }
    }
    out
}

/// The recommended `server.properties` text for this map. `folder_name` is the world folder's
/// name (the server looks for the world at `level-name`, relative to its working directory).
pub fn server_properties(level: &LevelSettings, folder_name: &str) -> String {
    let lines: [(&[&str], &str, String); 5] = [
        (
            &["The world folder, relative to the folder server.jar runs in."],
            "level-name",
            escape_value(folder_name),
        ),
        (
            &["A server ignores the game mode saved in the world and uses this one."],
            "gamemode",
            gamemode_name(level.game_mode).to_string(),
        ),
        (
            &[
                "Put every player back into that game mode when they join, even if a cutscene",
                "(spectator) or an operator changed it before they left.",
            ],
            "force-gamemode",
            "true".to_string(),
        ),
        (
            &["A server ignores the difficulty saved in the world and uses this one."],
            "difficulty",
            difficulty_name(level.difficulty).to_string(),
        ),
        (
            &[
                "No spawn protection: within its radius non-operators can't use blocks at all",
                "(chests, doors, buttons). Adventure mode already stops players breaking or",
                "placing blocks.",
            ],
            "spawn-protection",
            "0".to_string(),
        ),
    ];
    let mut s = String::new();
    s.push_str(&format!(
        "# Recommended server.properties for \"{}\" (Minecraft {}), written by rmlc.\n",
        level.name.replace(['\n', '\r'], " "),
        super::MC_VERSION
    ));
    s.push_str(
        "#\n\
         # To host this map on a dedicated server, copy this file next to server.jar as\n\
         # server.properties (or copy these lines into your existing one), and put this world\n\
         # folder next to server.jar too. Settings not listed here (port, online-mode, whitelist,\n\
         # max-players...) are yours to choose; the server fills in defaults for them.\n",
    );
    for (comments, key, value) in lines {
        s.push('\n');
        for c in comments {
            s.push_str(&format!("# {c}\n"));
        }
        s.push_str(&format!("{key}={value}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::BlockPos;

    fn settings(lines: &str) -> Vec<&str> {
        lines
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect()
    }

    #[test]
    fn adventure_map_settings() {
        let level = LevelSettings::adventure("Lamplighter", 1, BlockPos::new(0, 64, 0));
        let text = server_properties(&level, "lamplighter");
        assert_eq!(
            settings(&text),
            [
                "level-name=lamplighter",
                "gamemode=adventure",
                "force-gamemode=true",
                "difficulty=normal",
                "spawn-protection=0",
            ]
        );
        assert!(text.starts_with("# Recommended server.properties for \"Lamplighter\""));
        assert!(text.contains("copy this file next to server.jar"));
        // Every setting has a comment right above it.
        let lines: Vec<&str> = text.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            if !l.is_empty() && !l.starts_with('#') {
                assert!(lines[i - 1].starts_with("# "), "no comment above {l}");
            }
        }
    }

    #[test]
    fn values_follow_the_level_settings() {
        let mut level = LevelSettings::adventure("t", 1, BlockPos::new(0, 64, 0));
        level.game_mode = GameMode::Survival;
        level.difficulty = Difficulty::Hard;
        let text = server_properties(&level, "w");
        assert!(text.contains("\ngamemode=survival\n"));
        assert!(text.contains("\ndifficulty=hard\n"));
    }

    #[test]
    fn folder_names_are_escaped() {
        assert_eq!(escape_value("my map"), "my map");
        assert_eq!(escape_value(" x"), "\\u0020x");
        assert_eq!(escape_value("a\\b"), "a\\\\b");
        assert_eq!(escape_value("café"), "caf\\u00e9");
        assert_eq!(escape_value("🏮"), "\\ud83c\\udfee");
    }
}
