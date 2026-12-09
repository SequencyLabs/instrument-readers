//! Bruker TopSpin NMR reader: `acqus`/`procs` JCAMP-DX parameters and `1r` binary spectra, and the full measurement
//! of an experiment directory as one typed document (`document`).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::binary::{decode_text_auto, format_unix_plus_0800};
use crate::error::{InstrumentError, Result};
use crate::types::{
    InstrumentMethod, InstrumentReading, Technique, Trace, VendorFormat, prominent_peaks,
};

mod audit;
mod binary;
pub mod constants;
pub mod document;
mod jcamp;
pub mod mask;
mod params;
mod text;
mod types;

use crate::document::{Decoded, FileIndex, ReviewTexts};
pub use audit::{audit_hash, rehash_audit};
pub use document::{BrukerDocument, DropReason, read_document, read_document_dir};
use document::{Part, Processing};
pub use mask::{MaskedField, parse_file, select_fields_to_mask};
pub use types::{
    BrukerFileKind, ByteSpan, FieldKind, ParsedBrukerFile, Record, StringField, StringRole,
    verify_byte_coverage,
};

/// Endianness of a Bruker binary `1r` processed spectrum (`BYTORDP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ByteOrder {
    /// Little-endian (`BYTORDP = 0`).
    #[default]
    LittleEndian,
    /// Big-endian (`BYTORDP = 1`).
    BigEndian,
}

/// Numeric sample representation in a Bruker `1r` binary file (`DTYPP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PdataType {
    /// Signed 32-bit integers (`DTYPP = 0`, four bytes per point).
    #[default]
    Int32,
    /// IEEE-754 64-bit floats (`DTYPP = 2`, eight bytes per point).
    Float64,
}

/// Parsed JCAMP-DX parameter table from an `acqus` or `procs` text file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JcampParams {
    /// Acquisition/processing stamp (`YYYY-MM-DD HH:MM:SS +ZZZZ`), if present in `$$` comments.
    pub timestamp: Option<String>,
    /// Dataset path preceding `/acqus` in `$$` comments, if present.
    pub data_path: Option<String>,
    /// Scalar `##KEY=` / `##$KEY=` entries with surrounding `<...>` stripped.
    pub scalars: BTreeMap<String, String>,
    /// Indexed `##$KEY= (0..N)` array entries as whitespace-split tokens.
    pub arrays: BTreeMap<String, Vec<String>>,
}

/// Acquisition parameters parsed from a Bruker `acqus` JCAMP-DX file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct AcqusParams {
    /// Acquisition timestamp (`YYYY-MM-DD HH:MM:SS +ZZZZ`).
    pub acquired_at: Option<String>,
    /// Observed nucleus (`NUC1`), such as `"1H"` or `"13C"`.
    pub nucleus: String,
    /// Pulse program name (`PULPROG`), such as `"zg30"`.
    pub pulse_program: String,
    /// Spectrometer name (`INSTRUM`), such as `"Avance NEO 600"`.
    pub instrument: String,
    /// Deuterated lock solvent (`SOLVENT`), such as `"CDCl3"` or `"DMSO"`.
    pub solvent: String,
    /// Number of scans (`NS`).
    pub scans: u32,
    /// Relaxation delay `D1` (`D[1]`) in seconds.
    pub relaxation_delay_s: f64,
    /// Transmitter frequency `SFO1` in MHz.
    pub sfo1_mhz: Option<f64>,
    /// Base spectrometer frequency `BF1` in MHz.
    pub bf1_mhz: Option<f64>,
    /// Spectral width `SW_h` in Hz.
    pub sw_h_hz: Option<f64>,
    /// Dataset path from the `$$ .../acqus` header comment.
    pub data_path: Option<String>,
}

impl AcqusParams {
    /// The parameters of a document's acquisition, its text read from `review`, the store the reader returned
    /// beside the document. `acquired_at` is `DATE`, else the stamp of `acqus`'s first `$$` line, each to the second.
    #[must_use]
    pub fn from_acquisition(a: &document::Acquisition, review: &ReviewTexts) -> Self {
        let text = |n: Option<&document::Named>| {
            n.and_then(|n| n.value(review))
                .map(std::borrow::Cow::into_owned)
                .unwrap_or_default()
        };
        let slot = |t: Option<&document::TextSlot>| {
            t.and_then(|t| t.value(review))
                .map(std::borrow::Cow::into_owned)
        };
        let direct = a.axes.first();
        Self {
            acquired_at: a
                .acquired_at
                .as_ref()
                .and_then(document::as_int)
                .filter(|&v| v > 0)
                .map(format_unix_plus_0800)
                .or_else(|| a.stamped_at.map(|t| t.to_seconds_string())),
            nucleus: text(direct.and_then(|d| d.nucleus.as_ref())),
            pulse_program: text(a.pulse_program.as_ref()),
            instrument: slot(a.instrument.as_ref()).unwrap_or_default(),
            solvent: text(a.solvent.as_ref()),
            scans: a
                .scans
                .as_ref()
                .and_then(document::as_int)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0),
            relaxation_delay_s: a.relaxation_delay().unwrap_or(0.0),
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

/// Processing parameters parsed from a Bruker `procs` JCAMP-DX file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcsParams {
    /// Binary byte order (`BYTORDP`: 0 = little-endian, 1 = big-endian).
    pub byte_order: ByteOrder,
    /// Binary element type (`DTYPP`: 0 = `i32`, 2 = `f64`).
    pub data_type: PdataType,
    /// Intensity scaling exponent (`NC_proc`): true intensity equals `raw * 2^NC_proc`.
    pub nc_proc: i32,
    /// Chemical shift at point 0 (high-ppm edge, `OFFSET`).
    pub offset_ppm: Option<f64>,
    /// Spectrometer reference frequency (`SF`) in MHz.
    pub sf_mhz: Option<f64>,
    /// Processed spectral width (`SW_p`) in Hz.
    pub sw_p_hz: Option<f64>,
    /// Number of real points (`SI`).
    pub si: Option<usize>,
    /// Processed axis nucleus (`AXNUC`), when recorded.
    pub axnuc: Option<String>,
}

/// Parses any Bruker JCAMP-DX parameter file (`acqus`, `procs`, `acqu2s`, `proc2s`).
#[must_use]
pub fn parse_jcamp(text: &str) -> JcampParams {
    let mut out = JcampParams::default();
    let mut active_array: Option<String> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(comment) = line.strip_prefix("$$ ") {
            active_array = None;
            if out.timestamp.is_none()
                && let Some(stamp) = parse_comment_stamp(comment)
            {
                out.timestamp = Some(stamp);
            }
            if out.data_path.is_none()
                && let Some(path) = parse_acqus_path(comment)
            {
                out.data_path = Some(path);
            }
            continue;
        }
        if line.starts_with("$$") {
            active_array = None;
            continue;
        }
        if let Some(rest) = line.strip_prefix("##") {
            active_array = None;
            let Some((raw_key, raw_val)) = rest.split_once('=') else {
                continue;
            };
            let key = raw_key.strip_prefix('$').unwrap_or(raw_key).trim();
            if key.is_empty() || key == "END" {
                continue;
            }
            let val = raw_val.trim();
            if let Some(after_paren) = strip_array_spec(val) {
                let mut items: Vec<String> = after_paren
                    .split_whitespace()
                    .map(ToOwned::to_owned)
                    .collect();
                let entry = out.arrays.entry(key.to_owned()).or_default();
                entry.append(&mut items);
                active_array = Some(key.to_owned());
            } else {
                let cleaned = strip_angle_brackets(val);
                out.scalars.insert(key.to_owned(), cleaned.to_owned());
            }
            continue;
        }

        if let Some(arr_key) = active_array.as_ref()
            && let Some(vec) = out.arrays.get_mut(arr_key)
        {
            for tok in line.split_whitespace() {
                vec.push(tok.to_owned());
            }
        }
    }

    out
}

/// Parses Bruker `acqus` text leniently into [`AcqusParams`], returning empty defaults when fields are absent. It
/// stays for the MestReNova reader (`mnova::parse_spectra`), whose API cannot refuse an embedded `acqus`.
#[must_use]
pub fn parse_acqus_fields(text: &str) -> AcqusParams {
    acqus_from_jcamp(parse_jcamp(text), false)
}

/// Parses Bruker `acqus` text through the measurement document ([`read_document`]): the byte-complete parser in
/// `jcamp.rs` reads it, and the reader refuses what that parser refuses or a value outside its domain.
pub fn parse_acqus(text: &str) -> Result<AcqusParams> {
    let read = read_parts(&[("acqus", text.as_bytes())])?;
    read.document
        .acquisition
        .as_ref()
        .map(|a| AcqusParams::from_acquisition(a, &read.review))
        .ok_or_else(|| InstrumentError::InvalidBruker("no acqus the reader reads".to_owned()))
}

fn acqus_from_jcamp(jcamp: JcampParams, fallback_timestamp: bool) -> AcqusParams {
    let get_str = |k: &str| jcamp.scalars.get(k).cloned().unwrap_or_default();
    let get_f64 = |k: &str| {
        jcamp
            .scalars
            .get(k)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };

    let acquired_at = jcamp
        .scalars
        .get("DATE")
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|&ts| ts > 0)
        .map(format_unix_plus_0800)
        .or_else(|| fallback_timestamp.then_some(jcamp.timestamp).flatten());

    let scans = jcamp
        .scalars
        .get("NS")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    let relaxation_delay_s = jcamp
        .arrays
        .get("D")
        .and_then(|d| d.get(1))
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);

    AcqusParams {
        acquired_at,
        nucleus: get_str("NUC1"),
        pulse_program: get_str("PULPROG"),
        instrument: get_str("INSTRUM"),
        solvent: get_str("SOLVENT"),
        scans,
        relaxation_delay_s,
        sfo1_mhz: get_f64("SFO1"),
        bf1_mhz: get_f64("BF1"),
        sw_h_hz: get_f64("SW_h"),
        data_path: jcamp.data_path,
    }
}

/// Parses Bruker `acqus` bytes leniently into [`AcqusParams`], refusing only a file with no JCAMP-DX parameters. It
/// stays for the cleaner's measurement check (`written::measure`), which reads files the cleaner has masked; a reader
/// of a dataset uses [`read_document`] or [`parse_acqus`].
pub fn parse_acqus_bytes(data: &[u8]) -> Result<AcqusParams> {
    let jcamp = parse_jcamp(&decode_text_auto(data));
    if jcamp.scalars.is_empty() && jcamp.arrays.is_empty() && jcamp.timestamp.is_none() {
        return Err(InstrumentError::InvalidBruker(
            "acqus contains no JCAMP-DX parameters".to_owned(),
        ));
    }
    Ok(acqus_from_jcamp(jcamp, true))
}

/// Parses Bruker `procs` text leniently into [`ProcsParams`]. It stays for the cleaner's measurement check
/// (`written::measure`), which reads files the cleaner has masked; a reader of a dataset uses [`read_document`].
pub fn parse_procs(text: &str) -> Result<ProcsParams> {
    let jcamp = parse_jcamp(text);
    if jcamp.scalars.is_empty() {
        return Err(InstrumentError::InvalidBruker(
            "procs contains no JCAMP-DX parameters".to_owned(),
        ));
    }

    let byte_order = match jcamp.scalars.get("BYTORDP").map(String::as_str) {
        None | Some("0") => ByteOrder::LittleEndian,
        Some("1") => ByteOrder::BigEndian,
        Some(_) => {
            return Err(InstrumentError::InvalidBruker(
                "a BYTORDP other than 0 or 1".to_owned(),
            ));
        }
    };

    let data_type = match jcamp.scalars.get("DTYPP").map(String::as_str) {
        None | Some("0") => PdataType::Int32,
        Some("2") => PdataType::Float64,
        Some(other) => {
            return Err(InstrumentError::InvalidBruker(format!(
                "unsupported DTYPP value: {other}"
            )));
        }
    };

    let nc_proc = match jcamp.scalars.get("NC_proc") {
        None => 0,
        Some(s) => s
            .parse::<i32>()
            .map_err(|_| InstrumentError::InvalidBruker(format!("invalid NC_proc integer: {s}")))?,
    };

    let get_f64 = |k: &str| {
        jcamp
            .scalars
            .get(k)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };

    let si = jcamp
        .scalars
        .get("SI")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0);
    let axnuc = jcamp
        .scalars
        .get("AXNUC")
        .filter(|s| !s.is_empty() && *s != "off")
        .cloned();

    Ok(ProcsParams {
        byte_order,
        data_type,
        nc_proc,
        offset_ppm: get_f64("OFFSET"),
        sf_mhz: get_f64("SF"),
        sw_p_hz: get_f64("SW_p"),
        si,
        axnuc,
    })
}

/// Parses Bruker `procs` bytes into [`ProcsParams`].
pub fn parse_procs_bytes(data: &[u8]) -> Result<ProcsParams> {
    let text = decode_text_auto(data);
    parse_procs(&text)
}

/// The spectrum of a 1D real processed spectrum in `processing`, on a ppm axis in descending order (high ppm first),
/// as TopSpin stores it and nmrglue's `ppm_scale()` gives it. The axis takes the observe frequency from `SF`, else
/// `SFO1`, else `BF1`; the width from `SW_h`, else `SW_p`; and the first shift from `SFO1` and `SF` when both are
/// known, else `OFFSET`.
fn trace_of(
    processing: &Processing,
    acqus: Option<&AcqusParams>,
    review: &ReviewTexts,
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
        .ok_or_else(|| {
            InstrumentError::InvalidBruker("missing positive SF or SFO1 frequency".to_owned())
        })?;
    let sw_hz = acqus
        .and_then(|a| a.sw_h_hz)
        .filter(|&w| w > 0.0)
        .or_else(|| document::f64_of(axis.sw_p).filter(|&w| w > 0.0))
        .ok_or_else(|| {
            InstrumentError::InvalidBruker(
                "missing positive SW_h or SW_p spectral width".to_owned(),
            )
        })?;
    let first_ppm = match (sfo1, sf) {
        (Some(sfo1), Some(sf)) if sfo1 > 0.0 && sf > 0.0 => {
            ((sfo1 - sf) * 1.0e6) / sf + sw_hz / (2.0 * sf)
        }
        _ => document::f64_of(axis.offset)
            .ok_or_else(|| InstrumentError::InvalidBruker("missing OFFSET in procs".to_owned()))?,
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
    let axis_nucleus = axis
        .nucleus
        .as_ref()
        .filter(|n| n.constant() != Some("off"))
        .and_then(|n| n.value(review));
    let nucleus = acqus
        .map(|a| a.nucleus.as_str())
        .filter(|s| !s.is_empty())
        .or(axis_nucleus.as_deref());
    Ok(Some(Trace {
        label: nucleus.map_or_else(|| "NMR spectrum".to_owned(), |n| format!("{n} NMR")),
        x_unit: "ppm".to_owned(),
        y_unit: "intensity".to_owned(),
        points,
    }))
}

/// Reads `files` (paths relative to an experiment) as one document, failing with the reader's reason when it refuses
/// any of them.
fn read_parts(files: &[(&str, &[u8])]) -> Result<Decoded<BrukerDocument>> {
    let read = read_document(files)?;
    for i in 0..files.len() {
        let file = FileIndex(u32::try_from(i).unwrap_or(u32::MAX));
        if let Some(DropReason::Refused(reason)) = read.document.dropped_file(file) {
            return Err(InstrumentError::InvalidBruker(reason.clone()));
        }
    }
    Ok(read)
}

/// The [`InstrumentReading`] of a document: its acquisition, and the 1D real spectrum of `pdata/1` when it holds one.
fn reading(read: &Decoded<BrukerDocument>) -> Result<InstrumentReading> {
    let (doc, review) = (&read.document, &read.review);
    let acqus = doc
        .acquisition
        .as_ref()
        .map(|a| AcqusParams::from_acquisition(a, review));
    let processing = doc.processing(1);
    let trace = processing
        .map(|p| trace_of(p, acqus.as_ref(), review))
        .transpose()?
        .flatten();
    let axis = processing.map(|p| &p.axes[0]);
    let nucleus = acqus
        .as_ref()
        .map(|a| a.nucleus.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            axis.and_then(|a| a.nucleus.as_ref())
                .filter(|n| n.constant() != Some("off"))
                .and_then(|n| n.value(review))
                .map(std::borrow::Cow::into_owned)
        });
    let frequency_mhz = axis
        .and_then(|a| a.sf)
        .map(|q| q.as_f64())
        .or_else(|| acqus.as_ref().and_then(|a| a.sfo1_mhz))
        .or_else(|| acqus.as_ref().and_then(|a| a.bf1_mhz));
    let present = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_owned());
    let pulse_program = acqus.as_ref().and_then(|a| present(&a.pulse_program));
    let title = processing
        .and_then(|p| p.title.as_ref())
        .and_then(|t| t.value(review))
        .and_then(|t| first_nonempty_line(&t));
    let method = InstrumentMethod {
        name: pulse_program.clone(),
        solvents: acqus
            .as_ref()
            .and_then(|a| present(&a.solvent))
            .into_iter()
            .collect(),
        frequency_mhz,
        nucleus,
        pulse_program,
        scans: acqus.as_ref().map(|a| a.scans).filter(|&n| n > 0),
        relaxation_delay_s: acqus
            .as_ref()
            .map(|a| a.relaxation_delay_s)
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
        instrument: acqus.as_ref().and_then(|a| present(&a.instrument)),
        method,
        peaks: Vec::new(),
        traces: trace.into_iter().collect(),
    })
}

/// Builds a metadata-only [`InstrumentReading`] from a Bruker `acqus` byte slice, read through the document.
pub fn read_acqus(acqus_bytes: &[u8]) -> Result<InstrumentReading> {
    reading(&read_parts(&[("acqus", acqus_bytes)])?)
}

/// Builds a full [`InstrumentReading`] from optional `acqus`, `procs`, and `1r` byte slices, read through the document
/// as one experiment's `acqus`, `pdata/1/procs` and `pdata/1/1r`.
pub fn read_pdata(
    acqus_bytes: Option<&[u8]>,
    procs_bytes: &[u8],
    data_1r: &[u8],
) -> Result<InstrumentReading> {
    let mut files = vec![("pdata/1/procs", procs_bytes), ("pdata/1/1r", data_1r)];
    files.extend(acqus_bytes.map(|b| ("acqus", b)));
    let out = reading(&read_parts(&files)?)?;
    if out.traces.is_empty() {
        return Err(InstrumentError::InvalidBruker(
            "no 1r spectrum the reader reads".to_owned(),
        ));
    }
    Ok(out)
}

/// Reads a Bruker experiment directory (`<exp>/acqus` and optional `<exp>/pdata/1/{procs,1r,title}`), or a
/// `pdata/<procno>` directory with the `acqus` two levels up, through the document.
pub fn read_dir(exp_dir: &Path) -> Result<InstrumentReading> {
    let (acqus_path, pdata_dir) = if exp_dir.join("procs").is_file() {
        (
            exp_dir
                .parent()
                .and_then(Path::parent)
                .map(|p| p.join("acqus")),
            exp_dir.to_path_buf(),
        )
    } else {
        (Some(exp_dir.join("acqus")), exp_dir.join("pdata").join("1"))
    };
    let mut owned: Vec<(&str, Vec<u8>)> = Vec::new();
    if let Some(bytes) = acqus_path
        .as_deref()
        .map(read_optional_file)
        .transpose()?
        .flatten()
    {
        owned.push(("acqus", bytes));
    }
    for name in ["procs", "1r", "title"] {
        if let Some(bytes) = read_optional_file(&pdata_dir.join(name))? {
            owned.push((
                match name {
                    "procs" => "pdata/1/procs",
                    "1r" => "pdata/1/1r",
                    _ => "pdata/1/title",
                },
                bytes,
            ));
        }
    }
    if !owned
        .iter()
        .any(|(p, _)| matches!(*p, "acqus" | "pdata/1/procs"))
    {
        return Err(InstrumentError::InvalidBruker(
            "no acqus or pdata/1/procs in the experiment directory".to_owned(),
        ));
    }
    let files: Vec<(&str, &[u8])> = owned.iter().map(|(p, b)| (*p, b.as_slice())).collect();
    reading(&read_parts(&files)?)
}

fn read_optional_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// One NMR peak chemical shift in ppm and normalized relative intensity (strictly numeric, no text attributes).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct BrukerPeak {
    pub ppm: f64,
    pub intensity: f64,
}

/// One NMR integration region (`from_ppm` >= `to_ppm`) and its normalized baseline-subtracted area.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct BrukerIntegral {
    pub from_ppm: f64,
    pub to_ppm: f64,
    pub area: f64,
}

/// Extracts top `max_peaks` prominent positive peaks from a 1D NMR `(ppm, signal)` trace, normalized to relative
/// intensity and sorted descending by chemical shift.
#[must_use]
pub fn extract_peaks_from_xy(ppm: &[f64], signal: &[f64], max_peaks: usize) -> Vec<BrukerPeak> {
    if max_peaks == 0 || ppm.len() < 3 || ppm.len() != signal.len() {
        return Vec::new();
    }
    let span_ppm = (ppm[0] - ppm[ppm.len() - 1]).abs();
    let min_spacing = (span_ppm * 0.0005).max(0.005);
    let indices = prominent_peaks(ppm, signal, max_peaks, min_spacing, 0.01);
    let peaks: Vec<BrukerPeak> = indices
        .into_iter()
        .filter_map(|i| {
            let (shift, intensity) = (ppm[i], signal[i]);
            (shift.is_finite() && intensity.is_finite() && intensity > 0.0).then_some(BrukerPeak {
                ppm: shift,
                intensity,
            })
        })
        .collect();
    normalize_and_cap_peaks(peaks, max_peaks)
}

fn normalize_and_cap_peaks(mut peaks: Vec<BrukerPeak>, max_peaks: usize) -> Vec<BrukerPeak> {
    if max_peaks == 0 || peaks.is_empty() {
        return Vec::new();
    }
    if peaks.len() > max_peaks {
        peaks.sort_by(|a, b| {
            b.intensity
                .abs()
                .total_cmp(&a.intensity.abs())
                .then_with(|| b.ppm.total_cmp(&a.ppm))
        });
        peaks.truncate(max_peaks);
    }
    let max_abs = peaks
        .iter()
        .map(|p| p.intensity.abs())
        .fold(0.0_f64, f64::max);
    if max_abs > 0.0 {
        for p in &mut peaks {
            p.intensity /= max_abs;
        }
    }
    peaks.sort_by(|a, b| b.ppm.total_cmp(&a.ppm));
    peaks
}

/// Parses numeric 1D peak positions (`F1` ppm) and normalized intensities from Bruker `pdata/1/peaklist.xml`,
/// stripping all text, `creator`, `owner`, `source`, `annotation`, `comment`, and `label` attributes.
pub fn parse_peaklist_xml(data: &[u8], max_peaks: usize) -> Result<Vec<BrukerPeak>> {
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let text = decode_text_auto(data);
    let doc = roxmltree::Document::parse(&text)
        .map_err(|e| InstrumentError::InvalidBruker(format!("invalid peaklist.xml: {e}")))?;

    let mut peaks = Vec::new();
    for node in doc.descendants() {
        if !node.is_element() || node.tag_name().name() != "Peak1D" {
            continue;
        }
        let Some(ppm) = node
            .attribute("F1")
            .or_else(|| node.attribute("F1_ppm"))
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        let Some(intensity) = node
            .attribute("intensity")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        peaks.push(BrukerPeak { ppm, intensity });
    }
    Ok(normalize_and_cap_peaks(peaks, max_peaks))
}

/// Extracts compact numeric 1D NMR peaks from a Bruker dataset, preferring `pdata/1/peaklist.xml` when present
/// and falling back to prominent peaks over `read_pdata(acqus, procs, data_1r)` when `peaklist.xml` is absent
/// or empty.
pub fn extract_peaks(
    peaklist_xml: Option<&[u8]>,
    procs: Option<&[u8]>,
    data_1r: Option<&[u8]>,
    acqus: Option<&[u8]>,
    max_peaks: usize,
) -> Result<Vec<BrukerPeak>> {
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let mut xml_err = None;
    if let Some(xml) = peaklist_xml {
        match parse_peaklist_xml(xml, max_peaks) {
            Ok(peaks) if !peaks.is_empty() => return Ok(peaks),
            Ok(_) => {}
            Err(err) => xml_err = Some(err),
        }
    }
    if let (Some(procs_bytes), Some(raw_1r)) = (procs, data_1r) {
        let reading = read_pdata(acqus, procs_bytes, raw_1r)?;
        let Some(trace) = reading.traces.first() else {
            return Ok(Vec::new());
        };
        let x: Vec<f64> = trace.points.iter().map(|&(ppm, _)| ppm).collect();
        let signal: Vec<f64> = trace.points.iter().map(|&(_, y)| y).collect();
        return Ok(extract_peaks_from_xy(&x, &signal, max_peaks));
    }
    if let Some(err) = xml_err {
        return Err(err);
    }
    Ok(Vec::new())
}

/// Parses integration regions `(from_ppm, to_ppm)` with `from_ppm > to_ppm` from a Bruker `pdata/1/intrng` file,
/// ignoring the TopSpin scale header line and any non-numeric text.
pub fn parse_intrng(data: &[u8]) -> Result<Vec<(f64, f64)>> {
    let text = decode_text_auto(data);
    let mut regions = Vec::new();
    for raw_line in text.lines() {
        let mut parts = raw_line.split_whitespace();
        let (Some(first), Some(second)) = (parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(a), Ok(b)) = (first.parse::<f64>(), second.parse::<f64>()) else {
            continue;
        };
        if !a.is_finite() || !b.is_finite() {
            continue;
        }
        let (from_ppm, to_ppm) = (a.max(b), a.min(b));
        if from_ppm > to_ppm {
            regions.push((from_ppm, to_ppm));
        }
    }
    regions.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    Ok(regions)
}

/// Extracts normalized baseline-subtracted integration regions from Bruker `pdata/1/intrng` over `read_pdata`.
pub fn extract_integrals(
    intrng: &[u8],
    procs: &[u8],
    data_1r: &[u8],
    acqus: Option<&[u8]>,
) -> Result<Vec<BrukerIntegral>> {
    let regions = parse_intrng(intrng)?;
    if regions.is_empty() {
        return Ok(Vec::new());
    }
    let reading = read_pdata(acqus, procs, data_1r)?;
    let Some(trace) = reading.traces.first() else {
        return Ok(Vec::new());
    };
    let mut out: Vec<BrukerIntegral> = regions
        .into_iter()
        .map(|(from_ppm, to_ppm)| BrukerIntegral {
            from_ppm,
            to_ppm,
            area: integral(&trace.points, to_ppm, from_ppm, 0.02),
        })
        .filter(|r| r.area.is_finite())
        .collect();
    let max_abs = out.iter().map(|r| r.area.abs()).fold(0.0_f64, f64::max);
    if max_abs > 0.0 {
        for r in &mut out {
            r.area /= max_abs;
        }
    }
    Ok(out)
}

/// Integrates signal intensity between `lo` and `hi` ppm after subtracting median flank baseline.
///
/// Mirrors `sequency_lab_data.instruments.bruker.integral`.
#[must_use]
pub fn integral(points: &[(f64, f64)], lo: f64, hi: f64, flank: f64) -> f64 {
    let mut flanks: Vec<f64> = points
        .iter()
        .filter_map(|&(ppm, y)| {
            (((lo - flank)..lo).contains(&ppm) || (ppm > hi && ppm <= hi + flank)).then_some(y)
        })
        .collect();

    let baseline = median_in_place(&mut flanks).unwrap_or(0.0);
    points
        .iter()
        .filter(|&&(ppm, _)| ppm >= lo && ppm <= hi)
        .map(|&(_, y)| y - baseline)
        .sum()
}

/// Computes the intensity-weighted chemical shift center of the tallest signal in `[lo, hi]` ppm.
///
/// Mirrors `sequency_lab_data.instruments.bruker.multiplet_center`.
#[must_use]
pub fn multiplet_center(points: &[(f64, f64)], lo: f64, hi: f64, half_width: f64) -> Option<f64> {
    let mut top_ppm = None;
    let mut max_y = f64::NEG_INFINITY;
    for &(ppm, y) in points {
        if ppm >= lo && ppm <= hi && y > max_y {
            max_y = y;
            top_ppm = Some(ppm);
        }
    }
    let center = top_ppm?;
    let floor = 0.1 * max_y;

    let mut weighted_sum = 0.0_f64;
    let mut y_sum = 0.0_f64;
    for &(ppm, y) in points {
        if ppm >= center - half_width && ppm <= center + half_width && y > floor {
            weighted_sum += ppm * y;
            y_sum += y;
        }
    }
    (y_sum != 0.0).then_some(weighted_sum / y_sum)
}

/// Every stored point of a Bruker signal file, a `fid`, `ser` or processed spectrum, in file order, as
/// `BYTORDA`/`BYTORDP` and `DTYPA`/`DTYPP` give them.
fn decode_samples(data: &[u8], byte_order: ByteOrder, data_type: PdataType) -> Result<Vec<f64>> {
    match data_type {
        PdataType::Int32 => {
            let (chunks, rem) = data.as_chunks::<4>();
            if !rem.is_empty() {
                return Err(InstrumentError::InvalidBruker(format!(
                    "a signal file of {} bytes, not a multiple of 4 for int32 data",
                    data.len()
                )));
            }
            let out = chunks
                .iter()
                .map(|&arr| {
                    let val = match byte_order {
                        ByteOrder::LittleEndian => i32::from_le_bytes(arr),
                        ByteOrder::BigEndian => i32::from_be_bytes(arr),
                    };
                    f64::from(val)
                })
                .collect();
            Ok(out)
        }
        PdataType::Float64 => {
            let (chunks, rem) = data.as_chunks::<8>();
            if !rem.is_empty() {
                return Err(InstrumentError::InvalidBruker(format!(
                    "a signal file of {} bytes, not a multiple of 8 for float64 data",
                    data.len()
                )));
            }
            let out = chunks
                .iter()
                .map(|&arr| match byte_order {
                    ByteOrder::LittleEndian => f64::from_le_bytes(arr),
                    ByteOrder::BigEndian => f64::from_be_bytes(arr),
                })
                .collect();
            Ok(out)
        }
    }
}

fn parse_comment_stamp(comment: &str) -> Option<String> {
    let trimmed = comment.trim_start();
    let dt = trimmed.get(..19)?;
    let bytes = dt.as_bytes();
    let valid_dt = bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b' '
        && bytes[13] == b':'
        && bytes[16] == b':'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 7 | 10 | 13 | 16) || b.is_ascii_digit());
    if !valid_dt {
        return None;
    }

    let rest = &trimmed[19..];
    let after_frac = if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        &frac[digits..]
    } else {
        rest
    };

    let after_space = after_frac.strip_prefix(' ')?;
    if after_space.len() < 5 {
        return None;
    }
    let tz = &after_space[..5];
    let tz_bytes = tz.as_bytes();
    let valid_tz =
        matches!(tz_bytes[0], b'+' | b'-') && tz_bytes[1..].iter().all(u8::is_ascii_digit);
    valid_tz.then(|| format!("{dt} {tz}"))
}

fn parse_acqus_path(comment: &str) -> Option<String> {
    let trimmed = comment.trim();
    let prefix = trimmed.strip_suffix("/acqus")?;
    if prefix.is_empty() || prefix.contains(char::is_whitespace) {
        return None;
    }
    let bytes = prefix.as_bytes();
    let is_abs = prefix.starts_with('/')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'/');
    is_abs.then(|| prefix.to_owned())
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

fn strip_array_spec(val: &str) -> Option<&str> {
    let rest = val.strip_prefix("(0..")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    rest[digits..].strip_prefix(')')
}

fn strip_angle_brackets(val: &str) -> &str {
    val.strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(val)
}

fn median_in_place(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        Some(values[mid])
    } else {
        Some((values[mid - 1] + values[mid]) / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_ACQUS: &[u8] = b"##TITLE= Parameter file\n\
##$NUC1= <1H>\n\
##$PULPROG= <zg30>\n\
##$INSTRUM= <Avance NEO 600>\n\
##$SOLVENT= <CDCl3>\n\
##$NS= 16\n\
##$SFO1= 600.13\n\
##$SW_h= 12000\n\
##END=\n";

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
    fn a_reading_takes_the_title_of_pdata_1_and_the_acqus() {
        let data_1r = i32_le(&[100, 250]);
        let reading = reading(
            &read_parts(&[
                ("acqus", SAMPLE_ACQUS),
                ("pdata/1/procs", SAMPLE_PROCS),
                ("pdata/1/1r", &data_1r),
                ("pdata/1/title", b"\n  Exp 1  \nmore\n"),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(reading.sample_name.as_deref(), Some("Exp 1"));
        assert_eq!(reading.instrument.as_deref(), Some("Avance NEO 600"));
        assert_eq!(reading.method.nucleus.as_deref(), Some("1H"));
        assert_eq!(reading.method.scans, Some(16));
        assert_eq!(reading.traces.len(), 1);
    }

    #[test]
    fn a_reading_of_procs_and_1r_alone_takes_axnuc() {
        let data_1r = i32_le(&[100, 250]);
        let reading = read_pdata(None, SAMPLE_PROCS, &data_1r).unwrap();
        assert_eq!(reading.method.nucleus.as_deref(), Some("1H"));
        assert_eq!(reading.traces[0].points.len(), 2);
        assert_eq!(reading.traces[0].points[0].1, 100.0);
        assert_eq!(reading.traces[0].points[1].1, 250.0);
    }

    #[test]
    fn a_folder_with_neither_acqus_nor_procs_is_refused() {
        assert!(read_parts(&[("pdata/1/title", b"orphan title")]).is_err());
    }

    #[test]
    fn a_refused_file_fails_the_reading_with_its_reason() {
        let err = read_pdata(None, SAMPLE_PROCS, &i32_le(&[1, 2, 3]))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("a size other than the SI points its proc files declare in 1r"),
            "{err}"
        );
    }

    #[test]
    fn parse_peaklist_xml_strips_text_normalizes_and_caps() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<PeakList modified="2026-01-02T03:04:05">
  <PeakList1D>
    <PeakList1DHeader creator="alice" owner="lab_user" source="D:/data/alice/1"/>
    <Peak1D F1="1.2500" intensity="25.0" type="0" annotation="methyl" comment="secret"/>
    <Peak1D F1="7.2600" intensity="100.0" type="0" label="CDCl3"/>
    <Peak1D F1="3.8000" intensity="50.0" type="0"/>
    <Peak1D F1="0.9000" intensity="10.0" type="0"/>
  </PeakList1D>
</PeakList>"#;
        let peaks = parse_peaklist_xml(xml, 3).unwrap();
        assert_eq!(peaks.len(), 3);
        assert!((peaks[0].ppm - 7.26).abs() < 1e-9);
        assert!((peaks[0].intensity - 1.0).abs() < 1e-9);
        assert!((peaks[1].ppm - 3.80).abs() < 1e-9);
        assert!((peaks[1].intensity - 0.5).abs() < 1e-9);
        assert!((peaks[2].ppm - 1.25).abs() < 1e-9);
        assert!((peaks[2].intensity - 0.25).abs() < 1e-9);
        assert!(parse_peaklist_xml(xml, 0).unwrap().is_empty());
    }

    #[test]
    fn extract_peaks_falls_back_to_pdata_when_peaklist_absent_or_empty() {
        let procs = b"##TITLE= Parameter file\n\
##$BYTORDP= 0\n\
##$DTYPP= 0\n\
##$NC_proc= 0\n\
##$OFFSET= 10\n\
##$SF= 500\n\
##$SW_p= 5000\n\
##$SI= 64\n\
##$AXNUC= <1H>\n\
##END=\n";
        let mut values = vec![10_i32; 64];
        values[12] = 1000;
        values[40] = 500;
        let data_1r = i32_le(&values);

        let from_pdata = extract_peaks(None, Some(procs), Some(&data_1r), None, 10).unwrap();
        assert_eq!(from_pdata.len(), 2);
        assert!(from_pdata[0].ppm > from_pdata[1].ppm);
        assert!((from_pdata[0].intensity - 1.0).abs() < 1e-9);
        assert!((from_pdata[1].intensity - 0.5).abs() < 1e-9);

        let empty_xml = b"<PeakList><PeakList1D/></PeakList>";
        let fallback =
            extract_peaks(Some(empty_xml), Some(procs), Some(&data_1r), None, 10).unwrap();
        assert_eq!(fallback, from_pdata);

        let bad_xml = b"<not valid xml";
        assert!(extract_peaks(Some(bad_xml), None, None, None, 10).is_err());
        let fallback_on_bad =
            extract_peaks(Some(bad_xml), Some(procs), Some(&data_1r), None, 10).unwrap();
        assert_eq!(fallback_on_bad, from_pdata);
    }

    #[test]
    fn parse_intrng_and_extract_integrals_normalize_regions() {
        let intrng = b"A 0.0\n8.50 7.90\n3.90 3.50\n5.00 5.00\ncomment line\n";
        let regions = parse_intrng(intrng).unwrap();
        assert_eq!(regions, vec![(8.5, 7.9), (3.9, 3.5)]);

        let procs = b"##TITLE= Parameter file\n\
##$BYTORDP= 0\n\
##$DTYPP= 0\n\
##$NC_proc= 0\n\
##$OFFSET= 10\n\
##$SF= 500\n\
##$SW_p= 5000\n\
##$SI= 64\n\
##$AXNUC= <1H>\n\
##END=\n";
        let mut values = vec![0_i32; 64];
        values[12] = 1000;
        values[40] = 500;
        let data_1r = i32_le(&values);

        let integrals = extract_integrals(intrng, procs, &data_1r, None).unwrap();
        assert_eq!(integrals.len(), 2);
        assert!((integrals[0].from_ppm - 8.5).abs() < 1e-9);
        assert!((integrals[0].to_ppm - 7.9).abs() < 1e-9);
        assert!((integrals[0].area - 1.0).abs() < 1e-9);
        assert!((integrals[1].area - 0.5).abs() < 1e-9);
    }
}
