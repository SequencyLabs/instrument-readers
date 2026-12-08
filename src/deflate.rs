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
/// and the fixed: sync-flushed and padded with empty blocks after it when it leaves two bytes or more, else the stream
/// as it finishes, with empty blocks before it (`shifted`). `None` when it does not fit.
pub(crate) fn raw(text: &[u8], size: usize) -> Option<Vec<u8>> {
    let strategies = [Strategy::Default, Strategy::Filtered, Strategy::Fixed];
    strategies
        .into_iter()
        .flat_map(|strategy| (1..=9).rev().map(move |level| (strategy, level)))
        .find_map(|(strategy, level)| {
            let config = DeflateConfig {
                level,
                window_bits: -15,
                strategy,
                ..DeflateConfig::default()
            };
            compressed(config, &[(text, DeflateFlush::SyncFlush)])
                .and_then(|body| padded(body, size))
                .or_else(|| {
                    shifted(
                        text,
                        &compressed(config, &[(text, DeflateFlush::Finish)])?,
                        size,
                    )
                })
        })
}

/// `stream`, raw deflate of `text` that starts on a byte, made exactly `size` bytes by what comes before its data:
/// empty stored blocks, 5 bytes each; one group of up to 3 empty fixed-code blocks ended by an empty stored block, 6,
/// 7 or 9 bytes; empty fixed-code blocks, 10 bits each; and, when its first block is dynamic, unused code length codes
/// added to that block, 3 bits each. When the stream is one block, that block can also be made non-final and an empty
/// final stored block put after it. The bits shift the data, so a gap of 2 bytes or more is filled whatever bit the
/// data ends on, and one of a byte when the bits allow. A stream is given only once it inflates back to `text`.
fn shifted(text: &[u8], stream: &[u8], size: usize) -> Option<Vec<u8>> {
    let data: Vec<bool> = stream
        .iter()
        .flat_map(|&b| (0..8).map(move |i| b >> i & 1 == 1))
        .collect();
    let dynamic = data.get(1..3)? == [false, true];
    let codes = if dynamic {
        4 + number(data.get(13..17)?)
    } else {
        19
    };
    for code in 0..=19 - codes {
        let mut moved = data.clone();
        if code > 0 {
            let count = codes - 4 + code;
            moved.splice(13..17, (0..4).map(|i| count >> i & 1 == 1));
            let at = 17 + 3 * codes;
            moved.splice(at..at, std::iter::repeat_n(false, 3 * code));
        }
        let ends = (0..8).take_while(|&end| end == 0 || !moved[moved.len() - end]);
        let tails = if moved[0] { 0..=1 } else { 0..=0 };
        for (end, tail, group, fixed) in ends.flat_map(|end| {
            tails.clone().flat_map(move |tail| {
                (0..=3usize)
                    .flat_map(move |group| (0..=7).map(move |fixed| (end, tail, group, fixed)))
            })
        }) {
            let head = if group > 0 {
                (10 * group + 3).div_ceil(8) + 4
            } else {
                0
            };
            let len = head + (10 * fixed + moved.len() - end + 3 * tail).div_ceil(8) + 4 * tail;
            let Some(pad) = size.checked_sub(len) else {
                continue;
            };
            if !pad.is_multiple_of(5) {
                continue;
            }
            let mut bits: Vec<bool> = Vec::new();
            for _ in 0..group {
                bits.extend(EMPTY_FIXED);
            }
            if group > 0 {
                stored(&mut bits, false);
            }
            for _ in 0..fixed {
                bits.extend(EMPTY_FIXED);
            }
            let at = bits.len();
            bits.extend(&moved[..moved.len() - end]);
            if tail == 1 {
                bits[at] = false;
                stored(&mut bits, true);
            }
            let mut out = EMPTY_STORED.repeat(pad / 5);
            out.extend(
                bits.chunks(8)
                    .map(|c| c.iter().rev().fold(0u8, |b, &bit| b << 1 | u8::from(bit))),
            );
            if out.len() == size && inflates_to(&out, text) {
                return Some(out);
            }
        }
    }
    None
}

/// An empty non-final fixed-code block, as the bits that write it: its header, then the end-of-block code.
const EMPTY_FIXED: [bool; 10] = [
    false, true, false, false, false, false, false, false, false, false,
];

/// `bits` followed by an empty stored block, the last of its stream when `last`.
fn stored(bits: &mut Vec<bool>, last: bool) {
    bits.extend([last, false, false]);
    bits.resize(bits.len().next_multiple_of(8), false);
    bits.extend((0..32).map(|i| i >= 16));
}

/// The number written in `bits`, least significant first.
fn number(bits: &[bool]) -> usize {
    bits.iter()
        .rev()
        .fold(0, |n, &bit| n << 1 | usize::from(bit))
}

/// Whether `stream` is raw deflate that ends at its last byte and gives `text`.
fn inflates_to(stream: &[u8], text: &[u8]) -> bool {
    let mut inflate = flate2::Decompress::new(false);
    let mut out = Vec::with_capacity(text.len() + 1);
    matches!(
        inflate.decompress_vec(stream, &mut out, flate2::FlushDecompress::Finish),
        Ok(flate2::Status::StreamEnd)
    ) && usize::try_from(inflate.total_in()).ok() == Some(stream.len())
        && out == text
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

    /// Text of 20 to 600 bytes, from alphabets of 4 to 19 letters, fills every slot from the tightest any level
    /// compresses it to, and 29 bytes beyond.
    #[test]
    fn a_deflated_member_fills_any_gap() {
        for seed in 1u32..80 {
            let mut state = seed.wrapping_mul(2_654_435_761) | 1;
            let letters = 4 + seed as usize % 16;
            let text: Vec<u8> = (0..20 + (seed as usize * 7) % 600)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    b"abcdefghXY<> /=\"ACML"[state as usize % letters]
                })
                .collect();
            let tightest = [Strategy::Default, Strategy::Filtered, Strategy::Fixed]
                .into_iter()
                .flat_map(|strategy| (1..=9).map(move |level| (strategy, level)))
                .filter_map(|(strategy, level)| {
                    let config = DeflateConfig {
                        level,
                        window_bits: -15,
                        strategy,
                        ..DeflateConfig::default()
                    };
                    compressed(config, &[(&text, DeflateFlush::Finish)])
                })
                .map(|stream| stream.len())
                .min()
                .unwrap();
            for size in tightest..tightest + 30 {
                let stream = raw(&text, size).unwrap_or_else(|| panic!("seed {seed}, size {size}"));
                assert!(
                    stream.len() == size && inflates_to(&stream, &text),
                    "seed {seed}, size {size}"
                );
            }
        }
    }

    /// The review's case: a masked OpenLab `.acaml` that compresses 4 bytes under the slot its lab copy left, too
    /// few for empty blocks after a sync flush.
    #[test]
    fn a_member_a_few_bytes_under_its_slot_fills_it() {
        let acaml = |login: &str| {
            format!(
                "<ACAML xmlns=\"urn:schemas-agilent-com:acaml21\"><Doc><DocInfo>\
                 <CreatedByUser>{login}</CreatedByUser>\
                 <CustomField Name=\"InjectionMetaDataItems\"><Xml>\
                 <ArrayOfInjectionMetaData xmlns=\"\">\
                 <InjectionMetaData AcqMethodName=\"GC_STD\" DaMethodName=\"AREA\" \
                 InjectionAcqDateTime=\"2026-01-01T00:00:00Z\" InjectionId=\"i1\" \
                 InstrumentName=\"Agilent 8890\" InjectionVolume=\"1.0\" \
                 RawDataFileName=\"run1.dx\" SampleName=\"WHECJ-83\" \
                 SampleType=\"Sample\" VialNumber=\"1\" />\
                 </ArrayOfInjectionMetaData></Xml></CustomField></DocInfo>\
                 <Content><Injections>\
                 <MeasData id=\"i1\"><Info><CreatedBy><Username>{login}</Username></CreatedBy></Info>\
                 <AcquitionStatus><Status>Complete</Status></AcquitionStatus>\
                 <ExternalResultPath>run1.rx</ExternalResultPath></MeasData>\
                 </Injections></Content></Doc></ACAML>"
            )
            .into_bytes()
        };
        let lab = compressed(
            DeflateConfig {
                level: 6,
                window_bits: -15,
                ..DeflateConfig::default()
            },
            &[(&acaml("ccca"), DeflateFlush::Finish)],
        )
        .unwrap();
        let masked = acaml("XXXX");
        let stream = raw(&masked, lab.len()).unwrap();
        assert!(stream.len() == lab.len() && inflates_to(&stream, &masked));
    }
}
