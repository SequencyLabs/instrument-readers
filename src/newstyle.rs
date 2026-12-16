use std::collections::BTreeMap;

use crate::binary::{decode_text_auto, file_name, round_digits};
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentReading, Peak, Technique, Trace, VendorFormat};
use crate::xml::{elements, parse_xml, text_content};

const DEFAULT_SAMPLING_RATE_PER_MS: f64 = 0.01;

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::NewstyleNu3000, kind)
}

struct ParsedIcm {
    sampling_rate_per_ms: f64,
    peaks: Vec<Peak>,
}

struct ParsedDataFile {
    y_unit: String,
    values: Vec<f64>,
}

pub(crate) fn read_data(data: &[u8]) -> Result<InstrumentReading> {
    let trace = build_trace(
        "UV".to_owned(),
        parse_data_xml(data)?,
        DEFAULT_SAMPLING_RATE_PER_MS,
    );
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::NewstyleNu3000,
        traces: vec![trace],
        ..InstrumentReading::default()
    })
}

pub(crate) fn read_icm(data: &[u8]) -> Result<InstrumentReading> {
    let parsed = parse_icm_xml(data)?;
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::NewstyleNu3000,
        peaks: parsed.peaks,
        ..InstrumentReading::default()
    })
}

#[derive(Default)]
struct StemFiles<'a> {
    data: Option<&'a [u8]>,
    filter_data: Option<&'a [u8]>,
    icm: Option<&'a [u8]>,
}

pub(crate) fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let mut stems: BTreeMap<&str, StemFiles<'_>> = BTreeMap::new();
    let mut sys_files: Vec<&[u8]> = Vec::new();

    for &(path, bytes) in files {
        let base = file_name(path);
        let lower = base.to_ascii_lowercase();
        let suffixed = |suffix: &str| {
            lower
                .ends_with(suffix)
                .then(|| &base[..base.len() - suffix.len()])
        };
        if let Some(stem) = suffixed(".data") {
            stems.entry(stem).or_default().data = Some(bytes);
        } else if let Some(stem) = suffixed(".filterdata") {
            stems.entry(stem).or_default().filter_data = Some(bytes);
        } else if let Some(stem) = suffixed(".icm") {
            stems.entry(stem).or_default().icm = Some(bytes);
        } else if lower.ends_with(".sys") {
            sys_files.push(bytes);
        }
    }

    let instrument = sys_files.into_iter().find_map(parse_sys_instrument);
    let mut traces = Vec::new();
    let mut peaks = Vec::new();

    for (idx, stem) in stems.values().enumerate() {
        let icm = stem.icm.map(parse_icm_xml).transpose()?;
        let sampling_rate = icm
            .as_ref()
            .map_or(DEFAULT_SAMPLING_RATE_PER_MS, |p| p.sampling_rate_per_ms);

        if let Some(bytes) = stem.data.or(stem.filter_data) {
            traces.push(build_trace(
                format!("UV {}", idx + 1),
                parse_data_xml(bytes)?,
                sampling_rate,
            ));
        }

        if let Some(parsed_icm) = icm
            && peaks.is_empty()
        {
            peaks = parsed_icm.peaks;
        }
    }

    if traces.is_empty() && peaks.is_empty() {
        return Err(bad(Kind::missing(".Data, .FilterData or .icm file")));
    }

    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::NewstyleNu3000,
        instrument,
        peaks,
        traces,
        ..InstrumentReading::default()
    })
}

fn parse_data_xml(data: &[u8]) -> Result<ParsedDataFile> {
    let text = decode_text_auto(data);
    let doc = parse_xml(&text, VendorFormat::NewstyleNu3000)?;
    let root = doc.root_element();
    let tag = root.tag_name().name();
    if tag != "Data" && tag != "FilterData" {
        return Err(bad(Kind::malformed(format!(
            "root tag <{tag}>, expected <Data> or <FilterData>"
        ))));
    }
    let y_unit = root
        .attribute("unit")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("mAU")
        .to_owned();
    let body = text_content(root);
    let values: Vec<f64> = body
        .split_ascii_whitespace()
        .filter_map(|tok| tok.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .collect();
    if values.is_empty() {
        return Err(bad(Kind::malformed("no numeric points in <Data>")));
    }
    Ok(ParsedDataFile { y_unit, values })
}

fn parse_icm_xml(data: &[u8]) -> Result<ParsedIcm> {
    let text = decode_text_auto(data);
    let doc = parse_xml(&text, VendorFormat::NewstyleNu3000)?;
    let chrom = elements(doc.root(), "Chrom")
        .next()
        .ok_or_else(|| bad(Kind::missing("<Chrom> element")))?;

    let sampling_rate_per_ms = chrom
        .attribute("samplingRate")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|&v| v > 0.0 && v.is_finite())
        .unwrap_or(DEFAULT_SAMPLING_RATE_PER_MS);

    let mut peaks = Vec::new();
    for node in elements(chrom, "Peak") {
        let rt_min = elements(node, "Feature")
            .next()
            .and_then(|f| f.attribute("SummitIndex"))
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|idx| round_digits(idx / (sampling_rate_per_ms * 60_000.0), 4));
        let area = parse_opt_f64(node.attribute("AREA"));
        let area_pct = parse_opt_f64(node.attribute("AREA_PERCENT"));
        let height = parse_opt_f64(node.attribute("HEIGHT"));
        let compound = node
            .attribute("name")
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "N.A.")
            .map(ToOwned::to_owned);
        peaks.push(Peak {
            rt_min,
            area,
            area_pct,
            height,
            compound,
            ..Peak::default()
        });
    }

    Ok(ParsedIcm {
        sampling_rate_per_ms,
        peaks,
    })
}

fn parse_sys_instrument(data: &[u8]) -> Option<String> {
    let text = decode_text_auto(data);
    let doc = parse_xml(&text, VendorFormat::NewstyleNu3000).ok()?;
    let mut vendor: Option<String> = None;
    let mut devices = Vec::new();
    for dev in elements(doc.root(), "Device") {
        let cat = dev.attribute("Category").unwrap_or("");
        if matches!(cat, "Pump" | "Detector" | "Collector") {
            if vendor.is_none() {
                vendor = dev
                    .attribute("Manufactory")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
            }
            if let Some(name) = dev
                .attribute("Name")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && !devices.iter().any(|d: &String| d == name)
            {
                devices.push(name.to_owned());
            }
        }
    }
    match (vendor, devices.is_empty()) {
        (Some(v), false) => Some(format!("{v} ({})", devices.join(", "))),
        (Some(v), true) => Some(v),
        (None, false) => Some(devices.join(", ")),
        (None, true) => None,
    }
}

fn parse_opt_f64(attr: Option<&str>) -> Option<f64> {
    attr.and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
}

fn build_trace(label: String, parsed: ParsedDataFile, sampling_rate_per_ms: f64) -> Trace {
    let step_min = 1.0 / (sampling_rate_per_ms * 60_000.0);
    Trace {
        label,
        x_unit: "min".to_owned(),
        y_unit: parsed.y_unit,
        points: parsed
            .values
            .into_iter()
            .enumerate()
            .map(|(i, y)| ((i as f64) * step_min, y))
            .collect(),
        ..Trace::default()
    }
}
