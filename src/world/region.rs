//! Anvil region files (`r.<rx>.<rz>.mca`): containers of up to 32 x 32 compressed chunks.
//!
//! Layout (unchanged since Minecraft 1.2; `docs/research/minecraft-tech.md` section 5): an 8 KiB
//! header of 1024 big-endian location entries (3-byte sector offset, 1-byte sector count, in
//! 4 KiB sectors) and 1024 timestamps, then the chunks. Each chunk is a 4-byte length, a 1-byte
//! compression type and the compressed NBT, padded to whole sectors. We write timestamps as 0
//! (deterministic output; the game does not need them) and place chunks in index order.

use std::collections::BTreeMap;

use crate::compress;

const SECTOR: usize = 4096;
const HEADER_SECTORS: usize = 2;
/// Compression type byte for zlib, the game's default.
const COMPRESSION_ZLIB: u8 = 2;
/// A location entry has one byte for the sector count; bigger chunks need an external `.mcc`
/// file, which we do not write.
const MAX_CHUNK_SECTORS: usize = 255;

/// A chunk too big for a region file (over 1 MiB compressed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkTooLarge {
    pub index: usize,
    pub bytes: usize,
}

/// Build a region file from uncompressed chunk NBT keyed by index in the region
/// (`(x & 31) + (z & 31) * 32`, see [`super::ChunkPos::region_index`]).
pub fn build(chunks: &BTreeMap<usize, Vec<u8>>) -> Result<Vec<u8>, ChunkTooLarge> {
    let mut out = vec![0u8; HEADER_SECTORS * SECTOR];
    for (&index, nbt) in chunks {
        assert!(index < 1024, "region index {index} out of range");
        let data = compress::zlib(nbt);
        let payload_len = data.len() + 1; // + compression byte
        let sectors = (4 + payload_len).div_ceil(SECTOR);
        if sectors > MAX_CHUNK_SECTORS {
            return Err(ChunkTooLarge {
                index,
                bytes: data.len(),
            });
        }
        let offset = out.len() / SECTOR;
        let entry = ((offset as u32) << 8) | sectors as u32;
        out[index * 4..index * 4 + 4].copy_from_slice(&entry.to_be_bytes());
        out.extend_from_slice(&(payload_len as u32).to_be_bytes());
        out.push(COMPRESSION_ZLIB);
        out.extend_from_slice(&data);
        out.resize(out.len().div_ceil(SECTOR) * SECTOR, 0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_region_is_just_the_header() {
        assert_eq!(build(&BTreeMap::new()).unwrap(), vec![0u8; 8192]);
    }

    #[test]
    fn header_points_at_padded_zlib_chunks() {
        let mut chunks = BTreeMap::new();
        chunks.insert(33, b"chunk-a".to_vec());
        chunks.insert(0, vec![0u8; 5000]);
        let r = build(&chunks).unwrap();
        assert_eq!(r.len() % SECTOR, 0);
        // Index 0 comes first, at sector 2, one sector long.
        assert_eq!(&r[0..4], &[0, 0, 2, 1]);
        // Index 33 follows at sector 3.
        assert_eq!(&r[33 * 4..33 * 4 + 4], &[0, 0, 3, 1]);
        // Unused entries and all timestamps are zero.
        assert!(r[4..33 * 4].iter().all(|&b| b == 0));
        assert!(r[4096..8192].iter().all(|&b| b == 0));
        // Chunk record: length (data + 1), type 2, zlib data.
        let at = 3 * SECTOR;
        let len = u32::from_be_bytes(r[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(r[at + 4], 2);
        let data = compress::unzlib(&r[at + 5..at + 4 + len]).unwrap();
        assert_eq!(data, b"chunk-a");
        assert_eq!(r.len(), 4 * SECTOR);
    }
}
