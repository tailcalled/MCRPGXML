//! Reading a zip archive (a `.jar`) held in memory: its central directory, and entries that
//! are stored or deflated. Only what reading the game's client jar in place needs
//! (`version::texture_colors`): no zip64, no encryption, no writing.

use std::collections::BTreeMap;

use crate::compress;

/// An open archive: entry names to where their data is.
pub struct Zip<'a> {
    data: &'a [u8],
    entries: BTreeMap<String, Entry>,
}

#[derive(Clone, Copy)]
struct Entry {
    method: u16,
    compressed: usize,
    size: usize,
    local: usize,
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*d.get(i)?, *d.get(i + 1)?]))
}

fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *d.get(i)?,
        *d.get(i + 1)?,
        *d.get(i + 2)?,
        *d.get(i + 3)?,
    ]))
}

impl<'a> Zip<'a> {
    /// Reads the archive's central directory.
    pub fn open(data: &'a [u8]) -> Result<Zip<'a>, String> {
        // The end-of-central-directory record: in the last 64 KiB (+22), searched backwards.
        let lowest = data.len().saturating_sub(22 + 0xffff);
        let eocd = (lowest..data.len().saturating_sub(21))
            .rev()
            .find(|&i| u32_at(data, i) == Some(0x0605_4b50))
            .ok_or("not a zip archive (no end of central directory)")?;
        let count = u16_at(data, eocd + 10).ok_or("truncated")? as usize;
        let mut at = u32_at(data, eocd + 16).ok_or("truncated")? as usize;
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            if u32_at(data, at) != Some(0x0201_4b50) {
                return Err(format!("bad central directory entry at {at}"));
            }
            let field = |o: usize| u32_at(data, at + o).ok_or("truncated");
            let short = |o: usize| u16_at(data, at + o).ok_or("truncated");
            let method = short(10)?;
            let compressed = field(20)? as usize;
            let size = field(24)? as usize;
            let (name_len, extra, comment) = (
                short(28)? as usize,
                short(30)? as usize,
                short(32)? as usize,
            );
            let local = field(42)? as usize;
            let name = data
                .get(at + 46..at + 46 + name_len)
                .ok_or("truncated name")?;
            entries.insert(
                String::from_utf8_lossy(name).into_owned(),
                Entry {
                    method,
                    compressed,
                    size,
                    local,
                },
            );
            at += 46 + name_len + extra + comment;
        }
        Ok(Zip { data, entries })
    }

    /// The names of every entry, sorted.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// An entry's contents (`None` if there is no such entry).
    pub fn read(&self, name: &str) -> Option<Result<Vec<u8>, String>> {
        let e = *self.entries.get(name)?;
        Some(self.read_entry(name, e))
    }

    fn read_entry(&self, name: &str, e: Entry) -> Result<Vec<u8>, String> {
        let d = self.data;
        if u32_at(d, e.local) != Some(0x0403_4b50) {
            return Err(format!("{name}: bad local header"));
        }
        let name_len = u16_at(d, e.local + 26).ok_or("truncated")? as usize;
        let extra = u16_at(d, e.local + 28).ok_or("truncated")? as usize;
        let start = e.local + 30 + name_len + extra;
        let raw = d
            .get(start..start + e.compressed)
            .ok_or_else(|| format!("{name}: data runs past the end"))?;
        let out = match e.method {
            0 => raw.to_vec(),
            8 => compress::inflate(raw).map_err(|err| format!("{name}: {err}"))?,
            m => return Err(format!("{name}: compression method {m} is not supported")),
        };
        if out.len() != e.size {
            return Err(format!("{name}: {} bytes, expected {}", out.len(), e.size));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-entry archive, stored (method 0), written by hand.
    fn stored(name: &str, body: &[u8]) -> Vec<u8> {
        let mut z = Vec::new();
        let local = z.len() as u32;
        z.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        z.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&0u32.to_le_bytes()); // crc (not checked)
        z.extend_from_slice(&(body.len() as u32).to_le_bytes());
        z.extend_from_slice(&(body.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(name.as_bytes());
        z.extend_from_slice(body);
        let cd = z.len() as u32;
        z.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        z.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&0u32.to_le_bytes());
        z.extend_from_slice(&(body.len() as u32).to_le_bytes());
        z.extend_from_slice(&(body.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&[0; 12]);
        z.extend_from_slice(&local.to_le_bytes());
        z.extend_from_slice(name.as_bytes());
        let cd_len = z.len() as u32 - cd;
        z.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        z.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
        z.extend_from_slice(&cd_len.to_le_bytes());
        z.extend_from_slice(&cd.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z
    }

    #[test]
    fn reads_a_stored_entry() {
        let z = stored("a/b.json", b"{\"x\": 1}");
        let zip = Zip::open(&z).unwrap();
        assert_eq!(zip.names().collect::<Vec<_>>(), ["a/b.json"]);
        assert_eq!(zip.read("a/b.json").unwrap().unwrap(), b"{\"x\": 1}");
        assert!(zip.read("missing").is_none());
    }

    #[test]
    fn rejects_garbage() {
        assert!(Zip::open(b"not a zip at all, just some bytes").is_err());
    }
}
