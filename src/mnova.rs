use std::collections::BTreeMap;

use flate2::{Decompress, FlushDecompress, Status};
use memchr::{memchr_iter, memmem};

use crate::binary::{latin_1, read_f32_be, read_f64_be, read_u16_be, read_u32_be};
use crate::bruker;
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentReading, Technique, VendorFormat};

mod records;

pub(crate) use records::document;

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::MestReNova, kind)
}

fn be_u32(content: &[u8], at: usize) -> Result<u32> {
    read_u32_be(content, at).ok_or_else(|| {
        let have = content.len().saturating_sub(at);
        bad(Kind::Truncated { need: 4, have }).at(at)
    })
}

const NULL_STR: u32 = 0xFFFF_FFFF;
const ENTRY_META_LEN: usize = 39;
const MAX_ZLIB_STREAM: usize = 8 << 20;
const AXIS_VALUES_LEN: usize = 7 * 8;
const J2K_SOC_SIZ: [u8; 4] = [0xFF, 0x4F, 0xFF, 0x51];
const ROW_PREFIX: [u8; 12] = [0, 0, 0, 0x0D, 0, 0, 0, 0x05, 0, 0, 0, 0];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MnovaEmbedded {
    pub name: String,
    pub entry: (usize, usize),
    pub start: usize,
    pub end: usize,
    pub path: (usize, usize),
    pub after: (usize, usize),
    pub text: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MnovaRow {
    pub span: (usize, usize),
    pub label: Option<String>,
    pub key: Option<String>,
    pub formula: Option<String>,
    pub value: (usize, usize),
}

struct Axis {
    at: usize,
    low: f64,
    mhz: f64,
    width: f64,
    nucleus: String,
}

/// A 2D spectrum that a MestReNova document stores as a JPEG 2000 image.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct Jpeg2000Frame {
    /// Byte offset of the codestream in the document.
    pub at: usize,
    /// Index of the spectrum in the document. `None` when not known.
    pub position: Option<usize>,
    /// Nucleus of the axis, such as `1H`.
    pub nucleus: String,
    /// Low end of the axis, in Hz.
    pub low_hz: f64,
    /// Spectrometer frequency, in MHz.
    pub mhz: f64,
    /// Width of the axis, in Hz.
    pub width_hz: f64,
    /// Intensity of the lowest pixel value.
    pub low_val: f32,
    /// Intensity of the highest pixel value.
    pub high_val: f32,
    /// Bits per pixel.
    pub depth: u8,
    /// JPEG 2000 codestream.
    pub codestream: Vec<u8>,
}

enum InflateError {
    Corrupt,
    TooLarge,
}

struct Stream {
    start: usize,
    end: usize,
    len: usize,
    parameters: bool,
}

pub(crate) struct Streams<'a> {
    content: &'a [u8],
    streams: Vec<Stream>,
}

impl<'a> Streams<'a> {
    pub(crate) fn scan(content: &'a [u8]) -> Self {
        let streams = memchr_iter(0x78, content)
            .filter(|&i| matches!(content.get(i + 1), Some(0x01 | 0x5E | 0x9C | 0xDA)))
            .filter_map(|i| {
                let window_end = content.len().min(i.saturating_add(MAX_ZLIB_STREAM));
                let (consumed, bytes) =
                    inflate_zlib(&content[i..window_end], MAX_ZLIB_STREAM).ok()?;
                (!bytes.is_empty()).then(|| Stream {
                    start: i,
                    end: i + consumed,
                    len: bytes.len(),
                    parameters: bytes.starts_with(b"##TITLE= Parameter file")
                        && memmem::find(&bytes, b"##$NUC1=").is_some(),
                })
            })
            .collect();
        Self { content, streams }
    }

    pub(crate) fn embedded(self) -> Result<Vec<MnovaEmbedded>> {
        let content = self.content;
        let mut cache: BTreeMap<usize, (usize, usize)> = self
            .streams
            .into_iter()
            .map(|s| (s.start, (s.end, s.len)))
            .collect();
        let starts: Vec<usize> = cache.keys().copied().collect();
        let mut found: Vec<MnovaEmbedded> = Vec::new();
        for start in starts {
            if found.iter().any(|e| e.start == start) {
                continue;
            }
            let no_table = || bad(Kind::missing("file table entry for the zlib stream")).at(start);
            let (first, count) = file_table(content, start).ok_or_else(no_table)?;
            let mut at = first;
            for _ in 0..count {
                let entry = parse_entry(content, at, &mut cache)?;
                at = entry.entry.1;
                found.push(entry);
            }
            if !found.iter().any(|e| e.start == start) {
                return Err(no_table());
            }
        }
        Ok(found)
    }

    fn experiments(&self) -> impl Iterator<Item = (usize, &Stream)> {
        self.streams.iter().filter(|s| s.parameters).enumerate()
    }

    fn spectra(&self) -> Result<Vec<InstrumentReading>> {
        let mut out: Vec<InstrumentReading> = Vec::new();
        let mut seen: Vec<(String, String)> = Vec::new();
        for (position, s) in self.experiments() {
            let (_, bytes) = inflate_zlib(&self.content[s.start..s.end], s.len)
                .map_err(|_| bad(Kind::Corrupt).at(s.start))?;
            let text = latin_1(&bytes);
            let Some((folder, dataset, expno)) = acqus_folder(&text) else {
                continue;
            };
            let key = (dataset.to_owned(), expno.to_owned());
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            out.push(InstrumentReading {
                sample_name: Some(dataset.to_owned()),
                id: Some(position.to_string()),
                data_file: Some(folder.to_owned()),
                ..bruker::read(bruker::Experiment {
                    acqus: Some(text.as_bytes()),
                    ..bruker::Experiment::default()
                })?
            });
        }
        Ok(out)
    }

    pub(crate) fn j2k_frames(&self) -> Vec<Jpeg2000Frame> {
        let content = self.content;
        let axes = parse_axes(content);
        let experiments: Vec<(usize, usize)> = self
            .experiments()
            .map(|(position, s)| (s.start, position))
            .collect();
        let mut frames = Vec::new();

        for at in memmem::find_iter(content, &J2K_SOC_SIZ) {
            let Some(axis) = axes.iter().rev().find(|a| a.at < at) else {
                continue;
            };
            if framed_end(content, at).is_none() {
                continue;
            }
            let Some(size) = read_u32_be(content, at - 4).map(|v| v as usize) else {
                continue;
            };
            let (Some(low_val), Some(high_val), Some(rows), Some(components), Some(&depth)) = (
                read_f32_be(content, at - 12),
                read_f32_be(content, at - 8),
                read_u32_be(content, at + 12),
                read_u16_be(content, at + 40),
                content.get(at + 42),
            ) else {
                continue;
            };
            if rows != 1
                || components != 1
                || (depth & 0x7F) == 0
                || !low_val.is_finite()
                || !high_val.is_finite()
            {
                continue;
            }
            let Some(codestream) = content.get(at..at + size) else {
                continue;
            };
            let position = experiments
                .iter()
                .rev()
                .find(|&&(at, _)| at < axis.at)
                .map(|&(_, position)| position);
            frames.push(Jpeg2000Frame {
                at,
                position,
                nucleus: axis.nucleus.clone(),
                low_hz: axis.low,
                mhz: axis.mhz,
                width_hz: axis.width,
                low_val,
                high_val,
                depth,
                codestream: codestream.to_vec(),
            });
        }

        frames
    }
}

pub(crate) fn parse_embedded(content: &[u8]) -> Result<Vec<MnovaEmbedded>> {
    Streams::scan(content).embedded()
}

pub(crate) fn parse_rows(content: &[u8]) -> Result<Vec<MnovaRow>> {
    let mut found = Vec::new();
    let mut i = 0usize;
    let prefix = memmem::Finder::new(&ROW_PREFIX);
    while let Some(offset) = prefix.find(&content[i..]) {
        i += offset;
        if matches!(content.get(i + 12), Some(0 | 1)) {
            let at = i + 17;
            let shows = match (
                read_u32_be(content, at),
                read_u32_be(content, at + 4),
                read_u32_be(content, at + 8),
                read_u32_be(content, at + 12),
            ) {
                (Some(1), Some(0), _, _) => at + 8,
                (Some(1), Some(8), Some(NULL_STR), Some(0)) => at + 16,
                _ => {
                    i += 1;
                    continue;
                }
            };
            let source = qt_string(content, shows, true)?;
            let (key, formula, value_at) = if source.0 == source.1 {
                let f = qt_string(content, source.1, true)?;
                (None, Some(f), f.1)
            } else {
                let k = qt_string(content, source.1, true)?;
                (Some(k), None, k.1)
            };
            let value = qt_string(content, value_at + 1, true)?;
            let label = qt_string(content, value.1 + 1, true)?;
            let label_str = utf16be(&content[label.0..label.1]);
            found.push(MnovaRow {
                span: (i, label.1),
                label: (!label_str.is_empty()).then_some(label_str),
                key: key.map(|(a, b)| utf16be(&content[a..b])),
                formula: formula.map(|(a, b)| utf16be(&content[a..b])),
                value,
            });
            i = label.1;
        } else {
            i += 1;
        }
    }
    Ok(found)
}

#[must_use]
pub(crate) fn parse_measurements(content: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for at in memmem::find_iter(content, &J2K_SOC_SIZ) {
        if let Some(end) = framed_end(content, at) {
            spans.push((at - 12, end));
        }
    }
    for i in memchr_iter(5, content).filter_map(|at| at.checked_sub(13)) {
        if i + 19 <= content.len()
            && content[i + 4..i + 11] == [0, 0, 0, 0, 1, 0, 0]
            && matches!(content[i + 11], 2 | 4 | 8 | 32)
            && content[i + 12..i + 15] == [0, 5, 0]
            && content[i + 15] == content[i + 11]
            && content[i + 16..i + 19] == [0, 0, 1]
            && let Some(size) = read_u32_be(content, i)
        {
            let size = size as usize;
            let width = content[i + 11] as usize;
            if size >= 15
                && (size - 15).is_multiple_of(width)
                && let Some(end) = i.checked_add(4).and_then(|s| s.checked_add(size))
                && end <= content.len()
            {
                spans.push((i, end));
            }
        }
    }
    spans.sort_unstable();
    spans
}

fn parse_axes(content: &[u8]) -> Vec<Axis> {
    memmem::find_iter(content, &[1, 0, 0, 0])
        .filter_map(|i| {
            let at = i.checked_sub(AXIS_VALUES_LEN)?;
            let nbytes = *content
                .get(i + 4)
                .filter(|&&n| (4..=10).contains(&n) && n.is_multiple_of(2))?;
            let nucleus = parse_nucleus_utf16be(content.get(i + 5..i + 5 + usize::from(nbytes))?)?;
            let low = read_f64_be(content, at)?;
            let mhz = read_f64_be(content, at + 8)?;
            let width = read_f64_be(content, at + 16)?;
            (mhz > 1.0 && mhz < 2000.0 && width > 0.0 && width < 1e7 && low.abs() < 1e7).then_some(
                Axis {
                    at,
                    low,
                    mhz,
                    width,
                    nucleus,
                },
            )
        })
        .collect()
}

pub(crate) fn read(content: &[u8]) -> Result<InstrumentReading> {
    Ok(InstrumentReading {
        technique: Technique::Nmr,
        vendor_format: VendorFormat::MestReNova,
        runs: Streams::scan(content).spectra()?,
        ..InstrumentReading::default()
    })
}

/// Finds the JPEG 2000 frames of a MestReNova document.
///
/// Decode each [`codestream`](Jpeg2000Frame::codestream) with a JPEG 2000 decoder.
#[must_use]
pub fn jpeg2000_frames(content: &[u8]) -> Vec<Jpeg2000Frame> {
    Streams::scan(content).j2k_frames()
}

fn acqus_folder(text: &str) -> Option<(&str, &str, &str)> {
    text.lines().find_map(|line| {
        let path = line.strip_prefix("$$ ")?.trim_end();
        let mut parts = path.rsplit(['/', '\\']);
        let (file, expno, dataset) = (parts.next()?, parts.next()?, parts.next()?);
        (file == "acqus"
            && !dataset.is_empty()
            && !expno.is_empty()
            && expno.bytes().all(|b| b.is_ascii_digit()))
        .then(|| (&path[..path.len() - file.len() - 1], dataset, expno))
    })
}

fn file_table(content: &[u8], stream: usize) -> Option<(usize, usize)> {
    let name = string_before(content, stream.checked_sub(8 + ENTRY_META_LEN)?)?;
    let count = read_u32_be(content, name.0.checked_sub(8)?)? as usize;
    (1..1024).contains(&count).then_some((name.0 - 4, count))
}

fn parse_entry(
    content: &[u8],
    at: usize,
    cache: &mut BTreeMap<usize, (usize, usize)>,
) -> Result<MnovaEmbedded> {
    let name = qt_string(content, at, true)?;
    let head = name.1;
    let magic_ok = matches!(
        (
            read_u32_be(content, head),
            read_u32_be(content, head + 4),
            read_u32_be(content, head + ENTRY_META_LEN - 4),
        ),
        (Some(0x1F), Some(0), Some(0))
    );
    if !magic_ok {
        return Err(bad(Kind::malformed("file table entry has an unknown header")).at(head));
    }
    let size = be_u32(content, head + ENTRY_META_LEN)? as usize;
    let length = be_u32(content, head + ENTRY_META_LEN + 4)? as usize;
    let start = head + ENTRY_META_LEN + 8;
    let (end, text) = if size == 4 && length == 0 {
        (start, Vec::new())
    } else {
        if length > MAX_ZLIB_STREAM {
            return Err(bad(Kind::unsupported(format!(
                "embedded file of {length} bytes, over the {MAX_ZLIB_STREAM}-byte limit"
            )))
            .at(start));
        }
        let unframed = || {
            bad(Kind::malformed(format!(
                "embedded stream does not fill its {size}-byte frame of {length} bytes"
            )))
            .at(start)
        };
        let comp_len = size.checked_sub(4).ok_or_else(unframed)?;
        let end = start
            .checked_add(comp_len)
            .filter(|&e| e <= content.len())
            .ok_or_else(unframed)?;

        if cache
            .remove(&start)
            .is_some_and(|scanned| scanned != (end, length))
        {
            return Err(unframed());
        }
        let decoded = match inflate_zlib(&content[start..end], length.max(1)) {
            Ok((consumed, decoded)) if consumed == comp_len && decoded.len() == length => decoded,
            Ok(_) | Err(InflateError::TooLarge) => return Err(unframed()),
            Err(InflateError::Corrupt) => return Err(bad(Kind::Corrupt).at(start)),
        };
        (end, decoded)
    };
    let path = qt_string(content, end, true)?;
    let after = qt_string(content, path.1, true)?;
    Ok(MnovaEmbedded {
        name: utf16be(&content[name.0..name.1]),
        entry: (at, after.1),
        start,
        end,
        path,
        after,
        text,
    })
}

pub(crate) fn qt_string(content: &[u8], at: usize, wide: bool) -> Result<(usize, usize)> {
    let size = be_u32(content, at)?;
    if size == NULL_STR {
        return Ok((at + 4, at + 4));
    }
    let end = (at + 4)
        .checked_add(size as usize)
        .filter(|&end| end <= content.len() && !(wide && size % 2 == 1))
        .ok_or_else(|| {
            bad(Kind::malformed(format!(
                "string of {size} bytes runs past the end or splits a UTF-16 unit"
            )))
            .at(at)
        })?;
    Ok((at + 4, end))
}

fn string_before(content: &[u8], end: usize) -> Option<(usize, usize)> {
    let mut at = end.checked_sub(6)?;
    let floor = end.saturating_sub(136);
    loop {
        if let Some(len) = read_u32_be(content, at)
            && (len as usize) == end - at - 4
        {
            return Some((at + 4, end));
        }
        if at < floor + 2 {
            break;
        }
        at -= 2;
    }
    None
}

fn framed_end(content: &[u8], at: usize) -> Option<usize> {
    if at < 12 || at + 43 > content.len() {
        return None;
    }
    let size = read_u32_be(content, at - 4)? as usize;
    let tail_start = at.checked_add(size)?;
    let tail_end = tail_start.checked_add(8)?;
    if tail_end > content.len() {
        return None;
    }
    (content[tail_start..tail_end] == content[at - 12..at - 4]).then_some(tail_end)
}

fn parse_nucleus_utf16be(bytes: &[u8]) -> Option<String> {
    let s = utf16be(bytes);
    let b = s.as_bytes();
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    if !(1..=3).contains(&digits) || digits >= b.len() {
        return None;
    }
    let sym = &b[digits..];
    let valid_symbol = (sym.len() == 1 && sym[0].is_ascii_uppercase())
        || (sym.len() == 2 && sym[0].is_ascii_uppercase() && sym[1].is_ascii_lowercase());
    valid_symbol.then_some(s)
}

fn utf16be(bytes: &[u8]) -> String {
    let (cow, _) = encoding_rs::UTF_16BE.decode_without_bom_handling(bytes);
    cow.into_owned()
}

fn inflate_zlib(
    input: &[u8],
    max_out: usize,
) -> std::result::Result<(usize, Vec<u8>), InflateError> {
    let mut decomp = Decompress::new(true);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let before_in = decomp.total_in() as usize;
        let before_out = decomp.total_out() as usize;
        let status = decomp
            .decompress(&input[before_in..], &mut buf, FlushDecompress::None)
            .map_err(|_| InflateError::Corrupt)?;
        let produced = (decomp.total_out() as usize) - before_out;
        if produced > max_out.saturating_sub(out.len()) {
            return Err(InflateError::TooLarge);
        }
        out.extend_from_slice(&buf[..produced]);
        match status {
            Status::StreamEnd => return Ok((decomp.total_in() as usize, out)),
            Status::Ok => {
                if produced == 0 && (decomp.total_in() as usize) == before_in {
                    return Err(InflateError::Corrupt);
                }
            }
            Status::BufError => return Err(InflateError::Corrupt),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_that_fails_to_inflate_is_corrupt_and_a_cut_one_truncated() {
        let mut doc = vec![0, 0, 0, 2, 0, b'a'];
        let mut meta = [0; ENTRY_META_LEN];
        meta[3] = 0x1F;
        doc.extend(meta);
        let cut = doc.len() + 2;
        doc.extend(8u32.to_be_bytes());
        doc.extend(10u32.to_be_bytes());
        doc.extend([0x78, 0x9C, 0xFF, 0xFF]);
        let err = parse_entry(&doc, 0, &mut BTreeMap::new()).unwrap_err();
        assert!(matches!(
            err,
            Error::Invalid {
                format: VendorFormat::MestReNova,
                at: Some(53),
                kind: Kind::Corrupt,
                ..
            }
        ));
        let err = parse_entry(&doc[..cut], 0, &mut BTreeMap::new()).unwrap_err();
        assert_eq!(err.kind(), Some(&Kind::Truncated { need: 4, have: 2 }));
    }

    #[test]
    fn spectra_keep_the_first_copy_s_position_and_refuse_an_unreadable_acqus() {
        use std::io::Write;
        let zlib = |text: &[u8]| {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
            z.write_all(text).unwrap();
            z.finish().unwrap()
        };
        let parameters = |tail: &str| {
            let mut text = format!("##TITLE= Parameter file\n##$NUC1= <13C>\n{tail}").into_bytes();
            text.resize(1 << 16, b' ');
            zlib(&text)
        };
        let mut content = b"Mestrelab Research S.L.".to_vec();
        for tail in ["", "$$ D:/nmr/run/10/acqus\n", "$$ D:/nmr/run/10/acqus\n"] {
            content.extend(parameters(tail));
        }
        content.extend(zlib(&[0; 1 << 16]));
        let spectra = read(&content).unwrap().runs;
        assert_eq!(spectra.len(), 1);
        assert_eq!(
            (
                spectra[0].sample_name.as_deref(),
                spectra[0].data_file.as_deref()
            ),
            (Some("run"), Some("D:/nmr/run/10"))
        );
        assert_eq!(spectra[0].id.as_deref(), Some("1"));
        assert_eq!(spectra[0].method.nucleus.as_deref(), Some("13C"));
        content.extend(parameters("$$ D:/nmr/run/11/acqus\n##$NS 16\n"));
        assert!(read(&content).is_err());
    }
}
