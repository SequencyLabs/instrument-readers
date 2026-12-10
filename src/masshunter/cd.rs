use std::ops::Range;

use super::{AGILENT_HEADER_LEN, CD_TYPE, CG_TYPE, check_agilent_header};
use crate::binary::{read_f64_le, read_u32_le, read_u64_le};
use crate::error::{InstrumentError, Result};

const CD_VERSION: u32 = 1;
const SIGNAL_KIND_ANALYTICAL: u32 = 1;
const SIGNAL_KIND_STATUS: u32 = 2;
const AXIS_FLAGS: [u32; 4] = [1, 2, 1, 2];
const UNIT_FLAGS: [u32; 4] = [6, 3, 2, 0];
const TRAILING_FLAGS: [u32; 2] = [6, 2];
const AXIS_SCALE: f64 = 1.0;
const CG_BLOCK_HEADER_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CdStringRole {
    SignalId,
    Description,
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CdStringField {
    pub(crate) text: String,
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
            points.checked_mul(8)?.checked_add(CG_BLOCK_HEADER_LEN)
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedCd {
    file_len: usize,
    pub(crate) signals: Vec<CdSignal>,
    spans: Vec<(usize, usize)>,
}

impl ParsedCd {
    #[must_use]
    pub fn signal_count(&self) -> usize {
        self.signals.len()
    }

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

fn is_known_signal_id(s: &str) -> bool {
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
    KNOWN_DESCRIPTIONS.contains(&s) || is_known_wavelength_desc(s)
}

fn is_known_unit(s: &str) -> bool {
    KNOWN_UNITS.contains(&s)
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
    Ok(CdStringField { text })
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

pub fn parse_cd(data: &[u8]) -> Result<ParsedCd> {
    check_agilent_header(data, CD_TYPE, "*.cd")?;

    let mut spans = vec![(0, AGILENT_HEADER_LEN)];
    let mut pos = AGILENT_HEADER_LEN;

    let version = read_u32_span(data, &mut pos, &mut spans)?;
    if version != CD_VERSION {
        return Err(invalid(format!(
            "*.cd unsupported version {version} at byte {AGILENT_HEADER_LEN}, expected {CD_VERSION}"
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
        if ![SIGNAL_KIND_ANALYTICAL, SIGNAL_KIND_STATUS].contains(&signal_kind) {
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
        if f1 != AXIS_FLAGS {
            return Err(invalid(format!(
                "*.cd unexpected axis flags {f1:?} at byte {flags1_at}"
            )));
        }

        let xscale_at = pos;
        let x_scale = read_f64_span(data, &mut pos, &mut spans)?;
        if x_scale.to_bits() != AXIS_SCALE.to_bits() {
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
        if f2 != UNIT_FLAGS {
            return Err(invalid(format!(
                "*.cd unexpected unit flags {f2:?} at byte {flags2_at}"
            )));
        }

        let unit = read_cd_string(data, &mut pos, CdStringRole::Unit, &mut spans)?;

        let yscale_at = pos;
        let y_scale = read_f64_span(data, &mut pos, &mut spans)?;
        if y_scale.to_bits() != AXIS_SCALE.to_bits() {
            return Err(invalid(format!(
                "*.cd invalid y_scale {y_scale} at byte {yscale_at}"
            )));
        }

        let flags3_at = pos;
        let f3 = [
            read_u32_span(data, &mut pos, &mut spans)?,
            read_u32_span(data, &mut pos, &mut spans)?,
        ];
        if f3 != TRAILING_FLAGS {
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

pub fn check_cg(cd: &ParsedCd, cg: &[u8]) -> Result<()> {
    check_agilent_header(cg, CG_TYPE, "*.cg")?;
    let mut expected = AGILENT_HEADER_LEN;
    for signal in &cd.signals {
        expected = signal
            .cg_byte_len()
            .and_then(|n| expected.checked_add(n))
            .ok_or_else(|| invalid("*.cg signal byte length overflow"))?;
    }
    if expected != cg.len() {
        return Err(invalid(format!(
            "*.cg has {} bytes, its *.cd declares {expected}",
            cg.len()
        )));
    }
    Ok(())
}

pub(crate) fn measured_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let _ = parse_cd(data)?;
    Ok(data.to_vec())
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
        out.extend_from_slice(&CD_VERSION.to_le_bytes());
        out.extend_from_slice(&device_id.to_le_bytes());
        out.extend_from_slice(&(channels.len() as u32).to_le_bytes());
        let mut offset = AGILENT_HEADER_LEN as u64;
        for &(sig_id, desc, kind, points, unit) in channels {
            push_str(&mut out, sig_id);
            push_str(&mut out, desc);
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&points.to_le_bytes());
            for v in AXIS_FLAGS {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&AXIS_SCALE.to_le_bytes());
            for v in UNIT_FLAGS {
                out.extend_from_slice(&v.to_le_bytes());
            }
            push_str(&mut out, unit);
            out.extend_from_slice(&AXIS_SCALE.to_le_bytes());
            for v in TRAILING_FLAGS {
                out.extend_from_slice(&v.to_le_bytes());
            }
            offset += 16 + u64::from(points) * 8;
        }
        out
    }

    #[test]
    fn parses_english_and_chinese_vendor_strings() {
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
        assert_eq!(measured_bytes(&english).unwrap(), english);

        let chinese = build_cd(
            1012,
            &[
                ("A", " 压力", 2, 10, "bar"),
                ("VWD: 样品强度", " 样品强度", 2, 20, "计数"),
            ],
        );
        let parsed_zh = parse_cd(&chinese).unwrap();
        assert_eq!(parsed_zh.signal_count(), 2);
        assert_eq!(measured_bytes(&chinese).unwrap(), chinese);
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

    const VERSION_AT: usize = 68;
    const DEVICE_AT: usize = 72;
    const KIND_AT: usize = 88;
    const CG_OFFSET_AT: usize = 92;
    const AXIS_FLAGS_AT: usize = 104;
    const X_SCALE_AT: usize = 120;
    const UNIT_FLAGS_AT: usize = 128;
    const UNIT_AT: usize = 144;
    const Y_SCALE_AT: usize = 151;
    const TRAILING_FLAGS_AT: usize = 159;

    fn one_channel() -> Vec<u8> {
        build_cd(1014, &[("A", " Flow", 2, 10, "mL/min")])
    }

    fn with_u32(mut data: Vec<u8>, at: usize, value: u32) -> Vec<u8> {
        data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        data
    }

    fn with_f64(mut data: Vec<u8>, at: usize, value: f64) -> Vec<u8> {
        data[at..at + 8].copy_from_slice(&value.to_le_bytes());
        data
    }

    fn refusal(data: &[u8]) -> String {
        parse_cd(data).unwrap_err().to_string()
    }

    #[test]
    fn refuses_each_pinned_field_that_differs() {
        let good = one_channel();
        assert_eq!(&good[UNIT_AT..Y_SCALE_AT], b"\x06mL/min");
        parse_cd(&good).unwrap();

        let mut wrong_type = good.clone();
        wrong_type[..2].copy_from_slice(&CG_TYPE);
        assert!(refusal(&wrong_type).contains("type code"));
        assert!(refusal(&good[..AGILENT_HEADER_LEN - 1]).contains("shorter"));
        assert!(refusal(&with_u32(good.clone(), VERSION_AT, 2)).contains("unsupported version 2"));
        assert!(refusal(&with_u32(good.clone(), DEVICE_AT, 1015)).contains("device_id"));
        assert!(refusal(&with_u32(good.clone(), KIND_AT, 3)).contains("signal kind"));
        assert!(refusal(&with_u32(good.clone(), CG_OFFSET_AT, 69)).contains("signal offset"));
        for at in (0..4).map(|i| AXIS_FLAGS_AT + 4 * i) {
            assert!(refusal(&with_u32(good.clone(), at, 9)).contains("axis flags"));
        }
        for at in (0..4).map(|i| UNIT_FLAGS_AT + 4 * i) {
            assert!(refusal(&with_u32(good.clone(), at, 9)).contains("unit flags"));
        }
        for at in [TRAILING_FLAGS_AT, TRAILING_FLAGS_AT + 4] {
            assert!(refusal(&with_u32(good.clone(), at, 9)).contains("trailing flags"));
        }
        assert!(refusal(&with_f64(good.clone(), X_SCALE_AT, 2.0)).contains("x_scale"));
        assert!(refusal(&with_f64(good.clone(), Y_SCALE_AT, -1.0)).contains("y_scale"));
        assert!(
            refusal(&with_f64(
                good,
                Y_SCALE_AT,
                f64::from_bits(1.0f64.to_bits() + 1)
            ))
            .contains("y_scale")
        );
    }

    #[test]
    fn a_cg_must_hold_exactly_the_blocks_its_cd_declares() {
        let cd = parse_cd(&build_cd(
            1014,
            &[
                ("A", " Flow", 2, 10, "mL/min"),
                ("B", " Pressure", 2, 0, "bar"),
            ],
        ))
        .unwrap();
        let mut cg = vec![0u8; AGILENT_HEADER_LEN + CG_BLOCK_HEADER_LEN + 10 * 8];
        cg[..2].copy_from_slice(&CG_TYPE);
        check_cg(&cd, &cg).unwrap();

        assert!(check_cg(&cd, &cg[..cg.len() - 1]).is_err());
        assert!(check_cg(&cd, &[&cg[..], &[0]].concat()).is_err());
        let mut wrong_type = cg.clone();
        wrong_type[..2].copy_from_slice(&CD_TYPE);
        assert!(check_cg(&cd, &wrong_type).is_err());
        let mut dirty_header = cg;
        dirty_header[AGILENT_HEADER_LEN - 1] = 1;
        assert!(check_cg(&cd, &dirty_header).is_err());
    }
}
