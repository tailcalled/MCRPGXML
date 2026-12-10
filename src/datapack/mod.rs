//! The datapack model and writer: `pack.mcmeta`, functions, function tags (`#minecraft:load`,
//! `#minecraft:tick`), advancements (event hooks) and structure templates.
//!
//! Only content that is *not* a dynamic registry belongs here (functions, tags, structures,
//! later loot tables, advancements, predicates): registry content such as dimensions, biomes or
//! dialogs makes singleplayer show the "Experimental Settings" warning (research section 2).
//!
//! [`Datapack::render`] returns the pack's files; the world writer mounts them under
//! `<world>/datapacks/<dir_name>/`, where the game enables the pack automatically.

use std::collections::BTreeMap;
use std::fmt;

use crate::files::FileTree;
use crate::nbt::{self, Compound};
use crate::version;

/// A namespaced resource id, `namespace:path` (e.g. `rml_demo:sys/start`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceId {
    pub namespace: String,
    pub path: String,
}

impl ResourceId {
    /// Validates the characters the game allows: namespace `[a-z0-9_.-]`, path also `/`.
    pub fn new(namespace: &str, path: &str) -> Result<Self, DatapackError> {
        let ns_ok = !namespace.is_empty()
            && namespace
                .chars()
                .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '.' | '-'));
        let path_ok = !path.is_empty()
            && path
                .chars()
                .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '.' | '-' | '/'))
            && path
                .split('/')
                .all(|s| !s.is_empty() && s != "." && s != "..");
        if ns_ok && path_ok {
            Ok(ResourceId {
                namespace: namespace.to_string(),
                path: path.to_string(),
            })
        } else {
            Err(DatapackError::BadId(format!("{namespace}:{path}")))
        }
    }

    /// Parse `namespace:path`.
    pub fn parse(s: &str) -> Result<Self, DatapackError> {
        let (ns, path) = s
            .split_once(':')
            .ok_or_else(|| DatapackError::BadId(s.to_string()))?;
        Self::new(ns, path)
    }

    /// File path of this resource inside a pack: `data/<ns>/<dir>/<path>.<ext>`.
    fn file(&self, dir: &str, ext: &str) -> String {
        format!("data/{}/{dir}/{}.{ext}", self.namespace, self.path)
    }
}

impl fmt::Display for ResourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.namespace, self.path)
    }
}

/// An mcfunction file under construction: one command per line, with comments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Function {
    lines: Vec<String>,
}

impl Function {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a command (no leading `/`, one line).
    pub fn cmd(&mut self, command: impl Into<String>) -> &mut Self {
        self.lines.push(command.into());
        self
    }

    /// Append a `# comment` line (each line of a multi-line comment gets its own `#`).
    pub fn comment(&mut self, text: &str) -> &mut Self {
        for line in text.lines() {
            self.lines.push(format!("# {line}").trim_end().to_string());
        }
        self
    }

    /// Append an empty line (to group commands).
    pub fn blank(&mut self) -> &mut Self {
        self.lines.push(String::new());
        self
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Append every line of `other`.
    pub fn extend(&mut self, other: &Function) -> &mut Self {
        self.lines.extend(other.lines.iter().cloned());
        self
    }

    /// Whether it has no lines at all.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The file text. Fails on a command that is empty, spans lines, or starts with `/`
    /// (a function line with `/` is a parse error in the game).
    fn render(&self, id: &ResourceId) -> Result<String, DatapackError> {
        let mut out = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            let is_comment = line.starts_with('#');
            let bad = if line.contains('\n') || line.contains('\r') {
                Some("contains a line break")
            } else if !is_comment && !line.is_empty() && line.starts_with('/') {
                Some("starts with `/` (function lines have no slash)")
            } else if !is_comment && !line.is_empty() && line.trim() != line {
                Some("has leading or trailing whitespace")
            } else {
                None
            };
            if let Some(why) = bad {
                return Err(DatapackError::BadCommand {
                    function: id.to_string(),
                    line: i + 1,
                    why,
                });
            }
            out.push_str(line);
            out.push('\n');
        }
        Ok(out)
    }
}

/// A world datapack.
#[derive(Debug, Clone, PartialEq)]
pub struct Datapack {
    /// Folder name under `<world>/datapacks/` (the game calls the pack `file/<dir_name>`).
    pub dir_name: String,
    pub description: String,
    functions: BTreeMap<ResourceId, Function>,
    function_tags: BTreeMap<ResourceId, Vec<ResourceId>>,
    /// Advancement JSON files (hidden event hooks whose reward runs a function).
    advancements: BTreeMap<ResourceId, String>,
    structures: BTreeMap<ResourceId, Compound>,
    /// Loot table JSON files.
    loot_tables: BTreeMap<ResourceId, String>,
    /// Biome JSON files (registry content: fog, `crate::fog`).
    biomes: BTreeMap<ResourceId, String>,
    /// Biome tags: their values (ids, as written).
    biome_tags: BTreeMap<ResourceId, Vec<String>>,
}

impl Datapack {
    pub fn new(dir_name: &str, description: &str) -> Self {
        Datapack {
            dir_name: dir_name.to_string(),
            description: description.to_string(),
            functions: BTreeMap::new(),
            function_tags: BTreeMap::new(),
            advancements: BTreeMap::new(),
            structures: BTreeMap::new(),
            loot_tables: BTreeMap::new(),
            biomes: BTreeMap::new(),
            biome_tags: BTreeMap::new(),
        }
    }

    /// Add (or replace) a biome, as its JSON text.
    pub fn add_biome(&mut self, id: ResourceId, json: String) {
        self.biomes.insert(id, json);
    }

    /// Add (or replace) a biome tag with its values.
    pub fn add_biome_tag(&mut self, id: ResourceId, values: Vec<String>) {
        self.biome_tags.insert(id, values);
    }

    /// The biomes, by id.
    pub fn biomes(&self) -> impl Iterator<Item = (&ResourceId, &String)> {
        self.biomes.iter()
    }

    /// The biome tags, by id.
    pub fn biome_tags(&self) -> impl Iterator<Item = (&ResourceId, &Vec<String>)> {
        self.biome_tags.iter()
    }

    /// The id the game lists this pack under (`file/<dir_name>`).
    pub fn pack_id(&self) -> String {
        version::world_pack_id(&self.dir_name)
    }

    /// Add (or replace) a function.
    pub fn add_function(&mut self, id: ResourceId, f: Function) {
        self.functions.insert(id, f);
    }

    /// Whether the pack defines this function.
    pub fn has_function(&self, id: &ResourceId) -> bool {
        self.functions.contains_key(id)
    }

    /// Every function, by id (sorted).
    pub fn functions(&self) -> impl Iterator<Item = (&ResourceId, &Function)> {
        self.functions.iter()
    }

    pub fn advancements(&self) -> impl Iterator<Item = (&ResourceId, &String)> {
        self.advancements.iter()
    }

    /// Add (or replace) an advancement, as its JSON text.
    pub fn add_advancement(&mut self, id: ResourceId, json: String) {
        self.advancements.insert(id, json);
    }

    /// Get a function to append to, creating it if needed.
    pub fn function_mut(&mut self, id: ResourceId) -> &mut Function {
        self.functions.entry(id).or_default()
    }

    /// Add `function` to the function tag `tag` (kept in insertion order, no duplicates).
    pub fn tag_function(&mut self, tag: ResourceId, function: ResourceId) {
        let list = self.function_tags.entry(tag).or_default();
        if !list.contains(&function) {
            list.push(function);
        }
    }

    /// Run `function` when the pack loads (world start, `/reload`).
    pub fn on_load(&mut self, function: ResourceId) {
        let (ns, path) = version::LOAD_TAG;
        let tag = ResourceId::new(ns, path).expect("valid built-in tag id");
        self.tag_function(tag, function);
    }

    /// Run `function` every game tick.
    pub fn on_tick(&mut self, function: ResourceId) {
        let (ns, path) = version::TICK_TAG;
        let tag = ResourceId::new(ns, path).expect("valid built-in tag id");
        self.tag_function(tag, function);
    }

    /// Add a structure template (the root compound of a `.nbt` structure file), placeable with
    /// `/place template <id>`.
    pub fn add_structure(&mut self, id: ResourceId, template: Compound) {
        self.structures.insert(id, template);
    }

    /// Add (or replace) a loot table, as its JSON text.
    pub fn add_loot_table(&mut self, id: ResourceId, json: String) {
        self.loot_tables.insert(id, json);
    }

    /// The loot tables, by id.
    pub fn loot_tables(&self) -> impl Iterator<Item = (&ResourceId, &String)> {
        self.loot_tables.iter()
    }

    /// The structure templates, by id.
    pub fn structures(&self) -> impl Iterator<Item = (&ResourceId, &Compound)> {
        self.structures.iter()
    }

    /// All files of the pack, relative to the pack folder.
    pub fn render(&self) -> Result<FileTree, DatapackError> {
        let mut files = FileTree::new();
        files.insert(
            version::PACK_MCMETA_FILE,
            version::pack_mcmeta(&self.description),
        );
        for (id, f) in &self.functions {
            files.insert(
                &id.file(version::FUNCTION_DIR, version::FUNCTION_EXT),
                f.render(id)?,
            );
        }
        for (tag, values) in &self.function_tags {
            for v in values {
                if v.namespace != "minecraft" && !self.functions.contains_key(v) {
                    return Err(DatapackError::MissingFunction {
                        tag: tag.to_string(),
                        function: v.to_string(),
                    });
                }
            }
            files.insert(
                &tag.file(version::FUNCTION_TAG_DIR, "json"),
                tag_json(values),
            );
        }
        for (id, json) in &self.advancements {
            files.insert(&id.file(version::ADVANCEMENT_DIR, "json"), json.clone());
        }
        for (id, json) in &self.loot_tables {
            files.insert(&id.file(version::LOOT_TABLE_DIR, "json"), json.clone());
        }
        for (id, json) in &self.biomes {
            files.insert(&id.file(version::biomes::BIOME_DIR, "json"), json.clone());
        }
        for (id, values) in &self.biome_tags {
            files.insert(
                &id.file(version::biomes::BIOME_TAG_DIR, "json"),
                version::biomes::tag_json(values),
            );
        }
        for (id, template) in &self.structures {
            let bytes = nbt::encode("", template).map_err(|e| DatapackError::Structure {
                id: id.to_string(),
                error: e,
            })?;
            files.insert(
                &id.file(version::STRUCTURE_DIR, "nbt"),
                crate::compress::gzip(&bytes),
            );
        }
        Ok(files)
    }
}

/// A tag file: `{"values": [...]}` (format unchanged since 1.13).
fn tag_json(values: &[ResourceId]) -> String {
    let items: Vec<String> = values
        .iter()
        .map(|v| format!("    {}", version::json_string(&v.to_string())))
        .collect();
    format!("{{\n  \"values\": [\n{}\n  ]\n}}\n", items.join(",\n"))
}

/// Problems the compiler made while building a pack (internal errors, not user errors).
#[derive(Debug, Clone, PartialEq)]
pub enum DatapackError {
    BadId(String),
    BadCommand {
        function: String,
        line: usize,
        why: &'static str,
    },
    MissingFunction {
        tag: String,
        function: String,
    },
    Structure {
        id: String,
        error: nbt::NbtError,
    },
}

impl fmt::Display for DatapackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DatapackError::BadId(s) => write!(
                f,
                "invalid resource id `{s}`: expected `namespace:path` using only a-z, 0-9, _ . - (and / in the path)"
            ),
            DatapackError::BadCommand {
                function,
                line,
                why,
            } => write!(f, "function {function}, line {line}: command {why}"),
            DatapackError::MissingFunction { tag, function } => {
                write!(
                    f,
                    "function tag #{tag} lists {function}, which the pack does not define"
                )
            }
            DatapackError::Structure { id, error } => write!(f, "structure {id}: {error}"),
        }
    }
}

impl std::error::Error for DatapackError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> ResourceId {
        ResourceId::parse(s).unwrap()
    }

    #[test]
    fn resource_ids_are_validated() {
        assert!(ResourceId::parse("demo:a/b_c").is_ok());
        assert!(ResourceId::parse("Demo:a").is_err());
        assert!(ResourceId::parse("demo:a//b").is_err());
        assert!(ResourceId::parse("demo:../x").is_err());
        assert!(ResourceId::parse("nocolon").is_err());
    }

    #[test]
    fn pack_files_have_the_datapack_layout() {
        let mut dp = Datapack::new("demo", "A demo");
        let mut load = Function::new();
        load.comment("Runs on load").cmd("say hi");
        dp.add_function(id("demo:load"), load);
        dp.function_mut(id("demo:tick"))
            .cmd("scoreboard players add #t t 1");
        dp.on_load(id("demo:load"));
        dp.on_tick(id("demo:tick"));
        dp.add_structure(
            id("demo:hut"),
            Compound::new().with("DataVersion", crate::version::DATA_VERSION),
        );
        let files = dp.render().unwrap();
        let paths: Vec<&str> = files.paths().collect();
        assert_eq!(
            paths,
            [
                "data/demo/function/load.mcfunction",
                "data/demo/function/tick.mcfunction",
                "data/demo/structure/hut.nbt",
                "data/minecraft/tags/function/load.json",
                "data/minecraft/tags/function/tick.json",
                "pack.mcmeta",
            ]
        );
        assert_eq!(
            files.get("data/demo/function/load.mcfunction").unwrap(),
            b"# Runs on load\nsay hi\n"
        );
        assert_eq!(
            files.get("data/minecraft/tags/function/load.json").unwrap(),
            b"{\n  \"values\": [\n    \"demo:load\"\n  ]\n}\n"
        );
        assert_eq!(dp.pack_id(), "file/demo");
    }

    #[test]
    fn bad_commands_are_rejected_with_their_line() {
        let mut dp = Datapack::new("demo", "");
        dp.function_mut(id("demo:f")).cmd("say a").cmd("/say b");
        assert_eq!(
            dp.render(),
            Err(DatapackError::BadCommand {
                function: "demo:f".into(),
                line: 2,
                why: "starts with `/` (function lines have no slash)"
            })
        );
        let mut dp = Datapack::new("demo", "");
        dp.function_mut(id("demo:f")).cmd("say a\nsay b");
        assert!(dp.render().is_err());
    }

    #[test]
    fn tags_must_point_at_defined_functions() {
        let mut dp = Datapack::new("demo", "");
        dp.on_load(id("demo:missing"));
        assert!(matches!(
            dp.render(),
            Err(DatapackError::MissingFunction { .. })
        ));
    }
}
