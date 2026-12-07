//! Byte-complete parser for Thermo Nicolet OMNIC (`.spa`) infrared spectra.
//!
//! Walks every byte from `0` to `EOF` and assigns it to a typed [`ByteSpan`]. Unknown block keys,
//! unexpected subtypes, non-zero padding, truncated blocks, gaps, overlaps, or trailing bytes fail
//! closed with the exact byte offset.

use crate::binary::{read_f32_le, read_i32_le, read_u16_le, read_u32_le};
use crate::error::{InstrumentError, Result};
use crate::omnic::types::{
    ByteSpan, FieldKind, ParsedSpa, SpaBlock, StringEncoding, StringField, StringRole,
};

const MAGIC: &[u8] = b"Spectral Data File";
const HEADER_LEN: usize = 304;
const DIR_ENTRY_LEN: usize = 16;
const KEY_SPECTRUM_HEADER: u8 = 2;
const KEY_SPECTRUM_DATA: u8 = 3;
const KEY_COMMENT: u8 = 4;
const KEY_HISTORY: u8 = 27;
const KEY_SAMPLE_IFG_HEADER: u8 = 100;
const KEY_BG_IFG_HEADER: u8 = 101;
const KEY_SAMPLE_IFG_DATA: u8 = 102;
const KEY_BG_IFG_DATA: u8 = 103;
const KEY_PEAK_LABELS: u8 = 104;
const KEY_AUX_FLAGS: u8 = 105;
const KEY_BENCH_PARAMS: u8 = 106;
const KEY_RESERVED_128: u8 = 128;
const KEY_SUBBLOCK: u8 = 130;

const SUBTAG_EXPERIMENT: u16 = 0x0079;
const SUBTAG_SYSTEM_STATUS: u16 = 0x009e;
const SUBTAG_REPORT_TABLE: u16 = 0x00ab;

fn err(offset: usize, msg: impl std::fmt::Display) -> InstrumentError {
    InstrumentError::InvalidOmnic(format!("byte {offset}: {msg}"))
}

fn decode_omnic_text(raw: &[u8]) -> String {
    if let Ok(utf8) = std::str::from_utf8(raw) {
        return utf8.to_owned();
    }
    let (decoded, _, _) = encoding_rs::GBK.decode(raw);
    decoded.into_owned()
}

struct Builder<'a> {
    data: &'a [u8],
    spans: Vec<ByteSpan>,
    strings: Vec<StringField>,
}

#[derive(Clone, Copy)]
enum WordRule {
    Zero,
    U32Max(u32),
    U32MaxOrAllOnes(u32),
    F32Range(f32, f32),
    MaskZeroMiddle,
}

const KEY2_RULES: [WordRule; 35] = [
    WordRule::U32Max(10),
    WordRule::U32Max(1_000_000),
    WordRule::U32Max(10),
    WordRule::U32Max(64),
    WordRule::F32Range(0.0, 100_000.0),
    WordRule::F32Range(0.0, 100_000.0),
    WordRule::F32Range(-100.0, 100.0),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::U32Max(10_000),
    WordRule::F32Range(0.0, 100_000.0),
    WordRule::U32Max(1_000_000),
    WordRule::U32Max(1_000_000),
    WordRule::U32Max(10_000),
    WordRule::F32Range(0.0, 100.0),
    WordRule::U32Max(100),
    WordRule::Zero,
    WordRule::U32Max(100_000),
    WordRule::F32Range(-1_000.0, 1_000.0),
    WordRule::Zero,
    WordRule::F32Range(0.0, 50_000.0),
    WordRule::F32Range(0.0, 10.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::Zero,
    WordRule::Zero,
    WordRule::Zero,
    WordRule::Zero,
    WordRule::U32Max(1_000_000),
    WordRule::Zero,
    WordRule::Zero,
    WordRule::U32Max(1_000),
    WordRule::U32MaxOrAllOnes(1_000),
    WordRule::U32Max(1_000),
    WordRule::U32MaxOrAllOnes(1_000),
];

const KEY100_RULES: [WordRule; 6] = [
    WordRule::U32Max(1_000_000),
    WordRule::U32Max(10_000),
    WordRule::Zero,
    WordRule::F32Range(0.0, 100_000.0),
    WordRule::U32Max(1_000_000),
    WordRule::F32Range(0.0, 50_000.0),
];

const KEY106_RULES: [WordRule; 14] = [
    WordRule::U32Max(10_000),
    WordRule::U32Max(10_000),
    WordRule::U32Max(10_000),
    WordRule::U32Max(10_000),
    WordRule::U32Max(10_000),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 100_000.0),
    WordRule::Zero,
    WordRule::Zero,
    WordRule::Zero,
    WordRule::Zero,
    WordRule::F32Range(0.0, 100.0),
    WordRule::F32Range(0.0, 100.0),
    WordRule::U32Max(0x0100_0000),
];

const EXP_OPTICAL_RULES: [WordRule; 39] = [
    WordRule::U32Max(0x0100_0000),
    WordRule::U32Max(0x0100_0000),
    WordRule::Zero,
    WordRule::Zero,
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::Zero,
    WordRule::Zero,
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::MaskZeroMiddle,
    WordRule::U32Max(100),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
];

const MIN_VALID_OMNIC_TIMESTAMP: u32 = 3_155_760_000;

impl<'a> Builder<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            spans: Vec::new(),
            strings: Vec::new(),
        }
    }

    fn push(&mut self, start: usize, end: usize, kind: FieldKind) {
        if start < end {
            self.spans.push(ByteSpan { start, end, kind });
        }
    }

    fn push_zeros(&mut self, start: usize, end: usize, what: &str) -> Result<()> {
        let slice = self
            .data
            .get(start..end)
            .ok_or_else(|| err(start, format!("truncated {what}")))?;
        if let Some(rel) = slice.iter().position(|&b| b != 0) {
            return Err(err(
                start + rel,
                format!("unexpected non-zero byte 0x{:02x} in {what}", slice[rel]),
            ));
        }
        self.push(start, end, FieldKind::Fixed);
        Ok(())
    }

    fn push_nul_padded_string(
        &mut self,
        start: usize,
        end: usize,
        encoding: StringEncoding,
        role: StringRole,
        what: &str,
    ) -> Result<&'a [u8]> {
        let slice = self
            .data
            .get(start..end)
            .ok_or_else(|| err(start, format!("truncated {what}")))?;
        let nul = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        let text = &slice[..nul];
        if encoding == StringEncoding::Ascii && !text.is_ascii() {
            return Err(err(start, format!("non-ASCII byte in {what}")));
        }
        if nul > 0 {
            self.push(start, start + nul, FieldKind::String(encoding, role));
            self.strings.push(StringField {
                start,
                end: start + nul,
                encoding,
                role,
            });
        }
        self.push_zeros(start + nul, end, &format!("{what} zero padding"))?;
        Ok(text)
    }

    fn push_word_rules(&mut self, start: usize, rules: &[WordRule], what: &str) -> Result<()> {
        let end = start
            .checked_add(rules.len() * 4)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| err(start, format!("truncated {what}")))?;
        for (i, &rule) in rules.iter().enumerate() {
            let off = start + i * 4;
            match rule {
                WordRule::Zero => {
                    self.push_zeros(off, off + 4, &format!("{what} reserved word {i}"))?;
                }
                WordRule::U32Max(max) => {
                    let v = read_u32_le(self.data, off)
                        .ok_or_else(|| err(off, format!("truncated {what} word {i}")))?;
                    if v > max {
                        return Err(err(
                            off,
                            format!("{what} word {i} value {v} exceeds bound {max}"),
                        ));
                    }
                    self.push(off, off + 4, FieldKind::Number);
                }
                WordRule::U32MaxOrAllOnes(max) => {
                    let v = read_u32_le(self.data, off)
                        .ok_or_else(|| err(off, format!("truncated {what} word {i}")))?;
                    if v > max && v != u32::MAX {
                        return Err(err(
                            off,
                            format!("{what} word {i} value {v} outside allowed range"),
                        ));
                    }
                    self.push(off, off + 4, FieldKind::Number);
                }
                WordRule::F32Range(lo, hi) => {
                    let v = read_f32_le(self.data, off)
                        .ok_or_else(|| err(off, format!("truncated {what} word {i}")))?;
                    if !v.is_finite() || !(lo..=hi).contains(&v) {
                        return Err(err(
                            off,
                            format!("{what} word {i} float {v} outside [{lo}, {hi}]"),
                        ));
                    }
                    self.push(off, off + 4, FieldKind::Number);
                }
                WordRule::MaskZeroMiddle => {
                    let v = read_u32_le(self.data, off)
                        .ok_or_else(|| err(off, format!("truncated {what} word {i}")))?;
                    if (v & 0x00FF_FF00) != 0 {
                        return Err(err(
                            off,
                            format!("{what} word {i} flags 0x{v:08x} out of bounds"),
                        ));
                    }
                    self.push(off, off + 4, FieldKind::Number);
                }
            }
        }
        let _ = end;
        Ok(())
    }
}

/// Parses an OMNIC `.spa` file completely from byte 0 to EOF, verifying 100% typed byte coverage.
pub fn parse_document(data: &[u8]) -> Result<ParsedSpa> {
    if data.len() < HEADER_LEN || !data.starts_with(MAGIC) {
        return Err(err(0, "not an OMNIC Spectral Data File"));
    }

    let mut b = Builder::new(data);
    b.push(0, 18, FieldKind::Fixed);
    if &data[18..30] != b"\r\n\0\0\0\0\0\0\0\0\0\0" {
        return Err(err(18, "unexpected bytes in OMNIC file signature"));
    }
    b.push(18, 30, FieldKind::Fixed);

    let title_raw = b.push_nul_padded_string(
        30,
        285,
        StringEncoding::Gbk,
        StringRole::Title,
        "OMNIC title slot",
    )?;
    let title = decode_omnic_text(title_raw);

    b.push_zeros(285, 286, "OMNIC header byte 285")?;
    if &data[286..292] != b"\x1a\x00\x01\x00\xca\x03" {
        return Err(err(286, "unexpected OMNIC header constants at 286..292"));
    }
    b.push(286, 292, FieldKind::Fixed);

    let flags = read_u16_le(data, 292).ok_or_else(|| err(292, "truncated OMNIC header flags"))?;
    if !matches!(flags, 1 | 3) {
        return Err(err(292, format!("unexpected OMNIC header flags {flags}")));
    }
    b.push(292, 294, FieldKind::Number);

    let nlines = usize::from(
        read_u16_le(data, 294).ok_or_else(|| err(294, "truncated OMNIC directory entry count"))?,
    );
    if nlines == 0 {
        return Err(err(294, "OMNIC directory has zero entries"));
    }
    b.push(294, 296, FieldKind::Number);

    let acquired_epoch_secs =
        read_u32_le(data, 296).ok_or_else(|| err(296, "truncated OMNIC timestamp"))?;
    if acquired_epoch_secs != 0 && acquired_epoch_secs < MIN_VALID_OMNIC_TIMESTAMP {
        return Err(err(
            296,
            format!("out-of-range OMNIC timestamp {acquired_epoch_secs}"),
        ));
    }
    b.push(296, 300, FieldKind::Number);
    let edit_count =
        read_u32_le(data, 300).ok_or_else(|| err(300, "truncated OMNIC edit count"))?;
    if edit_count > 1000 {
        return Err(err(
            300,
            format!("out-of-range OMNIC edit count {edit_count}"),
        ));
    }
    b.push(300, 304, FieldKind::Number);

    let dir_end = HEADER_LEN
        .checked_add(
            nlines
                .checked_mul(DIR_ENTRY_LEN)
                .ok_or_else(|| err(294, "OMNIC directory length overflow"))?,
        )
        .filter(|&e| e <= data.len())
        .ok_or_else(|| err(HEADER_LEN, "truncated OMNIC block directory"))?;

    let mut blocks = Vec::with_capacity(nlines);
    for i in 0..nlines {
        let base = HEADER_LEN + i * DIR_ENTRY_LEN;
        let key = data[base];
        let subtype = data[base + 1];
        let expected_sub = u8::from(key == KEY_RESERVED_128);
        match key {
            KEY_SPECTRUM_HEADER
            | KEY_SPECTRUM_DATA
            | KEY_COMMENT
            | KEY_HISTORY
            | KEY_SAMPLE_IFG_HEADER
            | KEY_BG_IFG_HEADER
            | KEY_SAMPLE_IFG_DATA
            | KEY_BG_IFG_DATA
            | KEY_PEAK_LABELS
            | KEY_AUX_FLAGS
            | KEY_BENCH_PARAMS
            | KEY_RESERVED_128
            | KEY_SUBBLOCK => {}
            _ => {
                return Err(err(base, format!("unknown OMNIC block key {key}")));
            }
        }
        if subtype != expected_sub {
            return Err(err(
                base + 1,
                format!(
                    "unexpected subtype {subtype} for OMNIC block key {key} (expected {expected_sub})"
                ),
            ));
        }
        let offset = read_u32_le(data, base + 2)
            .ok_or_else(|| err(base + 2, "truncated block offset"))? as usize;
        let length = read_u32_le(data, base + 6)
            .ok_or_else(|| err(base + 6, "truncated block length"))? as usize;
        if offset < dir_end || offset.checked_add(length).is_none_or(|e| e > data.len()) {
            return Err(err(
                base + 2,
                format!(
                    "OMNIC block key {key} range {offset}..{} is outside valid payload {dir_end}..{}",
                    offset.saturating_add(length),
                    data.len()
                ),
            ));
        }
        b.push(base, base + 2, FieldKind::Fixed);
        b.push(base + 2, base + 6, FieldKind::Number);
        b.push(base + 6, base + 10, FieldKind::Number);
        let sequence = if key == KEY_SUBBLOCK {
            let seq = read_u16_le(data, base + 10)
                .ok_or_else(|| err(base + 10, "truncated subblock sequence"))?;
            if seq > 64 {
                return Err(err(
                    base + 10,
                    format!("out-of-range OMNIC subblock sequence {seq}"),
                ));
            }
            b.push(base + 10, base + 12, FieldKind::Number);
            b.push_zeros(base + 12, base + 16, "key 130 directory tail")?;
            seq
        } else {
            b.push_zeros(base + 10, base + 16, "directory entry tail")?;
            0
        };
        blocks.push(SpaBlock {
            key,
            subtype,
            offset,
            length,
            sequence,
        });
    }

    let mut ordered = blocks.clone();
    ordered.sort_by_key(|blk| (blk.offset, blk.length));
    let first_off = ordered[0].offset;
    b.push_zeros(dir_end, first_off, "OMNIC directory padding")?;

    let mut cursor = first_off;
    for blk in &ordered {
        if blk.offset > cursor {
            return Err(err(
                cursor,
                format!(
                    "unaccounted gap of {} bytes before block key {}",
                    blk.offset - cursor,
                    blk.key
                ),
            ));
        }
        if blk.offset < cursor {
            return Err(err(
                blk.offset,
                format!("overlapping OMNIC block key {}", blk.key),
            ));
        }
        cursor = blk.offset + blk.length;
    }
    if cursor != data.len() {
        return Err(err(
            cursor,
            format!(
                "unaccounted trailing {} bytes after last OMNIC block",
                data.len() - cursor
            ),
        ));
    }

    let mut spec_npts: Option<usize> = None;
    let mut y_unit: Option<String> = None;
    let mut wmax: Option<f64> = None;
    let mut wmin: Option<f64> = None;
    let mut sample_ifg_npts: Option<usize> = None;
    let mut bg_ifg_npts: Option<usize> = None;

    for blk in &ordered {
        match blk.key {
            KEY_SPECTRUM_HEADER => {
                if spec_npts.is_some() {
                    return Err(err(blk.offset, "duplicate OMNIC key 2 spectrum header"));
                }
                if blk.length != 140 {
                    return Err(err(
                        blk.offset,
                        format!(
                            "unexpected OMNIC key 2 length {} (expected 140)",
                            blk.length
                        ),
                    ));
                }
                let npts_i32 = read_i32_le(data, blk.offset + 4)
                    .ok_or_else(|| err(blk.offset + 4, "truncated point count"))?;
                let npts = usize::try_from(npts_i32)
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| err(blk.offset + 4, "invalid OMNIC point count"))?;
                let unit_word = read_u32_le(data, blk.offset + 12)
                    .ok_or_else(|| err(blk.offset + 12, "truncated y-axis unit"))?;
                y_unit = match unit_word {
                    11 => Some("reflectance_pct".to_owned()),
                    15 | 22 => None,
                    16 => Some("transmittance_pct".to_owned()),
                    17 => Some("absorbance".to_owned()),
                    _ => {
                        return Err(err(
                            blk.offset + 12,
                            format!("unknown OMNIC key 2 y-axis unit code {unit_word}"),
                        ));
                    }
                };
                let wmax_val = f64::from(
                    read_f32_le(data, blk.offset + 16)
                        .ok_or_else(|| err(blk.offset + 16, "truncated wmax"))?,
                );
                let wmin_val = f64::from(
                    read_f32_le(data, blk.offset + 20)
                        .ok_or_else(|| err(blk.offset + 20, "truncated wmin"))?,
                );
                if !wmax_val.is_finite()
                    || !wmin_val.is_finite()
                    || !(0.0..=100_000.0).contains(&wmax_val)
                    || !(0.0..=100_000.0).contains(&wmin_val)
                    || (wmax_val - wmin_val).abs() < f64::EPSILON
                {
                    return Err(err(
                        blk.offset + 16,
                        "invalid OMNIC key 2 wavenumber bounds",
                    ));
                }
                wmax = Some(wmax_val);
                wmin = Some(wmin_val);
                spec_npts = Some(npts);
                b.push_word_rules(blk.offset, &KEY2_RULES, "OMNIC key 2 spectrum header")?;
            }
            KEY_SAMPLE_IFG_HEADER => {
                if blk.length != 24 {
                    return Err(err(
                        blk.offset,
                        format!(
                            "unexpected OMNIC key 100 length {} (expected 24)",
                            blk.length
                        ),
                    ));
                }
                sample_ifg_npts = Some(
                    read_u32_le(data, blk.offset)
                        .ok_or_else(|| err(blk.offset, "truncated key 100 npts"))?
                        as usize,
                );
                b.push_word_rules(
                    blk.offset,
                    &KEY100_RULES,
                    "OMNIC key 100 interferogram header",
                )?;
            }
            KEY_BG_IFG_HEADER => {
                if blk.length != 24 {
                    return Err(err(
                        blk.offset,
                        format!(
                            "unexpected OMNIC key 101 length {} (expected 24)",
                            blk.length
                        ),
                    ));
                }
                bg_ifg_npts = Some(
                    read_u32_le(data, blk.offset)
                        .ok_or_else(|| err(blk.offset, "truncated key 101 npts"))?
                        as usize,
                );
                b.push_word_rules(
                    blk.offset,
                    &KEY100_RULES,
                    "OMNIC key 101 interferogram header",
                )?;
            }
            _ => {}
        }
    }

    let npts = spec_npts.ok_or_else(|| err(HEADER_LEN, "OMNIC spectrum without key 2 header"))?;
    let wmax = wmax.ok_or_else(|| err(HEADER_LEN, "OMNIC spectrum missing wmax"))?;
    let wmin = wmin.ok_or_else(|| err(HEADER_LEN, "OMNIC spectrum missing wmin"))?;

    let mut saw_spectrum_data = false;
    for blk in &ordered {
        match blk.key {
            KEY_SPECTRUM_HEADER | KEY_SAMPLE_IFG_HEADER | KEY_BG_IFG_HEADER => {}
            KEY_SPECTRUM_DATA => {
                if saw_spectrum_data {
                    return Err(err(blk.offset, "duplicate OMNIC key 3 spectrum data"));
                }
                let expected = npts
                    .checked_mul(4)
                    .ok_or_else(|| err(blk.offset, "spectrum byte length overflow"))?;
                if blk.length != expected {
                    return Err(err(
                        blk.offset,
                        format!(
                            "OMNIC key 3 length {} does not match key 2 npts*4 ({expected})",
                            blk.length
                        ),
                    ));
                }
                b.push(blk.offset, blk.offset + blk.length, FieldKind::NumericArray);
                saw_spectrum_data = true;
            }
            KEY_SAMPLE_IFG_DATA => {
                if !blk.length.is_multiple_of(4) {
                    return Err(err(blk.offset, "OMNIC key 102 length not a multiple of 4"));
                }
                if let Some(expected_pts) = sample_ifg_npts
                    && blk.length != expected_pts * 4
                {
                    return Err(err(
                        blk.offset,
                        format!(
                            "OMNIC key 102 length {} does not match key 100 npts*4 ({})",
                            blk.length,
                            expected_pts * 4
                        ),
                    ));
                }
                b.push(blk.offset, blk.offset + blk.length, FieldKind::NumericArray);
            }
            KEY_BG_IFG_DATA => {
                if !blk.length.is_multiple_of(4) {
                    return Err(err(blk.offset, "OMNIC key 103 length not a multiple of 4"));
                }
                if let Some(expected_pts) = bg_ifg_npts
                    && blk.length != expected_pts * 4
                {
                    return Err(err(
                        blk.offset,
                        format!(
                            "OMNIC key 103 length {} does not match key 101 npts*4 ({})",
                            blk.length,
                            expected_pts * 4
                        ),
                    ));
                }
                b.push(blk.offset, blk.offset + blk.length, FieldKind::NumericArray);
            }
            KEY_COMMENT => {
                b.push_nul_padded_string(
                    blk.offset,
                    blk.offset + blk.length,
                    StringEncoding::Gbk,
                    StringRole::Comment,
                    "OMNIC key 4 comment block",
                )?;
            }
            KEY_HISTORY => {
                b.push_nul_padded_string(
                    blk.offset,
                    blk.offset + blk.length,
                    StringEncoding::Gbk,
                    StringRole::History,
                    "OMNIC key 27 history block",
                )?;
            }
            KEY_PEAK_LABELS => parse_peak_labels(&mut b, blk.offset, blk.offset + blk.length)?,
            KEY_AUX_FLAGS => {
                if blk.length != 12 {
                    return Err(err(
                        blk.offset,
                        format!(
                            "unexpected OMNIC key 105 length {} (expected 12)",
                            blk.length
                        ),
                    ));
                }
                let ver = read_u16_le(data, blk.offset)
                    .ok_or_else(|| err(blk.offset, "truncated key 105 version"))?;
                let flags = read_u16_le(data, blk.offset + 2)
                    .ok_or_else(|| err(blk.offset + 2, "truncated key 105 flags"))?;
                let mode = read_u32_le(data, blk.offset + 4)
                    .ok_or_else(|| err(blk.offset + 4, "truncated key 105 mode"))?;
                if ver != 2 || !matches!(flags, 0 | 4 | 12 | 260) {
                    return Err(err(
                        blk.offset,
                        format!("unexpected OMNIC key 105 version {ver} or flags {flags}"),
                    ));
                }
                if !matches!(mode, 0 | 0x0000_1000 | 0x0080_1000) {
                    return Err(err(
                        blk.offset + 4,
                        format!("unexpected OMNIC key 105 mode 0x{mode:08x}"),
                    ));
                }
                b.push(blk.offset, blk.offset + 8, FieldKind::Number);
                b.push_zeros(blk.offset + 8, blk.offset + 12, "OMNIC key 105 tail")?;
            }
            KEY_BENCH_PARAMS => {
                if blk.length != 56 {
                    return Err(err(
                        blk.offset,
                        format!(
                            "unexpected OMNIC key 106 length {} (expected 56)",
                            blk.length
                        ),
                    ));
                }
                b.push_word_rules(
                    blk.offset,
                    &KEY106_RULES,
                    "OMNIC key 106 spectrometer parameters",
                )?;
            }
            KEY_RESERVED_128 => {
                if blk.length != 128 {
                    return Err(err(
                        blk.offset,
                        format!(
                            "unexpected OMNIC key 128 length {} (expected 128)",
                            blk.length
                        ),
                    ));
                }
                b.push_zeros(blk.offset, blk.offset + 128, "OMNIC key 128 reserved block")?;
            }
            KEY_SUBBLOCK => parse_subblock(&mut b, blk.offset, blk.offset + blk.length)?,
            _ => {
                return Err(err(
                    blk.offset,
                    format!("unhandled OMNIC block key {}", blk.key),
                ));
            }
        }
    }

    if !saw_spectrum_data {
        return Err(err(HEADER_LEN, "OMNIC spectrum without key 3 data block"));
    }

    let doc = ParsedSpa {
        doc_len: data.len(),
        title,
        y_unit,
        acquired_epoch_secs,
        npts,
        wmax,
        wmin,
        blocks,
        spans: b.spans,
        strings: b.strings,
    };
    doc.verify_full_coverage()?;
    Ok(doc)
}

fn parse_peak_labels(b: &mut Builder<'_>, start: usize, end: usize) -> Result<()> {
    if end - start < 4 {
        return Err(err(start, "truncated OMNIC key 104 peak label count"));
    }
    let count = read_u32_le(b.data, start).ok_or_else(|| err(start, "truncated peak count"))?;
    b.push(start, start + 4, FieldKind::Number);
    let mut pos = start + 4;
    for _ in 0..count {
        if pos + 14 > end {
            return Err(err(pos, "truncated OMNIC key 104 peak record"));
        }
        let tag = read_u16_le(b.data, pos).ok_or_else(|| err(pos, "truncated peak tag"))?;
        if tag != 0x1008 {
            return Err(err(
                pos,
                format!("unexpected OMNIC key 104 peak tag 0x{tag:04x}"),
            ));
        }
        b.push(pos, pos + 2, FieldKind::Fixed);
        let c0 = read_f32_le(b.data, pos + 2).ok_or_else(|| err(pos + 2, "truncated peak x1"))?;
        let c1 = read_f32_le(b.data, pos + 6).ok_or_else(|| err(pos + 6, "truncated peak x2"))?;
        let c2 = read_f32_le(b.data, pos + 10).ok_or_else(|| err(pos + 10, "truncated peak y"))?;
        if !c0.is_finite() || !(-1_000.0..=100_000.0).contains(&c0) {
            return Err(err(
                pos + 2,
                format!("out-of-range peak x1 coordinate {c0}"),
            ));
        }
        if !c1.is_finite() || !(-1_000.0..=100_000.0).contains(&c1) {
            return Err(err(
                pos + 6,
                format!("out-of-range peak x2 coordinate {c1}"),
            ));
        }
        if !c2.is_finite() || !(-1.0e15..=1.0e15).contains(&c2) {
            return Err(err(
                pos + 10,
                format!("out-of-range peak y coordinate {c2}"),
            ));
        }
        b.push(pos + 2, pos + 6, FieldKind::Number);
        b.push(pos + 6, pos + 10, FieldKind::Number);
        b.push(pos + 10, pos + 14, FieldKind::Number);
        pos += 14;
        let rel_nul = b.data[pos..end]
            .iter()
            .position(|&x| x == 0)
            .ok_or_else(|| err(pos, "unterminated OMNIC key 104 peak label"))?;
        if rel_nul > 0 {
            b.push(
                pos,
                pos + rel_nul,
                FieldKind::String(StringEncoding::Gbk, StringRole::PeakLabel),
            );
            b.strings.push(StringField {
                start: pos,
                end: pos + rel_nul,
                encoding: StringEncoding::Gbk,
                role: StringRole::PeakLabel,
            });
        }
        b.push(pos + rel_nul, pos + rel_nul + 1, FieldKind::Fixed);
        pos += rel_nul + 1;
    }
    b.push_zeros(pos, end, "OMNIC key 104 trailing padding")?;
    Ok(())
}

fn parse_subblock(b: &mut Builder<'_>, start: usize, end: usize) -> Result<()> {
    let len = end - start;
    if len < 6 {
        return Err(err(start, "truncated OMNIC key 130 sub-block header"));
    }
    let tag = read_u16_le(b.data, start).ok_or_else(|| err(start, "truncated sub-block tag"))?;
    let declared_len = read_u32_le(b.data, start + 2)
        .ok_or_else(|| err(start + 2, "truncated sub-block len"))? as usize;
    b.push(start, start + 2, FieldKind::Fixed);
    b.push(start + 2, start + 6, FieldKind::Number);

    match tag {
        SUBTAG_EXPERIMENT => parse_experiment_subblock(b, start, end, declared_len),
        SUBTAG_SYSTEM_STATUS => parse_system_status_subblock(b, start, end, declared_len),
        SUBTAG_REPORT_TABLE => parse_report_table_subblock(b, start, end, declared_len),
        _ => Err(err(
            start,
            format!("unknown OMNIC key 130 sub-block tag 0x{tag:04x}"),
        )),
    }
}

fn parse_experiment_subblock(
    b: &mut Builder<'_>,
    start: usize,
    end: usize,
    declared_len: usize,
) -> Result<()> {
    if end - start != 932 || declared_len != 925 {
        return Err(err(
            start,
            format!(
                "unexpected OMNIC 0x0079 experiment sub-block size {} (declared {declared_len})",
                end - start
            ),
        ));
    }
    let exp_ver =
        read_u32_le(b.data, start + 6).ok_or_else(|| err(start + 6, "truncated 0x0079 version"))?;
    if exp_ver > 0x0010_0000 {
        return Err(err(
            start + 6,
            format!("out-of-range OMNIC 0x0079 version 0x{exp_ver:08x}"),
        ));
    }
    b.push(start + 6, start + 10, FieldKind::Number);
    b.push_nul_padded_string(
        start + 10,
        start + 90,
        StringEncoding::Gbk,
        StringRole::ExperimentPath,
        "experiment short path",
    )?;
    b.push_nul_padded_string(
        start + 90,
        start + 154,
        StringEncoding::Gbk,
        StringRole::ExperimentName,
        "experiment name",
    )?;
    b.push_nul_padded_string(
        start + 154,
        start + 409,
        StringEncoding::Gbk,
        StringRole::ExperimentDescription,
        "experiment description",
    )?;
    let acc_code0 = read_u16_le(b.data, start + 409)
        .ok_or_else(|| err(start + 409, "truncated 0x0079 accessory code 0"))?;
    let acc_code1 = read_u16_le(b.data, start + 411)
        .ok_or_else(|| err(start + 411, "truncated 0x0079 accessory code 1"))?;
    if acc_code0 > 1_000 || acc_code1 > 1_000 {
        return Err(err(
            start + 409,
            format!("out-of-range OMNIC 0x0079 accessory codes {acc_code0}/{acc_code1}"),
        ));
    }
    b.push(start + 409, start + 411, FieldKind::Number);
    b.push(start + 411, start + 413, FieldKind::Number);
    b.push_nul_padded_string(
        start + 413,
        start + 477,
        StringEncoding::Gbk,
        StringRole::AccessoryName,
        "accessory name",
    )?;
    b.push_zeros(start + 477, start + 515, "experiment reserved zeros")?;
    b.push_word_rules(
        start + 515,
        &EXP_OPTICAL_RULES,
        "experiment optical parameters",
    )?;
    b.push_nul_padded_string(
        start + 671,
        start + 931,
        StringEncoding::Gbk,
        StringRole::ExperimentPath,
        "experiment long path",
    )?;
    b.push_zeros(start + 931, start + 932, "experiment alignment pad")?;
    Ok(())
}

fn parse_system_status_subblock(
    b: &mut Builder<'_>,
    start: usize,
    end: usize,
    declared_len: usize,
) -> Result<()> {
    let len = end - start;
    let aligned = declared_len
        .checked_add(6)
        .map(|n| n.next_multiple_of(4))
        .ok_or_else(|| err(start + 2, "system status length overflow"))?;
    if aligned != len || len < 8 {
        return Err(err(
            start + 2,
            format!(
                "OMNIC 0x009e system status declared length {declared_len} does not match block length {len}"
            ),
        ));
    }
    let count =
        read_u16_le(b.data, start + 6).ok_or_else(|| err(start + 6, "truncated string count"))?;
    if count != 2 {
        return Err(err(
            start + 6,
            format!("unexpected OMNIC 0x009e string count {count} (expected 2)"),
        ));
    }
    b.push(start + 6, start + 8, FieldKind::Number);
    let payload_end = start + 6 + declared_len;
    let mut pos = start + 8;
    for (idx, role) in [StringRole::SystemStatusRtf, StringRole::SystemStatusText]
        .into_iter()
        .enumerate()
    {
        let slen = usize::from(
            read_u16_le(b.data, pos)
                .ok_or_else(|| err(pos, format!("truncated 0x009e string {idx} length")))?,
        );
        b.push(pos, pos + 2, FieldKind::Number);
        pos += 2;
        if slen == 0 || pos + slen > payload_end {
            return Err(err(
                pos,
                format!("OMNIC 0x009e string {idx} length {slen} out of bounds"),
            ));
        }
        let sbytes = &b.data[pos..pos + slen];
        if *sbytes.last().unwrap_or(&1) != 0 {
            return Err(err(
                pos + slen - 1,
                format!("OMNIC 0x009e string {idx} missing NUL terminator"),
            ));
        }
        if sbytes[..slen - 1].contains(&0) {
            return Err(err(
                pos,
                format!("OMNIC 0x009e string {idx} contains interior NUL"),
            ));
        }
        if slen > 1 {
            b.push(
                pos,
                pos + slen - 1,
                FieldKind::String(StringEncoding::Gbk, role),
            );
            b.strings.push(StringField {
                start: pos,
                end: pos + slen - 1,
                encoding: StringEncoding::Gbk,
                role,
            });
        }
        b.push(pos + slen - 1, pos + slen, FieldKind::Fixed);
        pos += slen;
    }
    b.push_zeros(pos, end, "OMNIC 0x009e trailing zero pad")?;
    Ok(())
}

fn parse_report_table_subblock(
    b: &mut Builder<'_>,
    start: usize,
    end: usize,
    declared_len: usize,
) -> Result<()> {
    let len = end - start;
    if declared_len != 526 || len < 536 {
        return Err(err(
            start + 2,
            format!("unexpected OMNIC 0x00ab header length {declared_len} or block length {len}"),
        ));
    }
    let kind =
        read_u16_le(b.data, start + 6).ok_or_else(|| err(start + 6, "truncated table kind"))?;
    if !matches!(kind, 1 | 2) {
        return Err(err(
            start + 6,
            format!("unexpected OMNIC 0x00ab report format kind {kind}"),
        ));
    }
    b.push(start + 6, start + 8, FieldKind::Fixed);

    let name = b.push_nul_padded_string(
        start + 8,
        start + 520,
        StringEncoding::Ascii,
        StringRole::TableName,
        "OMNIC 0x00ab table name",
    )?;
    let role = match (name, kind) {
        (b"PEAKTABLE", 1) => StringRole::PeakTableText,
        (b"PEAKTABLE", 2) => StringRole::PeakTableRtf,
        (b"SEARCHTABLE", 1) => StringRole::SearchTableText,
        (b"SEARCHTABLE", 2) => StringRole::SearchTableRtf,
        _ => {
            return Err(err(
                start + 8,
                format!(
                    "unknown OMNIC 0x00ab table {:?} (kind {kind})",
                    String::from_utf8_lossy(name)
                ),
            ));
        }
    };

    let handle = read_u32_le(b.data, start + 520)
        .ok_or_else(|| err(start + 520, "truncated 0x00ab handle"))?;
    if handle >= 0x2000_0000 {
        return Err(err(
            start + 520,
            format!("out-of-range OMNIC 0x00ab handle 0x{handle:08x}"),
        ));
    }
    b.push(start + 520, start + 524, FieldKind::Number);
    b.push_zeros(start + 524, start + 532, "OMNIC 0x00ab reserved zeros")?;

    let body_len = read_u32_le(b.data, start + 532)
        .ok_or_else(|| err(start + 532, "truncated body len"))? as usize;
    let body_end = 532usize
        .checked_add(body_len)
        .ok_or_else(|| err(start + 532, "0x00ab body length overflow"))?;
    if body_len < 5 || body_end.next_multiple_of(4) != len {
        return Err(err(
            start + 532,
            format!("OMNIC 0x00ab body length {body_len} does not match block length {len}"),
        ));
    }
    b.push(start + 532, start + 536, FieldKind::Number);

    let text_start = start + 536;
    let nul_pos = start + body_end - 1;
    if b.data[nul_pos] != 0 {
        return Err(err(nul_pos, "OMNIC 0x00ab text missing NUL terminator"));
    }
    if b.data[text_start..nul_pos].contains(&0) {
        return Err(err(text_start, "OMNIC 0x00ab text contains interior NUL"));
    }
    if text_start < nul_pos {
        b.push(
            text_start,
            nul_pos,
            FieldKind::String(StringEncoding::Gbk, role),
        );
        b.strings.push(StringField {
            start: text_start,
            end: nul_pos,
            encoding: StringEncoding::Gbk,
            role,
        });
    }
    b.push_zeros(nul_pos, end, "OMNIC 0x00ab trailing alignment pad")?;
    Ok(())
}
