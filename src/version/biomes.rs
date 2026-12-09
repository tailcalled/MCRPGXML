//! Fog biomes (26.4): a copy of a vanilla biome with its fog and sky set by an area's `fog` and
//! `dark` steps (docs/SCRIPT.md, "Fog"; experiments/fog/README.md).
//!
//! Since 1.21.11 fog and sky are *environment attributes*, and a biome may set them
//! (`minecraft:visual/...` in its `attributes`) [JAR `EnvironmentAttributes`; rpg-runtime.md §3].
//! The client reads them at the camera, averaged over the biomes around it, so a fog biome's edge
//! blends over about 20 blocks [JAR client `AtmosphericFogEnvironment`; experiment G.5]:
//! - `fog_start_distance` and `fog_end_distance`: the fog is clear before the start and solid at
//!   the end (blocks from the camera), `fog_color` its colour;
//! - `sky_color`, and `sky_fog_end_distance`: how far the sky dome is fogged over (it is fully the
//!   fog's colour beyond it), which also pulls the fog's colour toward the sky's (by up to about a
//!   quarter as it shortens); `cloud_fog_end_distance` the same for the clouds.
//!
//! A biome is registry content: a map that defines one makes singleplayer show the
//! experimental-settings warning every time the world is opened; a server shows none
//! (experiments/fog/README.md, "The experimental-settings warning") [JAR, SERVER].
//!
//! The other settings (colours of grass and water, temperature, music, mob spawns) are the base
//! biome's, from `data/26.4/biome_settings.txt` (`scripts/gen-registries.sh`); `features` and
//! `carvers` are empty (they only matter while the game generates terrain, which it never does in
//! chunks rmlc wrote).

use std::sync::OnceLock;

use crate::fog::STEPS;

/// Biome files in a datapack, under `data/<ns>/`.
pub const BIOME_DIR: &str = "worldgen/biome";
/// Biome tag files, under `data/<ns>/`.
pub const BIOME_TAG_DIR: &str = "tags/worldgen/biome";

/// Fog steps 1 to [`STEPS`]: fog start and end distance (blocks) and colour. From the experiment's
/// light fog (16-96, `#c4c9cf`) to its heavy one (2-24, `#b4b9bd`), which the user judged in the
/// game: the distances shrink by the same factor each step (so each step looks about as much
/// thicker as the last), the colour darkens evenly. Step 0 sets nothing (the base biome's fog).
pub const FOG: [(u16, u16, &str); STEPS as usize] = [
    (16, 96, "#c4c9cf"),
    (12, 79, "#c2c7cc"),
    (9, 65, "#bfc4ca"),
    (7, 53, "#bdc2c7"),
    (5, 43, "#bbc0c5"),
    (4, 36, "#b9bec2"),
    (3, 29, "#b6bbc0"),
    (2, 24, "#b4b9bd"),
];

/// Dark steps 1 to [`STEPS`]: the sky's colour, and how far the sky (and the clouds) are fogged
/// over. Overcast grey to a slate near black; the sky fog closes in from 192 blocks to 48 by the
/// same factor each step. It never changes the fog's distances. Step 0 sets nothing.
/// (Chosen, not tried in a client: the experiment matched the sky to the fog instead.)
pub const DARK: [(&str, u16); STEPS as usize] = [
    ("#9aa3ad", 192),
    ("#8a929c", 158),
    ("#7a828a", 129),
    ("#6a7179", 106),
    ("#5a6067", 87),
    ("#4a4f56", 71),
    ("#3a3f44", 59),
    ("#2a2e33", 48),
];

/// Every vanilla biome's settings: (name without `minecraft:`, compact JSON).
fn settings() -> &'static [(&'static str, &'static str)] {
    static T: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    T.get_or_init(|| {
        version_data!("biome_settings.txt")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(' '))
            .collect()
    })
}

/// A vanilla biome's settings as JSON (`swamp` or `minecraft:swamp`), if it is one.
fn base_settings(base: &str) -> Option<&'static str> {
    let b = base.strip_prefix("minecraft:").unwrap_or(base);
    settings().iter().find(|(n, _)| *n == b).map(|(_, j)| *j)
}

/// The members of a JSON object, as raw text (`"key"`, value), in order; `None` if `text` isn't
/// one object. Enough for the biome files, which `jq -c` wrote.
fn members(text: &str) -> Option<Vec<(&str, &str)>> {
    let inner = text.trim().strip_prefix('{')?.strip_suffix('}')?;
    let b = inner.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        // The key: a string.
        if b[i] != b'"' {
            return None;
        }
        let key_end = string_end(b, i)?;
        let key = &inner[i..key_end];
        i = key_end;
        if b.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        // The value: up to the next comma at depth 0.
        let start = i;
        let mut depth = 0i32;
        while i < b.len() {
            match b[i] {
                b'"' => {
                    i = string_end(b, i)?;
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth -= 1,
                b',' if depth == 0 => break,
                _ => {}
            }
            i += 1;
        }
        out.push((key, &inner[start..i]));
        i += 1;
    }
    Some(out)
}

/// The index just past the string starting at `b[i]` (a `"`).
fn string_end(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// `minecraft:visual/<name>` as a JSON key.
fn visual(name: &str) -> String {
    format!("\"minecraft:visual/{name}\"")
}

/// The biome `base` with fog step `fog` and dark step `dark` (0 to [`STEPS`]; 0 sets nothing):
/// its JSON file, or `None` if `base` isn't a vanilla biome.
pub fn fog_biome(base: &str, fog: u8, dark: u8) -> Option<String> {
    let top = members(base_settings(base)?)?;
    let mut set: Vec<(String, String)> = Vec::new();
    if let Some(&(start, end, colour)) = fog.checked_sub(1).and_then(|k| FOG.get(usize::from(k))) {
        set.push((visual("fog_start_distance"), format!("{start}.0")));
        set.push((visual("fog_end_distance"), format!("{end}.0")));
        set.push((visual("fog_color"), super::json_string(colour)));
    }
    if let Some(&(sky, end)) = dark.checked_sub(1).and_then(|k| DARK.get(usize::from(k))) {
        set.push((visual("sky_color"), super::json_string(sky)));
        set.push((visual("sky_fog_end_distance"), format!("{end}.0")));
        set.push((visual("cloud_fog_end_distance"), format!("{end}.0")));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in top {
        if k == "\"attributes\"" {
            let mut attrs: Vec<(String, String)> = members(v)?
                .into_iter()
                .filter(|(a, _)| !set.iter().any(|(s, _)| s == a))
                .map(|(a, v)| (a.to_string(), v.to_string()))
                .collect();
            attrs.extend(set.iter().cloned());
            attrs.sort();
            out.push((k.to_string(), object(&attrs)));
        } else {
            out.push((k.to_string(), v.to_string()));
        }
    }
    if !out.iter().any(|(k, _)| k == "\"attributes\"") {
        let mut attrs = set;
        attrs.sort();
        out.push(("\"attributes\"".into(), object(&attrs)));
    }
    for k in ["\"carvers\"", "\"features\""] {
        out.retain(|(o, _)| o != k);
        out.push((k.into(), "[]".into()));
    }
    out.sort();
    Some(format!("{}\n", object(&out)))
}

fn object(members: &[(String, String)]) -> String {
    let inner: Vec<String> = members.iter().map(|(k, v)| format!("{k}:{v}")).collect();
    format!("{{{}}}", inner.join(","))
}

/// A biome tag file: `{"values": [...]}`.
pub fn tag_json(values: &[String]) -> String {
    let items: Vec<String> = values
        .iter()
        .map(|v| format!("    {}", super::json_string(v)))
        .collect();
    format!("{{\n  \"values\": [\n{}\n  ]\n}}\n", items.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vanilla_biome_has_its_settings() {
        let names = crate::version::registries::RegistryKind::Biome.ids();
        assert_eq!(settings().len(), names.len());
        for n in names {
            let j = base_settings(n).unwrap_or_else(|| panic!("{n}"));
            assert!(members(j).is_some(), "{n}: {j}");
        }
    }

    #[test]
    fn a_fog_biome_keeps_the_base_and_sets_its_fog_and_sky() {
        let j = fog_biome("minecraft:swamp", 8, 0).unwrap();
        // The base's music, water and grass are kept; its sky too (dark 0).
        assert!(j.contains("\"minecraft:audio/background_music\""), "{j}");
        assert!(j.contains("\"water_color\":\"#617b64\""), "{j}");
        assert!(j.contains("\"grass_color_modifier\":\"swamp\""), "{j}");
        assert!(
            j.contains("\"minecraft:visual/sky_color\":\"#78a7ff\""),
            "{j}"
        );
        assert!(
            j.contains("\"minecraft:visual/fog_start_distance\":2.0"),
            "{j}"
        );
        assert!(
            j.contains("\"minecraft:visual/fog_end_distance\":24.0"),
            "{j}"
        );
        assert!(
            j.contains("\"minecraft:visual/fog_color\":\"#b4b9bd\""),
            "{j}"
        );
        assert!(!j.contains("sky_fog_end_distance"), "{j}");
        assert!(
            j.contains("\"carvers\":[],") && j.contains("\"features\":[],"),
            "{j}"
        );
        assert!(j.contains("\"temperature\":0.8"), "{j}");
        // Dark replaces the sky's colour and never touches the fog's distances.
        let d = fog_biome("swamp", 0, 1).unwrap();
        assert!(
            d.contains("\"minecraft:visual/sky_color\":\"#9aa3ad\""),
            "{d}"
        );
        assert!(!d.contains("#78a7ff"), "{d}");
        assert!(
            d.contains("\"minecraft:visual/sky_fog_end_distance\":192.0"),
            "{d}"
        );
        assert!(
            d.contains("\"minecraft:visual/cloud_fog_end_distance\":192.0"),
            "{d}"
        );
        assert!(!d.contains("fog_start_distance") && !d.contains("\"minecraft:visual/fog_end"));
        // Keys come out sorted, every time the same.
        assert_eq!(fog_biome("swamp", 3, 5), fog_biome("swamp", 3, 5));
        let keys: Vec<String> = members(fog_biome("plains", 1, 1).unwrap().trim())
            .unwrap()
            .into_iter()
            .map(|(k, _)| k.to_string())
            .collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
        assert_eq!(fog_biome("not_a_biome", 1, 0), None);
    }

    #[test]
    fn the_steps_thicken_evenly() {
        // Each step's distances shrink by about the same factor (the tables' rule), within
        // rounding; the colours darken.
        for k in 1..FOG.len() {
            assert!(FOG[k].0 < FOG[k - 1].0 && FOG[k].1 < FOG[k - 1].1, "{k}");
            assert!(FOG[k].2 < FOG[k - 1].2, "{k}");
            assert!(
                DARK[k].0 < DARK[k - 1].0 && DARK[k].1 < DARK[k - 1].1,
                "{k}"
            );
        }
        let r = |a: f64, b: f64, k: usize| a * (b / a).powf(k as f64 / 7.0);
        for k in 0..FOG.len() {
            assert!(
                (f64::from(FOG[k].1) - r(96.0, 24.0, k)).abs() <= 0.5,
                "fog end {k}"
            );
            assert!(
                (f64::from(FOG[k].0) - r(16.0, 2.0, k)).abs() <= 0.6,
                "fog start {k}"
            );
            assert!(
                (f64::from(DARK[k].1) - r(192.0, 48.0, k)).abs() <= 0.6,
                "sky fog {k}"
            );
        }
    }
}
