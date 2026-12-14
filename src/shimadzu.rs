use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use encoding_rs::GB18030;
use roxmltree::Node;

use crate::binary::{
    FILETIME_UNIX_EPOCH_SECS, decode_hex, decode_utf16le, file_name, format_unix_timestamp,
    is_ascii_digits, latin_1, read_f64_le, read_i32_le, read_u16_le, read_u32_le, round_digits,
};
use crate::error::{Error, Kind, Result};
use crate::ole::{self, CompoundFile, ReadAt, StreamInfo};
use crate::types::{
    GradientStep, InstrumentMethod, InstrumentReading, Peak, Technique, Trace, VendorFormat,
};
use crate::xml::{elements, parse_xml, text_content, trimmed_text};

const PROCESSED_STORAGE: &str = "LSS Data Processing";
const ORIGINAL_STORAGE: &str = "LSS Data Processing Original";
const RUN_STORAGES: [&str; 4] = [
    "LSS Raw Data/",
    "PDA 3D Raw Data/",
    "LSS Data Processing/",
    "LSS Data Processing Original/",
];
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

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ShimadzuRun {
    pub injected: Option<String>,
    pub sample_name: Option<String>,
    pub data_file: Option<String>,
    pub method_file: Option<String>,
    pub instrument: String,
    pub method: InstrumentMethod,
    pub peaks: Vec<Peak>,
}

pub(crate) fn classify(ole: &CompoundFile<'_>) -> Option<VendorFormat> {
    let names = || stream_names(ole.streams());
    if names().any(|path| RUN_STORAGES.iter().any(|s| path.starts_with(s))) {
        return Some(VendorFormat::ShimadzuLcd);
    }
    if names().any(|p| p.starts_with(GUMM_PREFIX) || p.starts_with(METHOD_PROCESSING_PREFIX)) {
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

pub fn parse_run(data: &[u8]) -> Result<ShimadzuRun> {
    let ole = CompoundFile::parse(data)?;
    let props = ole.stream(FILE_PROPERTY_STREAM).ok_or_else(|| {
        Error::invalid(
            VendorFormat::ShimadzuLcd,
            Kind::missing(FILE_PROPERTY_STREAM),
        )
    })?;
    let props = parse_properties(&props);
    Ok(ShimadzuRun::read(&ole, &props))
}

pub(crate) fn read_lcm(data: &[u8]) -> Result<InstrumentReading> {
    let ole = CompoundFile::parse(data)?;
    if !stream_names(ole.streams()).any(|name| name.starts_with(GUMM_PREFIX)) {
        return Err(Error::invalid(
            VendorFormat::ShimadzuLcm,
            Kind::missing("GUMM_Information method streams"),
        ));
    }
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ShimadzuLcm,
        instrument: Some(parse_instrument(&ole)),
        method: parse_method(&ole, &read_optional_properties(&ole)),
        ..InstrumentReading::default()
    })
}

pub(crate) fn read_lcd(data: &[u8]) -> Result<InstrumentReading> {
    let ole = CompoundFile::parse(data)?;
    let run = ShimadzuRun::read(&ole, &read_optional_properties(&ole));
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ShimadzuLcd,
        acquired_at: run.injected,
        sample_name: run.sample_name,
        instrument: Some(run.instrument),
        method: run.method,
        peaks: run.peaks,
        traces: chromatogram_streams(stream_names(ole.streams()), |name| Ok(ole.stream(name)))?,
        ..InstrumentReading::default()
    })
}

impl ShimadzuRun {
    fn read(ole: &CompoundFile<'_>, props: &BTreeMap<String, String>) -> Self {
        let file_prop = |key: &str| {
            props
                .get(key)
                .map(|s| file_name(s))
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        };
        Self {
            injected: parse_filetime(
                props.get("dwLowDateTime").map(String::as_str),
                props.get("dwHighDateTime").map(String::as_str),
            ),
            sample_name: props
                .get("smpl_name")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && !is_masked(s))
                .map(ToOwned::to_owned),
            data_file: file_prop("datafile"),
            method_file: file_prop("methodfile"),
            instrument: parse_instrument(ole),
            method: parse_method(ole, props),
            peaks: read_best_peaks(ole),
        }
    }
}

fn read_optional_properties(ole: &CompoundFile<'_>) -> BTreeMap<String, String> {
    ole.stream(FILE_PROPERTY_STREAM)
        .map(|bytes| parse_properties(&bytes))
        .unwrap_or_default()
}

fn parse_properties(stream: &[u8]) -> BTreeMap<String, String> {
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
    latin_1(raw)
}

fn parse_filetime(low: Option<&str>, high: Option<&str>) -> Option<String> {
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

    let fraction = if subsec_us == 0 {
        String::new()
    } else {
        format!(".{subsec_us:06}")
    };
    Some(format_unix_timestamp(
        total_secs - FILETIME_UNIX_EPOCH_SECS,
        0,
        'T',
        &format!("{fraction}+00:00"),
    ))
}

fn parse_inj_vol(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix("@FtoX@") {
        let val = f64::from(f32::from_be_bytes(hex_array(hex)?));
        return (val.is_finite() && val >= 0.0).then(|| round_digits(val, 4));
    }
    let val: f64 = trimmed.parse().ok()?;
    (val.is_finite() && val >= 0.0).then_some(val)
}

fn parse_peak_table(stream: &[u8]) -> Vec<Peak> {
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

    let Some(rows) = (0..count)
        .map(|i| {
            let base = header + i * record_size;
            Some((
                read_i32_le(stream, base + 4)?,
                read_f64_le(stream, base + 8)?,
                read_f64_le(stream, base + 24)?,
            ))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Vec::new();
    };
    let total_area = rows.iter().fold(0.0, |total, &(_, area, _)| total + area);
    let denom = if total_area != 0.0 { total_area } else { 1.0 };
    rows.into_iter()
        .map(|(rt_ms, area, height)| Peak {
            rt_min: Some(round_digits(f64::from(rt_ms) / 60_000.0, 3)),
            area: Some(area),
            area_pct: Some(round_digits(area / denom * 100.0, 2)),
            height: Some(height),
            compound: None,
            x: None,
        })
        .collect()
}

fn decode_deltas(sub_block: &[u8], base: usize) -> Result<Vec<i64>> {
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
            return Err(
                bad_trace(format!("delta sign digit {digit} exceeds 4-byte encoding")).at(base + i),
            );
        }
        let size = 1 + usize::from(digit / 2);
        let Some(tail) = sub_block.get(i + 1..i + size) else {
            return Err(Error::invalid(
                VendorFormat::ShimadzuLcd,
                Kind::Truncated {
                    need: size,
                    have: sub_block.len() - i,
                },
            )
            .at(base + i));
        };
        let raw = tail
            .iter()
            .fold(i64::from(lead & 0x0F), |raw, &b| (raw << 8) | i64::from(b));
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

fn parse_trace(stream: &[u8]) -> Result<(Vec<f64>, Vec<i64>)> {
    let interval_ms = read_u32_le(stream, 4).unwrap_or(0);
    let count = read_u32_le(stream, 8).unwrap_or(0) as usize;
    let declared_len = read_i32_le(stream, 12).unwrap_or(0);
    let end = usize::try_from(declared_len)
        .map_err(|_| bad_trace(format!("negative byte length {declared_len}")).at(12))?
        .min(stream.len());

    let mut values = Vec::with_capacity(count.min(65_536));
    let mut pos = TRACE_HEADER_LEN;

    while values.len() < count && pos + 2 <= end {
        let block_len = read_u16_le(stream, pos).unwrap_or(0) as usize;
        let block_end = (pos + 2 + block_len).min(stream.len());
        if pos + 2 > block_end {
            break;
        }
        let sub = decode_deltas(&stream[pos + 2..block_end], pos + 2)?;
        values.extend_from_slice(&sub);
        pos = pos.saturating_add(block_len + 4);
    }

    values.truncate(count);
    let step_min = f64::from(interval_ms) / 60_000.0;
    let minutes = (0..values.len()).map(|idx| idx as f64 * step_min).collect();
    Ok((minutes, values))
}

fn bad_trace(text: String) -> Error {
    Error::invalid(VendorFormat::ShimadzuLcd, Kind::malformed(text))
}

pub fn chromatograms_ranged(src: &mut impl ReadAt) -> Result<Vec<Trace>> {
    let streams = ole::read_streams(src)?;
    let by_name: BTreeMap<&str, &StreamInfo> =
        streams.iter().map(|s| (s.name.as_str(), s)).collect();
    let mut prefetched = Vec::new();
    chromatogram_streams(streams.iter().map(|s| s.name.as_str()), |name| {
        let Some(&stream) = by_name.get(name) else {
            return Ok(None);
        };
        let family = TraceFamily::of(name);
        if !prefetched.contains(&family) {
            src.prefetch(&family.extents(&streams))?;
            prefetched.push(family);
        }
        Ok(Some(Cow::Owned(ole::read_stream(src, stream)?)))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    fn extents(self, streams: &[StreamInfo]) -> Vec<(usize, usize)> {
        streams
            .iter()
            .filter(|s| Self::of(&s.name) == self)
            .flat_map(|s| s.extents.iter().copied())
            .collect()
    }
}

fn channel_number(name: &str) -> Option<usize> {
    let suffix = name.strip_prefix(CHANNEL_PREFIX)?;
    if !is_ascii_digits(suffix.as_bytes()) {
        return None;
    }
    suffix.parse::<usize>().ok().filter(|&n| n > 0)
}

fn stream_names(streams: &[StreamInfo]) -> impl Iterator<Item = &str> {
    streams.iter().map(|s| s.name.as_str())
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
    let (minutes, raw_values) =
        parse_trace(&raw_stream).map_err(|err| err.in_file(stream_name.to_owned()))?;
    if raw_values.is_empty() {
        return Ok(None);
    }

    let (scale, unit) = stream(status_name)?
        .and_then(|status| parse_status_record(&status, status_index))
        .unwrap_or((1.0, String::new()));

    let (label, y_unit) = if unit.is_empty() {
        (base_label.to_owned(), "intensity".to_owned())
    } else {
        (format!("{base_label} ({unit})"), unit)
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
        ..Trace::default()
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
    Some((cf_norm / vf_norm, latin_1(unit_bytes).trim().to_owned()))
}

fn read_best_peaks(ole: &CompoundFile<'_>) -> Vec<Peak> {
    let mut tables: Vec<&str> = stream_names(ole.streams())
        .filter_map(|path| {
            let name = path.strip_prefix(PROCESSED_STORAGE)?.strip_prefix('/')?;
            (!name.contains('/') && name.starts_with("PT-")).then_some(name)
        })
        .collect();
    tables.sort_unstable();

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

fn parse_instrument(ole: &CompoundFile<'_>) -> String {
    ole.stream(GUM_CONFIG_STREAM)
        .and_then(|config| parse_gumm_xml(&decode_utf16le(&config)).model_name)
        .filter(|model| !is_masked(model))
        .map_or_else(
            || "Shimadzu".to_owned(),
            |model| format!("Shimadzu {model}"),
        )
}

fn parse_method(ole: &CompoundFile<'_>, props: &BTreeMap<String, String>) -> InstrumentMethod {
    let mut method = InstrumentMethod::default();

    if let Some(lc_bytes) = ole.stream(LC_METHOD_STREAM) {
        let lc = parse_gumm_xml(&decode_utf16le(&lc_bytes));
        method.flow_rate_ml_min = ["PumpA_Flow", "LPGE$tflow", "ISO$aflow", "Flow"]
            .into_iter()
            .find_map(|key| lc.float(key).filter(|&f| f > 0.0))
            .map(|f| round_digits(f, 4));

        if lc.float("OVEN$use").is_none_or(|u| u > 0.0) {
            method.column_temp_c = lc
                .float("OVEN$ovent")
                .filter(|&t| t > 0.0)
                .map(|t| round_digits(t, 4));
        }

        method.wavelength_nm = lc.wavelength();

        let initial = [
            ("PumpA_BConc", "LPGE$bconc"),
            ("PumpA_CConc", "LPGE$cconc"),
            ("PumpA_DConc", "LPGE$dconc"),
        ]
        .map(|(pump, lpge)| lc.float(pump).or_else(|| lc.float(lpge)));
        method.gradient = build_gradient(initial, &lc.events);
        method.solvents = solvents(&lc, &method.gradient);
    }

    if let Some(pda_bytes) = ole.stream(PDA_METHOD_STREAM) {
        let pda = parse_gumm_xml(&decode_utf16le(&pda_bytes));
        if let Some(wl) = pda.wavelength() {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdType {
    Decimal,
    HexF32,
    HexF64,
    Other,
}

impl UpdType {
    fn of(code: &str) -> Self {
        match code {
            "0" | "1" | "2" | "3" => Self::Decimal,
            "4" => Self::HexF32,
            "5" => Self::HexF64,
            _ => Self::Other,
        }
    }
}

struct Upd {
    val: String,
    kind: Option<UpdType>,
}

impl Upd {
    fn of(node: Node<'_, '_>) -> Self {
        Self {
            val: child_text(node, "Val").unwrap_or_default().into_owned(),
            kind: child_text(node, "Type")
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(UpdType::of),
        }
    }

    fn float(&self) -> Option<f64> {
        decode_upd_float(&self.val, self.kind)
    }
}

#[derive(Clone, Copy)]
enum Pump {
    B,
    C,
    D,
}

enum Action {
    Set(Pump, f64),
    Stop,
    Other,
}

struct TimeEvent {
    time_min: f64,
    action: Action,
}

#[derive(Default)]
struct GummData {
    model_name: Option<String>,
    params: BTreeMap<String, Upd>,
    events: Vec<TimeEvent>,
}

impl GummData {
    fn float(&self, key: &str) -> Option<f64> {
        self.params.get(key)?.float()
    }

    fn wavelength(&self) -> Option<f64> {
        [
            "2DCH_Wavelength#1",
            "PDA$wavelen1",
            "SPD$wavelen1",
            "DetectorA_Wavelength1",
        ]
        .into_iter()
        .find_map(|k| self.float(k))
        .filter(|&w| w > 0.0)
        .map(normalize_wavelength_nm)
    }
}

fn parse_gumm_xml(xml: &str) -> GummData {
    let Ok(doc) = parse_xml(xml, VendorFormat::ShimadzuLcd) else {
        return GummData::default();
    };

    let model_name = elements(doc.root(), "ModelName").find_map(trimmed_text);

    let mut params = BTreeMap::new();
    for node in doc.descendants().filter(|n| {
        n.is_element() && matches!(n.tag_name().name(), "UPD" | "TPD") && !in_scl_timeprog_tpld(*n)
    }) {
        let upd = Upd::of(node);
        if upd.val.is_empty() && upd.kind.is_none() {
            continue;
        }
        let id = node.attribute("ID").unwrap_or("").to_owned();
        params.entry(id).or_insert(upd);
    }

    let events = elements(doc.root(), "TP")
        .filter(|n| n.attribute("PgN") == Some("SCL$TIMEPROG"))
        .flat_map(|tp| elements(tp, "TPLD"))
        .filter_map(parse_tpld_event)
        .collect();

    GummData {
        model_name,
        params,
        events,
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

fn parse_tpld_event(tpld: Node<'_, '_>) -> Option<TimeEvent> {
    let field = |want: &str| {
        tpld.descendants()
            .rfind(|n| {
                n.is_element()
                    && matches!(n.tag_name().name(), "UPD" | "TPD")
                    && n.attribute("ID") == Some(want)
            })
            .map(Upd::of)
    };
    let time_min = field("TMPGtime")?.float()?;
    let code = field("TMPGcode")?.val.trim().parse::<i32>().ok()?;
    let value = || field("TMPGdata").and_then(|upd| upd.float()).unwrap_or(0.0);
    let action = match code {
        5 => Action::Set(Pump::B, value()),
        6 => Action::Set(Pump::C, value()),
        7 => Action::Set(Pump::D, value()),
        97 => Action::Stop,
        _ => Action::Other,
    };
    Some(TimeEvent { time_min, action })
}

fn solvents(lc: &GummData, gradient: &[GradientStep]) -> Vec<String> {
    let labels: [Option<String>; 4] = [1, 2, 3, 4].map(|n| {
        lc.params
            .get(&format!("PumpA_MobilePhaseName#{n}A"))
            .map(|upd| upd.val.trim())
            .filter(|s| !s.is_empty() && !is_masked(s))
            .map(str::to_owned)
    });
    let mut active = [false; 4];
    for step in gradient {
        let percentages = [step.a_pct(), step.b_pct, step.c_pct, step.d_pct];
        for (used, pct) in active.iter_mut().zip(percentages) {
            *used |= pct > 1e-6;
        }
    }
    let any_labeled = labels
        .iter()
        .zip(active)
        .any(|(name, used)| used && name.is_some());
    let mut seen = BTreeSet::new();
    labels
        .into_iter()
        .zip(active)
        .filter(|(_, used)| !any_labeled || *used)
        .filter_map(|(name, _)| name)
        .filter(|name| seen.insert(name.to_lowercase()))
        .collect()
}

fn build_gradient(initial: [Option<f64>; 3], events: &[TimeEvent]) -> Vec<GradientStep> {
    let is_set = |e: &TimeEvent| matches!(e.action, Action::Set(..));
    let has_conc_events = events.iter().any(is_set);
    if !has_conc_events && initial.iter().all(Option::is_none) {
        return Vec::new();
    }

    let mut pct = initial.map(|v| round_digits(v.unwrap_or(0.0), 3));
    let step = |time_min, [b_pct, c_pct, d_pct]: [f64; 3]| GradientStep {
        time_min,
        b_pct,
        c_pct,
        d_pct,
    };

    let mut steps: Vec<GradientStep> = Vec::new();
    if !events
        .first()
        .is_some_and(|e| e.time_min == 0.0 && is_set(e))
    {
        steps.push(step(0.0, pct));
    }

    for event in events {
        let time_min = round_digits(event.time_min, 3);
        match event.action {
            Action::Set(pump, value) => pct[pump as usize] = round_digits(value, 3),
            Action::Stop if has_conc_events => {
                if steps.last().is_some_and(|last| time_min > last.time_min) {
                    steps.push(step(time_min, pct));
                }
                continue;
            }
            Action::Stop | Action::Other => continue,
        }

        match steps.last_mut() {
            Some(last) if (last.time_min - time_min).abs() < 1e-6 => {
                *last = step(last.time_min, pct);
            }
            _ => steps.push(step(time_min, pct)),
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

fn decode_upd_float(val: &str, kind: Option<UpdType>) -> Option<f64> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return None;
    }
    match kind {
        Some(UpdType::HexF32) => le_hex_f32(trimmed).or_else(|| trimmed.parse().ok()),
        Some(UpdType::HexF64) => le_hex_f64(trimmed).or_else(|| trimmed.parse().ok()),
        Some(UpdType::Decimal) => trimmed.parse().ok(),
        None | Some(UpdType::Other) => match trimmed.len() {
            8 if looks_like_hex_float(trimmed) => le_hex_f32(trimmed),
            16 if looks_like_hex_float(trimmed) => le_hex_f64(trimmed),
            _ => trimmed.parse().ok(),
        },
    }
    .filter(|v| v.is_finite())
}

fn looks_like_hex_float(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
        && (s.bytes().any(|b| b.is_ascii_alphabetic()) || s.starts_with("0000"))
}

fn hex_array<const N: usize>(s: &str) -> Option<[u8; N]> {
    decode_hex(s.as_bytes())?.try_into().ok()
}

fn le_hex_f32(s: &str) -> Option<f64> {
    hex_array(s).map(f32::from_le_bytes).map(f64::from)
}

fn le_hex_f64(s: &str) -> Option<f64> {
    hex_array(s).map(f64::from_le_bytes)
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_masked(s: &str) -> bool {
    let trimmed = s.trim();
    !trimmed.is_empty() && trimmed.bytes().all(|b| b == b'X')
}

#[cfg(test)]
mod tests;
