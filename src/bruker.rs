use std::borrow::Cow;

use crate::binary::{file_name, format_unix_plus_0800};
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentMethod, InstrumentReading, Raw, Technique, Trace, VendorFormat};

mod audit;
pub(crate) mod constants;
pub(crate) mod document;
mod jcamp;
mod mask;
mod params;
mod peaks;
mod text;
mod types;

pub(crate) use audit::{audit_hash, rehash_audit};
use document::{BrukerDocument, read_document};
#[cfg(test)]
pub(crate) use document::{ByteOrder, NumberType};
use document::{Part, Processing, ProcessingAxis};
pub(crate) use mask::{parse_file, select_fields_to_mask};
pub use peaks::pick_peaks;
#[cfg(test)]
pub(crate) use types::{BrukerFileKind, FieldKind, StringRole};

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::BrukerNmr, kind)
}

fn malformed(at: usize, what: impl Into<Cow<'static, str>>) -> Error {
    bad(Kind::malformed(what)).at(at)
}

fn utf8<'a>(data: &'a [u8], what: &str) -> Result<&'a str> {
    std::str::from_utf8(data)
        .map_err(|e| malformed(e.valid_up_to(), format!("{what} is not valid UTF-8")))
}

#[derive(Debug, Clone, PartialEq)]
struct AcqusParams {
    acquired_at: Option<String>,
    nucleus: Option<String>,
    pulse_program: Option<String>,
    instrument: Option<String>,
    solvent: Option<String>,
    scans: Option<u32>,
    relaxation_delay_s: Option<f64>,
    sfo1_mhz: Option<f64>,
    bf1_mhz: Option<f64>,
    sw_h_hz: Option<f64>,
    data_path: Option<String>,
}

impl AcqusParams {
    fn from_acquisition(a: &document::Acquisition) -> Self {
        let present = |v: Option<&str>| v.filter(|s| !s.is_empty()).map(String::from);
        let text = |n: Option<&document::Named>| present(n.map(document::Named::value));
        let slot = |t: Option<&String>| present(t.map(String::as_str));
        let direct = a.axes.first();
        Self {
            acquired_at: a
                .acquired_at
                .as_ref()
                .and_then(document::as_int)
                .filter(|&date| date > 0)
                .map(format_unix_plus_0800)
                .or_else(|| a.stamped_at.map(|t| t.to_seconds_string())),
            nucleus: text(direct.and_then(|d| d.nucleus.as_ref())),
            pulse_program: text(a.pulse_program.as_ref()),
            instrument: slot(a.instrument.as_ref()),
            solvent: text(a.solvent.as_ref()),
            scans: a
                .scans
                .as_ref()
                .and_then(document::as_int)
                .and_then(|v| u32::try_from(v).ok()),
            relaxation_delay_s: a.relaxation_delay(),
            sfo1_mhz: document::f64_of(direct.and_then(|d| d.sfo1)),
            bf1_mhz: document::f64_of(direct.and_then(|d| d.bf1)),
            sw_h_hz: document::f64_of(direct.and_then(|d| d.sw_h)),
            data_path: slot(a.data_path.as_ref()).map(|p| {
                let p = p.trim();
                p.strip_suffix("/acqus").unwrap_or(p).to_owned()
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Experiment<'a> {
    pub(crate) acqus: Option<&'a [u8]>,
    pub(crate) procs: Option<&'a [u8]>,
    pub(crate) data_1r: Option<&'a [u8]>,
    pub(crate) title: Option<&'a [u8]>,
}

impl<'a> Experiment<'a> {
    fn files(self) -> Vec<(&'static str, &'a [u8])> {
        [
            ("acqus", self.acqus),
            ("pdata/1/procs", self.procs),
            ("pdata/1/1r", self.data_1r),
            ("pdata/1/title", self.title),
        ]
        .into_iter()
        .filter_map(|(path, data)| Some((path, data?)))
        .collect()
    }
}

pub(crate) fn read(experiment: Experiment<'_>) -> Result<InstrumentReading> {
    if experiment.acqus.is_none() && experiment.procs.is_none() {
        return Err(bad(Kind::missing("acqus or pdata/1/procs")));
    }
    let read = read_parts(&experiment.files())?;
    let mut out = reading(&read)?;
    if experiment.procs.is_some() && experiment.data_1r.is_some() && out.traces.is_empty() {
        return Err(bad(Kind::missing("1r spectrum")).in_file("pdata/1/1r"));
    }
    out.raw = Raw(read.stored());
    Ok(out)
}

pub(crate) fn read_folder(
    files: &[(&str, &[u8])],
    experiment: Experiment<'_>,
) -> Result<InstrumentReading> {
    let mut out = read(experiment)?;
    let find = |want: &str| {
        files
            .iter()
            .find(|(p, _)| file_name(p).eq_ignore_ascii_case(want))
            .map(|&(_, d)| d)
    };
    let spectrum = out.traces.first();
    let mut found = peaks::picked(find("peaklist.xml"), spectrum);
    if let (Some(intrng), Some(spectrum)) = (find("intrng"), spectrum) {
        found.extend(peaks::integrals(intrng, spectrum));
    }
    out.peaks = found;
    let normal = |p: &str| p.replace('\\', "/").to_ascii_lowercase();
    let is = |file: Option<&[u8]>, data: &[u8]| file.is_some_and(|f| std::ptr::eq(f, data));
    let root = [
        (experiment.acqus, &["acqus"][..]),
        (experiment.procs, &["pdata", "#", "procs"]),
    ]
    .into_iter()
    .find_map(|(file, tail)| {
        let (path, _) = files.iter().find(|&&(_, d)| is(file, d))?;
        let path = normal(path);
        let parts: Vec<&str> = path.split('/').collect();
        let at = parts.len().checked_sub(tail.len())?;
        let fits = parts[at..]
            .iter()
            .zip(tail)
            .all(|(part, want)| match *want {
                "#" => !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()),
                want => *part == want,
            });
        fits.then(|| {
            parts[..at]
                .iter()
                .map(|p| format!("{p}/"))
                .collect::<String>()
        })
    });
    if let Some(root) = root {
        let folder: Vec<(String, &[u8])> = files
            .iter()
            .filter_map(|&(path, data)| {
                Some((normal(path).strip_prefix(root.as_str())?.to_owned(), data))
            })
            .collect();
        let folder: Vec<(&str, &[u8])> = folder.iter().map(|(p, d)| (p.as_str(), *d)).collect();
        out.raw = Raw(read_document(&folder).ok().and_then(|d| d.stored()));
    }
    Ok(out)
}

fn nucleus<'r>(
    acqus: Option<&'r AcqusParams>,
    axis: Option<&'r ProcessingAxis>,
) -> Option<&'r str> {
    acqus.and_then(|a| a.nucleus.as_deref()).or_else(|| {
        axis.and_then(|a| a.nucleus.as_ref())
            .filter(|n| n.constant() != Some("off"))
            .map(document::Named::value)
    })
}

fn trace_of(
    processing: &Processing,
    acqus: Option<&AcqusParams>,
    nucleus: Option<&str>,
) -> Result<Option<Trace>> {
    let Some(spectrum) = processing.spectra.iter().find(|s| s.parts == [Part::Real]) else {
        return Ok(None);
    };
    let axis = &processing.axes[0];
    let sf = document::f64_of(axis.sf);
    let sfo1 = acqus.and_then(|a| a.sfo1_mhz);
    let obs_mhz = sf
        .or(sfo1)
        .or_else(|| acqus.and_then(|a| a.bf1_mhz))
        .filter(|&f| f > 0.0)
        .ok_or_else(|| bad(Kind::missing("positive SF or SFO1 frequency")))?;
    let sw_hz = acqus
        .and_then(|a| a.sw_h_hz)
        .filter(|&w| w > 0.0)
        .or_else(|| document::f64_of(axis.sw_p).filter(|&w| w > 0.0))
        .ok_or_else(|| bad(Kind::missing("positive SW_h or SW_p spectral width")))?;
    let first_ppm = match (sfo1, sf) {
        (Some(sfo1), Some(sf)) if sfo1 > 0.0 && sf > 0.0 => {
            ((sfo1 - sf) * 1.0e6) / sf + sw_hz / (2.0 * sf)
        }
        _ => document::f64_of(axis.offset)
            .ok_or_else(|| bad(Kind::missing("OFFSET")).in_file("procs"))?,
    };
    let count = spectrum.values.len();
    let step_ppm = sw_hz / ((count as f64) * obs_mhz);
    let factor = processing.storage.factor();
    let points = spectrum
        .values
        .iter()
        .enumerate()
        .map(|(i, &y)| (first_ppm - (i as f64) * step_ppm, y * factor))
        .collect();
    Ok(Some(Trace {
        label: nucleus.map_or_else(|| "NMR spectrum".to_owned(), |n| format!("{n} NMR")),
        x_unit: "ppm".to_owned(),
        y_unit: "intensity".to_owned(),
        points,
        ..Trace::default()
    }))
}

fn read_parts(files: &[(&str, &[u8])]) -> Result<BrukerDocument> {
    let mut read = read_document(files)?;
    if read.refused.is_empty() {
        Ok(read)
    } else {
        Err(read.refused.swap_remove(0).error)
    }
}

fn reading(doc: &BrukerDocument) -> Result<InstrumentReading> {
    let acqus = doc.acquisition.as_ref().map(AcqusParams::from_acquisition);
    let processing = doc.processing(1);
    let axis = processing.map(|p| &p.axes[0]);
    let nucleus = nucleus(acqus.as_ref(), axis);
    let trace = processing
        .map(|p| trace_of(p, acqus.as_ref(), nucleus))
        .transpose()?
        .flatten();
    let frequency_mhz = axis
        .and_then(|a| a.sf)
        .map(|q| q.as_f64())
        .or_else(|| acqus.as_ref().and_then(|a| a.sfo1_mhz))
        .or_else(|| acqus.as_ref().and_then(|a| a.bf1_mhz));
    let present = |s: Option<&String>| {
        s.map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    };
    let pulse_program = acqus
        .as_ref()
        .and_then(|a| present(a.pulse_program.as_ref()));
    let title = processing
        .and_then(|p| p.title.as_deref())
        .and_then(first_nonempty_line);
    let method = InstrumentMethod {
        name: pulse_program.clone(),
        solvents: acqus
            .as_ref()
            .and_then(|a| present(a.solvent.as_ref()))
            .into_iter()
            .collect(),
        frequency_mhz,
        nucleus: nucleus.map(str::to_owned),
        pulse_program,
        scans: acqus.as_ref().and_then(|a| a.scans).filter(|&n| n > 0),
        relaxation_delay_s: acqus
            .as_ref()
            .and_then(|a| a.relaxation_delay_s)
            .filter(|&d| d > 0.0),
        ..InstrumentMethod::default()
    };
    Ok(InstrumentReading {
        technique: Technique::Nmr,
        vendor_format: VendorFormat::BrukerNmr,
        acquired_at: acqus.as_ref().and_then(|a| a.acquired_at.clone()),
        sample_name: title.or_else(|| {
            acqus
                .as_ref()
                .and_then(|a| dataset_name(a.data_path.as_deref()))
        }),
        instrument: acqus.as_ref().and_then(|a| present(a.instrument.as_ref())),
        method,
        traces: trace.into_iter().collect(),
        data_file: acqus.as_ref().and_then(|a| a.data_path.clone()),
        ..InstrumentReading::default()
    })
}

fn dataset_name(data_path: Option<&str>) -> Option<String> {
    let path = data_path?;
    let mut parts = path.rsplit(['/', '\\']).filter(|s| !s.is_empty());
    let last = parts.next()?;
    if last.bytes().all(|b| b.is_ascii_digit()) {
        parts.next().map(ToOwned::to_owned)
    } else {
        Some(last.to_owned())
    }
}

fn first_nonempty_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_PROCS: &[u8] = b"##TITLE= Parameter file\n\
##$BYTORDP= 0\n\
##$DTYPP= 0\n\
##$NC_proc= 0\n\
##$OFFSET= 12\n\
##$SF= 600.13\n\
##$SW_p= 12000\n\
##$SI= 2\n\
##$AXNUC= <1H>\n\
##END=\n";

    fn i32_le(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn a_reading_of_procs_and_1r_alone_takes_axnuc() {
        let data_1r = i32_le(&[100, 250]);
        let reading = read(Experiment {
            procs: Some(SAMPLE_PROCS),
            data_1r: Some(&data_1r),
            ..Experiment::default()
        })
        .unwrap();
        assert_eq!(reading.method.nucleus.as_deref(), Some("1H"));
        assert_eq!(reading.traces[0].points.len(), 2);
        assert_eq!(reading.traces[0].points[0].1, 100.0);
        assert_eq!(reading.traces[0].points[1].1, 250.0);
    }

    #[test]
    fn a_folder_with_neither_acqus_nor_procs_is_refused() {
        let title = Experiment {
            title: Some(b"orphan title"),
            ..Experiment::default()
        };
        for experiment in [title, Experiment::default()] {
            let err = read(experiment).unwrap_err();
            assert_eq!(err.kind(), Some(&Kind::missing("acqus or pdata/1/procs")));
        }
    }

    #[test]
    fn a_refused_file_fails_the_reading_with_its_reason() {
        let err = read(Experiment {
            procs: Some(SAMPLE_PROCS),
            data_1r: Some(&i32_le(&[1, 2, 3])),
            ..Experiment::default()
        })
        .unwrap_err();
        assert!(matches!(
            err,
            Error::Invalid {
                format: VendorFormat::BrukerNmr,
                file: Some(ref file),
                kind: Kind::Malformed(_),
                ..
            } if file == "1r"
        ));
    }
}
