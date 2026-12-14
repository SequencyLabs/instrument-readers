mod fields;
pub use fields::SYSTEM_LOGINS;
pub(crate) use fields::{login, written_values};

use std::collections::{BTreeMap, BTreeSet};

use roxmltree::Node;
use serde::{Deserialize, Serialize};

use crate::binary::{decode_text_auto, file_name, round_digits};
use crate::chemstation;
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentMethod, InstrumentReading, Peak, Technique, VendorFormat};
use crate::xml::{elements, parse_xml, text_content, trimmed_text};
use crate::zip_archive::ZipArchive;

const NO_TIME_PREFIX: &str = "1601-01-01";
const INJECTION_ACAML_PATH: &str = "Base/InjectionACAML";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct OpenLabInjection {
    pub(crate) id: Option<String>,
    pub(crate) data_file: Option<String>,
    pub(crate) sample_name: Option<String>,
    pub(crate) sample_type: Option<String>,
    pub(crate) vial: Option<String>,
    pub(crate) instrument: Option<String>,
    pub(crate) acquired_utc: Option<String>,
    pub(crate) method: Option<String>,
    pub(crate) status: Option<String>,
    pub(crate) result_file: Option<String>,
    pub(crate) injection_volume_ul: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AcamlResultSet {
    pub(crate) injections: Vec<OpenLabInjection>,
    pub(crate) logins: BTreeSet<String>,
}

pub(crate) fn parse_acaml(data: &[u8]) -> Result<AcamlResultSet> {
    let text = decode_text_auto(data);
    let doc = parse_xml(&text, VendorFormat::OpenLabAcaml)?;
    if doc.root_element().tag_name().name() != "ACAML" {
        return Err(Error::invalid(
            VendorFormat::OpenLabAcaml,
            Kind::missing("ACAML root element"),
        ));
    }

    let mut measured: BTreeMap<&str, (Option<String>, Option<String>)> = BTreeMap::new();
    for meas in elements(doc.root(), "MeasData") {
        let Some(id) = meas.attribute("id") else {
            continue;
        };
        let entry = measured.entry(id).or_default();
        if let Some(status) = elements(meas, "Status")
            .filter(|n| {
                n.parent().is_some_and(|p| {
                    matches!(p.tag_name().name(), "AcquitionStatus" | "AcquisitionStatus")
                })
            })
            .filter_map(trimmed_text)
            .next_back()
        {
            entry.0 = Some(status);
        }
        if let Some(result_file) = elements(meas, "ExternalResultPath")
            .filter_map(trimmed_text)
            .next_back()
        {
            entry.1 = Some(result_file);
        }
    }

    let injections = elements(doc.root(), "InjectionMetaData")
        .map(|n| parse_injection_meta(n, &measured))
        .collect();

    let logins = doc
        .descendants()
        .filter(|n| n.is_element() && matches!(n.tag_name().name(), "Username" | "CreatedByUser"))
        .map(|n| text_content(n).trim().to_owned())
        .collect();

    Ok(AcamlResultSet { injections, logins })
}

pub(crate) fn parse_rx_peaks(data: &[u8]) -> Result<Vec<Peak>> {
    rx_peaks(data)?
        .ok_or_else(|| Error::invalid(VendorFormat::OpenLabRx, Kind::missing(INJECTION_ACAML_PATH)))
}

fn rx_peaks(data: &[u8]) -> Result<Option<Vec<Peak>>> {
    ZipArchive::parse(data, VendorFormat::OpenLabRx)?
        .read(|name| name == INJECTION_ACAML_PATH)?
        .map(|xml| parse_injection_acaml_peaks(&xml))
        .transpose()
}

pub(crate) fn read_acaml(data: &[u8]) -> Result<InstrumentReading> {
    Ok(result_set_reading(parse_acaml(data)?))
}

fn injection_reading(i: OpenLabInjection) -> InstrumentReading {
    InstrumentReading {
        technique: infer_openlab_technique(i.instrument.as_deref(), i.method.as_deref())
            .unwrap_or(Technique::Hplc),
        vendor_format: VendorFormat::OpenLabAcaml,
        acquired_at: i.acquired_utc,
        sample_name: i.sample_name,
        instrument: i.instrument,
        method: InstrumentMethod {
            name: i.method,
            injection_volume_ul: i.injection_volume_ul,
            ..InstrumentMethod::default()
        },
        id: i.id,
        data_file: i.data_file,
        sample_type: i.sample_type,
        vial: i.vial,
        status: i.status,
        files: i.result_file.into_iter().collect(),
        ..InstrumentReading::default()
    }
}

fn primary(runs: &[InstrumentReading]) -> Option<&InstrumentReading> {
    runs.iter()
        .find(|r| {
            r.sample_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("Sample"))
        })
        .or_else(|| runs.first())
}

fn result_set_reading(rs: AcamlResultSet) -> InstrumentReading {
    let runs: Vec<InstrumentReading> = rs.injections.into_iter().map(injection_reading).collect();
    let mut reading = match primary(&runs) {
        Some(r) => InstrumentReading {
            technique: r.technique,
            acquired_at: r.acquired_at.clone(),
            sample_name: r.sample_name.clone(),
            instrument: r.instrument.clone(),
            method: r.method.clone(),
            ..InstrumentReading::default()
        },
        None => InstrumentReading {
            technique: Technique::Hplc,
            ..InstrumentReading::default()
        },
    };
    reading.vendor_format = VendorFormat::OpenLabAcaml;
    reading.logins = rs.logins.into_iter().collect();
    reading.runs = runs;
    reading
}

pub(crate) fn read_rx(data: &[u8]) -> Result<InstrumentReading> {
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::OpenLabRx,
        peaks: parse_rx_peaks(data)?,
        ..InstrumentReading::default()
    })
}

pub(crate) fn read_dx(data: &[u8]) -> Result<InstrumentReading> {
    let archive = ZipArchive::parse(data, VendorFormat::OpenLabDx)?;
    let (sample_name, method_name) =
        match archive.read(|name| name.eq_ignore_ascii_case("injection.acmd"))? {
            Some(acmd) => parse_acmd_metadata(&acmd),
            None => (None, None),
        };
    let mut reading = InstrumentReading {
        vendor_format: VendorFormat::OpenLabDx,
        sample_name,
        method: InstrumentMethod {
            name: method_name,
            ..InstrumentMethod::default()
        },
        ..InstrumentReading::default()
    };

    let mut channels = archive
        .read_each(|name| has_ext_ignore_case(name, ".ch"))
        .collect::<Result<Vec<_>>>()?;
    channels.sort_by_key(|&(name, _)| name);
    for (_, ch_bytes) in channels {
        reading.fill_from(chemstation::read_ch(&ch_bytes)?);
    }

    reading.technique = infer_openlab_technique(
        reading.instrument.as_deref(),
        reading.method.name.as_deref(),
    )
    .unwrap_or(Technique::Hplc);
    Ok(reading)
}

pub(crate) fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let acaml = files
        .iter()
        .find(|(name, _)| has_ext_ignore_case(name, ".acaml"))
        .map(|&(_, bytes)| parse_acaml(bytes))
        .transpose()?;
    let (mut reading, target_rx) = match acaml.map(result_set_reading) {
        Some(reading) => {
            let target = primary(&reading.runs).and_then(|r| r.files.first().cloned());
            (reading, target)
        }
        None => {
            let reading = InstrumentReading {
                technique: Technique::Hplc,
                vendor_format: VendorFormat::OpenLabDx,
                ..InstrumentReading::default()
            };
            (reading, None)
        }
    };

    let rx_file = files.iter().find(|(path, _)| {
        if !has_ext_ignore_case(path, ".rx") {
            return false;
        }
        target_rx
            .as_deref()
            .is_none_or(|want| file_name(path).eq_ignore_ascii_case(file_name(want)))
    });
    if let Some((_, rx_bytes)) = rx_file {
        reading.peaks = rx_peaks(rx_bytes)?.unwrap_or_default();
    }

    if let [(_, dx_bytes)] = files
        .iter()
        .filter(|(path, _)| {
            let base = file_name(path);
            has_ext_ignore_case(base, ".dx") && !starts_with_ignore_case(base, "snapshot-")
        })
        .collect::<Vec<_>>()[..]
    {
        reading.fill_from(read_dx(dx_bytes)?);
    }

    Ok(reading)
}

fn infer_openlab_technique(instrument: Option<&str>, method: Option<&str>) -> Option<Technique> {
    [instrument, method].into_iter().flatten().find_map(|text| {
        let upper = text.to_ascii_uppercase();
        let has = |words: &[&str]| words.iter().any(|w| upper.contains(w));
        if has(&["LCMS", "GCMS", "MSD", "QTOF"]) {
            Some(Technique::LcMs)
        } else {
            has(&["HPLC", "LC", "DAD", "VWD", "GC"]).then_some(Technique::Hplc)
        }
    })
}

fn parse_injection_meta(
    node: Node<'_, '_>,
    measured: &BTreeMap<&str, (Option<String>, Option<String>)>,
) -> OpenLabInjection {
    let id = node.attribute("InjectionId");
    let (status, result_file) = id
        .and_then(|id| measured.get(id))
        .cloned()
        .unwrap_or((None, None));
    let text = |value: Option<&str>| value.filter(|s| !s.is_empty()).map(ToOwned::to_owned);
    let attr = |name| text(node.attribute(name));
    let injection_volume_ul = node
        .attribute("InjectionVolume")
        .or_else(|| node.attribute("InjVolume"))
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0);

    OpenLabInjection {
        id: id.map(ToOwned::to_owned),
        data_file: text(
            node.attribute("RawDataFileName")
                .map(|f| strip_suffix_ignore_case(f, ".dx")),
        ),
        sample_name: text(node.attribute("SampleName").map(str::trim)),
        sample_type: attr("SampleType"),
        vial: attr("VialNumber"),
        instrument: attr("InstrumentName"),
        acquired_utc: text(
            node.attribute("InjectionAcqDateTime")
                .filter(|at| !at.starts_with(NO_TIME_PREFIX)),
        ),
        method: attr("AcqMethodName"),
        status,
        result_file,
        injection_volume_ul,
    }
}

fn parse_injection_acaml_peaks(data: &[u8]) -> Result<Vec<Peak>> {
    let text = decode_text_auto(data);
    let doc =
        parse_xml(&text, VendorFormat::OpenLabRx).map_err(|e| e.in_file(INJECTION_ACAML_PATH))?;

    let mut named_peaks: BTreeMap<&str, String> = BTreeMap::new();
    for compound in elements(doc.root(), "InjectionCompound") {
        let Some(name) = elements(compound, "CompoundName")
            .filter_map(trimmed_text)
            .next_back()
        else {
            continue;
        };
        for pid in elements(compound, "Peak_ID") {
            if let Some(id) = pid.attribute("id") {
                named_peaks.insert(id, name.clone());
            }
        }
    }

    let mut peaks: Vec<Peak> = elements(doc.root(), "Peak")
        .filter_map(|node| {
            let rt_min = peak_val(node, "RetentionTime", 3);
            let area = peak_val(node, "Area", 3);
            let area_pct = peak_val(node, "AreaPercent", 2);
            let height = peak_val(node, "Height", 3);
            if rt_min.is_none() && area.is_none() && area_pct.is_none() && height.is_none() {
                return None;
            }
            Some(Peak {
                rt_min,
                area,
                area_pct,
                height,
                compound: node
                    .attribute("id")
                    .and_then(|id| named_peaks.get(id))
                    .cloned(),
                ..Peak::default()
            })
        })
        .collect();

    peaks.sort_by(|a, b| match (a.rt_min, b.rt_min) {
        (Some(ra), Some(rb)) => ra.total_cmp(&rb),
        (ra, rb) => rb.is_some().cmp(&ra.is_some()),
    });
    Ok(peaks)
}

fn peak_val(peak: Node<'_, '_>, tag: &str, decimals: i32) -> Option<f64> {
    elements(peak, tag)
        .filter_map(|n| n.attribute("val")?.parse::<f64>().ok())
        .rfind(|v| v.is_finite())
        .map(|v| round_digits(v, decimals))
}

fn parse_acmd_metadata(data: &[u8]) -> (Option<String>, Option<String>) {
    let text = decode_text_auto(data);
    let Ok(doc) = parse_xml(&text, VendorFormat::OpenLabDx) else {
        return (None, None);
    };
    let sample = elements(doc.root(), "SampleName").find_map(trimmed_text);
    let method = elements(doc.root(), "AcquisitionMethod")
        .find_map(trimmed_text)
        .map(|s| file_name(&s).to_owned())
        .filter(|m| !m.is_empty());
    (sample, method)
}

fn strip_suffix_ignore_case<'a>(s: &'a str, suffix: &str) -> &'a str {
    let start = s.len().saturating_sub(suffix.len());
    match s.get(start..) {
        Some(tail) if tail.eq_ignore_ascii_case(suffix) => &s[..start],
        _ => s,
    }
}

fn has_ext_ignore_case(path: &str, ext: &str) -> bool {
    strip_suffix_ignore_case(path, ext).len() != path.len()
}

fn starts_with_ignore_case(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_acaml_merges_duplicate_meas_data_and_joins_split_text() {
        let xml = b"  \n<?xml version=\"1.0\" encoding=\"utf-8\"?>
<ACAML>
  <Doc>
    <Username>ab<!--comment-->cd</Username>
    <MeasData id=\"inj-1\">
      <AcquisitionStatus><Status>Completed</Status></AcquisitionStatus>
    </MeasData>
    <MeasData id=\"inj-1\">
      <ExternalResultPath>results/run1.rx</ExternalResultPath>
    </MeasData>
    <InjectionMetaData InjectionId=\"inj-1\" RawDataFileName=\"run1.dx\" SampleName=\"S1\" SampleType=\"Sample\" VialNumber=\"1\" AcqMethodName=\"M1\"/>
  </Doc>
</ACAML>\0\0";

        let rs = parse_acaml(xml).unwrap();
        assert!(rs.logins.contains("abcd"));
        assert_eq!(rs.injections.len(), 1);
        assert_eq!(rs.injections[0].status.as_deref(), Some("Completed"));
        assert_eq!(
            rs.injections[0].result_file.as_deref(),
            Some("results/run1.rx")
        );
    }

    #[test]
    fn parse_injection_acaml_peaks_skips_empty_peak() {
        let xml = b"<ACAML>
  <InjectionCompound>
    <CompoundName>Caffeine</CompoundName>
    <Peak_ID id=\"p1\"/>
    <Peak_ID id=\"p2\"/>
  </InjectionCompound>
  <Peak id=\"p1\"/>
  <Peak id=\"p2\">
    <RetentionTime val=\"2.3456\"/>
    <Area val=\"100.5\"/>
  </Peak>
</ACAML>";

        let peaks = parse_injection_acaml_peaks(xml).unwrap();
        assert_eq!(peaks.len(), 1);
        assert_eq!(peaks[0].rt_min, Some(2.346));
        assert_eq!(peaks[0].area, Some(100.5));
        assert_eq!(peaks[0].compound.as_deref(), Some("Caffeine"));
    }
}
