//! Shimadzu LabSolutions `.lcd` run and `.lcm` method reader: properties, method/gradient, peak tables, and chromatograms.

use std::borrow::Cow;
use std::collections::BTreeMap;

use encoding_rs::GB18030;
use roxmltree::Node;

use crate::binary::{
    civil_from_days, decode_hex, decode_utf16le, file_name, read_f64_le, read_i32_le, read_u16_le,
    read_u32_le, round_digits,
};
use crate::error::{InstrumentError, Result};
use crate::ole::{self, OleFile, ReadAt};
use crate::types::{
    GradientStep, InstrumentMethod, InstrumentReading, Peak, Technique, Trace, VendorFormat,
};
use crate::xml::{elements, parse_xml, text_content, trimmed_text};

const PROCESSED_STORAGE: &str = "LSS Data Processing";
const ORIGINAL_STORAGE: &str = "LSS Data Processing Original";
const MAX_PLOT_STREAM: &str = "PDA 3D Raw Data/Max Plot";
const MAX_PLOT_STATUS: &str = "PDA 3D Raw Data/Max Plot Status";
const CHANNEL_PREFIX: &str = "LSS Raw Data/Chromatogram Ch";
const CHANNEL_STATUS: &str = "LSS Raw Data/Chromatogram Status";
const GUM_CONFIG_STREAM: &str = "GUMM_Information/ShimadzuLC.1/GUM.CONFIG";
const LC_METHOD_STREAM: &str = "GUMM_Information/ShimadzuLC.1/GUC.1.METHOD";
const PDA_METHOD_STREAM: &str = "GUMM_Information/ShimadzuPDA.1/PDA.1.METHOD";
const GUMM_PREFIX: &str = "GUMM_Information/";
const METHOD_PROCESSING_PREFIX: &str = "LSS Data Processing-";
const FILE_PROPERTY_STREAM: &str = "File Property";

const TRACE_HEADER_LEN: usize = 24;
const PEAK_RECORD_MIN_LEN: usize = 32;
const STATUS_RECORD_LEN: usize = 64;
const FILETIME_UNIX_DIFF_SECS: i64 = 11_644_473_600;

/// Run summary extracted directly from a Shimadzu `.lcd` compound file.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ShimadzuRun {
    /// UTC injection time as an ISO-8601 string, if recorded.
    pub injected: Option<String>,
    /// Trimmed sample name from `File Property`, unless empty or masked with `X`.
    pub sample_name: Option<String>,
    /// Data file basename from `File Property`, if non-empty.
    pub data_file: Option<String>,
    /// Method file basename from `File Property`, if non-empty.
    pub method_file: Option<String>,
    /// Instrument model label, such as `"Shimadzu CBM-20A"`.
    pub instrument: String,
    /// Parsed acquisition method parameters embedded in the `.lcd` file.
    pub method: InstrumentMethod,
    /// Peaks from Ch1 (or the first available `PT-*` table).
    pub peaks: Vec<Peak>,
}

/// Classifies an already-parsed OLE2 container as a Shimadzu `.lcd` run or `.lcm` method file.
#[must_use]
pub fn classify(ole: &OleFile<'_>) -> Option<VendorFormat> {
    let is_run_stream = |path: &str| {
        path.starts_with("LSS Raw Data/")
            || path.starts_with("PDA 3D Raw Data/")
            || path.starts_with(&format!("{PROCESSED_STORAGE}/"))
            || path.starts_with(&format!("{ORIGINAL_STORAGE}/"))
    };
    if ole.stream_names().any(is_run_stream) {
        return Some(VendorFormat::ShimadzuLcd);
    }
    if ole
        .stream_names()
        .any(|p| p.starts_with(GUMM_PREFIX) || p.starts_with(METHOD_PROCESSING_PREFIX))
    {
        let props = read_optional_properties(ole);
        return Some(
            if props.contains_key("smpl_name") || props.contains_key("datafile") {
                VendorFormat::ShimadzuLcd
            } else {
                VendorFormat::ShimadzuLcm
            },
        );
    }
    ole.stream(FILE_PROPERTY_STREAM)
        .map(|_| VendorFormat::ShimadzuLcd)
}

/// Parses a Shimadzu `.lcd` compound file into a [`ShimadzuRun`] summary.
pub fn read_run(data: &[u8]) -> Result<ShimadzuRun> {
    let ole = OleFile::parse(data)?;
    let props = parse_properties(&ole.require_stream(FILE_PROPERTY_STREAM)?);
    let run = LcdRun::read(&ole, &props);
    let file_prop = |key: &str| {
        props
            .get(key)
            .map(|s| file_name(s))
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    };
    Ok(ShimadzuRun {
        injected: run.acquired_at,
        sample_name: run.sample_name,
        data_file: file_prop("datafile"),
        method_file: file_prop("methodfile"),
        instrument: run.instrument,
        method: run.method,
        peaks: run.peaks,
    })
}

/// Parses a Shimadzu `.lcm` method file into a unified [`InstrumentReading`].
pub fn read_lcm(data: &[u8]) -> Result<InstrumentReading> {
    let ole = OleFile::parse(data)?;
    read_lcm_ole(&ole)
}

/// Parses a Shimadzu `.lcm` method file from an already-opened [`OleFile`].
pub fn read_lcm_ole(ole: &OleFile<'_>) -> Result<InstrumentReading> {
    if !ole.stream_names().any(|p| p.starts_with(GUMM_PREFIX)) {
        return Err(InstrumentError::InvalidShimadzu(
            "OLE2 container has no Shimadzu GUMM_Information method streams".to_owned(),
        ));
    }
    let props = read_optional_properties(ole);
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ShimadzuLcm,
        acquired_at: None,
        sample_name: None,
        instrument: Some(parse_instrument(ole)),
        method: parse_method(ole, &props),
        peaks: Vec::new(),
        traces: Vec::new(),
    })
}

/// Parses a Shimadzu `.lcd` compound file into a unified [`InstrumentReading`].
pub fn read_lcd(data: &[u8]) -> Result<InstrumentReading> {
    let ole = OleFile::parse(data)?;
    read_lcd_ole(&ole)
}

/// Parses a Shimadzu `.lcd` from an already-opened [`OleFile`].
pub fn read_lcd_ole(ole: &OleFile<'_>) -> Result<InstrumentReading> {
    let run = LcdRun::read(ole, &read_optional_properties(ole));
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ShimadzuLcd,
        acquired_at: run.acquired_at,
        sample_name: run.sample_name,
        instrument: Some(run.instrument),
        method: run.method,
        peaks: run.peaks,
        traces: chromatograms_ole(ole)?,
    })
}

/// What both `.lcd` readers take from the `File Property` stream and the method and peak streams.
struct LcdRun {
    acquired_at: Option<String>,
    sample_name: Option<String>,
    instrument: String,
    method: InstrumentMethod,
    peaks: Vec<Peak>,
}

impl LcdRun {
    fn read(ole: &OleFile<'_>, props: &BTreeMap<String, String>) -> Self {
        Self {
            acquired_at: parse_filetime(
                props.get("dwLowDateTime").map(String::as_str),
                props.get("dwHighDateTime").map(String::as_str),
            ),
            sample_name: props
                .get("smpl_name")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && !is_masked(s))
                .map(ToOwned::to_owned),
            instrument: parse_instrument(ole),
            method: parse_method(ole, props),
            peaks: read_best_peaks(ole),
        }
    }
}

fn read_optional_properties(ole: &OleFile<'_>) -> BTreeMap<String, String> {
    ole.stream(FILE_PROPERTY_STREAM)
        .map(|bytes| parse_properties(&bytes))
        .unwrap_or_default()
}

/// Extracts key-value XML leaf fields from a Shimadzu `File Property` stream.
///
/// Decodes `@StoX@` hex strings using GB18030 and preserves the first occurrence of each tag.
#[must_use]
pub fn parse_properties(stream: &[u8]) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut i = 0usize;
    while i < stream.len() {
        if stream[i] != b'<' {
            i += 1;
            continue;
        }
        let tag_start = i + 1;
        let mut tag_end = tag_start;
        while tag_end < stream.len() && is_word_byte(stream[tag_end]) {
            tag_end += 1;
        }
        if tag_end == tag_start || tag_end >= stream.len() || stream[tag_end] != b'>' {
            i += 1;
            continue;
        }
        let tag = &stream[tag_start..tag_end];
        let val_start = tag_end + 1;
        let mut val_end = val_start;
        while val_end < stream.len() && stream[val_end] != b'<' {
            val_end += 1;
        }
        let close_len = 2 + tag.len() + 1;
        if val_end + close_len <= stream.len()
            && stream[val_end] == b'<'
            && stream[val_end + 1] == b'/'
            && &stream[val_end + 2..val_end + 2 + tag.len()] == tag
            && stream[val_end + 2 + tag.len()] == b'>'
        {
            if let Ok(key) = std::str::from_utf8(tag) {
                let raw_val = &stream[val_start..val_end];
                found
                    .entry(key.to_owned())
                    .or_insert_with(|| decode_property_value(raw_val));
            }
            i = val_end + close_len;
        } else {
            i = tag_end + 1;
        }
    }
    found
}

fn decode_property_value(raw: &[u8]) -> String {
    if let Some(hex_part) = raw.strip_prefix(b"@StoX@")
        && let Some(bytes) = decode_hex(hex_part)
    {
        let (cow, _) = GB18030.decode_without_bom_handling(&bytes);
        return cow.into_owned();
    }
    raw.iter().map(|&b| b as char).collect()
}

/// Converts a Windows `FILETIME` split across two signed 32-bit decimal strings into ISO-8601 UTC.
#[must_use]
pub fn parse_filetime(low: Option<&str>, high: Option<&str>) -> Option<String> {
    let lo_str = low?.trim();
    let lo_u32 = lo_str
        .parse::<u32>()
        .or_else(|_| lo_str.parse::<i32>().map(|v| v as u32))
        .ok()?;
    let hi_i32: i32 = high?.trim().parse().ok()?;
    if hi_i32 <= 0 {
        return None;
    }
    let ticks = ((hi_i32 as u64) << 32) | u64::from(lo_u32);
    let micros = ticks / 10;
    let total_secs = i64::try_from(micros / 1_000_000).ok()?;
    let subsec_us = micros % 1_000_000;

    let unix_secs = total_secs - FILETIME_UNIX_DIFF_SECS;
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    if subsec_us == 0 {
        Some(format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}+00:00"
        ))
    } else {
        Some(format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{subsec_us:06}+00:00"
        ))
    }
}

/// Decodes a Shimadzu `inj_vol` property (`@FtoX@` big-endian IEEE-754 float hex or decimal).
#[must_use]
pub fn parse_inj_vol(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix("@FtoX@") {
        let bytes: [u8; 4] = decode_hex(hex.as_bytes())?.try_into().ok()?;
        let val = f64::from(f32::from_be_bytes(bytes));
        return (val.is_finite() && val >= 0.0).then(|| round_digits(val, 4));
    }
    let val: f64 = trimmed.parse().ok()?;
    (val.is_finite() && val >= 0.0).then_some(val)
}

/// Parses one detector channel's binary `PT-*` peak table (`VER1` 20-byte or legacy 8-byte header).
#[must_use]
pub fn parse_peak_table(stream: &[u8]) -> Vec<Peak> {
    if stream.len() < 8 {
        return Vec::new();
    }
    let (count_raw, header) = if stream.starts_with(b"VER1") {
        if stream.len() < 20 {
            return Vec::new();
        }
        (read_i32_le(stream, 4).unwrap_or(0), 20usize)
    } else {
        (read_i32_le(stream, 0).unwrap_or(0), 8usize)
    };

    if count_raw <= 0 {
        return Vec::new();
    }
    let count = count_raw as usize;
    let record_size = (stream.len() - header) / count;
    if record_size < PEAK_RECORD_MIN_LEN {
        return Vec::new();
    }

    let mut rows = Vec::with_capacity(count);
    let mut total_area = 0.0_f64;
    for i in 0..count {
        let base = header + i * record_size;
        let Some(rt_ms) = read_i32_le(stream, base + 4) else {
            return Vec::new();
        };
        let Some(area) = read_f64_le(stream, base + 8) else {
            return Vec::new();
        };
        let Some(height) = read_f64_le(stream, base + 24) else {
            return Vec::new();
        };
        total_area += area;
        rows.push((rt_ms, area, height));
    }

    let denom = if total_area != 0.0 { total_area } else { 1.0 };
    rows.into_iter()
        .map(|(rt_ms, area, height)| Peak {
            rt_min: Some(round_digits(f64::from(rt_ms) / 60_000.0, 3)),
            area: Some(area),
            area_pct: Some(round_digits(area / denom * 100.0, 2)),
            height: Some(height),
            compound: None,
        })
        .collect()
}

/// Decodes one delta-encoded chromatogram sub-block into cumulative `i64` intensities.
pub fn decode_deltas(sub_block: &[u8]) -> Result<Vec<i64>> {
    let mut out = Vec::with_capacity(sub_block.len());
    let mut acc = 0i64;
    let mut i = 0usize;

    while i < sub_block.len() {
        let lead = sub_block[i];
        if lead == 0x82 {
            i += 1;
            continue;
        }
        let digit = lead >> 4;
        if digit >= 8 {
            return Err(InstrumentError::InvalidShimadzu(format!(
                "delta sign digit {digit} exceeds 4-byte encoding"
            )));
        }
        let size = 1.max(1 + (digit as usize) / 2);
        let mut raw = i64::from(lead & 0x0F);
        for offset in 1..size {
            let b = sub_block.get(i + offset).copied().unwrap_or(0);
            raw = (raw << 8) | i64::from(b);
        }
        let delta = if digit % 2 == 1 {
            raw - (1i64 << (8 * size - 4))
        } else {
            raw
        };
        acc += delta;
        out.push(acc);
        i += size;
    }

    Ok(out)
}

/// Parses a raw chromatogram stream into `(minutes, raw_values)`.
pub fn parse_trace(stream: &[u8]) -> Result<(Vec<f64>, Vec<i64>)> {
    if stream.len() < TRACE_HEADER_LEN {
        return Err(InstrumentError::InvalidShimadzu(
            "chromatogram stream shorter than 24-byte header".to_owned(),
        ));
    }
    let interval_ms = read_u32_le(stream, 4).unwrap_or(0);
    let count = read_u32_le(stream, 8).unwrap_or(0) as usize;
    let declared_len = read_i32_le(stream, 12).unwrap_or(0);
    if declared_len < 0 {
        return Err(InstrumentError::InvalidShimadzu(
            "negative chromatogram byte length".to_owned(),
        ));
    }
    let end = (declared_len as usize).min(stream.len());

    let mut values = Vec::with_capacity(count.min(65_536));
    let mut pos = TRACE_HEADER_LEN;

    while values.len() < count && pos + 2 <= end {
        let block_len = read_u16_le(stream, pos).unwrap_or(0) as usize;
        let block_end = (pos + 2 + block_len).min(stream.len());
        if pos + 2 > block_end {
            break;
        }
        let sub = decode_deltas(&stream[pos + 2..block_end])?;
        values.extend_from_slice(&sub);
        pos = pos.saturating_add(block_len + 4);
    }

    values.truncate(count);
    let step_min = f64::from(interval_ms) / 60_000.0;
    let minutes = (0..values.len()).map(|idx| idx as f64 * step_min).collect();
    Ok((minutes, values))
}

/// Extracts chromatogram traces from a Shimadzu `.lcd` byte slice.
///
/// Prefers `PDA 3D Raw Data/Max Plot` when non-empty; otherwise reads each `Chromatogram Ch<n>`.
pub fn chromatograms(data: &[u8]) -> Result<Vec<Trace>> {
    let ole = OleFile::parse(data)?;
    chromatograms_ole(&ole)
}

/// Extracts chromatogram traces from an already-parsed [`OleFile`].
pub fn chromatograms_ole(ole: &OleFile<'_>) -> Result<Vec<Trace>> {
    chromatogram_streams(ole.stream_names(), |name| Ok(ole.stream(name)))
}

/// Reads the allocation tables and chromatogram streams of an OLE2 file by byte range.
///
/// Before reading the first stream of the PDA trace or of the detector channels, it prefetches
/// every stream of that trace family together with its status stream.
pub fn chromatograms_ranged(src: &mut impl ReadAt) -> Result<Vec<Trace>> {
    let streams = ole::read_layout(src)?.streams;
    let mut prefetched = Vec::new();
    chromatogram_streams(streams.iter().map(|s| s.name.as_str()), |name| {
        let Some(stream) = streams.iter().rfind(|s| s.name == name) else {
            return Ok(None);
        };
        let family = TraceFamily::of(name);
        if !prefetched.contains(&family) {
            let extents: Vec<_> = streams
                .iter()
                .filter(|s| TraceFamily::of(&s.name) == family)
                .flat_map(|s| s.extents.iter().copied())
                .collect();
            src.prefetch(&extents)?;
            prefetched.push(family);
        }
        Ok(Some(Cow::Owned(ole::read_stream(src, stream)?)))
    })
}

/// The streams one chromatogram source reads: the PDA's Max Plot or the detector channels.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TraceFamily {
    Pda,
    Channels,
    Other,
}

impl TraceFamily {
    fn of(name: &str) -> Self {
        if name == MAX_PLOT_STREAM || name == MAX_PLOT_STATUS {
            Self::Pda
        } else if name == CHANNEL_STATUS || channel_number(name).is_some() {
            Self::Channels
        } else {
            Self::Other
        }
    }
}

fn channel_number(name: &str) -> Option<usize> {
    let suffix = name.strip_prefix(CHANNEL_PREFIX)?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    suffix.parse::<usize>().ok().filter(|&n| n > 0)
}

fn chromatogram_streams<'a>(
    names: impl Iterator<Item = &'a str>,
    mut stream: impl FnMut(&str) -> Result<Option<Cow<'a, [u8]>>>,
) -> Result<Vec<Trace>> {
    if let Some(pda) = read_channel_trace(
        &mut stream,
        MAX_PLOT_STREAM,
        MAX_PLOT_STATUS,
        0,
        "Max absorbance",
    )? {
        return Ok(vec![pda]);
    }

    let mut channels: Vec<_> = names
        .filter_map(|name| Some((channel_number(name)?, name)))
        .collect();
    channels.sort_by_key(|(n, _)| *n);

    let mut traces = Vec::new();
    for (n, stream_name) in channels {
        let label = format!("Ch{n}");
        if let Some(trace) =
            read_channel_trace(&mut stream, stream_name, CHANNEL_STATUS, n - 1, &label)?
        {
            traces.push(trace);
        }
    }
    Ok(traces)
}

fn read_channel_trace<'a>(
    mut stream: impl FnMut(&str) -> Result<Option<Cow<'a, [u8]>>>,
    stream_name: &str,
    status_name: &str,
    status_index: usize,
    base_label: &str,
) -> Result<Option<Trace>> {
    let Some(raw_stream) = stream(stream_name)?.filter(|bytes| bytes.len() > TRACE_HEADER_LEN)
    else {
        return Ok(None);
    };
    let (minutes, raw_values) = parse_trace(&raw_stream)?;
    if raw_values.is_empty() {
        return Ok(None);
    }

    let (scale, unit) = stream(status_name)?
        .and_then(|status| parse_status_record(&status, status_index))
        .unwrap_or((1.0, String::new()));

    let label = if unit.is_empty() {
        base_label.to_owned()
    } else {
        format!("{base_label} ({unit})")
    };
    let y_unit = if unit.is_empty() {
        "intensity".to_owned()
    } else {
        unit
    };
    let points = minutes
        .into_iter()
        .zip(raw_values.into_iter().map(|v| (v as f64) * scale))
        .collect();

    Ok(Some(Trace {
        label,
        x_unit: "min".to_owned(),
        y_unit,
        points,
    }))
}

fn parse_status_record(status: &[u8], index: usize) -> Option<(f64, String)> {
    let start = index.checked_mul(STATUS_RECORD_LEN)?;
    let record = status.get(start..start + STATUS_RECORD_LEN)?;
    let cf = read_f64_le(record, 16)?;
    let vf = read_f64_le(record, 32)?;
    let cf_norm = if cf > 0.0 { cf } else { 1.0 };
    let vf_norm = if vf > 0.0 { vf } else { 1.0 };
    let unit_bytes = record[40..].split(|&b| b == 0).next().unwrap_or(&[]);
    let unit: String = unit_bytes.iter().map(|&b| b as char).collect();
    Some((cf_norm / vf_norm, unit.trim().to_owned()))
}

fn read_best_peaks(ole: &OleFile<'_>) -> Vec<Peak> {
    let prefix = format!("{PROCESSED_STORAGE}/");
    let mut tables: Vec<String> = ole
        .stream_names()
        .filter_map(|path| {
            let name = path.strip_prefix(&prefix)?;
            (!name.contains('/') && name.starts_with("PT-")).then(|| name.to_owned())
        })
        .collect();
    tables.sort();

    let Some(chosen) = tables
        .iter()
        .find(|t| t.ends_with(".1"))
        .or_else(|| tables.first())
    else {
        return Vec::new();
    };

    for storage in [PROCESSED_STORAGE, ORIGINAL_STORAGE] {
        let full = format!("{storage}/{chosen}");
        if let Some(bytes) = ole.stream(&full) {
            let peaks = parse_peak_table(&bytes);
            if !peaks.is_empty() {
                return peaks;
            }
        }
    }
    Vec::new()
}

fn parse_instrument(ole: &OleFile<'_>) -> String {
    let Some(config_bytes) = ole.stream(GUM_CONFIG_STREAM) else {
        return "Shimadzu".to_owned();
    };
    let gumm = parse_gumm_xml(&decode_utf16le(&config_bytes));
    if let Some(model) = gumm.model_name.as_deref().map(str::trim)
        && !model.is_empty()
        && !is_masked(model)
    {
        return format!("Shimadzu {model}");
    }
    "Shimadzu".to_owned()
}

fn parse_method(ole: &OleFile<'_>, props: &BTreeMap<String, String>) -> InstrumentMethod {
    let mut method = InstrumentMethod::default();

    if let Some(lc_bytes) = ole.stream(LC_METHOD_STREAM) {
        let lc = parse_gumm_xml(&decode_utf16le(&lc_bytes));
        for key in [
            "PumpA_MobilePhaseName#1A",
            "PumpA_MobilePhaseName#2A",
            "PumpA_MobilePhaseName#3A",
            "PumpA_MobilePhaseName#4A",
        ] {
            if let Some((val, _)) = lc.params.get(key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() && !is_masked(trimmed) {
                    method.solvents.push(trimmed.to_owned());
                }
            }
        }

        method.flow_rate_ml_min = ["PumpA_Flow", "LPGE$tflow", "ISO$aflow", "Flow"]
            .into_iter()
            .find_map(|key| get_upd_float(&lc.params, key).filter(|&f| f > 0.0))
            .map(|f| round_digits(f, 4));

        if get_upd_float(&lc.params, "OVEN$use").is_none_or(|u| u > 0.0) {
            method.column_temp_c = get_upd_float(&lc.params, "OVEN$ovent")
                .filter(|&t| t > 0.0)
                .map(|t| round_digits(t, 4));
        }

        method.wavelength_nm = find_wavelength(&lc.params);

        let init_b = get_upd_float(&lc.params, "PumpA_BConc")
            .or_else(|| get_upd_float(&lc.params, "LPGE$bconc"));
        let init_c = get_upd_float(&lc.params, "PumpA_CConc")
            .or_else(|| get_upd_float(&lc.params, "LPGE$cconc"));
        let init_d = get_upd_float(&lc.params, "PumpA_DConc")
            .or_else(|| get_upd_float(&lc.params, "LPGE$dconc"));

        method.gradient = build_gradient(init_b, init_c, init_d, &lc.tp_events);
    }

    if let Some(pda_bytes) = ole.stream(PDA_METHOD_STREAM) {
        let pda = parse_gumm_xml(&decode_utf16le(&pda_bytes));
        if let Some(wl) = find_wavelength(&pda.params) {
            method.wavelength_nm = Some(wl);
        }
    }

    method.name = props
        .get("methodfile")
        .map(|s| file_name(s))
        .filter(|s| !s.is_empty() && !is_masked(s))
        .map(ToOwned::to_owned);
    method.injection_volume_ul = props.get("inj_vol").and_then(|v| parse_inj_vol(v));

    method
}

#[derive(Default)]
struct GummData {
    model_name: Option<String>,
    params: BTreeMap<String, (String, Option<String>)>,
    tp_events: Vec<(f64, i32, f64)>,
}

fn parse_gumm_xml(xml: &str) -> GummData {
    let Ok(doc) = parse_xml(xml) else {
        return GummData::default();
    };

    let model_name = elements(doc.root(), "ModelName").find_map(trimmed_text);

    let mut params = BTreeMap::new();
    for node in doc.descendants().filter(|n| {
        n.is_element() && matches!(n.tag_name().name(), "UPD" | "TPD") && !in_scl_timeprog_tpld(*n)
    }) {
        let val = child_text(node, "Val").unwrap_or_default();
        let kind = child_text(node, "Type")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        if val.is_empty() && kind.is_none() {
            continue;
        }
        let id = node.attribute("ID").unwrap_or("").to_owned();
        params.entry(id).or_insert((val.into_owned(), kind));
    }

    let tp_events = elements(doc.root(), "TP")
        .filter(|n| n.attribute("PgN") == Some("SCL$TIMEPROG"))
        .flat_map(|tp| elements(tp, "TPLD"))
        .filter_map(parse_tpld_event)
        .collect();

    GummData {
        model_name,
        params,
        tp_events,
    }
}

fn child_text<'a>(node: Node<'a, 'a>, tag: &str) -> Option<Cow<'a, str>> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == tag)
        .map(text_content)
}

fn in_scl_timeprog_tpld(node: Node<'_, '_>) -> bool {
    let Some(tpld) = node
        .ancestors()
        .skip(1)
        .find(|a| a.tag_name().name() == "TPLD")
    else {
        return false;
    };
    tpld.ancestors()
        .skip(1)
        .any(|a| a.tag_name().name() == "TP" && a.attribute("PgN") == Some("SCL$TIMEPROG"))
}

fn parse_tpld_event(tpld: Node<'_, '_>) -> Option<(f64, i32, f64)> {
    let field = |want: &str| {
        tpld.descendants()
            .rfind(|n| {
                n.is_element()
                    && matches!(n.tag_name().name(), "UPD" | "TPD")
                    && n.attribute("ID") == Some(want)
            })
            .map(|n| {
                (
                    child_text(n, "Val").unwrap_or_default(),
                    child_text(n, "Type").map(|s| s.trim().to_owned()),
                )
            })
    };
    let (t_val, t_kind) = field("TMPGtime")?;
    let (c_val, _) = field("TMPGcode")?;
    let time_min = decode_upd_float(&t_val, t_kind.as_deref())?;
    let code = c_val.trim().parse::<i32>().ok()?;
    let data = field("TMPGdata")
        .and_then(|(v, k)| decode_upd_float(&v, k.as_deref()))
        .unwrap_or(0.0);
    Some((time_min, code, data))
}

fn find_wavelength(params: &BTreeMap<String, (String, Option<String>)>) -> Option<f64> {
    [
        "2DCH_Wavelength#1",
        "PDA$wavelen1",
        "SPD$wavelen1",
        "DetectorA_Wavelength1",
    ]
    .into_iter()
    .find_map(|k| get_upd_float(params, k))
    .filter(|&w| w > 0.0)
    .map(normalize_wavelength_nm)
}

fn build_gradient(
    init_b: Option<f64>,
    init_c: Option<f64>,
    init_d: Option<f64>,
    tp_events: &[(f64, i32, f64)],
) -> Vec<GradientStep> {
    let has_conc_events = tp_events.iter().any(|(_, c, _)| matches!(c, 5..=7));
    if !has_conc_events && init_b.is_none() && init_c.is_none() && init_d.is_none() {
        return Vec::new();
    }

    let mut cur_b = round_digits(init_b.unwrap_or(0.0), 3);
    let mut cur_c = round_digits(init_c.unwrap_or(0.0), 3);
    let mut cur_d = round_digits(init_d.unwrap_or(0.0), 3);

    let mut steps: Vec<GradientStep> = Vec::new();
    let starts_at_zero = tp_events
        .first()
        .is_some_and(|&(t, code, _)| t == 0.0 && matches!(code, 5..=7));
    if !starts_at_zero {
        steps.push(GradientStep {
            time_min: 0.0,
            b_pct: cur_b,
            c_pct: cur_c,
            d_pct: cur_d,
        });
    }

    for &(raw_time, code, raw_val) in tp_events {
        let time_min = round_digits(raw_time, 3);
        let val = round_digits(raw_val, 3);
        match code {
            5 => cur_b = val,
            6 => cur_c = val,
            7 => cur_d = val,
            97 if has_conc_events => {
                if steps.last().is_some_and(|last| time_min > last.time_min) {
                    steps.push(GradientStep {
                        time_min,
                        b_pct: cur_b,
                        c_pct: cur_c,
                        d_pct: cur_d,
                    });
                }
                continue;
            }
            _ => continue,
        }

        if let Some(last) = steps.last_mut()
            && (last.time_min - time_min).abs() < 1e-6
        {
            last.b_pct = cur_b;
            last.c_pct = cur_c;
            last.d_pct = cur_d;
        } else {
            steps.push(GradientStep {
                time_min,
                b_pct: cur_b,
                c_pct: cur_c,
                d_pct: cur_d,
            });
        }
    }

    steps
}

fn normalize_wavelength_nm(raw: f64) -> f64 {
    if raw >= 1000.0 {
        round_digits(raw / 100.0, 2)
    } else {
        round_digits(raw, 2)
    }
}

fn get_upd_float(params: &BTreeMap<String, (String, Option<String>)>, key: &str) -> Option<f64> {
    let (val, kind) = params.get(key)?;
    decode_upd_float(val, kind.as_deref())
}

fn decode_upd_float(val: &str, kind: Option<&str>) -> Option<f64> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return None;
    }
    match kind {
        Some("4") => decode_le_hex_f32(trimmed).or_else(|| trimmed.parse::<f64>().ok()),
        Some("5") => decode_le_hex_f64(trimmed).or_else(|| trimmed.parse::<f64>().ok()),
        Some("0" | "1" | "2" | "3") => trimmed.parse::<f64>().ok(),
        _ => {
            if trimmed.len() == 8 && looks_like_hex_float(trimmed) {
                decode_le_hex_f32(trimmed)
            } else if trimmed.len() == 16 && looks_like_hex_float(trimmed) {
                decode_le_hex_f64(trimmed)
            } else {
                trimmed.parse::<f64>().ok()
            }
        }
    }
    .filter(|v| v.is_finite())
}

fn looks_like_hex_float(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
        && (s.bytes().any(|b| b.is_ascii_alphabetic()) || s.starts_with("0000"))
}

fn decode_le_hex_f32(s: &str) -> Option<f64> {
    let bytes: [u8; 4] = decode_hex(s.as_bytes())?.try_into().ok()?;
    Some(f64::from(f32::from_le_bytes(bytes)))
}

fn decode_le_hex_f64(s: &str) -> Option<f64> {
    let bytes: [u8; 8] = decode_hex(s.as_bytes())?.try_into().ok()?;
    Some(f64::from_le_bytes(bytes))
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_masked(s: &str) -> bool {
    let trimmed = s.trim();
    !trimmed.is_empty() && trimmed.bytes().all(|b| b == b'X')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_gumm_xml_skips_empty_model_and_empty_upd_and_joins_split_text() {
        let xml = "  \n<?xml version=\"1.0\"?>\n\
<GUM>\n\
  <ModelName/>\n\
  <ModelName>CBM<!--x-->-20A</ModelName>\n\
  <UPD ID=\"A\"/>\n\
  <UPD ID=\"A\"><Val>1<x/>2</Val><Type>0</Type></UPD>\n\
</GUM>\0\0";

        let parsed = parse_gumm_xml(xml);
        assert_eq!(parsed.model_name.as_deref(), Some("CBM-20A"));
        assert_eq!(
            parsed.params.get("A"),
            Some(&("12".to_owned(), Some("0".to_owned())))
        );
    }
}
