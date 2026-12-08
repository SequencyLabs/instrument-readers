//! Pure-Rust ANDI Chromatography (ASTM E1947) reader.
//!
//! Extracts chromatography metadata, detector traces, and integrated peak tables from classic
//! (`CDF\x01`) and 64-bit offset (`CDF\x02`) netCDF-3 files. Every value comes from the file's typed
//! document ([`document::read_document`]), so a file the document refuses is refused here too. Every number is read
//! through [`document::Variable::values`], which applies the scaling, fill and range attributes. Each text the dataset
//! gives is a text slot's value in the review store the reader returns beside the document. The document's
//! `ALLOWED_DROPPED`, on its `crate::document::Document` implementation, names each kind of run it drops and why.

mod contract;
pub mod decimal;
pub mod document;
mod grammar;
mod name;
mod values;
pub(crate) mod vocabulary;

use serde::{Deserialize, Serialize};

use self::document::{AndiDocument, Data, Values, Variable};
use crate::binary::round_digits;
use crate::document::{Decoded, ReviewTexts};
use crate::error::Result;
use crate::netcdf::invalid;
pub use crate::netcdf::{DropKind, NcType, NetCdfVersion};
use crate::types::{InstrumentMethod, InstrumentReading, Peak, Technique, Trace, VendorFormat};

/// Integrated peak extracted from an ANDI Chromatography `.cdf` peak table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AndiPeak {
    /// Retention time at the peak apex in minutes.
    pub rt_min: Option<f64>,
    /// Integrated peak area in detector units.
    pub area: Option<f64>,
    /// Relative area percentage across integrated peaks.
    pub area_pct: Option<f64>,
    /// Peak height above baseline in detector units.
    pub height: Option<f64>,
    /// Peak width in minutes, when present.
    pub width_min: Option<f64>,
    /// Peak start time in minutes, when present.
    pub start_time_min: Option<f64>,
    /// Peak end time in minutes, when present.
    pub end_time_min: Option<f64>,
    /// Compound name assigned to this peak, when present.
    pub compound: Option<String>,
}

impl AndiPeak {
    /// Converts this ANDI peak into the crate's unified [`Peak`].
    #[must_use]
    pub fn into_peak(self) -> Peak {
        Peak {
            rt_min: self.rt_min,
            area: self.area,
            area_pct: self.area_pct,
            height: self.height,
            compound: self.compound,
        }
    }
}

/// Full parsed ANDI Chromatography netCDF-3 dataset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AndiDataset {
    /// NetCDF-3 binary format version (`CDF\x01` or `CDF\x02`).
    pub version: NetCdfVersion,
    /// Sample name from the `sample_name` global attribute.
    pub sample_name: Option<String>,
    /// Operator name from `operator_name`.
    pub operator_name: Option<String>,
    /// Detection method name from `detection_method_name`.
    pub detection_method_name: Option<String>,
    /// Raw `injection_date_time_stamp` global attribute, when present.
    pub injection_date_time_stamp: Option<String>,
    /// Normalized acquisition timestamp from `dataset_date_time_stamp` or `injection_date_time_stamp`.
    pub acquired_at: Option<String>,
    /// Detector name from `detector_name`.
    pub detector_name: Option<String>,
    /// Experiment title from `experiment_title`.
    pub experiment_title: Option<String>,
    /// Source file reference from `source_file_reference`.
    pub source_file_reference: Option<String>,
    /// Detector signal unit from `detector_unit`.
    pub detector_unit: Option<String>,
    /// Acquisition delay time in seconds (`actual_delay_time`).
    pub delay_time_s: Option<f64>,
    /// Total run duration in seconds (`actual_run_time_length`).
    pub run_time_length_s: Option<f64>,
    /// Sampling interval in seconds (`actual_sampling_interval`).
    pub sampling_interval_s: Option<f64>,
    /// Integrated peaks from the ANDI peak table.
    pub peaks: Vec<AndiPeak>,
    /// Extracted chromatogram traces.
    pub traces: Vec<Trace>,
}

/// Parses an ANDI Chromatography netCDF-3 `.cdf` buffer into an [`AndiDataset`].
pub fn parse_cdf(data: &[u8]) -> Result<AndiDataset> {
    let Decoded { document, review } = document::read_document(data)?;
    from_document(&document, &review)
}

/// The dataset a decoded ANDI document and its review store give.
fn from_document(doc: &AndiDocument, review: &ReviewTexts) -> Result<AndiDataset> {
    let global_str = |name: &str| doc.global(name).and_then(|v| text(v, review));
    let sample_name = global_str("sample_name");
    let operator_name = global_str("operator_name");
    let detection_method_name = global_str("detection_method_name");
    let injection_date_time_stamp = global_str("injection_date_time_stamp");
    let acquired_at = global_str("dataset_date_time_stamp")
        .or_else(|| global_str("injection_date_time_stamp"))
        .map(|raw| normalize_andi_timestamp(&raw));
    let detector_name = global_str("detector_name");
    let experiment_title = global_str("experiment_title");
    let source_file_reference = global_str("source_file_reference");
    let detector_unit = global_str("detector_unit")
        .or_else(|| doc.signal().and_then(|v| var_attr_str(v, "units", review)));

    let delay_time_s = doc.seconds("actual_delay_time");
    let run_time_length_s = doc.seconds("actual_run_time_length");
    let sampling_interval_s = doc.seconds("actual_sampling_interval");

    let mut traces = Vec::new();
    if let Some(trace) = build_chromatogram_trace(
        doc,
        detector_name.as_deref(),
        experiment_title.as_deref(),
        detector_unit.as_deref(),
    )? {
        traces.push(trace);
    }

    let peaks = parse_peak_table(doc, review)?;

    Ok(AndiDataset {
        version: doc.version,
        sample_name,
        operator_name,
        detection_method_name,
        injection_date_time_stamp,
        acquired_at,
        detector_name,
        experiment_title,
        source_file_reference,
        detector_unit,
        delay_time_s,
        run_time_length_s,
        sampling_interval_s,
        peaks,
        traces,
    })
}

/// Parses an ANDI Chromatography netCDF-3 `.cdf` file into a unified [`InstrumentReading`].
pub fn read_cdf(data: &[u8]) -> Result<InstrumentReading> {
    let dataset = parse_cdf(data)?;
    let method_name = dataset
        .experiment_title
        .clone()
        .or_else(|| dataset.source_file_reference.clone());

    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::AndiCdf,
        acquired_at: dataset.acquired_at,
        sample_name: dataset.sample_name.or(dataset.experiment_title),
        instrument: dataset.detector_name,
        method: InstrumentMethod {
            name: method_name,
            ..InstrumentMethod::default()
        },
        peaks: dataset.peaks.into_iter().map(AndiPeak::into_peak).collect(),
        traces: dataset.traces,
    })
}

/// The detector trace, with its times in minutes by `AndiDocument::time_unit`: each point at its listed time, else at
/// the stored delay plus its index times the stored sampling interval. A point with neither is left out: no time is
/// derived in their place.
fn build_chromatogram_trace(
    doc: &AndiDocument,
    detector_name: Option<&str>,
    experiment_title: Option<&str>,
    detector_unit: Option<&str>,
) -> Result<Option<Trace>> {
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

    let label = detector_name
        .or(experiment_title)
        .unwrap_or("Chromatogram")
        .to_owned();
    let y_unit = detector_unit.unwrap_or("intensity").to_owned();

    Ok(Some(Trace {
        label,
        x_unit: "min".to_owned(),
        y_unit,
        points,
    }))
}

fn parse_peak_table(doc: &AndiDocument, review: &ReviewTexts) -> Result<Vec<AndiPeak>> {
    let rts = minutes(doc, "peak_retention_time").unwrap_or_default();
    let areas = read_optional_num_vec(doc, "peak_area")?.unwrap_or_default();
    let area_pcts = read_optional_num_vec(doc, "peak_area_percent")?.unwrap_or_default();
    let heights = read_optional_num_vec(doc, "peak_height")?.unwrap_or_default();
    let widths = minutes(doc, "peak_width").unwrap_or_default();
    let starts = minutes(doc, "peak_start_time").unwrap_or_default();
    let ends = minutes(doc, "peak_end_time").unwrap_or_default();
    let names = var_strings(doc, "peak_name", review);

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
        if peak.rt_min.is_some()
            || peak.area.is_some()
            || peak.area_pct.is_some()
            || peak.height.is_some()
            || peak.width_min.is_some()
            || peak.start_time_min.is_some()
            || peak.end_time_min.is_some()
            || peak.compound.is_some()
        {
            peaks.push(peak);
        }
    }
    Ok(peaks)
}

/// The text of a value, trimmed, or None when it is not text or is blank.
fn text(values: &Values, review: &ReviewTexts) -> Option<String> {
    let Values::Chars(chars) = values else {
        return None;
    };
    let text = chars.value.text(review);
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn var_attr_str(var: &Variable, name: &str, review: &ReviewTexts) -> Option<String> {
    var.attribute(name).and_then(|v| text(v, review))
}

/// The rows of a `CHAR` variable, each trimmed, or empty when the variable is absent.
fn var_strings(doc: &AndiDocument, name: &str, review: &ReviewTexts) -> Vec<String> {
    let Some(Data::Rows(rows)) = doc.variable(name).map(|v| &v.data) else {
        return Vec::new();
    };
    rows.iter()
        .map(|r| r.value.text(review).trim().to_owned())
        .collect()
}

/// Every element of a numeric variable, read through `Variable::values`: None where it holds no value.
fn numbers(var: &Variable) -> Result<Vec<Option<f64>>> {
    var.values().ok_or_else(|| {
        invalid(format!(
            "variable '{}' is NC_CHAR, expected numeric",
            var.name
        ))
    })
}

fn read_optional_num_vec(doc: &AndiDocument, name: &str) -> Result<Option<Vec<Option<f64>>>> {
    let Some(var) = doc.variable(name) else {
        return Ok(None);
    };
    numbers(var).map(Some)
}

/// Each value of time variable `name` in minutes, by `AndiDocument::minutes`, rounded to six decimals.
fn minutes(doc: &AndiDocument, name: &str) -> Option<Vec<Option<f64>>> {
    Some(
        doc.minutes(name)?
            .into_iter()
            .map(|v| v.map(|v| round_digits(v, 6)))
            .collect(),
    )
}

/// Normalizes an ASTM E1947 compact timestamp (`YYYYMMDDhhmmss[±hhmm|Z]`) to RFC 3339 when possible.
fn normalize_andi_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 14 && bytes[..14].iter().all(u8::is_ascii_digit) {
        let year = &trimmed[0..4];
        let month = &trimmed[4..6];
        let day = &trimmed[6..8];
        let hour = &trimmed[8..10];
        let min = &trimmed[10..12];
        let sec = &trimmed[12..14];
        let rest = trimmed[14..].trim();
        let tz = if rest.is_empty() || rest.eq_ignore_ascii_case("z") {
            "Z".to_owned()
        } else if rest.len() == 5
            && (rest.starts_with('+') || rest.starts_with('-'))
            && rest[1..].bytes().all(|b| b.is_ascii_digit())
        {
            format!("{}:{}", &rest[0..3], &rest[3..5])
        } else if rest.len() == 6
            && (rest.starts_with('+') || rest.starts_with('-'))
            && rest.as_bytes()[3] == b':'
            && rest[1..3].bytes().all(|b| b.is_ascii_digit())
            && rest[4..6].bytes().all(|b| b.is_ascii_digit())
        {
            rest.to_owned()
        } else {
            return trimmed.to_owned();
        };
        return format!("{year}-{month}-{day}T{hour}:{min}:{sec}{tz}");
    }
    trimmed.to_owned()
}
