//! gzip and zlib helpers (via `flate2`'s pure-Rust `miniz_oxide` backend).
//!
//! `level.dat` and the other `.dat` files are gzipped NBT; chunks inside region files are
//! zlib-compressed. Output is deterministic: the gzip header carries no timestamp (mtime 0) and
//! no file name, and the compression level is fixed.

use std::io::{self, Read, Write};

use flate2::Compression;
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use flate2::write::{GzEncoder, ZlibEncoder};

/// Fixed so output never depends on library defaults.
const LEVEL: u32 = 6;

/// gzip-compress `data` (header with mtime 0, no file name).
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::new(LEVEL));
    // Writing into a Vec cannot fail.
    enc.write_all(data).expect("write to Vec");
    enc.finish().expect("write to Vec")
}

/// zlib-compress `data` (RFC 1950).
pub fn zlib(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::new(LEVEL));
    enc.write_all(data).expect("write to Vec");
    enc.finish().expect("write to Vec")
}

/// Decompress gzip data (used by tests and tools that read our output back).
pub fn gunzip(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(data).read_to_end(&mut out)?;
    Ok(out)
}

/// Decompress zlib data.
pub fn unzlib(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    ZlibDecoder::new(data).read_to_end(&mut out)?;
    Ok(out)
}

/// Decompress raw deflate data (zip archive entries).
pub fn inflate(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    DeflateDecoder::new(data).read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_round_trips_and_has_a_fixed_header() {
        let data = b"hello hello hello hello";
        let z = gzip(data);
        // Magic, deflate, no flags, mtime 0.
        assert_eq!(&z[..8], &[0x1f, 0x8b, 8, 0, 0, 0, 0, 0]);
        assert_eq!(gunzip(&z).unwrap(), data);
        assert_eq!(gzip(data), z, "deterministic");
    }

    #[test]
    fn zlib_round_trips_with_standard_header() {
        let data = vec![7u8; 10_000];
        let z = zlib(&data);
        // CMF 0x78 = deflate with 32 KiB window; header checksum is a multiple of 31.
        assert_eq!(z[0], 0x78);
        assert_eq!((u16::from(z[0]) << 8 | u16::from(z[1])) % 31, 0);
        assert!(z.len() < 200);
        assert_eq!(unzlib(&z).unwrap(), data);
    }
}
