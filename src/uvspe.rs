//! Byte-complete reader and masker for UV quantitation files (`.spe`, `.sp2`, `.sp3`, `.sp4`).
//!
//! Each file is a fixed-record Delphi `array[0..24] of string[20]` binary table: a 1,050-byte
//! header (50 Pascal `ShortString[20]` slots of 21 bytes, stored as two 525-byte halves) followed
//! by zero or more 525-byte measurement records (25 slots of 21 bytes). Every byte from `0` to
//! `EOF` is assigned to a typed [`ByteSpan`], including stale buffer bytes left past a slot's
//! active Pascal length when the vendor software reuses an in-memory record buffer.

use std::collections::HashSet;

use crate::error::{InstrumentError, Result};
use crate::types::prominent_peaks;
use crate::uvtext::UvPeak;

/// Strictly ASCII acquisition date and clock time from a UV `.spe`/`.sp2`/`.sp3`/`.sp4` file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct UvSpeHeader {
    pub date: Option<String>,
    pub clock_time: Option<String>,
}

/// Header byte length (50 Pascal `ShortString[20]` slots).
pub const HEADER_LEN: usize = 1050;
/// Measurement record byte length (25 Pascal `ShortString[20]` slots).
pub const RECORD_LEN: usize = 525;
/// Byte length of one Pascal `ShortString[20]` slot (1 length byte + 20 payload bytes).
pub const SLOT_LEN: usize = 21;
/// Number of 21-byte slots in the header.
pub const HEADER_SLOTS: usize = HEADER_LEN / SLOT_LEN;
/// Number of 21-byte slots in each record.
pub const RECORD_SLOTS: usize = RECORD_LEN / SLOT_LEN;

/// Text encoding of a string payload inside a UV `.spe`/`.sp2`/`.sp3`/`.sp4` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringEncoding {
    /// Pure 7-bit ASCII text.
    Ascii,
    /// Legacy 8-bit Windows code page text (ASCII or GBK on Chinese workstations).
    Gbk,
}

/// Semantic role of a string payload or stale tail inside a UV quantitation slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRole {
    /// Header ISO or slash date (slots 0, 6).
    HeaderDate,
    /// Header integer/numeric instrument parameter (slots 1..=4).
    HeaderParam,
    /// Header concentration unit (slot 5, such as `ug/l` or `ug/ml`).
    HeaderUnit,
    /// Header project or sample identifier (slot 8, lab-typed).
    HeaderSampleId,
    /// Header method or sample description (slot 9, lab-typed, often Chinese GBK).
    HeaderDescription,
    /// Operator login in header slot 16 or stale tail in record slot 16.
    Operator,
    /// Secondary operator/note field in header/record slot 17.
    OperatorExtra,
    /// Auxiliary parameter or note in header/record slot 18.
    AuxiliaryNote,
    /// Record row index (slot 0).
    RowIndex,
    /// Record sample name (slot 1, lab-typed; missing/empty is valid).
    SampleName,
    /// Record sample name stale tail bytes after `1 + len` in slot 1.
    SampleNameTail,
    /// Record numeric measurement value, wavelength, concentration, RSD%, or replicate CSV.
    MeasurementNumber,
    /// Record mode tag (`A`, `T`, `E`, numeric factor, or blank) in slot 4.
    MeasurementMode,
    /// Record wall-clock time or timestamp in slots 5 and 8.
    MeasurementTime,
    /// Record free-text comment in slot 9.
    RecordComment,
    /// Stale header/previous-record bytes in a numeric/date slot (ASCII only).
    NumericStaleTail,
    /// Stale bytes copied from header slots 8 or 9 into record slots 8 or 9.
    SensitiveStaleTail,
}

/// High-level byte classification assigned to every byte range of a UV `.spe` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// NUL zero padding or unused all-zero slots.
    Fixed,
    /// Pascal string length prefix byte (`0..=20`).
    Number,
    /// Active string bytes or non-zero stale tail bytes inside a 21-byte slot.
    String(StringEncoding, StringRole),
}

/// One typed, non-empty byte span within a UV `.spe` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

/// One typed string or stale-tail span extracted during parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringField {
    pub start: usize,
    pub end: usize,
    pub encoding: StringEncoding,
    pub role: StringRole,
}

/// Complete byte-for-byte structured parse of a UV `.spe`/`.sp2`/`.sp3`/`.sp4` file.
#[derive(Debug, Clone)]
pub struct ParsedSpe {
    pub doc_len: usize,
    pub record_count: usize,
    pub spans: Vec<ByteSpan>,
    pub strings: Vec<StringField>,
}

impl ParsedSpe {
    /// Verifies that `self.spans` partitions `[0..self.doc_len)` with no gaps and no overlaps.
    pub fn verify_full_coverage(&self) -> Result<()> {
        match crate::binary::coverage_gap(self.spans.iter().map(|s| (s.start, s.end)), self.doc_len)
        {
            Some(why) => Err(InstrumentError::InvalidUvText(why)),
            None => Ok(()),
        }
    }
}

/// One byte span selected for in-place masking in a UV `.spe` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedField {
    pub start: usize,
    pub end: usize,
    pub personal: bool,
}

fn err(offset: usize, msg: impl std::fmt::Display) -> InstrumentError {
    InstrumentError::InvalidUvText(format!("UV quantitation byte {offset}: {msg}"))
}

fn is_blank(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == b' ')
}

fn is_ascii_digits(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit)
}

fn is_ascii_float(bytes: &[u8]) -> bool {
    if bytes.is_empty() || !bytes.is_ascii() {
        return false;
    }
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .is_some_and(f64::is_finite)
}

fn is_iso_date(bytes: &[u8]) -> bool {
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
}

fn is_slash_date(bytes: &[u8]) -> bool {
    let mut parts = bytes.split(|&b| b == b'/');
    let (Some(y), Some(m), Some(d), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    y.len() == 4
        && (1..=2).contains(&m.len())
        && (1..=2).contains(&d.len())
        && is_ascii_digits(y)
        && is_ascii_digits(m)
        && is_ascii_digits(d)
}

fn is_clock_time(bytes: &[u8]) -> bool {
    let body = bytes.strip_suffix(b"*").unwrap_or(bytes);
    body.len() == 12
        && body[2] == b':'
        && body[5] == b':'
        && body[8] == b':'
        && body[0..2].iter().all(u8::is_ascii_digit)
        && body[3..5].iter().all(u8::is_ascii_digit)
        && body[6..8].iter().all(u8::is_ascii_digit)
        && body[9..12].iter().all(u8::is_ascii_digit)
}

fn is_yymmdd_timestamp(bytes: &[u8]) -> bool {
    bytes.len() == 15
        && bytes[6] == b' '
        && bytes[9] == b':'
        && bytes[12] == b':'
        && bytes[0..6].iter().all(u8::is_ascii_digit)
        && bytes[7..9].iter().all(u8::is_ascii_digit)
        && bytes[10..12].iter().all(u8::is_ascii_digit)
        && bytes[13..15].iter().all(u8::is_ascii_digit)
}

fn is_percent_value(bytes: &[u8]) -> bool {
    bytes.strip_suffix(b"%").is_some_and(is_ascii_float)
}

fn is_replicate_csv(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b',' | b'-' | b'+'))
}

const KNOWN_CONCENTRATION_UNITS: &[&[u8]] = &[
    b"ug/l", b"ug/ml", b"mg/l", b"mg/ml", b"g/l", b"g/ml", b"ng/l", b"ng/ml", b"ppm", b"ppb", b"%",
    b"mol/l", b"mmol/l",
];

fn is_known_unit(bytes: &[u8]) -> bool {
    KNOWN_CONCENTRATION_UNITS.contains(&bytes)
}

fn is_numeric_tail_byte(b: u8) -> bool {
    b.is_ascii_digit()
        || matches!(
            b,
            b' ' | b'-' | b'/' | b':' | b'.' | b',' | b'%' | b'*' | b'+'
        )
}

fn is_valid_numeric_tail_run(slot: usize, run: &[u8]) -> bool {
    if run.iter().copied().all(is_numeric_tail_byte) {
        return true;
    }
    slot == 5
        && KNOWN_CONCENTRATION_UNITS
            .iter()
            .any(|unit| unit.ends_with(run))
}

fn emit_tail_spans(
    data: &[u8],
    tail_start: usize,
    tail_end: usize,
    encoding: StringEncoding,
    role: StringRole,
    spans: &mut Vec<ByteSpan>,
    strings: &mut Vec<StringField>,
) {
    let mut pos = tail_start;
    while pos < tail_end {
        if data[pos] == 0 {
            let zstart = pos;
            while pos < tail_end && data[pos] == 0 {
                pos += 1;
            }
            spans.push(ByteSpan {
                start: zstart,
                end: pos,
                kind: FieldKind::Fixed,
            });
        } else {
            let nzstart = pos;
            while pos < tail_end && data[pos] != 0 {
                pos += 1;
            }
            spans.push(ByteSpan {
                start: nzstart,
                end: pos,
                kind: FieldKind::String(encoding, role),
            });
            strings.push(StringField {
                start: nzstart,
                end: pos,
                encoding,
                role,
            });
        }
    }
}

fn parse_unused_slot(data: &[u8], off: usize, spans: &mut Vec<ByteSpan>) -> Result<()> {
    if let Some(rel) = data[off..off + SLOT_LEN].iter().position(|&b| b != 0) {
        return Err(err(
            off + rel,
            format!(
                "unexpected non-zero byte 0x{:02x} in unused slot",
                data[off + rel]
            ),
        ));
    }
    spans.push(ByteSpan {
        start: off,
        end: off + SLOT_LEN,
        kind: FieldKind::Fixed,
    });
    Ok(())
}

/// Parses a UV quantitation `.spe`/`.sp2`/`.sp3`/`.sp4` file from byte 0 to EOF, assigning every
/// byte of the 1,050-byte header and every 525-byte record to a typed [`ByteSpan`].
pub fn parse_document(data: &[u8]) -> Result<ParsedSpe> {
    if data.len() < HEADER_LEN || !data.len().is_multiple_of(RECORD_LEN) {
        return Err(err(
            0,
            format!(
                "file of {} bytes is not a 1050-byte header and 525-byte records",
                data.len()
            ),
        ));
    }

    let record_count = (data.len() - HEADER_LEN) / RECORD_LEN;
    let mut spans = Vec::with_capacity(HEADER_SLOTS * 2 + record_count * RECORD_SLOTS * 2);
    let mut strings = Vec::new();

    for s in 0..HEADER_SLOTS {
        let off = s * SLOT_LEN;
        if !matches!(s, 0..=6 | 8 | 9 | 16 | 17 | 18) {
            parse_unused_slot(data, off, &mut spans)?;
            continue;
        }
        let len = usize::from(data[off]);
        if len >= SLOT_LEN {
            return Err(err(
                off,
                format!("header slot {s} gives Pascal length {len} >= {SLOT_LEN}"),
            ));
        }
        spans.push(ByteSpan {
            start: off,
            end: off + 1,
            kind: FieldKind::Number,
        });
        let val = &data[off + 1..off + 1 + len];
        if val.contains(&0) {
            return Err(err(
                off + 1,
                format!("header slot {s} contains interior NUL"),
            ));
        }
        let tail = &data[off + 1 + len..off + SLOT_LEN];
        if let Some(rel) = tail.iter().position(|&b| b != 0) {
            return Err(err(
                off + 1 + len + rel,
                format!(
                    "header slot {s} has non-zero padding byte 0x{:02x}",
                    tail[rel]
                ),
            ));
        }

        let (encoding, role) = match s {
            0 => {
                if !val.is_empty() && !is_iso_date(val) {
                    return Err(err(off + 1, "header slot 0 is not an ISO date"));
                }
                (StringEncoding::Ascii, StringRole::HeaderDate)
            }
            1..=4 => {
                if !val.is_empty() && !is_ascii_float(val) {
                    return Err(err(off + 1, format!("header slot {s} is not numeric")));
                }
                (StringEncoding::Ascii, StringRole::HeaderParam)
            }
            5 => {
                if !val.is_empty() && !is_known_unit(val) {
                    return Err(err(
                        off + 1,
                        "header slot 5 is not a known concentration unit",
                    ));
                }
                (StringEncoding::Ascii, StringRole::HeaderUnit)
            }
            6 => {
                if !val.is_empty() && !is_slash_date(val) && !is_iso_date(val) {
                    return Err(err(off + 1, "header slot 6 is not a date"));
                }
                (StringEncoding::Ascii, StringRole::HeaderDate)
            }
            8 => (StringEncoding::Gbk, StringRole::HeaderSampleId),
            9 => (StringEncoding::Gbk, StringRole::HeaderDescription),
            16 => (StringEncoding::Gbk, StringRole::Operator),
            17 => (StringEncoding::Gbk, StringRole::OperatorExtra),
            18 => (StringEncoding::Gbk, StringRole::AuxiliaryNote),
            _ => unreachable!(),
        };

        if len > 0 {
            spans.push(ByteSpan {
                start: off + 1,
                end: off + 1 + len,
                kind: FieldKind::String(encoding, role),
            });
            strings.push(StringField {
                start: off + 1,
                end: off + 1 + len,
                encoding,
                role,
            });
        }
        if 1 + len < SLOT_LEN {
            spans.push(ByteSpan {
                start: off + 1 + len,
                end: off + SLOT_LEN,
                kind: FieldKind::Fixed,
            });
        }
    }

    for rec_idx in 0..record_count {
        let base = HEADER_LEN + rec_idx * RECORD_LEN;
        for s in 0..RECORD_SLOTS {
            let off = base + s * SLOT_LEN;
            if !matches!(s, 0..=10 | 16 | 17 | 18) {
                parse_unused_slot(data, off, &mut spans)?;
                continue;
            }
            let len = usize::from(data[off]);
            if len >= SLOT_LEN {
                return Err(err(
                    off,
                    format!("record {rec_idx} slot {s} gives Pascal length {len} >= {SLOT_LEN}"),
                ));
            }
            spans.push(ByteSpan {
                start: off,
                end: off + 1,
                kind: FieldKind::Number,
            });
            let val = &data[off + 1..off + 1 + len];
            if val.contains(&0) {
                return Err(err(
                    off + 1,
                    format!("record {rec_idx} slot {s} contains interior NUL"),
                ));
            }

            let (val_enc, val_role, tail_enc, tail_role, validate_numeric_tail) = match s {
                0 => {
                    if !val.is_empty() && !is_blank(val) && !is_ascii_digits(val) {
                        return Err(err(off + 1, "record slot 0 is not a row index"));
                    }
                    (
                        StringEncoding::Ascii,
                        StringRole::RowIndex,
                        StringEncoding::Ascii,
                        StringRole::NumericStaleTail,
                        true,
                    )
                }
                1 => (
                    StringEncoding::Gbk,
                    StringRole::SampleName,
                    StringEncoding::Gbk,
                    StringRole::SampleNameTail,
                    false,
                ),
                2 | 3 | 6 => {
                    if !val.is_empty() && !is_blank(val) && !is_ascii_float(val) {
                        return Err(err(
                            off + 1,
                            format!("record {rec_idx} slot {s} is not numeric"),
                        ));
                    }
                    (
                        StringEncoding::Ascii,
                        StringRole::MeasurementNumber,
                        StringEncoding::Ascii,
                        StringRole::NumericStaleTail,
                        true,
                    )
                }
                4 => {
                    if !val.is_empty()
                        && !is_blank(val)
                        && !matches!(val, b"A" | b"T" | b"E")
                        && !is_ascii_float(val)
                    {
                        return Err(err(off + 1, "record slot 4 is not a measurement mode"));
                    }
                    (
                        StringEncoding::Ascii,
                        StringRole::MeasurementMode,
                        StringEncoding::Ascii,
                        StringRole::NumericStaleTail,
                        true,
                    )
                }
                5 => {
                    if !val.is_empty()
                        && !is_blank(val)
                        && !is_clock_time(val)
                        && !is_ascii_float(val)
                    {
                        return Err(err(off + 1, "record slot 5 is not a clock time or number"));
                    }
                    (
                        StringEncoding::Ascii,
                        StringRole::MeasurementTime,
                        StringEncoding::Ascii,
                        StringRole::NumericStaleTail,
                        true,
                    )
                }
                7 => {
                    if !val.is_empty() && !is_blank(val) && !is_percent_value(val) {
                        return Err(err(off + 1, "record slot 7 is not a percentage"));
                    }
                    (
                        StringEncoding::Ascii,
                        StringRole::MeasurementNumber,
                        StringEncoding::Ascii,
                        StringRole::NumericStaleTail,
                        true,
                    )
                }
                8 => {
                    if !val.is_empty() && !is_blank(val) && !is_yymmdd_timestamp(val) {
                        return Err(err(off + 1, "record slot 8 is not a timestamp"));
                    }
                    (
                        StringEncoding::Ascii,
                        StringRole::MeasurementTime,
                        StringEncoding::Gbk,
                        StringRole::SensitiveStaleTail,
                        false,
                    )
                }
                9 => (
                    StringEncoding::Gbk,
                    StringRole::RecordComment,
                    StringEncoding::Gbk,
                    StringRole::SensitiveStaleTail,
                    false,
                ),
                10 => {
                    if !val.is_empty() && !is_blank(val) && !is_replicate_csv(val) {
                        return Err(err(off + 1, "record slot 10 is not a numeric CSV"));
                    }
                    (
                        StringEncoding::Ascii,
                        StringRole::MeasurementNumber,
                        StringEncoding::Ascii,
                        StringRole::NumericStaleTail,
                        true,
                    )
                }
                16 => (
                    StringEncoding::Gbk,
                    StringRole::Operator,
                    StringEncoding::Gbk,
                    StringRole::Operator,
                    false,
                ),
                17 => (
                    StringEncoding::Gbk,
                    StringRole::OperatorExtra,
                    StringEncoding::Gbk,
                    StringRole::OperatorExtra,
                    false,
                ),
                18 => (
                    StringEncoding::Gbk,
                    StringRole::AuxiliaryNote,
                    StringEncoding::Gbk,
                    StringRole::AuxiliaryNote,
                    false,
                ),
                _ => unreachable!(),
            };

            if len > 0 {
                spans.push(ByteSpan {
                    start: off + 1,
                    end: off + 1 + len,
                    kind: FieldKind::String(val_enc, val_role),
                });
                strings.push(StringField {
                    start: off + 1,
                    end: off + 1 + len,
                    encoding: val_enc,
                    role: val_role,
                });
            }

            let tail_start = off + 1 + len;
            let tail_end = off + SLOT_LEN;
            if validate_numeric_tail {
                let tail = &data[tail_start..tail_end];
                let mut p = 0;
                while p < tail.len() {
                    if tail[p] == 0 {
                        p += 1;
                        continue;
                    }
                    let start = p;
                    while p < tail.len() && tail[p] != 0 {
                        p += 1;
                    }
                    if !is_valid_numeric_tail_run(s, &tail[start..p]) {
                        return Err(err(
                            tail_start + start,
                            format!(
                                "record {rec_idx} numeric slot {s} has unexpected stale tail bytes"
                            ),
                        ));
                    }
                }
            }
            emit_tail_spans(
                data,
                tail_start,
                tail_end,
                tail_enc,
                tail_role,
                &mut spans,
                &mut strings,
            );
        }
    }

    let doc = ParsedSpe {
        doc_len: data.len(),
        record_count,
        spans,
        strings,
    };
    doc.verify_full_coverage()?;
    Ok(doc)
}

/// Selects every byte span to mask in a parsed UV `.spe`/`.sp2`/`.sp3`/`.sp4` file.
#[must_use]
pub fn select_fields_to_mask(data: &[u8], doc: &ParsedSpe) -> Vec<MaskedField> {
    let mut out = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut push = |start: usize, end: usize, personal: bool| {
        if start < end && end <= data.len() && seen.insert((start, end)) {
            out.push(MaskedField {
                start,
                end,
                personal,
            });
        }
    };

    for sf in &doc.strings {
        let slice = &data[sf.start..sf.end];
        if is_blank(slice) {
            continue;
        }
        match sf.role {
            StringRole::Operator | StringRole::OperatorExtra => push(sf.start, sf.end, true),
            StringRole::HeaderSampleId
            | StringRole::HeaderDescription
            | StringRole::SampleName
            | StringRole::SampleNameTail
            | StringRole::RecordComment
            | StringRole::SensitiveStaleTail => push(sf.start, sf.end, false),
            StringRole::AuxiliaryNote => {
                if !is_ascii_float(slice) {
                    push(sf.start, sf.end, false);
                }
            }
            StringRole::HeaderDate
            | StringRole::HeaderParam
            | StringRole::HeaderUnit
            | StringRole::RowIndex
            | StringRole::MeasurementNumber
            | StringRole::MeasurementMode
            | StringRole::MeasurementTime
            | StringRole::NumericStaleTail => {}
        }
    }

    out.sort_unstable_by_key(|f| (f.start, f.end));
    out
}

fn slot_bytes(data: &[u8], off: usize) -> &[u8] {
    let len = usize::from(data[off]);
    &data[off + 1..off + 1 + len]
}

fn normalize_header_date(bytes: &[u8]) -> Option<String> {
    if is_iso_date(bytes) {
        return std::str::from_utf8(bytes).ok().map(str::to_owned);
    }
    if is_slash_date(bytes) {
        let s = std::str::from_utf8(bytes).ok()?;
        let mut parts = s.split('/');
        let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
        return Some(format!("{y}-{m:0>2}-{d:0>2}"));
    }
    None
}

/// Parses the strictly ASCII acquisition date and first record's clock time from a UV `.spe` file.
pub fn parse_header(data: &[u8]) -> Result<UvSpeHeader> {
    let doc = parse_document(data)?;
    let date = normalize_header_date(slot_bytes(data, 0))
        .or_else(|| normalize_header_date(slot_bytes(data, 6 * SLOT_LEN)));
    let mut clock_time = None;
    for rec_idx in 0..doc.record_count {
        let val = slot_bytes(data, HEADER_LEN + rec_idx * RECORD_LEN + 5 * SLOT_LEN);
        if is_clock_time(val)
            && let Ok(s) = std::str::from_utf8(&val[..8])
        {
            clock_time = Some(s.to_owned());
            break;
        }
    }
    Ok(UvSpeHeader { date, clock_time })
}

/// Extracts up to `max_peaks` prominent λ_max absorbance peaks from a UV `.spe`/`.sp2`/`.sp3`/`.sp4` file.
pub fn extract_peaks(data: &[u8], max_peaks: usize) -> Result<Vec<UvPeak>> {
    let doc = parse_document(data)?;
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let mut pairs: Vec<(f64, f64)> = Vec::new();
    for rec_idx in 0..doc.record_count {
        let base = HEADER_LEN + rec_idx * RECORD_LEN;
        let val_s = slot_bytes(data, base + 2 * SLOT_LEN);
        let wl_s = slot_bytes(data, base + 3 * SLOT_LEN);
        let absorbance = std::str::from_utf8(val_s)
            .ok()
            .and_then(|s| s.parse::<f64>().ok());
        let nm = std::str::from_utf8(wl_s)
            .ok()
            .and_then(|s| s.parse::<f64>().ok());
        if let (Some(nm), Some(absorbance)) = (nm, absorbance)
            && nm.is_finite()
            && nm > 0.0
            && absorbance.is_finite()
        {
            pairs.push((nm, absorbance));
        }
    }
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut dedup: Vec<(f64, f64)> = Vec::with_capacity(pairs.len());
    for (nm, abs) in pairs {
        if let Some(last) = dedup.last_mut()
            && (last.0 - nm).abs() < 1e-9
        {
            if abs > last.1 {
                last.1 = abs;
            }
        } else {
            dedup.push((nm, abs));
        }
    }

    if dedup.len() < 3 {
        dedup.truncate(max_peaks);
        return Ok(dedup
            .into_iter()
            .map(|(nm, absorbance)| UvPeak { nm, absorbance })
            .collect());
    }

    let wls: Vec<f64> = dedup.iter().map(|&(w, _)| w).collect();
    let vals: Vec<f64> = dedup.iter().map(|&(_, a)| a).collect();
    let indices = prominent_peaks(&wls, &vals, max_peaks, 5.0, 0.02);
    let mut peaks: Vec<UvPeak> = indices
        .into_iter()
        .map(|i| UvPeak {
            nm: wls[i],
            absorbance: vals[i],
        })
        .collect();
    peaks.sort_by(|a, b| a.nm.total_cmp(&b.nm));
    Ok(peaks)
}
