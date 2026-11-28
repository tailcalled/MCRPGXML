//! NBT (Named Binary Tag): Minecraft's binary save format, used by `level.dat`, chunks in region
//! files, and structure templates.
//!
//! This module has the tag model, the big-endian binary writer (strings in Java's "modified
//! UTF-8"), and an SNBT (text) formatter for embedding data in commands. It knows nothing about
//! what the tags mean; the version layer (`crate::version`) decides the schemas.
//!
//! Compounds keep insertion order (a `Vec`, not a map) so output bytes are deterministic and
//! match the order the writer chose. We own this encoder instead of using `fastnbt`
//! (see `docs/DEPENDENCIES.md`).

use std::fmt;

/// One NBT value.
#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    /// Every element must have the same tag type ([`NbtError::MixedList`] otherwise).
    /// An empty list is written with element type `TAG_End`, as the game does.
    List(Vec<Tag>),
    Compound(Compound),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

/// Binary tag type ids.
const END: u8 = 0;

impl Tag {
    /// The numeric tag type id used in the binary format.
    pub fn type_id(&self) -> u8 {
        match self {
            Tag::Byte(_) => 1,
            Tag::Short(_) => 2,
            Tag::Int(_) => 3,
            Tag::Long(_) => 4,
            Tag::Float(_) => 5,
            Tag::Double(_) => 6,
            Tag::ByteArray(_) => 7,
            Tag::String(_) => 8,
            Tag::List(_) => 9,
            Tag::Compound(_) => 10,
            Tag::IntArray(_) => 11,
            Tag::LongArray(_) => 12,
        }
    }

    /// A boolean as the game stores it: a byte, `1b` or `0b`.
    pub fn bool(b: bool) -> Tag {
        Tag::Byte(i8::from(b))
    }

    /// A list of strings.
    pub fn strings<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> Tag {
        Tag::List(
            items
                .into_iter()
                .map(|s| Tag::String(s.as_ref().to_string()))
                .collect(),
        )
    }
}

/// An ordered NBT compound. Keys are unique; [`Compound::insert`] replaces in place.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Compound(Vec<(String, Tag)>);

impl Compound {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder form of [`Compound::insert`]: `Compound::new().with("x", 1i32)`.
    pub fn with(mut self, key: &str, value: impl Into<Tag>) -> Self {
        self.insert(key, value);
        self
    }

    /// Set `key`. An existing key keeps its position and gets the new value.
    pub fn insert(&mut self, key: &str, value: impl Into<Tag>) {
        let value = value.into();
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key.to_string(), value)),
        }
    }

    pub fn get(&self, key: &str) -> Option<&Tag> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Tag)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }
}

macro_rules! tag_from {
    ($($t:ty => $v:ident),* $(,)?) => {
        $(impl From<$t> for Tag {
            fn from(v: $t) -> Tag {
                Tag::$v(v)
            }
        })*
    };
}
tag_from!(i8 => Byte, i16 => Short, i32 => Int, i64 => Long, f32 => Float, f64 => Double,
    String => String, Compound => Compound);

impl From<bool> for Tag {
    fn from(b: bool) -> Tag {
        Tag::bool(b)
    }
}

impl From<&str> for Tag {
    fn from(s: &str) -> Tag {
        Tag::String(s.to_string())
    }
}

/// Why a tag tree could not be encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NbtError {
    /// A string is longer than 65535 bytes in modified UTF-8.
    StringTooLong { bytes: usize },
    /// A list or array has more than `i32::MAX` elements.
    TooManyElements { len: usize },
    /// A list mixes tag types (`first` and `found` are type ids).
    MixedList { first: u8, found: u8 },
}

impl fmt::Display for NbtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NbtError::StringTooLong { bytes } => {
                write!(
                    f,
                    "NBT string is {bytes} bytes long (at most 65535 allowed)"
                )
            }
            NbtError::TooManyElements { len } => {
                write!(f, "NBT list or array has {len} elements (too many)")
            }
            NbtError::MixedList { first, found } => write!(
                f,
                "NBT list mixes tag types {first} and {found} (all elements must share one type)"
            ),
        }
    }
}

impl std::error::Error for NbtError {}

/// Encode `root` as a named root compound (the layout of every NBT file: type byte 10, name,
/// payload). Minecraft's files use the empty name.
pub fn encode(name: &str, root: &Compound) -> Result<Vec<u8>, NbtError> {
    let mut out = Vec::with_capacity(1024);
    out.push(10);
    write_string(&mut out, name)?;
    write_compound(&mut out, root)?;
    Ok(out)
}

fn write_len(out: &mut Vec<u8>, len: usize) -> Result<(), NbtError> {
    let n = i32::try_from(len).map_err(|_| NbtError::TooManyElements { len })?;
    out.extend_from_slice(&n.to_be_bytes());
    Ok(())
}

/// Java's "modified UTF-8" (`DataOutput.writeUTF`): like UTF-8, except U+0000 is the two bytes
/// `C0 80`, and characters above U+FFFF are written as a UTF-16 surrogate pair with each half
/// encoded as three bytes.
pub fn modified_utf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut units = [0u16; 2];
    for c in s.chars() {
        for &u in c.encode_utf16(&mut units).iter() {
            let u = u32::from(u);
            match u {
                0x0001..=0x007F => out.push(u as u8),
                0x0000 | 0x0080..=0x07FF => {
                    out.push(0xC0 | (u >> 6) as u8);
                    out.push(0x80 | (u & 0x3F) as u8);
                }
                _ => {
                    out.push(0xE0 | (u >> 12) as u8);
                    out.push(0x80 | ((u >> 6) & 0x3F) as u8);
                    out.push(0x80 | (u & 0x3F) as u8);
                }
            }
        }
    }
    out
}

fn write_string(out: &mut Vec<u8>, s: &str) -> Result<(), NbtError> {
    let bytes = modified_utf8(s);
    let len =
        u16::try_from(bytes.len()).map_err(|_| NbtError::StringTooLong { bytes: bytes.len() })?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&bytes);
    Ok(())
}

fn write_compound(out: &mut Vec<u8>, c: &Compound) -> Result<(), NbtError> {
    for (key, value) in &c.0 {
        out.push(value.type_id());
        write_string(out, key)?;
        write_payload(out, value)?;
    }
    out.push(END);
    Ok(())
}

fn write_payload(out: &mut Vec<u8>, tag: &Tag) -> Result<(), NbtError> {
    match tag {
        Tag::Byte(v) => out.push(*v as u8),
        Tag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::ByteArray(v) => {
            write_len(out, v.len())?;
            out.extend(v.iter().map(|&b| b as u8));
        }
        Tag::String(s) => write_string(out, s)?,
        Tag::List(items) => {
            let first = items.first().map_or(END, Tag::type_id);
            if let Some(bad) = items.iter().find(|t| t.type_id() != first) {
                return Err(NbtError::MixedList {
                    first,
                    found: bad.type_id(),
                });
            }
            out.push(first);
            write_len(out, items.len())?;
            for item in items {
                write_payload(out, item)?;
            }
        }
        Tag::Compound(c) => write_compound(out, c)?,
        Tag::IntArray(v) => {
            write_len(out, v.len())?;
            for x in v {
                out.extend_from_slice(&x.to_be_bytes());
            }
        }
        Tag::LongArray(v) => {
            write_len(out, v.len())?;
            for x in v {
                out.extend_from_slice(&x.to_be_bytes());
            }
        }
    }
    Ok(())
}

// --- SNBT -------------------------------------------------------------------------------------

/// Quote `s` as an SNBT string literal (double quotes; `"`, `\` and newlines escaped).
pub fn snbt_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A compound key: bare if it only uses SNBT's unquoted characters, quoted otherwise.
fn snbt_key(k: &str) -> String {
    let bare = !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'));
    if bare { k.to_string() } else { snbt_quote(k) }
}

impl Tag {
    /// The tag as SNBT text, e.g. for `summon`/`setblock` data in a function.
    pub fn to_snbt(&self) -> String {
        let mut s = String::new();
        self.write_snbt(&mut s);
        s
    }

    fn write_snbt(&self, s: &mut String) {
        use std::fmt::Write;
        // `write!` into a String cannot fail.
        let _ = match self {
            Tag::Byte(v) => write!(s, "{v}b"),
            Tag::Short(v) => write!(s, "{v}s"),
            Tag::Int(v) => write!(s, "{v}"),
            Tag::Long(v) => write!(s, "{v}L"),
            Tag::Float(v) => write!(s, "{v}f"),
            Tag::Double(v) => write!(s, "{v}d"),
            Tag::String(v) => write!(s, "{}", snbt_quote(v)),
            Tag::ByteArray(v) => write_array(s, "B", v.iter().map(|x| format!("{x}b"))),
            Tag::IntArray(v) => write_array(s, "I", v.iter().map(|x| x.to_string())),
            Tag::LongArray(v) => write_array(s, "L", v.iter().map(|x| format!("{x}L"))),
            Tag::List(items) => {
                s.push('[');
                for (i, t) in items.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    t.write_snbt(s);
                }
                s.push(']');
                Ok(())
            }
            Tag::Compound(c) => {
                s.push('{');
                for (i, (k, v)) in c.0.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    s.push_str(&snbt_key(k));
                    s.push(':');
                    v.write_snbt(s);
                }
                s.push('}');
                Ok(())
            }
        };
    }
}

fn write_array(s: &mut String, prefix: &str, items: impl Iterator<Item = String>) -> fmt::Result {
    s.push('[');
    s.push_str(prefix);
    s.push(';');
    for (i, x) in items.enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&x);
    }
    s.push(']');
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_world_matches_reference_bytes() {
        // The classic `hello_world.nbt` test file from the NBT spec (uncompressed).
        let root = Compound::new().with("name", "Bananrama");
        let bytes = encode("hello world", &root).unwrap();
        let mut want = vec![0x0a, 0x00, 0x0b];
        want.extend_from_slice(b"hello world");
        want.extend_from_slice(&[0x08, 0x00, 0x04]);
        want.extend_from_slice(b"name");
        want.extend_from_slice(&[0x00, 0x09]);
        want.extend_from_slice(b"Bananrama");
        want.push(0x00);
        assert_eq!(bytes, want);
    }

    #[test]
    fn every_scalar_type_is_big_endian() {
        let root = Compound::new()
            .with("b", -2i8)
            .with("s", 0x0102i16)
            .with("i", 0x01020304i32)
            .with("l", 0x0102030405060708i64)
            .with("f", 1.0f32)
            .with("d", -2.0f64);
        let bytes = encode("", &root).unwrap();
        let want: Vec<u8> = [
            &[10, 0, 0][..],
            &[1, 0, 1, b'b', 0xfe],
            &[2, 0, 1, b's', 1, 2],
            &[3, 0, 1, b'i', 1, 2, 3, 4],
            &[4, 0, 1, b'l', 1, 2, 3, 4, 5, 6, 7, 8],
            &[5, 0, 1, b'f', 0x3f, 0x80, 0, 0],
            &[6, 0, 1, b'd', 0xc0, 0, 0, 0, 0, 0, 0, 0],
            &[0],
        ]
        .concat();
        assert_eq!(bytes, want);
    }

    #[test]
    fn lists_and_arrays_have_reference_bytes() {
        let root = Compound::new()
            .with("e", Tag::List(vec![]))
            .with("l", Tag::List(vec![Tag::Short(7), Tag::Short(-1)]))
            .with("ba", Tag::ByteArray(vec![1, -1]))
            .with("ia", Tag::IntArray(vec![-1]))
            .with("la", Tag::LongArray(vec![1]));
        let bytes = encode("", &root).unwrap();
        let want: Vec<u8> = [
            &[10, 0, 0][..],
            &[9, 0, 1, b'e', 0, 0, 0, 0, 0],
            &[9, 0, 1, b'l', 2, 0, 0, 0, 2, 0, 7, 0xff, 0xff],
            &[7, 0, 2, b'b', b'a', 0, 0, 0, 2, 1, 0xff],
            &[11, 0, 2, b'i', b'a', 0, 0, 0, 1, 0xff, 0xff, 0xff, 0xff],
            &[12, 0, 2, b'l', b'a', 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1],
            &[0],
        ]
        .concat();
        assert_eq!(bytes, want);
    }

    #[test]
    fn nested_compound_ends_with_end_tags() {
        let root = Compound::new().with("c", Compound::new().with("x", 1i8));
        let bytes = encode("", &root).unwrap();
        assert_eq!(bytes, [10, 0, 0, 10, 0, 1, b'c', 1, 0, 1, b'x', 1, 0, 0]);
    }

    #[test]
    fn modified_utf8_encodes_nul_and_astral_chars_like_java() {
        assert_eq!(modified_utf8("A"), [0x41]);
        assert_eq!(modified_utf8("\0"), [0xC0, 0x80]);
        assert_eq!(modified_utf8("é"), [0xC3, 0xA9]);
        assert_eq!(modified_utf8("€"), [0xE2, 0x82, 0xAC]);
        // U+1F600 is the surrogate pair D83D DE00, each written as 3 bytes.
        assert_eq!(modified_utf8("😀"), [0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]);
    }

    #[test]
    fn mixed_lists_are_rejected() {
        let root = Compound::new().with("l", Tag::List(vec![Tag::Int(1), Tag::Byte(1)]));
        assert_eq!(
            encode("", &root),
            Err(NbtError::MixedList { first: 3, found: 1 })
        );
    }

    #[test]
    fn overlong_strings_are_rejected() {
        let root = Compound::new().with("s", "x".repeat(65536));
        assert_eq!(
            encode("", &root),
            Err(NbtError::StringTooLong { bytes: 65536 })
        );
    }

    #[test]
    fn insert_replaces_in_place() {
        let mut c = Compound::new().with("a", 1i32).with("b", 2i32);
        c.insert("a", 3i32);
        let keys: Vec<&str> = c.iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["a", "b"]);
        assert_eq!(c.get("a"), Some(&Tag::Int(3)));
    }

    #[test]
    fn snbt_formats_every_type() {
        let tag: Tag = Compound::new()
            .with("b", 1i8)
            .with("s", 2i16)
            .with("i", 3i32)
            .with("l", 4i64)
            .with("f", 0.5f32)
            .with("d", 1.0f64)
            .with("str", "say \"hi\"\n")
            .with("minecraft:key", Tag::List(vec![Tag::Int(1), Tag::Int(2)]))
            .with("ia", Tag::IntArray(vec![1, -2]))
            .with("ba", Tag::ByteArray(vec![1]))
            .with("la", Tag::LongArray(vec![]))
            .into();
        assert_eq!(
            tag.to_snbt(),
            r#"{b:1b,s:2s,i:3,l:4L,f:0.5f,d:1d,str:"say \"hi\"\n","minecraft:key":[1,2],ia:[I;1,-2],ba:[B;1b],la:[L;]}"#
        );
    }
}
