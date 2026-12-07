//! Byte-complete parser for Agilent MassHunter chromatogram directory (`*.cd`) files.
//!
//! Each `*.cd` file sits beside a `*.cg` signal data file (for example `VWD1.cd` beside `VWD1.cg`)
//! and declares the channel table for that device: a 68-byte Agilent header (`00 02` followed by 66
//! zero bytes), a 12-byte directory header (`version`, `device_id`, `signal_count`), and
//! `signal_count` channel entries. Each entry contains .NET `BinaryWriter` 7-bit length-prefixed
//! UTF-8 strings (`signal_id`, `description`, `unit`) together with the channel's byte offset and
//! sample count in the sibling `*.cg` file.
//!
//! Every byte from 0 to EOF is accounted for. Unknown constants, unknown string values, invalid
//! UTF-8, or trailing bytes are refused. [`select_fields_to_mask`] selects localized Chinese
//! vendor strings in `signal_id`, `description`, or `unit` for in-place ASCII `X` masking so no
//! Chinese text ships while byte lengths and all numeric offsets remain intact.

use std::ops::Range;

use crate::binary::{read_f64_le, read_u32_le, read_u64_le};
use crate::error::{InstrumentError, Result};
use crate::written::{Encoding, Kept, Kind};

const AGILENT_HEADER_LEN: usize = 68;
const CD_TYPE: [u8; 2] = [0x00, 0x02];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CdStringRole {
    SignalId,
    Description,
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CdStringField {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
    pub(crate) masked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CdSignal {
    pub(crate) signal_id: CdStringField,
    pub(crate) description: CdStringField,
    pub(crate) cg_offset: u64,
    pub(crate) point_count: u32,
    pub(crate) unit: CdStringField,
}

impl CdSignal {
    #[must_use]
    pub(crate) fn cg_byte_len(&self) -> Option<usize> {
        let points = usize::try_from(self.point_count).ok()?;
        if points == 0 {
            Some(0)
        } else {
            points.checked_mul(8)?.checked_add(16)
        }
    }
}

/// Fully parsed `*.cd` document with byte-for-byte coverage accounting.
#[derive(Debug, Clone)]
pub struct ParsedCd {
    file_len: usize,
    pub(crate) signals: Vec<CdSignal>,
    spans: Vec<(usize, usize)>,
}

impl ParsedCd {
    /// Number of chromatogram channels declared in this directory.
    #[must_use]
    pub fn signal_count(&self) -> usize {
        self.signals.len()
    }

    /// Iterates over every parsed string text in file order (`signal_id`, `description`, `unit`).
    pub fn string_texts(&self) -> impl Iterator<Item = &str> {
        self.strings().map(|s| s.text.as_str())
    }

    fn strings(&self) -> impl Iterator<Item = &CdStringField> {
        self.signals
            .iter()
            .flat_map(|s| [&s.signal_id, &s.description, &s.unit])
    }

    fn verify_full_coverage(&self) -> Result<()> {
        let mut cursor = 0usize;
        for &(start, end) in &self.spans {
            if start != cursor || end < start {
                return Err(invalid(format!(
                    "*.cd coverage gap or overlap at byte {cursor} (span {start}..{end})"
                )));
            }
            cursor = end;
        }
        if cursor != self.file_len {
            return Err(invalid(format!(
                "*.cd coverage ended at byte {cursor}, expected {}",
                self.file_len
            )));
        }
        Ok(())
    }
}

const KNOWN_DEVICE_IDS: &[u32] = &[1011, 1012, 1013, 1014];

const KNOWN_CHINESE_SIGNAL_IDS: &[&str] = &[
    "VWD: 板温度",
    "VWD: UV 灯阳极电压",
    "VWD: 样品强度",
    "VWD: 参比强度",
    "VWD: 光学设备温度",
    "VWD: 信号 A",
    "VWD: 信号 B",
];

const KNOWN_DESCRIPTIONS: &[&str] = &[
    " Direction of Piston A",
    " Direction of Piston B",
    " Flow",
    " Pressure",
    " Solvent Ratio A",
    " Solvent Ratio B",
    " Solvent Ratio C",
    " Solvent Ratio D",
    " Left Temperature",
    " Right Temperature",
    " Board Temperature",
    " Optical Unit Temperature",
    " Reference B only",
    " Reference Intensity",
    " Reference only",
    " Sample Intensity",
    " Signal B without Reference",
    " Signal without Reference",
    " UV Lamp Anode Voltage",
    " 位置 A 的定义",
    " 位置 B 的定义",
    " 压力",
    " 流量",
    " 溶剂比率 A",
    " 溶剂比率 B",
    " 溶剂比率 C",
    " 溶剂比率 D",
    " 右侧温度",
    " 左侧温度",
    " UV 灯阳极电压",
    " 光学设备温度",
    " 参比强度",
    " 板温度",
    " 样品强度",
];

const KNOWN_UNITS: &[&str] = &["", "°C", "%", "mAU", "counts", "V", "bar", "mL/min", "计数"];

fn invalid(msg: impl Into<String>) -> InstrumentError {
    InstrumentError::InvalidMassHunter(msg.into())
}

fn is_all_masked(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b == b'X')
}

fn is_known_signal_id(s: &str) -> bool {
    if is_all_masked(s) {
        return true;
    }
    if s.len() == 1 && s.as_bytes()[0].is_ascii_uppercase() {
        return true;
    }
    KNOWN_CHINESE_SIGNAL_IDS.contains(&s)
}

fn is_known_wavelength_desc(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("Wavelength=") else {
        return false;
    };
    let Some(num) = rest.strip_suffix(" nm") else {
        return false;
    };
    !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn is_known_description(s: &str) -> bool {
    is_all_masked(s) || KNOWN_DESCRIPTIONS.contains(&s) || is_known_wavelength_desc(s)
}

fn is_known_unit(s: &str) -> bool {
    is_all_masked(s) || KNOWN_UNITS.contains(&s)
}

fn read_7bit_len(data: &[u8], pos: &mut usize) -> Result<(usize, Range<usize>)> {
    let start = *pos;
    let mut len = 0usize;
    let mut shift = 0u32;
    loop {
        let &byte = data
            .get(*pos)
            .ok_or_else(|| invalid(format!("truncated *.cd string length at byte {}", *pos)))?;
        *pos += 1;
        len |= usize::from(byte & 0x7F)
            .checked_shl(shift)
            .ok_or_else(|| invalid(format!("*.cd string length overflow at byte {start}")))?;
        if (byte & 0x80) == 0 {
            break;
        }
        shift += 7;
        if shift >= 35 {
            return Err(invalid(format!(
                "*.cd 7-bit string length exceeds 5 bytes at byte {start}"
            )));
        }
    }
    Ok((len, start..*pos))
}

fn read_cd_string(
    data: &[u8],
    pos: &mut usize,
    role: CdStringRole,
    spans: &mut Vec<(usize, usize)>,
) -> Result<CdStringField> {
    let (byte_len, prefix_range) = read_7bit_len(data, pos)?;
    spans.push((prefix_range.start, prefix_range.end));
    let start = *pos;
    let end = start
        .checked_add(byte_len)
        .filter(|&e| e <= data.len())
        .ok_or_else(|| {
            invalid(format!(
                "*.cd string of {byte_len} bytes at byte {start} exceeds EOF"
            ))
        })?;
    let text = std::str::from_utf8(&data[start..end])
        .map_err(|_| invalid(format!("*.cd invalid UTF-8 string at byte {start}")))?
        .to_owned();
    *pos = end;
    let valid = match role {
        CdStringRole::SignalId => is_known_signal_id(&text),
        CdStringRole::Description => is_known_description(&text),
        CdStringRole::Unit => is_known_unit(&text),
    };
    if !valid {
        return Err(invalid(format!(
            "*.cd unknown {role:?} string at byte {start}"
        )));
    }
    spans.push((start, end));
    Ok(CdStringField {
        start,
        end,
        masked: is_all_masked(&text),
        text,
    })
}

fn read_u32_span(data: &[u8], pos: &mut usize, spans: &mut Vec<(usize, usize)>) -> Result<u32> {
    let start = *pos;
    let val = read_u32_le(data, start)
        .ok_or_else(|| invalid(format!("truncated *.cd u32 at byte {start}")))?;
    *pos = start + 4;
    spans.push((start, *pos));
    Ok(val)
}

fn read_u64_span(data: &[u8], pos: &mut usize, spans: &mut Vec<(usize, usize)>) -> Result<u64> {
    let start = *pos;
    let val = read_u64_le(data, start)
        .ok_or_else(|| invalid(format!("truncated *.cd u64 at byte {start}")))?;
    *pos = start + 8;
    spans.push((start, *pos));
    Ok(val)
}

fn read_f64_span(data: &[u8], pos: &mut usize, spans: &mut Vec<(usize, usize)>) -> Result<f64> {
    let start = *pos;
    let val = read_f64_le(data, start)
        .ok_or_else(|| invalid(format!("truncated *.cd f64 at byte {start}")))?;
    *pos = start + 8;
    spans.push((start, *pos));
    Ok(val)
}

/// Parses a `*.cd` chromatogram directory byte for byte, failing closed on any unknown header byte,
/// unknown constant, unknown string value, or trailing data.
pub fn parse_cd(data: &[u8]) -> Result<ParsedCd> {
    if data.len() < AGILENT_HEADER_LEN {
        return Err(invalid(format!(
            "*.cd shorter than 68-byte header ({} bytes)",
            data.len()
        )));
    }
    for (i, &b) in data[..AGILENT_HEADER_LEN].iter().enumerate() {
        let want = CD_TYPE.get(i).copied().unwrap_or(0);
        if b != want {
            return Err(invalid(format!(
                "*.cd unexpected header byte 0x{b:02x} at byte {i}, expected 0x{want:02x}"
            )));
        }
    }

    let mut spans = vec![(0, AGILENT_HEADER_LEN)];
    let mut pos = AGILENT_HEADER_LEN;

    let version = read_u32_span(data, &mut pos, &mut spans)?;
    if version != 1 {
        return Err(invalid(format!(
            "*.cd unsupported version {version} at byte 68, expected 1"
        )));
    }
    let device_id = read_u32_span(data, &mut pos, &mut spans)?;
    if !KNOWN_DEVICE_IDS.contains(&device_id) {
        return Err(invalid(format!(
            "*.cd unknown device_id {device_id} at byte 72"
        )));
    }
    let signal_count = read_u32_span(data, &mut pos, &mut spans)? as usize;

    let mut signals = Vec::with_capacity(signal_count.min(256));
    let mut expected_cg_offset = AGILENT_HEADER_LEN as u64;

    for _ in 0..signal_count {
        let signal_id = read_cd_string(data, &mut pos, CdStringRole::SignalId, &mut spans)?;
        let description = read_cd_string(data, &mut pos, CdStringRole::Description, &mut spans)?;

        let kind_at = pos;
        let signal_kind = read_u32_span(data, &mut pos, &mut spans)?;
        if signal_kind != 1 && signal_kind != 2 {
            return Err(invalid(format!(
                "*.cd unsupported signal kind {signal_kind} at byte {kind_at}"
            )));
        }

        let off_at = pos;
        let cg_offset = read_u64_span(data, &mut pos, &mut spans)?;
        if cg_offset != expected_cg_offset {
            return Err(invalid(format!(
                "*.cd signal offset {cg_offset} at byte {off_at}, expected {expected_cg_offset}"
            )));
        }
        let point_count = read_u32_span(data, &mut pos, &mut spans)?;

        let flags1_at = pos;
        let f1 = [
            read_u32_span(data, &mut pos, &mut spans)?,
            read_u32_span(data, &mut pos, &mut spans)?,
            read_u32_span(data, &mut pos, &mut spans)?,
            read_u32_span(data, &mut pos, &mut spans)?,
        ];
        if f1 != [1, 2, 1, 2] {
            return Err(invalid(format!(
                "*.cd unexpected axis flags {f1:?} at byte {flags1_at}"
            )));
        }

        let xscale_at = pos;
        let x_scale = read_f64_span(data, &mut pos, &mut spans)?;
        if x_scale.to_bits() != 1.0f64.to_bits() {
            return Err(invalid(format!(
                "*.cd invalid x_scale {x_scale} at byte {xscale_at}"
            )));
        }

        let flags2_at = pos;
        let f2 = [
            read_u32_span(data, &mut pos, &mut spans)?,
            read_u32_span(data, &mut pos, &mut spans)?,
            read_u32_span(data, &mut pos, &mut spans)?,
            read_u32_span(data, &mut pos, &mut spans)?,
        ];
        if f2 != [6, 3, 2, 0] {
            return Err(invalid(format!(
                "*.cd unexpected unit flags {f2:?} at byte {flags2_at}"
            )));
        }

        let unit = read_cd_string(data, &mut pos, CdStringRole::Unit, &mut spans)?;

        let yscale_at = pos;
        let y_scale = read_f64_span(data, &mut pos, &mut spans)?;
        if y_scale.to_bits() != 1.0f64.to_bits() {
            return Err(invalid(format!(
                "*.cd invalid y_scale {y_scale} at byte {yscale_at}"
            )));
        }

        let flags3_at = pos;
        let f3 = [
            read_u32_span(data, &mut pos, &mut spans)?,
            read_u32_span(data, &mut pos, &mut spans)?,
        ];
        if f3 != [6, 2] {
            return Err(invalid(format!(
                "*.cd unexpected trailing flags {f3:?} at byte {flags3_at}"
            )));
        }

        let signal = CdSignal {
            signal_id,
            description,
            cg_offset,
            point_count,
            unit,
        };
        let seg_bytes = signal
            .cg_byte_len()
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| invalid("*.cd signal byte length overflow"))?;
        expected_cg_offset = expected_cg_offset
            .checked_add(seg_bytes)
            .ok_or_else(|| invalid("*.cd signal offset overflow"))?;
        signals.push(signal);
    }

    if pos != data.len() {
        return Err(invalid(format!(
            "*.cd trailing {} bytes at byte {pos}",
            data.len() - pos
        )));
    }

    let parsed = ParsedCd {
        file_len: data.len(),
        signals,
        spans,
    };
    parsed.verify_full_coverage()?;
    Ok(parsed)
}

/// Selects every string field `(start, end)` in a parsed `*.cd` file that must be masked: any
/// localized Chinese vendor string (or one already masked with `X` bytes for cleaner round-trip
/// verification).
#[must_use]
pub(crate) fn select_fields_to_mask(doc: &ParsedCd) -> Vec<(usize, usize)> {
    doc.strings()
        .filter(|s| crate::document::contains_han(&s.text) || s.masked)
        .map(|s| (s.start, s.end))
        .collect()
}

/// Returns every byte of a `*.cd` file with maskable string spans zeroed out, for invariant
/// measurement comparison (`written::measure::masshunter_cd`).
pub(crate) fn measured_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let doc = parse_cd(data)?;
    let mut out = data.to_vec();
    for (start, end) in select_fields_to_mask(&doc) {
        out[start..end].fill(0);
    }
    Ok(out)
}

/// What each channel string is, for the cleaner (`written::Kind`): one it masks, or a signal id, description or unit
/// the parser found in its closed table.
#[must_use]
pub(crate) fn classify_strings(doc: &ParsedCd) -> Vec<Kept> {
    doc.strings()
        .map(|s| {
            let kind = if crate::document::contains_han(&s.text) || s.masked {
                Kind::Masked
            } else {
                Kind::Constant
            };
            Kept::new("channel string", s.start, s.end, Encoding::Utf8).of(kind)
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn push_str(buf: &mut Vec<u8>, s: &str) {
        let mut n = s.len();
        loop {
            let mut b = (n & 0x7F) as u8;
            n >>= 7;
            if n != 0 {
                b |= 0x80;
            }
            buf.push(b);
            if n == 0 {
                break;
            }
        }
        buf.extend_from_slice(s.as_bytes());
    }

    fn build_cd(device_id: u32, channels: &[(&str, &str, u32, u32, &str)]) -> Vec<u8> {
        let mut out = vec![0u8; AGILENT_HEADER_LEN];
        out[0..2].copy_from_slice(&CD_TYPE);
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&device_id.to_le_bytes());
        out.extend_from_slice(&(channels.len() as u32).to_le_bytes());
        let mut offset = AGILENT_HEADER_LEN as u64;
        for &(sig_id, desc, kind, points, unit) in channels {
            push_str(&mut out, sig_id);
            push_str(&mut out, desc);
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&points.to_le_bytes());
            for v in [1u32, 2, 1, 2] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&1.0f64.to_le_bytes());
            for v in [6u32, 3, 2, 0] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            push_str(&mut out, unit);
            out.extend_from_slice(&1.0f64.to_le_bytes());
            for v in [6u32, 2] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            offset += 16 + u64::from(points) * 8;
        }
        out
    }

    #[test]
    fn parses_english_and_selects_chinese_vendor_strings() {
        let english = build_cd(
            1014,
            &[
                ("A", "Wavelength=254 nm", 1, 100, "mAU"),
                ("P", " Board Temperature", 2, 50, "°C"),
            ],
        );
        let parsed = parse_cd(&english).unwrap();
        assert_eq!(parsed.signal_count(), 2);
        assert_eq!(parsed.signals[0].cg_offset, 68);
        assert_eq!(parsed.signals[1].cg_offset, 68 + 16 + 800);
        assert!(select_fields_to_mask(&parsed).is_empty());

        let chinese = build_cd(
            1012,
            &[
                ("A", " 压力", 2, 10, "bar"),
                ("VWD: 样品强度", " 样品强度", 2, 20, "计数"),
            ],
        );
        let parsed_zh = parse_cd(&chinese).unwrap();
        assert_eq!(select_fields_to_mask(&parsed_zh).len(), 4);
    }

    #[test]
    fn refuses_unknown_strings_bad_header_or_trailing_bytes() {
        let good = build_cd(1014, &[("A", " Flow", 2, 10, "mL/min")]);
        assert!(parse_cd(&[&good[..], &[0]].concat()).is_err());

        let mut bad_hdr = good.clone();
        bad_hdr[10] = 1;
        assert!(parse_cd(&bad_hdr).is_err());

        let unknown = build_cd(1014, &[("A", "Zhang San custom note", 2, 10, "mL/min")]);
        assert!(parse_cd(&unknown).is_err());
    }
}
