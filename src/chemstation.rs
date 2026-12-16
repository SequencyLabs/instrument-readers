use crate::binary::{
    decode_text_auto, decode_utf16le, file_name, read_f32_be, read_f64_be, read_i16_be,
    read_i32_be, read_u16_be, read_u16_le, read_u32_be,
};
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentMethod, InstrumentReading, Technique, Trace, VendorFormat};
use crate::xml::{elements, parse_xml, trimmed_text};

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::ChemStation, kind)
}

fn truncated(data: &[u8], at: usize, need: usize) -> Error {
    let have = data.len().saturating_sub(at);
    bad(Kind::Truncated { need, have }).at(at)
}

fn need<T>(data: &[u8], at: usize, read: fn(&[u8], usize) -> Option<T>) -> Result<T> {
    read(data, at).ok_or_else(|| truncated(data, at, size_of::<T>()))
}

const MS_MAGIC: [u8; 4] = [0x01, 0x32, 0x00, 0x00];
const MS_INT_POW8: [u32; 4] = [1, 8, 64, 512];

#[must_use]
pub(crate) fn is_ch(data: &[u8]) -> bool {
    matches!(
        read_pascal_ascii(data, 0).as_deref(),
        Some("30" | "130" | "179" | "181")
    )
}

#[must_use]
pub(crate) fn is_ms(data: &[u8]) -> bool {
    data.starts_with(&MS_MAGIC)
}

pub(crate) fn read_ms(data: &[u8]) -> Result<InstrumentReading> {
    if !is_ms(data) {
        return Err(bad(Kind::malformed("missing .MS magic")));
    }

    let ms_type = read_pascal_ascii(data, 0x04).unwrap_or_default();
    let num_times: usize = if ms_type == "MSD Spectral File" {
        need(data, 0x116, read_u32_be)? as usize
    } else {
        usize::from(need(data, 0x142, read_u16_le)?)
    };

    let raw_start = usize::from(need(data, 0x10A, read_u16_be)?);
    let mut pos = raw_start.saturating_mul(2).saturating_sub(2);
    if pos >= data.len() {
        return Err(bad(Kind::malformed(format!(
            "data starts at byte {pos}, past the end of the {}-byte file",
            data.len()
        )))
        .at(0x10A));
    }

    let mut points = Vec::with_capacity(num_times.min(data.len().saturating_sub(pos) / 28));
    for _ in 0..num_times {
        if pos + 18 > data.len() {
            break;
        }
        let Some(time_ms) = read_u32_be(data, pos + 2) else {
            break;
        };
        let Some(pair_count) = read_u16_be(data, pos + 12) else {
            break;
        };
        let pairs_start = pos + 18;
        let pairs_bytes = usize::from(pair_count) * 4;
        if pairs_start + pairs_bytes > data.len() {
            break;
        }

        let tic: u64 = data[pairs_start..pairs_start + pairs_bytes]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[_, _, hi, lo]| {
                let int_enc = u16::from_be_bytes([hi, lo]);
                u64::from(MS_INT_POW8[usize::from(int_enc >> 14)]) * u64::from(int_enc & 0x3FFF)
            })
            .sum();

        points.push((f64::from(time_ms) / 60_000.0, tic as f64));
        pos = pairs_start + pairs_bytes + 10;
    }

    if points.is_empty() {
        return Err(bad(Kind::missing("scans")));
    }

    let acquired_at = read_pascal_ascii(data, 0xB2);
    let method_name = read_pascal_ascii(data, 0xE4)
        .map(|s| file_name(&s).to_owned())
        .filter(|s| !s.is_empty());

    Ok(InstrumentReading {
        technique: Technique::LcMs,
        vendor_format: VendorFormat::ChemStation,
        acquired_at,
        method: InstrumentMethod {
            name: method_name,
            ..InstrumentMethod::default()
        },
        traces: vec![Trace {
            label: "MSD1 TIC".to_owned(),
            x_unit: "min".to_owned(),
            y_unit: "counts".to_owned(),
            points,
            ..Trace::default()
        }],
        ..InstrumentReading::default()
    })
}

pub(crate) fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let mut reading = InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ChemStation,
        ..InstrumentReading::default()
    };

    for &(path, bytes) in files {
        if in_method_dir(path) {
            continue;
        }
        let base_lower = file_name(path).to_ascii_lowercase();
        if base_lower == "sample.xml" {
            reading.sample_name = parse_sample_xml(bytes)?;
        } else if base_lower.ends_with(".ch") {
            reading.fill_from(read_ch(bytes)?);
        } else if base_lower.ends_with(".ms") {
            reading.technique = Technique::LcMs;
            reading.fill_from(read_ms(bytes)?);
        }
    }

    if reading.traces.is_empty() {
        return Err(bad(Kind::missing("a readable .CH or .MS file")));
    }

    Ok(reading)
}

fn in_method_dir(path: &str) -> bool {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    if parts.len() < 2 {
        return false;
    }
    let dirs = &parts[..parts.len() - 1];
    let start = dirs
        .iter()
        .rposition(|dir| dir.to_ascii_lowercase().ends_with(".d"))
        .map_or(0, |idx| idx + 1);
    dirs[start..]
        .iter()
        .any(|dir| dir.to_ascii_lowercase().ends_with(".m"))
}

fn parse_sample_xml(bytes: &[u8]) -> Result<Option<String>> {
    let text = decode_text_auto(bytes);
    let doc = parse_xml(&text, VendorFormat::ChemStation).map_err(|e| e.in_file("sample.xml"))?;
    Ok(elements(doc.root(), "Name").find_map(trimmed_text))
}

enum ChEncoding {
    Float64Le,
    DoubleDelta,
    SingleDelta,
}

struct ChLayout {
    encoding: ChEncoding,
    float_times: bool,
    utf16: bool,
    data_start: usize,
    scale_off: usize,
    sample_off: usize,
    method_off: usize,
    inst_off: usize,
    unit_off: usize,
    sig_off: Option<usize>,
}

const CH_179: ChLayout = ChLayout {
    encoding: ChEncoding::Float64Le,
    float_times: true,
    utf16: true,
    data_start: 0x1800,
    scale_off: 0x127C,
    sample_off: 0x35A,
    method_off: 0xA0E,
    inst_off: 0xC11,
    unit_off: 0x104C,
    sig_off: Some(0x1075),
};

const CH_181: ChLayout = ChLayout {
    encoding: ChEncoding::DoubleDelta,
    sig_off: None,
    ..CH_179
};

const CH_130: ChLayout = ChLayout {
    encoding: ChEncoding::SingleDelta,
    float_times: false,
    ..CH_179
};

const CH_30: ChLayout = ChLayout {
    encoding: ChEncoding::SingleDelta,
    float_times: false,
    utf16: false,
    data_start: 0x0400,
    scale_off: 0x0284,
    sample_off: 0x018,
    method_off: 0x0E4,
    inst_off: 0x0DA,
    unit_off: 0x0244,
    sig_off: Some(0x0254),
};

pub(crate) fn read_ch(data: &[u8]) -> Result<InstrumentReading> {
    let layout = match read_pascal_ascii(data, 0).as_deref() {
        Some("179") => &CH_179,
        Some("181") => &CH_181,
        Some("130") => &CH_130,
        Some("30") => &CH_30,
        _ => {
            return Err(bad(Kind::unsupported(
                "a .CH chromatogram that is not of version 30, 130, 179 or 181",
            )));
        }
    };
    let payload = data
        .get(layout.data_start..)
        .ok_or_else(|| truncated(data, 0, layout.data_start))?;
    let raw_values: Vec<f64> = match layout.encoding {
        ChEncoding::Float64Le => {
            let (chunks, _) = payload.as_chunks::<8>();
            chunks.iter().map(|&b| f64::from_le_bytes(b)).collect()
        }
        ChEncoding::DoubleDelta => decode_ch_double_delta(payload),
        ChEncoding::SingleDelta => decode_ch_delta(payload),
    };
    if raw_values.is_empty() && !payload.is_empty() {
        return Err(bad(Kind::malformed("no whole point in the .CH data")).at(layout.data_start));
    }

    let time = |at| {
        if layout.float_times {
            need(data, at, read_f32_be).map(f64::from)
        } else {
            need(data, at, read_i32_be).map(f64::from)
        }
    };
    let (start_ms, end_ms) = (time(0x11A)?, time(0x11E)?);

    let raw_scale = need(data, layout.scale_off, read_f64_be)?;
    let scale = if raw_scale == 0.0 || !raw_scale.is_finite() {
        1.0
    } else {
        raw_scale
    };

    let read_str = |off: usize| {
        if layout.utf16 {
            read_pascal_utf16le(data, off)
        } else {
            read_pascal_ascii(data, off)
        }
    };

    let sample_name = read_str(layout.sample_off);
    let method_name = read_str(layout.method_off)
        .map(|s| file_name(&s).to_owned())
        .filter(|s| !s.is_empty());
    let instrument = read_str(layout.inst_off);
    let unit = read_str(layout.unit_off).unwrap_or_default();
    let signal = layout.sig_off.and_then(read_str);
    let wavelength_nm = signal.as_deref().and_then(extract_signal_wavelength);
    let label = signal.unwrap_or_else(|| "Signal".to_owned());
    let points = build_ch_points(&raw_values, start_ms, end_ms, scale);

    let traces = (!points.is_empty())
        .then(|| Trace {
            label,
            x_unit: "min".to_owned(),
            y_unit: if unit.is_empty() {
                "intensity".to_owned()
            } else {
                unit
            },
            points,
            wavelength_nm,
        })
        .into_iter()
        .collect();
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ChemStation,
        sample_name,
        instrument,
        method: InstrumentMethod {
            name: method_name,
            wavelength_nm,
            ..InstrumentMethod::default()
        },
        traces,
        ..InstrumentReading::default()
    })
}

fn build_ch_points(raw: &[f64], start_ms: f64, end_ms: f64, scale: f64) -> Vec<(f64, f64)> {
    let n = raw.len();
    let start_min = start_ms / 60_000.0;
    let end_min = end_ms / 60_000.0;
    let has_span = n > 1 && end_min > start_min;
    let step_min = if has_span {
        (end_min - start_min) / ((n - 1) as f64)
    } else {
        1.0 / 60.0
    };
    let origin = if has_span { start_min } else { 0.0 };

    raw.iter()
        .enumerate()
        .map(|(i, &y)| (origin + (i as f64) * step_min, y * scale))
        .collect()
}

fn decode_ch_delta(buf: &[u8]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut accum = 0i64;
    let mut pos = 0usize;
    while pos + 2 <= buf.len() {
        if buf[pos] != 0x10 {
            break;
        }
        let seg_count = buf[pos + 1] as usize;
        pos += 2;
        for _ in 0..seg_count {
            let Some(delta) = read_i16_be(buf, pos) else {
                return out;
            };
            pos += 2;
            if delta == i16::MIN {
                let Some(abs_val) = read_i32_be(buf, pos) else {
                    return out;
                };
                pos += 4;
                accum = i64::from(abs_val);
            } else {
                accum = accum.wrapping_add(i64::from(delta));
            }
            out.push(accum as f64);
        }
    }
    out
}

fn decode_ch_double_delta(buf: &[u8]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut acc0 = 0i64;
    let mut acc1 = 0i64;
    let mut pos = 0usize;
    while let Some(d2) = read_i16_be(buf, pos) {
        pos += 2;
        if d2 == i16::MAX {
            let Some(hi) = read_i16_be(buf, pos) else {
                break;
            };
            let Some(lo) = read_i32_be(buf, pos + 2) else {
                break;
            };
            pos += 6;
            acc0 = (i64::from(hi) << 32) | i64::from(lo as u32);
            acc1 = 0;
        } else {
            acc1 = acc1.wrapping_add(i64::from(d2));
            acc0 = acc0.wrapping_add(acc1);
        }
        out.push(acc0 as f64);
    }
    out
}

fn parse_leading_pos_f64(s: &str) -> Option<f64> {
    let end = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    s[..end].parse::<f64>().ok().filter(|&v| v > 0.0)
}

fn extract_signal_wavelength(desc: &str) -> Option<f64> {
    if let Some((_, after)) = desc.split_once("Sig=")
        && let Some(wl) = parse_leading_pos_f64(after)
    {
        return Some(wl);
    }
    let lower = desc.to_ascii_lowercase();
    let idx = lower.find("wavelength")?;
    let rest = desc[idx + "wavelength".len()..]
        .trim_start()
        .strip_prefix('=')?
        .trim_start();
    parse_leading_pos_f64(rest)
}

fn nonblank(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn read_pascal_ascii(data: &[u8], offset: usize) -> Option<String> {
    let len = usize::from(*data.get(offset)?);
    nonblank(&String::from_utf8_lossy(
        data.get(offset + 1..offset + 1 + len)?,
    ))
}

fn pascal_utf16le(data: &[u8], offset: usize) -> Option<std::ops::Range<usize>> {
    let start = offset + 1;
    let end = start + usize::from(*data.get(offset)?) * 2;
    (end <= data.len()).then_some(start..end)
}

fn read_pascal_utf16le(data: &[u8], offset: usize) -> Option<String> {
    nonblank(&decode_utf16le(&data[pascal_utf16le(data, offset)?]))
}

const CH_179_LOGIN: usize = 0x758;

pub(crate) fn login_179(data: &[u8]) -> Result<(std::ops::Range<usize>, String)> {
    if !data.starts_with(b"\x03179") {
        return Err(bad(Kind::malformed("not a version 179 .CH signal")));
    }
    if data.len() <= CH_179.inst_off {
        return Err(truncated(data, 0, CH_179.inst_off + 1));
    }
    let span =
        pascal_utf16le(data, CH_179_LOGIN).ok_or_else(|| truncated(data, CH_179_LOGIN, 1))?;
    let login = crate::binary::utf16(&data[span.clone()], u16::from_le_bytes)
        .ok_or_else(|| bad(Kind::malformed("login is not UTF-16")).at(span.start))?;
    Ok((span, login))
}
