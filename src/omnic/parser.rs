//! Byte-complete parser for Thermo Nicolet OMNIC (`.spa`) infrared spectra.
//!
//! Walks every byte from `0` to `EOF` and assigns it to a typed [`ByteSpan`]. Unknown block keys,
//! unexpected subtypes, non-zero padding, truncated blocks, gaps, overlaps, or trailing bytes fail
//! closed with the exact byte offset.

use crate::binary::{read_f32_le, read_i32_le, read_u16_le, read_u32_le};
use crate::document::Encoding;
use crate::error::{InstrumentError, Result};
use crate::omnic::types::{
    ByteSpan, FieldKind, Number, NumberRole, NumberType, ParsedSpa, SpaBlock, StringEncoding,
    StringField, StringRole, XUnit,
};

mod subblock;

use subblock::{parse_peak_labels, parse_subblock};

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

fn err(offset: usize, msg: impl std::fmt::Display) -> InstrumentError {
    InstrumentError::InvalidOmnic(format!("byte {offset}: {msg}"))
}

/// A NUL-terminated string `Builder::push_terminated` placed: its text, where it ends, past its terminator or at the
/// end of its range when it has none, and whether it has a terminator.
struct Terminated {
    text: String,
    end: usize,
    terminated: bool,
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
    WordRule::U32Max(32),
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

    fn push_number(&mut self, start: usize, ty: NumberType, role: NumberRole) {
        let width = match ty {
            NumberType::U16 => 2,
            NumberType::U32 | NumberType::F32 => 4,
        };
        self.push(start, start + width, FieldKind::Number(Number { ty, role }));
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

    /// Records `start..end` as a text slot of `role` and returns its text, decoded in the encoding the shared
    /// `Encoding::detect` gives it.
    fn push_text(
        &mut self,
        start: usize,
        end: usize,
        encoding: StringEncoding,
        role: StringRole,
    ) -> Result<String> {
        let raw = &self.data[start..end];
        let text = Encoding::detect(raw).decode(raw).into_owned();
        self.push(start, end, FieldKind::String(encoding, role));
        self.strings.push(StringField {
            start,
            end,
            encoding,
            role,
        });
        Ok(text)
    }

    /// The NUL-terminated string at `start`, within `start..end`, as a text slot of `role`. With a `declared` length,
    /// terminator included, the string fills that length, and a string with no terminator at its end, or a NUL before
    /// it, fails. Without one, the text runs to the first NUL, or to `end` when there is none. The terminator is
    /// structure, outside the text slot, so changing it cannot resize the slot.
    fn push_terminated(
        &mut self,
        start: usize,
        end: usize,
        declared: Option<usize>,
        encoding: StringEncoding,
        role: StringRole,
        what: &str,
    ) -> Result<Terminated> {
        let range = self
            .data
            .get(start..end)
            .ok_or_else(|| err(start, format!("truncated {what}")))?;
        let len = match declared {
            Some(n) => {
                if n == 0 || n > range.len() || range[n - 1] != 0 {
                    return Err(err(start, format!("{what} missing NUL terminator")));
                }
                if range[..n - 1].contains(&0) {
                    return Err(err(start, format!("{what} contains interior NUL")));
                }
                n - 1
            }
            None => range.iter().position(|&b| b == 0).unwrap_or(range.len()),
        };
        let text = if len > 0 {
            self.push_text(start, start + len, encoding, role)?
        } else {
            String::new()
        };
        let terminated = start + len < end;
        if terminated {
            self.push(start + len, start + len + 1, FieldKind::Fixed);
        }
        Ok(Terminated {
            text,
            end: (start + len + 1).min(end),
            terminated,
        })
    }

    /// The NUL-terminated string in the fixed slot `start..end`, by `push_terminated`, followed by zeros to the slot's
    /// end.
    fn push_padded(
        &mut self,
        start: usize,
        end: usize,
        encoding: StringEncoding,
        role: StringRole,
        what: &str,
    ) -> Result<String> {
        let string = self.push_terminated(start, end, None, encoding, role, what)?;
        self.push_zeros(string.end, end, &format!("{what} zero padding"))?;
        Ok(string.text)
    }

    /// Checks and pushes `rules.len()` words from `start`, word `i` as a number of role `role(i)` unless its rule is
    /// [`WordRule::Zero`].
    fn push_word_rules(
        &mut self,
        start: usize,
        rules: &[WordRule],
        role: impl Fn(usize) -> NumberRole,
        what: &str,
    ) -> Result<()> {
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
                    self.push_number(off, NumberType::U32, role(i));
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
                    self.push_number(off, NumberType::U32, role(i));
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
                    self.push_number(off, NumberType::F32, role(i));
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
                    self.push_number(off, NumberType::U32, role(i));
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

    let title = b.push_padded(
        30,
        285,
        StringEncoding::Gbk,
        StringRole::Title,
        "OMNIC title slot",
    )?;

    b.push_zeros(285, 286, "OMNIC header byte 285")?;
    if &data[286..292] != b"\x1a\x00\x01\x00\xca\x03" {
        return Err(err(286, "unexpected OMNIC header constants at 286..292"));
    }
    b.push(286, 292, FieldKind::Fixed);

    let flags = read_u16_le(data, 292).ok_or_else(|| err(292, "truncated OMNIC header flags"))?;
    if !matches!(flags, 1 | 3) {
        return Err(err(292, format!("unexpected OMNIC header flags {flags}")));
    }
    b.push_number(292, NumberType::U16, NumberRole::HeaderFlags);

    let nlines = usize::from(
        read_u16_le(data, 294).ok_or_else(|| err(294, "truncated OMNIC directory entry count"))?,
    );
    if nlines == 0 {
        return Err(err(294, "OMNIC directory has zero entries"));
    }
    b.push_number(294, NumberType::U16, NumberRole::DirectoryEntryCount);

    let acquired_epoch_secs =
        read_u32_le(data, 296).ok_or_else(|| err(296, "truncated OMNIC timestamp"))?;
    if acquired_epoch_secs != 0 && acquired_epoch_secs < MIN_VALID_OMNIC_TIMESTAMP {
        return Err(err(
            296,
            format!("out-of-range OMNIC timestamp {acquired_epoch_secs}"),
        ));
    }
    b.push_number(296, NumberType::U32, NumberRole::AcquiredAt);
    let edit_count =
        read_u32_le(data, 300).ok_or_else(|| err(300, "truncated OMNIC edit count"))?;
    if edit_count > 1000 {
        return Err(err(
            300,
            format!("out-of-range OMNIC edit count {edit_count}"),
        ));
    }
    b.push_number(300, NumberType::U32, NumberRole::EditCount);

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
        b.push_number(base + 2, NumberType::U32, NumberRole::BlockOffset);
        b.push_number(base + 6, NumberType::U32, NumberRole::BlockLength);
        let sequence = if key == KEY_SUBBLOCK {
            let seq = read_u16_le(data, base + 10)
                .ok_or_else(|| err(base + 10, "truncated subblock sequence"))?;
            if seq > 64 {
                return Err(err(
                    base + 10,
                    format!("out-of-range OMNIC subblock sequence {seq}"),
                ));
            }
            b.push_number(base + 10, NumberType::U16, NumberRole::SubblockSequence);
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
    let mut x_unit: Option<XUnit> = None;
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
                let x_word = read_u32_le(data, blk.offset + 8)
                    .ok_or_else(|| err(blk.offset + 8, "truncated x-axis unit"))?;
                x_unit = Some(XUnit::from_code(x_word).ok_or_else(|| {
                    err(
                        blk.offset + 8,
                        format!("unknown OMNIC key 2 x-axis unit code {x_word}"),
                    )
                })?);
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
                b.push_word_rules(
                    blk.offset,
                    &KEY2_RULES,
                    |i| match i {
                        1 => NumberRole::PointCount,
                        2 => NumberRole::XUnit,
                        3 => NumberRole::YUnit,
                        4 => NumberRole::FirstX,
                        5 => NumberRole::LastX,
                        _ => NumberRole::SpectrumHeader,
                    },
                    "OMNIC key 2 spectrum header",
                )?;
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
                    |i| match i {
                        0 => NumberRole::InterferogramPointCount,
                        _ => NumberRole::SampleInterferogramHeader,
                    },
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
                    |i| match i {
                        0 => NumberRole::InterferogramPointCount,
                        _ => NumberRole::BackgroundInterferogramHeader,
                    },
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
                b.push_padded(
                    blk.offset,
                    blk.offset + blk.length,
                    StringEncoding::Gbk,
                    StringRole::Comment,
                    "OMNIC key 4 comment block",
                )?;
            }
            KEY_HISTORY => {
                b.push_padded(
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
                b.push_number(blk.offset, NumberType::U16, NumberRole::AuxVersion);
                b.push_number(blk.offset + 2, NumberType::U16, NumberRole::AuxFlags);
                b.push_number(blk.offset + 4, NumberType::U32, NumberRole::AuxMode);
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
                    |_| NumberRole::Bench,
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
        x_unit: x_unit.ok_or_else(|| err(HEADER_LEN, "OMNIC spectrum without key 2 header"))?,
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
