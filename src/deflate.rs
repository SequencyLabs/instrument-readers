use zlib_rs::adler32::adler32;
use zlib_rs::{Deflate, DeflateConfig, DeflateFlush, Method, Strategy, compress_bound};

const EMPTY_STORED: [u8; 5] = [0, 0, 0, 0xff, 0xff];
const FINAL_BLOCKS: [&[u8]; 5] = [
    b"\x03\0",
    b"\x02\x0c\0",
    b"\x02\x08\x30\0",
    b"\x01\0\0\xff\xff",
    b"\x02\x04\0\0\xff\xff",
];

pub(crate) fn zlib(text: &[u8], size: usize) -> Option<Vec<u8>> {
    sync_padded(text, size).or_else(|| {
        let body = raw(text, size.checked_sub(ZLIB_HEADER.len() + 4)?)?;
        Some([&ZLIB_HEADER[..], &body, &adler32(1, text).to_be_bytes()].concat())
    })
}

const ZLIB_HEADER: [u8; 2] = [0x78, 0xda];

fn sync_padded(text: &[u8], size: usize) -> Option<Vec<u8>> {
    if let Some(exact) = (1..=9)
        .rev()
        .filter_map(|level| compressed(DeflateConfig::new(level), text, DeflateFlush::Finish))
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
            compressed(config, text, DeflateFlush::SyncFlush)
        })
        .min_by_key(Vec::len)?;
    let mut out = padded(body, size.checked_sub(4)?)?;
    out.extend(adler32(1, text).to_be_bytes());
    Some(out)
}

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
            compressed(config, text, DeflateFlush::SyncFlush)
                .and_then(|body| padded(body, size))
                .or_else(|| shifted(text, &compressed(config, text, DeflateFlush::Finish)?, size))
        })
}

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

const EMPTY_FIXED: [bool; 10] = [
    false, true, false, false, false, false, false, false, false, false,
];

fn stored(bits: &mut Vec<bool>, last: bool) {
    bits.extend([last, false, false]);
    bits.resize(bits.len().next_multiple_of(8), false);
    bits.extend((0..32).map(|i| i >= 16));
}

fn number(bits: &[bool]) -> usize {
    bits.iter()
        .rev()
        .fold(0, |n, &bit| n << 1 | usize::from(bit))
}

fn inflates_to(stream: &[u8], text: &[u8]) -> bool {
    let mut inflate = flate2::Decompress::new(false);
    let mut out = Vec::with_capacity(text.len() + 1);
    matches!(
        inflate.decompress_vec(stream, &mut out, flate2::FlushDecompress::Finish),
        Ok(flate2::Status::StreamEnd)
    ) && usize::try_from(inflate.total_in()).ok() == Some(stream.len())
        && out == text
}

fn padded(mut body: Vec<u8>, size: usize) -> Option<Vec<u8>> {
    let pad = size.checked_sub(body.len() + 2)?;
    body.extend(EMPTY_STORED.repeat(pad / 5));
    body.extend_from_slice(FINAL_BLOCKS[pad % 5]);
    Some(body)
}

fn compressed(config: DeflateConfig, text: &[u8], flush: DeflateFlush) -> Option<Vec<u8>> {
    let mut deflate = Deflate::new_with_config(config);
    let mut out = vec![0; compress_bound(text.len()) + 64];
    deflate.compress(text, &mut out, flush).ok()?;
    out.truncate(usize::try_from(deflate.total_out()).ok()?);
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    const NUCLEUS: &[u8] = b"##OWNER= XXXXXXXX\n##$NUC1= <1H>\n";

    fn hash(stream: &[u8]) -> String {
        use sha2::Digest as _;
        sha2::Sha256::digest(stream)[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn a_member_fills_exactly_each_slot_it_compresses_into() {
        let nucleus = NUCLEUS.repeat(20);
        for size in 30..60 {
            let stream = zlib(&nucleus, size);
            assert_eq!(stream.is_some(), size >= 41, "{size}");
            if let Some(stream) = stream {
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(&stream[..])
                    .read_to_end(&mut out)
                    .unwrap();
                assert_eq!((stream.len(), &out), (size, &nucleus));
            }
        }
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
            let stream = raw(&text, size);
            assert_eq!(stream.is_some(), size >= 78, "{size}");
            assert!(stream.is_none_or(|s| s.len() == size && inflates_to(&s, &text)));
        }
    }

    #[test]
    fn a_member_compresses_to_the_same_bytes_on_every_run() {
        let parameters = b"##TITLE= Parameter file, TopSpin 4.5.0\n##OWNER= XXXXXXXX\n".repeat(8);
        assert_eq!(hash(&zlib(&parameters, 74).unwrap()), "0b6c7f1ed2842dc6");
        assert_eq!(
            hash(&zlib(&NUCLEUS.repeat(20), 41).unwrap()),
            "d3ab2b5f6df4b8bb"
        );
        let login = b"<Username>XXXXXX</Username>".repeat(4);
        assert_eq!(hash(&raw(&login, 40).unwrap()), "59137e4d2344f8d1");
    }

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
            &acaml("ccca"),
            DeflateFlush::Finish,
        )
        .unwrap();
        let masked = acaml("XXXX");
        let stream = raw(&masked, lab.len()).unwrap();
        assert!(stream.len() == lab.len() && inflates_to(&stream, &masked));
    }
}
