//! World-wide settings: name, seed, spawn, game mode, difficulty and game rules.

use super::BlockPos;
use crate::version::rules;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difficulty {
    Peaceful,
    Easy,
    Normal,
    Hard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameRuleValue {
    Bool(bool),
    Int(i32),
}

/// Everything about the world that is not blocks or entities.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelSettings {
    /// Shown in the singleplayer world list.
    pub name: String,
    /// Minecraft seed, used for anything the game generates itself (not our chunks).
    pub seed: u64,
    /// Where players appear: the block their feet are in.
    pub spawn: BlockPos,
    /// Facing at spawn in degrees (0 = south, 180 = north).
    pub spawn_yaw: f32,
    pub game_mode: GameMode,
    pub difficulty: Difficulty,
    /// Cheats in singleplayer. Functions in the datapack run either way.
    pub allow_commands: bool,
    /// `(name, value)`; names are the version layer's ([`crate::version::rules`]).
    /// Rules not listed keep the game's defaults.
    pub game_rules: Vec<(String, GameRuleValue)>,
}

impl LevelSettings {
    /// Defaults for an adventure map: adventure mode, normal difficulty, commands allowed
    /// (handy while developing a map), and game rules that keep the map as authored:
    /// a fixed time of day and clear weather (the map's scripts decide when that changes),
    /// no natural mob spawning (only the map's own spawners make mobs), no mob griefing or fire
    /// spread, no phantoms, patrols or wandering traders, and players
    /// placed exactly at the spawn (no random respawn radius).
    pub fn adventure(name: &str, seed: u64, spawn: BlockPos) -> Self {
        use GameRuleValue::{Bool, Int};
        let game_rules = [
            (rules::ADVANCE_TIME, Bool(false)),
            (rules::ADVANCE_WEATHER, Bool(false)),
            (rules::MOB_GRIEFING, Bool(false)),
            (rules::SPAWN_MOBS, Bool(false)),
            (rules::FIRE_SPREAD_RADIUS, Int(0)),
            (rules::SPAWN_PHANTOMS, Bool(false)),
            (rules::SPAWN_PATROLS, Bool(false)),
            (rules::SPAWN_WANDERING_TRADERS, Bool(false)),
            (rules::RESPAWN_RADIUS, Int(0)),
        ];
        LevelSettings {
            name: name.to_string(),
            seed,
            spawn,
            spawn_yaw: 0.0,
            game_mode: GameMode::Adventure,
            difficulty: Difficulty::Normal,
            allow_commands: true,
            game_rules: game_rules
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        }
    }

    /// Set (or override) a game rule.
    pub fn set_rule(&mut self, name: &str, value: GameRuleValue) {
        match self.game_rules.iter_mut().find(|(k, _)| k == name) {
            Some(slot) => slot.1 = value,
            None => self.game_rules.push((name.to_string(), value)),
        }
    }
}
