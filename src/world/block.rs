//! Block states and world coordinates.

use std::fmt;

/// A block position in world coordinates (y is absolute, e.g. -64..320 in the overworld).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        BlockPos { x, y, z }
    }

    pub const fn offset(self, dx: i32, dy: i32, dz: i32) -> Self {
        BlockPos::new(self.x + dx, self.y + dy, self.z + dz)
    }

    /// Chunk column containing this block.
    pub const fn chunk(self) -> ChunkPos {
        ChunkPos {
            x: self.x >> 4,
            z: self.z >> 4,
        }
    }
}

impl fmt::Display for BlockPos {
    /// `x y z`, the form commands take.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {}", self.x, self.y, self.z)
    }
}

/// A chunk column position (block x and z divided by 16, rounded down).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    /// The region file (32 x 32 chunks) holding this chunk.
    pub const fn region(self) -> (i32, i32) {
        (self.x >> 5, self.z >> 5)
    }

    /// Index of this chunk inside its region file (`(x & 31) + (z & 31) * 32`).
    pub const fn region_index(self) -> usize {
        ((self.x & 31) + (self.z & 31) * 32) as usize
    }
}

/// An axis-aligned box of blocks, both corners inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockBox {
    pub min: BlockPos,
    pub max: BlockPos,
}

impl BlockBox {
    /// The box spanned by two corners given in any order.
    pub fn new(a: BlockPos, b: BlockPos) -> Self {
        BlockBox {
            min: BlockPos::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            max: BlockPos::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        }
    }

    pub fn contains(&self, p: BlockPos) -> bool {
        (self.min.x..=self.max.x).contains(&p.x)
            && (self.min.y..=self.max.y).contains(&p.y)
            && (self.min.z..=self.max.z).contains(&p.z)
    }
}

/// A block with its state properties, e.g. `minecraft:oak_log[axis=x]`.
///
/// Properties are kept sorted by name so equal states compare (and intern) equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockState {
    id: String,
    properties: Vec<(String, String)>,
}

impl BlockState {
    /// A block in its default state. A bare name gets the `minecraft:` namespace.
    pub fn new(id: &str) -> Self {
        BlockState {
            id: namespaced(id),
            properties: Vec::new(),
        }
    }

    /// Builder: set one property (`axis` = `y`).
    pub fn with(mut self, key: &str, value: &str) -> Self {
        match self
            .properties
            .binary_search_by(|(k, _)| k.as_str().cmp(key))
        {
            Ok(i) => self.properties[i].1 = value.to_string(),
            Err(i) => self
                .properties
                .insert(i, (key.to_string(), value.to_string())),
        }
        self
    }

    /// Parse the command-style form `name` or `name[key=value,...]`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        let (name, props) = match s.find('[') {
            Some(i) => {
                let rest = s[i + 1..]
                    .strip_suffix(']')
                    .ok_or_else(|| format!("block state `{s}` is missing a closing `]`"))?;
                (&s[..i], Some(rest))
            }
            None => (s, None),
        };
        if name.is_empty() {
            return Err(format!("block state `{s}` has no block name"));
        }
        let mut state = BlockState::new(name);
        for pair in props.into_iter().flat_map(|p| p.split(',')) {
            let pair = pair.trim();
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair
                .split_once('=')
                .ok_or_else(|| format!("block property `{pair}` in `{s}` must be `key=value`"))?;
            state = state.with(k.trim(), v.trim());
        }
        Ok(state)
    }

    /// Namespaced id, e.g. `minecraft:stone`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Properties sorted by name.
    pub fn properties(&self) -> &[(String, String)] {
        &self.properties
    }

    pub fn is_air(&self) -> bool {
        matches!(
            self.id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    }
}

impl fmt::Display for BlockState {
    /// The command-style form, `minecraft:oak_log[axis=x]`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.id)?;
        if !self.properties.is_empty() {
            f.write_str("[")?;
            for (i, (k, v)) in self.properties.iter().enumerate() {
                if i > 0 {
                    f.write_str(",")?;
                }
                write!(f, "{k}={v}")?;
            }
            f.write_str("]")?;
        }
        Ok(())
    }
}

/// `stone` -> `minecraft:stone`; ids that already have a namespace stay as they are.
pub fn namespaced(id: &str) -> String {
    if id.contains(':') {
        id.to_string()
    } else {
        format!("minecraft:{id}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sorts_properties_and_adds_namespace() {
        let s = BlockState::parse("oak_stairs[half=bottom,facing=north]").unwrap();
        assert_eq!(s.id(), "minecraft:oak_stairs");
        assert_eq!(
            s.to_string(),
            "minecraft:oak_stairs[facing=north,half=bottom]"
        );
        assert_eq!(
            s,
            BlockState::new("oak_stairs")
                .with("half", "bottom")
                .with("facing", "north")
        );
    }

    #[test]
    fn parse_reports_malformed_states() {
        assert!(BlockState::parse("stone[").is_err());
        assert!(BlockState::parse("stone[axis]").is_err());
        assert!(BlockState::parse("").is_err());
    }

    #[test]
    fn chunk_and_region_math_rounds_down() {
        let p = BlockPos::new(-1, 0, 33);
        assert_eq!(p.chunk(), ChunkPos { x: -1, z: 2 });
        assert_eq!(ChunkPos { x: -1, z: 2 }.region(), (-1, 0));
        assert_eq!(ChunkPos { x: -1, z: 2 }.region_index(), 31 + 2 * 32);
    }
}
