mod channel;
pub(crate) mod decimal;
pub(crate) mod document;
mod name;
mod values;
pub(crate) mod vocabulary;

use serde::{Deserialize, Serialize};

use self::document::AndiDocument;
use self::document::{Data, Values, Variable};
use crate::binary::round_digits;
use crate::error::{Kind, Result};
use crate::export::Stored;
use crate::export::andi::Channel;
pub(crate) use crate::netcdf::NetCdfVersion;
#[cfg(test)]
pub(crate) use crate::netcdf::{DropKind, NcType};
use crate::netcdf::{bad, malformed};
use crate::types::{
    InstrumentMethod, InstrumentReading, Peak, Raw, Technique, Trace, VendorFormat,
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct AndiPeak {
    pub(crate) rt_min: Option<f64>,
    pub(crate) area: Option<f64>,
    pub(crate) area_pct: Option<f64>,
    pub(crate) height: Option<f64>,
    pub(crate) width_min: Option<f64>,
    pub(crate) start_time_min: Option<f64>,
    pub(crate) end_time_min: Option<f64>,
    pub(crate) compound: Option<String>,
}

impl From<AndiPeak> for Peak {
    fn from(peak: AndiPeak) -> Self {
        Self {
            rt_min: peak.rt_min,
            area: peak.area,
            area_pct: peak.area_pct,
            height: peak.height,
            compound: peak.compound,
            start: peak.start_time_min,
            end: peak.end_time_min,
            x: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AndiDataset {
    pub(crate) version: NetCdfVersion,
    pub(crate) sample_name: Option<String>,
    pub(crate) operator_name: Option<String>,
    pub(crate) detection_method_name: Option<String>,
    pub(crate) injection_date_time_stamp: Option<String>,
    pub(crate) acquired_at: Option<String>,
    pub(crate) detector_name: Option<String>,
    pub(crate) experiment_title: Option<String>,
    pub(crate) source_file_reference: Option<String>,
    pub(crate) detector_unit: Option<String>,
    pub(crate) delay_time_s: Option<f64>,
    pub(crate) run_time_length_s: Option<f64>,
    pub(crate) sampling_interval_s: Option<f64>,
    pub(crate) peaks: Vec<AndiPeak>,
    pub(crate) traces: Vec<Trace>,
}

pub(crate) fn parse_cdf(data: &[u8]) -> Result<AndiDataset> {
    parse(data).map(|(dataset, _)| dataset)
}

fn parse(data: &[u8]) -> Result<(AndiDataset, Option<Channel>)> {
    let document = document::parse(data)?;
    Ok((from_document(&document)?, document.channel()))
}

fn from_document(doc: &AndiDocument) -> Result<AndiDataset> {
    let global_str = |name: &str| doc.global(name).and_then(text);
    let mut dataset = AndiDataset {
        version: doc.version,
        sample_name: global_str("sample_name"),
        operator_name: global_str("operator_name"),
        detection_method_name: global_str("detection_method_name"),
        injection_date_time_stamp: global_str("injection_date_time_stamp"),
        acquired_at: global_str("injection_date_time_stamp")
            .or_else(|| global_str("dataset_date_time_stamp"))
            .map(|raw| normalize_andi_timestamp(&raw)),
        detector_name: global_str("detector_name"),
        experiment_title: global_str("experiment_title"),
        source_file_reference: global_str("source_file_reference"),
        detector_unit: global_str("detector_unit").or_else(|| {
            doc.signal()
                .and_then(|v| v.attribute("units"))
                .and_then(text)
        }),
        delay_time_s: doc.seconds("actual_delay_time"),
        run_time_length_s: doc.seconds("actual_run_time_length"),
        sampling_interval_s: doc.seconds("actual_sampling_interval"),
        peaks: Vec::new(),
        traces: Vec::new(),
    };
    dataset
        .traces
        .extend(build_chromatogram_trace(doc, &dataset)?);
    dataset.peaks = parse_peak_table(doc)?;
    Ok(dataset)
}

pub(crate) fn read_cdf(data: &[u8]) -> Result<InstrumentReading> {
    let (dataset, channel) = parse(data)?;
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::AndiCdf,
        acquired_at: dataset.acquired_at,
        sample_name: dataset.sample_name,
        instrument: dataset.detector_name,
        method: InstrumentMethod {
            name: dataset.detection_method_name,
            ..InstrumentMethod::default()
        },
        peaks: dataset.peaks.into_iter().map(Peak::from).collect(),
        traces: dataset.traces,
        data_file: dataset.source_file_reference,
        logins: dataset.operator_name.into_iter().collect(),
        raw: Raw(channel.map(Stored::Channel)),
        ..InstrumentReading::default()
    })
}

fn build_chromatogram_trace(doc: &AndiDocument, dataset: &AndiDataset) -> Result<Option<Trace>> {
    let Some(ord_var) = doc.signal() else {
        return Ok(None);
    };
    let ys = numbers(ord_var)?;
    if ys.is_empty() {
        return Ok(None);
    }

    let explicit_times_min = minutes(doc, "raw_data_retention");
    let uniform_min = doc.uniform_minutes();

    let mut points = Vec::with_capacity(ys.len());
    for (idx, &y) in ys.iter().enumerate() {
        let Some(y) = y.filter(|y| y.is_finite()) else {
            continue;
        };
        let listed = explicit_times_min
            .as_ref()
            .and_then(|times| times.get(idx).copied().flatten());
        let Some(x) = listed.or_else(|| {
            uniform_min.map(|(delay, step)| round_digits(delay + (idx as f64) * step, 6))
        }) else {
            continue;
        };
        points.push((x, y));
    }

    if points.is_empty() {
        return Ok(None);
    }

    let label = dataset
        .detector_name
        .as_ref()
        .or(dataset.experiment_title.as_ref());
    Ok(Some(Trace {
        label: label.map_or("Chromatogram", String::as_str).to_owned(),
        x_unit: "min".to_owned(),
        y_unit: dataset
            .detector_unit
            .as_deref()
            .unwrap_or("intensity")
            .to_owned(),
        points,
        ..Trace::default()
    }))
}

fn parse_peak_table(doc: &AndiDocument) -> Result<Vec<AndiPeak>> {
    let rts = minutes(doc, "peak_retention_time").unwrap_or_default();
    let areas = column(doc, "peak_area")?;
    let area_pcts = column(doc, "peak_area_percent")?;
    let heights = column(doc, "peak_height")?;
    let widths = minutes(doc, "peak_width").unwrap_or_default();
    let starts = minutes(doc, "peak_start_time").unwrap_or_default();
    let ends = minutes(doc, "peak_end_time").unwrap_or_default();
    let names = var_strings(doc, "peak_name");

    let count = [
        rts.len(),
        areas.len(),
        area_pcts.len(),
        heights.len(),
        widths.len(),
        starts.len(),
        ends.len(),
        names.len(),
    ]
    .into_iter()
    .max()
    .unwrap_or(0);

    let mut peaks = Vec::with_capacity(count);
    for i in 0..count {
        let compound = names
            .get(i)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let peak = AndiPeak {
            rt_min: rts.get(i).copied().flatten(),
            area: areas.get(i).copied().flatten(),
            area_pct: area_pcts.get(i).copied().flatten(),
            height: heights.get(i).copied().flatten(),
            width_min: widths.get(i).copied().flatten(),
            start_time_min: starts.get(i).copied().flatten(),
            end_time_min: ends.get(i).copied().flatten(),
            compound,
        };
        if peak != AndiPeak::default() {
            peaks.push(peak);
        }
    }
    Ok(peaks)
}

fn text(values: &Values) -> Option<String> {
    let Values::Chars(chars) = values else {
        return None;
    };
    let text = chars.value.text();
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn var_strings(doc: &AndiDocument, name: &str) -> Vec<String> {
    let Some(Data::Rows(rows)) = doc.variable(name).map(|v| &v.data) else {
        return Vec::new();
    };
    rows.iter()
        .map(|r| r.value.text().trim().to_owned())
        .collect()
}

fn numbers(var: &Variable) -> Result<Vec<Option<f64>>> {
    var.values().ok_or_else(|| {
        malformed(format!(
            "variable '{}' is NC_CHAR, expected numeric",
            var.name
        ))
    })
}

fn column(doc: &AndiDocument, name: &str) -> Result<Vec<Option<f64>>> {
    doc.variable(name).map_or_else(|| Ok(Vec::new()), numbers)
}

fn minutes(doc: &AndiDocument, name: &str) -> Option<Vec<Option<f64>>> {
    Some(
        doc.minutes(name)?
            .into_iter()
            .map(|v| v.map(|v| round_digits(v, 6)))
            .collect(),
    )
}

fn normalize_andi_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let Some((stamp, rest)) = trimmed
        .split_at_checked(14)
        .filter(|&(stamp, _)| digits(stamp))
    else {
        return trimmed.to_owned();
    };
    let rest = rest.trim();
    let tz = match rest.as_bytes() {
        [] | [b'z' | b'Z'] => "Z".to_owned(),
        [b'+' | b'-', _, _, _, _] if digits(&rest[1..]) => {
            format!("{}:{}", &rest[..3], &rest[3..])
        }
        [b'+' | b'-', _, _, b':', _, _] if digits(&rest[1..3]) && digits(&rest[4..]) => {
            rest.to_owned()
        }
        _ => return trimmed.to_owned(),
    };
    format!(
        "{}-{}-{}T{}:{}:{}{tz}",
        &stamp[..4],
        &stamp[4..6],
        &stamp[6..8],
        &stamp[8..10],
        &stamp[10..12],
        &stamp[12..]
    )
}
