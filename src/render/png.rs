//! A minimal PNG encoder: 8-bit RGB, no interlacing, one IDAT chunk.
//!
//! PNG = 8-byte signature, then chunks (`length`, 4-byte type, data, CRC-32 of type + data):
//! `IHDR` (size and pixel format), `IDAT` (zlib-compressed scanlines, each prefixed with a
//! filter byte), `IEND`. Each row uses the filter (None/Sub/Up/Average/Paeth) whose output has
//! the smallest sum of absolute values, the usual heuristic from the PNG spec; the choice and
//! the compression level are fixed, so the same pixels always give the same bytes.
//!
//! CRC-32 is our own table (the `crc32fast` crate is only a transitive dependency of `flate2`).

use crate::compress;

pub const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

/// Encode `rgb` (row-major, 3 bytes per pixel, `width * height * 3` bytes) as a PNG file.
pub fn encode_rgb(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    assert!(width > 0 && height > 0, "PNG images must not be empty");
    assert_eq!(
        rgb.len(),
        width as usize * height as usize * 3,
        "pixel buffer size"
    );
    let mut out = SIGNATURE.to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    // Bit depth 8, colour type 2 (RGB), compression 0, filter method 0, no interlace.
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &compress::zlib(&filter_rows(width, rgb)));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    let len = u32::try_from(data.len()).expect("PNG chunk over 4 GiB");
    out.extend_from_slice(&len.to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

const BPP: usize = 3;

/// Scanlines with their filter bytes, ready for zlib.
fn filter_rows(width: u32, rgb: &[u8]) -> Vec<u8> {
    let stride = width as usize * BPP;
    let mut out = Vec::with_capacity(rgb.len() + rgb.len() / stride);
    let zero = vec![0u8; stride];
    let mut candidate = vec![0u8; stride];
    let mut best = vec![0u8; stride];
    for (r, row) in rgb.chunks_exact(stride).enumerate() {
        let prev = if r == 0 {
            &zero[..]
        } else {
            &rgb[(r - 1) * stride..r * stride]
        };
        let mut best_kind = 0u8;
        let mut best_cost = u64::MAX;
        for kind in 0..5u8 {
            for i in 0..stride {
                let a = if i >= BPP { row[i - BPP] } else { 0 };
                let b = prev[i];
                let c = if i >= BPP { prev[i - BPP] } else { 0 };
                let predicted = match kind {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => paeth(a, b, c),
                };
                candidate[i] = row[i].wrapping_sub(predicted);
            }
            let cost: u64 = candidate
                .iter()
                .map(|&v| u64::from((v as i8).unsigned_abs()))
                .sum();
            if cost < best_cost {
                best_cost = cost;
                best_kind = kind;
                best.copy_from_slice(&candidate);
            }
        }
        out.push(best_kind);
        out.extend_from_slice(&best);
    }
    out
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// CRC-32 (ISO 3309 / PNG / zlib's `crc32`), reflected polynomial `0xEDB88320`.
pub fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c = CRC_TABLE[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
    }
    c ^ 0xffff_ffff
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[n] = c;
        n += 1;
    }
    t
};

/// A decoded PNG's header and pixels, for tests that read our output back.
#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(crate) struct Decoded {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Decode our own PNGs (8-bit RGB, non-interlaced), checking the signature, every chunk's CRC,
/// the IHDR fields and the chunk order. Panics on anything else: test-only.
#[cfg(test)]
pub(crate) fn decode(png: &[u8]) -> Decoded {
    assert_eq!(png[..8], SIGNATURE, "signature");
    let mut pos = 8;
    let mut kinds = Vec::new();
    let (mut width, mut height) = (0, 0);
    let mut idat = Vec::new();
    while pos < png.len() {
        let len = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = png[pos + 4..pos + 8].try_into().unwrap();
        let data = &png[pos + 8..pos + 8 + len];
        let crc = u32::from_be_bytes(png[pos + 8 + len..pos + 12 + len].try_into().unwrap());
        assert_eq!(crc32(&png[pos + 4..pos + 8 + len]), crc, "CRC of {kind:?}");
        match &kind {
            b"IHDR" => {
                assert_eq!(len, 13);
                width = u32::from_be_bytes(data[0..4].try_into().unwrap());
                height = u32::from_be_bytes(data[4..8].try_into().unwrap());
                assert_eq!(&data[8..], &[8, 2, 0, 0, 0], "depth, colour type, methods");
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => assert_eq!(len, 0),
            _ => panic!("unexpected chunk {kind:?}"),
        }
        kinds.push(kind);
        pos += 12 + len;
    }
    assert_eq!(kinds.first(), Some(b"IHDR"));
    assert_eq!(kinds.last(), Some(b"IEND"));
    let raw = compress::unzlib(&idat).expect("IDAT is zlib");
    let stride = width as usize * BPP;
    assert_eq!(raw.len(), height as usize * (stride + 1));
    let mut rgb = vec![0u8; height as usize * stride];
    for r in 0..height as usize {
        let kind = raw[r * (stride + 1)];
        let line = &raw[r * (stride + 1) + 1..(r + 1) * (stride + 1)];
        for i in 0..stride {
            let a = if i >= BPP {
                rgb[r * stride + i - BPP]
            } else {
                0
            };
            let b = if r > 0 { rgb[(r - 1) * stride + i] } else { 0 };
            let c = if r > 0 && i >= BPP {
                rgb[(r - 1) * stride + i - BPP]
            } else {
                0
            };
            let predicted = match kind {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => paeth(a, b, c),
                _ => panic!("bad filter {kind}"),
            };
            rgb[r * stride + i] = line[i].wrapping_add(predicted);
        }
    }
    Decoded { width, height, rgb }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_reference_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
    }

    #[test]
    fn png_structure_is_valid_and_round_trips() {
        let (w, h) = (7u32, 5u32);
        let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i * 37 % 251) as u8).collect();
        let png = encode_rgb(w, h, &rgb);
        let d = decode(&png);
        assert_eq!((d.width, d.height), (w, h));
        assert_eq!(d.rgb, rgb);
    }

    #[test]
    fn tiny_image_matches_reference_bytes() {
        // 2x1: one red and one blue pixel.
        let png = encode_rgb(2, 1, &[255, 0, 0, 0, 0, 255]);
        let ihdr: [u8; 25] = [
            0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 2, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x7b, 0x40,
            0xe8, 0xdd,
        ];
        let iend: [u8; 12] = [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82];
        assert_eq!(png[..8], SIGNATURE);
        assert_eq!(png[8..33], ihdr);
        assert_eq!(png[png.len() - 12..], iend);
        // The scanline before compression: filter byte, then the pixels. None (0) wins here.
        assert_eq!(
            filter_rows(2, &[255, 0, 0, 0, 0, 255]),
            [0, 255, 0, 0, 0, 0, 255]
        );
        let idat = &png[33..png.len() - 12];
        let len = u32::from_be_bytes(idat[..4].try_into().unwrap()) as usize;
        assert_eq!(&idat[4..8], b"IDAT");
        assert_eq!(
            compress::unzlib(&idat[8..8 + len]).unwrap(),
            [0, 255, 0, 0, 0, 0, 255]
        );
    }

    #[test]
    fn same_pixels_give_identical_bytes() {
        let rgb: Vec<u8> = (0..300).map(|i| (i % 7 * 40) as u8).collect();
        assert_eq!(encode_rgb(10, 10, &rgb), encode_rgb(10, 10, &rgb));
    }
}
