//! Text deflated back into the stream it came from, at exactly that stream's size, so the bytes around it keep their
//! offsets: a MestReNova file table's zlib stream, or an OpenLab zip member's raw deflate. Both compress with zlib-rs,
//! so a stream is the same on every run while its version stays.

use zlib_rs::adler32::adler32;
use zlib_rs::{Deflate, DeflateConfig, DeflateFlush, Method, Strategy, compress_bound};

/// An empty stored deflate block: a byte of the 3 bits that start it and the padding after them, then the length 0
/// and its complement.
const EMPTY_STORED: [u8; 5] = [0, 0, 0, 0xff, 0xff];
/// The final block that ends a sync-flushed stream in 2 to 6 bytes.
const FINAL_BLOCKS: [&[u8]; 5] = [
    b"\x03\0",
    b"\x02\x0c\0",
    b"\x02\x08\x30\0",
    b"\x01\0\0\xff\xff",
    b"\x02\x04\0\0\xff\xff",
];

/// `text` as a zlib stream of exactly `size` bytes: as zlib-rs compresses it when one level gives that size, else
/// compressed as tightly as it can and padded with empty deflate blocks before the end, which takes 7 bytes or more,
/// else a zlib header and adler32 around raw deflate of the size between them (`raw`), which pads before the data, to
/// the bit. `None` when it does not fit.
pub(crate) fn zlib(text: &[u8], size: usize) -> Option<Vec<u8>> {
    sync_padded(text, size).or_else(|| {
        let body = raw(text, size.checked_sub(ZLIB_HEADER.len() + 4)?)?;
        Some([&ZLIB_HEADER[..], &body, &adler32(1, text).to_be_bytes()].concat())
    })
}

/// The zlib header of a stream compressed at the best level with a 32 KiB window, which every inflater reads.
const ZLIB_HEADER: [u8; 2] = [0x78, 0xda];

fn sync_padded(text: &[u8], size: usize) -> Option<Vec<u8>> {
    if let Some(exact) = (1..=9)
        .rev()
        .filter_map(|level| compressed(DeflateConfig::new(level), &[(text, DeflateFlush::Finish)]))
        .find(|stream| stream.len() == size)
    {
        return Some(exact);
    }
    let body = [Strategy::Default, Strategy::Filtered, Strategy::Fixed]
        .into_iter()
        .filter_map(|strategy| {
            let config = DeflateConfig {
                level: 9,
                method: Method::Deflated,
                window_bits: 15,
                mem_level: 9,
                strategy,
            };
            compressed(config, &[(text, DeflateFlush::SyncFlush)])
        })
        .min_by_key(Vec::len)?;
    let mut out = padded(body, size.checked_sub(4)?)?;
    out.extend(adler32(1, text).to_be_bytes());
    Some(out)
}

/// `text` as raw deflate of exactly `size` bytes, level by level from 9 with the default strategy, then the filtered
/// and the fixed: sync-flushed and padded with empty blocks when two bytes or more are left, else after up to four
/// ten-bit empty fixed-code blocks, which shift the data by bits, and empty stored blocks before them. `None` when it
/// does not fit.
pub(crate) fn raw(text: &[u8], size: usize) -> Option<Vec<u8>> {
    const EMPTY: &[u8] = &[];
    let strategies = [Strategy::Default, Strategy::Filtered, Strategy::Fixed];
    for (strategy, level) in strategies
        .into_iter()
        .flat_map(|strategy| (1..=9).rev().map(move |level| (strategy, level)))
    {
        let config = DeflateConfig {
            level,
            window_bits: -15,
            strategy,
            ..DeflateConfig::default()
        };
        if let Some(out) = compressed(config, &[(text, DeflateFlush::SyncFlush)])
            .and_then(|body| padded(body, size))
        {
            return Some(out);
        }
        for count in 0..=4 {
            let mut steps = [
                (EMPTY, DeflateFlush::NoFlush),
                (EMPTY, DeflateFlush::PartialFlush),
            ]
            .repeat(count);
            steps.push((text, DeflateFlush::Finish));
            if let Some(stream) = compressed(config, &steps)
                && let Some(pad) = size.checked_sub(stream.len())
                && pad.is_multiple_of(5)
            {
                return Some([EMPTY_STORED.repeat(pad / 5), stream].concat());
            }
        }
    }
    None
}

/// `body`, a sync-flushed stream, ended at exactly `size` bytes by empty stored blocks and a final block.
fn padded(mut body: Vec<u8>, size: usize) -> Option<Vec<u8>> {
    let pad = size.checked_sub(body.len() + 2)?;
    body.extend(EMPTY_STORED.repeat(pad / 5));
    body.extend_from_slice(FINAL_BLOCKS[pad % 5]);
    Some(body)
}

/// What zlib-rs writes for each input in turn, each flushed as it says.
fn compressed(config: DeflateConfig, steps: &[(&[u8], DeflateFlush)]) -> Option<Vec<u8>> {
    let mut deflate = Deflate::new_with_config(config);
    let total: usize = steps.iter().map(|(input, _)| input.len()).sum();
    let mut out = vec![0; compress_bound(total) + 64 * steps.len()];
    for &(input, flush) in steps {
        let written = usize::try_from(deflate.total_out()).ok()?;
        deflate
            .compress(input, out.get_mut(written..)?, flush)
            .ok()?;
    }
    out.truncate(usize::try_from(deflate.total_out()).ok()?);
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    fn hash(stream: &[u8]) -> String {
        use sha2::Digest as _;
        sha2::Sha256::digest(stream)[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// As zlib-rs compresses it when a level gives that size, 41 to 44 bytes here, else padded with empty deflate
    /// blocks, which takes 7 bytes or more, from 48, and 45 to 47 by padding before the data.
    #[test]
    fn an_embedded_file_deflates_into_exactly_its_stream() {
        let text = b"##OWNER= XXXXXXXX\n##$NUC1= <1H>\n".repeat(20);
        for size in 30..60 {
            let stream = zlib(&text, size);
            if size < 41 {
                assert!(stream.is_none(), "{size}");
            } else {
                let stream = stream.unwrap();
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(&stream[..])
                    .read_to_end(&mut out)
                    .unwrap();
                assert_eq!((stream.len(), out), (size, text.clone()));
            }
        }
    }

    /// The clean hash is the same on every run only while zlib-rs compresses the same, so a new version that changes
    /// it fails here, and organize cleans every document again under a new version of the format.
    #[test]
    fn an_embedded_file_compresses_to_the_same_bytes() {
        let parameters = b"##TITLE= Parameter file, TopSpin 4.5.0\n##OWNER= XXXXXXXX\n".repeat(8);
        assert_eq!(hash(&zlib(&parameters, 74).unwrap()), "0b6c7f1ed2842dc6");
        let nucleus = b"##OWNER= XXXXXXXX\n##$NUC1= <1H>\n".repeat(20);
        assert_eq!(hash(&zlib(&nucleus, 41).unwrap()), "d3ab2b5f6df4b8bb");
    }

    /// Random letters deflate to 78 bytes at the least, and fill any slot from there.
    #[test]
    fn a_deflated_member_fills_any_slot_it_compresses_into() {
        let mut state = 1u32;
        let text: Vec<u8> = (0..120)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                b"abcdefghXY<> "[state as usize % 13]
            })
            .collect();
        for size in 60..110 {
            let Some(stream) = raw(&text, size) else {
                assert!(size < 78, "{size}");
                continue;
            };
            let mut out = Vec::new();
            flate2::read::DeflateDecoder::new(&stream[..])
                .read_to_end(&mut out)
                .unwrap();
            assert_eq!((size >= 78, stream.len(), &out), (true, size, &text));
        }
    }

    #[test]
    fn a_deflated_member_fills_its_slot_with_the_same_bytes_on_every_run() {
        let text = b"<Username>XXXXXX</Username>".repeat(4);
        let stream = raw(&text, 40).unwrap();
        assert_eq!(
            stream,
            b"\xb2\x09\x2d\x4e\x2d\xca\x4b\xcc\x4d\xb5\x8b\x00\x03\x1b\x7d\xb8\x80\x0d\xb5\xa5\x00\x00\x00\x00\xff\xff\
              \x00\x00\x00\xff\xff\x00\x00\x00\xff\xff\x02\x08\x30\x00"
        );
        let mut out = Vec::new();
        flate2::read::DeflateDecoder::new(&stream[..])
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(out, text);
    }
}
