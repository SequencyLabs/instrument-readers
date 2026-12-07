//! An mzML 1.1 writer for a neutral mass spectrometry or diode-array run, clean by construction.
//!
//! [`write`] takes an [`MsRun`]: numbers and closed enums only. It holds no string, so no sample name, file name,
//! method, operator, path or comment from a lab file can reach the output. The writer composes every byte itself:
//!
//! - Metadata is PSI-MS and Unit Ontology terms alone (`cv.rs`), with typed numbers as their values. The instrument
//!   model is a closed enum ([`InstrumentModel`]) mapped to a CV term.
//! - The only identifiers are the run's [`ExportId`], minted by [`crate::export::id`] and never a caller's string, the
//!   writer's fixed IDs, and `scan=N` and `chromatogram=N` from each spectrum's and chromatogram's position.
//! - Arrays are little-endian 64-bit floats, base64-encoded, uncompressed or zlib-compressed ([`Compression`]).
//!
//! Before returning, [`write`] re-parses its output with [`check`], a default-deny check of every element, attribute
//! and text, and compares the counts it reads back with the run's. Any departure withholds the run ([`Withheld`]),
//! whose reasons are closed and never quote the document.

mod base64;
mod check;
pub(crate) mod cv;

use std::fmt::Write as _;
use std::io::Write as _;

pub use check::{Checked, MAX_DOCUMENT_BYTES, check};
use cv::Term;

use crate::export::id::ExportId;

/// The mzML namespace.
pub(crate) const NAMESPACE: &str = "http://psi.hupo.org/ms/mzml";
/// The exact first line of every document [`write`] produces.
pub(crate) const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n";
/// The ID of the single `instrumentConfiguration`.
pub(crate) const INSTRUMENT_CONFIGURATION_ID: &str = "ic_1";
/// The ID of the single `dataProcessing`.
pub(crate) const DATA_PROCESSING_ID: &str = "dp_1";
/// The ID and name of the single `sourceFile`: a fixed literal, since the lab's file name is never written.
pub(crate) const SOURCE_FILE_ID: &str = "source_1";
/// The ID of the writer's own `software` entry.
pub(crate) const SOFTWARE_ID: &str = "sequency_instruments";
/// The version of the writer's own `software` entry: this crate's.
pub(crate) const SOFTWARE_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Where every `sourceFile` says it is: nowhere in particular, since the lab's path is never written.
pub(crate) const SOURCE_LOCATION: &str = "file:///";
/// The PSI-MS vocabulary's `cv` entry: `(id, fullName, URI)`.
pub(crate) const CV_MS: (&str, &str, &str) = (
    "MS",
    "Proteomics Standards Initiative Mass Spectrometry Ontology",
    "https://raw.githubusercontent.com/HUPO-PSI/psi-ms-CV/master/psi-ms.obo",
);
/// The Unit Ontology's `cv` entry: `(id, fullName, URI)`.
pub(crate) const CV_UO: (&str, &str, &str) = (
    "UO",
    "Unit Ontology",
    "http://ontologies.berkeleybop.org/uo.obo",
);

/// mzML's `defaultArrayLength` is an `xs:int`, so no array may be longer.
pub const MAX_ARRAY_LENGTH: usize = i32::MAX as usize;

/// The polarity of a scan or chromatogram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Polarity {
    Positive,
    Negative,
}

/// How a spectrum's points were stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Representation {
    /// One point per detected peak.
    Centroid,
    /// Points sampled along the m/z axis.
    Profile,
}

/// The file format a run was read from, written as the source file's format term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    ThermoRaw,
    WatersRaw,
    AgilentMassHunter,
}

/// The instrument model, from the readers' closed vendor tables. A model with no term of its own is written as its
/// vendor's generic term, and an unknown vendor as the generic "instrument model".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstrumentModel {
    Unknown,
    Thermo,
    Waters,
    Agilent,
    WatersSqDetector2,
    WatersAcquityQda,
    Agilent6530,
    Agilent6530A,
    Agilent6530B,
}

impl InstrumentModel {
    const fn term(self) -> Term {
        match self {
            Self::Unknown => cv::INSTRUMENT_MODEL,
            Self::Thermo => cv::THERMO_MODEL,
            Self::Waters => cv::WATERS_MODEL,
            Self::Agilent => cv::AGILENT_MODEL,
            Self::WatersSqDetector2 => cv::SQ_DETECTOR_2,
            Self::WatersAcquityQda => cv::ACQUITY_QDA,
            Self::Agilent6530 => cv::AGILENT_6530,
            Self::Agilent6530A => cv::AGILENT_6530A,
            Self::Agilent6530B => cv::AGILENT_6530B,
        }
    }
}

/// The precursor an MSn scan fragmented.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Precursor {
    /// The selected ion's m/z.
    pub mz: f64,
    /// The full width of the isolation window in m/z, centered on `mz`, when known.
    pub isolation_width: Option<f64>,
    /// The collision energy in electronvolts of collision-induced dissociation, when known. Without it the activation
    /// is left unstated.
    pub collision_energy_ev: Option<f64>,
}

/// One spectrum: every point the instrument stored for one scan.
#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    /// 1 for MS1, 2 or more for MSn.
    pub ms_level: u8,
    /// Scan start time in minutes.
    pub rt_minutes: f64,
    pub polarity: Option<Polarity>,
    pub representation: Representation,
    /// The precursor of an MSn scan; None for MS1.
    pub precursor: Option<Precursor>,
    pub mz: Vec<f64>,
    pub intensity: Vec<f64>,
}

/// What a chromatogram traces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChromatogramKind {
    /// The total ion current of the MS scans.
    TotalIonCurrent,
    /// The current of one selected ion, at this m/z.
    SelectedIon { mz: f64 },
    /// A UV/Vis absorbance trace, at this wavelength in nanometers when known. Intensities are in absorbance units.
    Absorbance { wavelength_nm: Option<f64> },
}

/// One chromatogram: a signal over the run's minutes.
#[derive(Debug, Clone, PartialEq)]
pub struct Chromatogram {
    pub kind: ChromatogramKind,
    pub polarity: Option<Polarity>,
    pub time_minutes: Vec<f64>,
    pub intensity: Vec<f64>,
}

/// One diode-array spectrum: the absorbance at every wavelength at one time point. Written as ProteoWizard writes a
/// PDA or DAD scan: an "electromagnetic radiation spectrum", a "profile spectrum" since the mzML mapping rules require
/// a spectrum representation, with a "wavelength array" in nanometers, after the MS scans, with no MS level.
#[derive(Debug, Clone, PartialEq)]
pub struct AbsorptionSpectrum {
    /// Scan start time in minutes.
    pub rt_minutes: f64,
    pub wavelength_nm: Vec<f64>,
    /// Absorbance at each wavelength, in absorbance units.
    pub absorbance: Vec<f64>,
}

/// A whole LC-MS, MS or diode-array run, as neutral numbers and closed enums.
#[derive(Debug, Clone, PartialEq)]
pub struct MsRun {
    pub instrument: InstrumentModel,
    pub source_format: Option<SourceFormat>,
    pub scans: Vec<Scan>,
    /// The diode-array cube, one spectrum per time point, written after the scans.
    pub absorption: Vec<AbsorptionSpectrum>,
    pub chromatograms: Vec<Chromatogram>,
}

/// How binary arrays are compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    #[default]
    None,
    Zlib,
}

/// Why a run is withheld rather than written. Every reason is closed: none quotes the run or the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Withheld {
    /// The run has no scans, no absorption spectra and no chromatograms.
    #[error("empty: the run has no scans, no absorption spectra and no chromatograms")]
    Empty,
    /// A scan's MS level is 0, or an MS1 scan has a precursor.
    #[error("invalid_ms_level: an MS level is 0, or an MS1 scan has a precursor")]
    InvalidMsLevel,
    /// A scalar value (a time, m/z, width, energy or wavelength) is not finite, or a width is negative.
    #[error("non_finite: a scalar value is not finite, or a width is negative")]
    NonFinite,
    /// Paired arrays differ in length.
    #[error("array_length_mismatch: paired arrays differ in length")]
    ArrayLengthMismatch,
    /// An array is longer than mzML's `defaultArrayLength` can say, or the document is longer than the self-check
    /// reads ([`MAX_DOCUMENT_BYTES`], 4 GiB).
    #[error("too_large: an array or the document is larger than the writer can write and check")]
    TooLarge,
    /// zlib compression failed.
    #[error("compression: zlib compression failed")]
    Compression,
    /// The written document failed the self-check at byte `at`.
    #[error("self_check: the document fails the self-check at byte {at}: {why}")]
    SelfCheck { at: usize, why: &'static str },
}

impl Withheld {
    /// A short, closed code for the reason, for counting withheld runs by reason.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::InvalidMsLevel => "invalid_ms_level",
            Self::NonFinite => "non_finite",
            Self::ArrayLengthMismatch => "array_length_mismatch",
            Self::TooLarge => "too_large",
            Self::Compression => "compression",
            Self::SelfCheck { .. } => "self_check",
        }
    }
}

fn validate(run: &MsRun) -> Result<(), Withheld> {
    if run.scans.is_empty() && run.absorption.is_empty() && run.chromatograms.is_empty() {
        return Err(Withheld::Empty);
    }
    let finite = |v: f64| v.is_finite().then_some(()).ok_or(Withheld::NonFinite);
    let paired = |a: &[f64], b: &[f64]| {
        if a.len() != b.len() {
            Err(Withheld::ArrayLengthMismatch)
        } else if a.len() > MAX_ARRAY_LENGTH {
            Err(Withheld::TooLarge)
        } else {
            Ok(())
        }
    };
    if run.scans.len().saturating_add(run.absorption.len()) > MAX_ARRAY_LENGTH
        || run.chromatograms.len() > MAX_ARRAY_LENGTH
    {
        return Err(Withheld::TooLarge);
    }
    for scan in &run.scans {
        if scan.ms_level == 0 || (scan.ms_level == 1 && scan.precursor.is_some()) {
            return Err(Withheld::InvalidMsLevel);
        }
        finite(scan.rt_minutes)?;
        if let Some(p) = scan.precursor {
            finite(p.mz)?;
            if let Some(w) = p.isolation_width {
                finite(w)?;
                if w < 0.0 {
                    return Err(Withheld::NonFinite);
                }
            }
            if let Some(e) = p.collision_energy_ev {
                finite(e)?;
            }
        }
        paired(&scan.mz, &scan.intensity)?;
    }
    for a in &run.absorption {
        finite(a.rt_minutes)?;
        for &nm in &a.wavelength_nm {
            finite(nm)?;
        }
        paired(&a.wavelength_nm, &a.absorbance)?;
    }
    for c in &run.chromatograms {
        match c.kind {
            ChromatogramKind::TotalIonCurrent
            | ChromatogramKind::Absorbance {
                wavelength_nm: None,
            } => {}
            ChromatogramKind::SelectedIon { mz } => finite(mz)?,
            ChromatogramKind::Absorbance {
                wavelength_nm: Some(nm),
            } => finite(nm)?,
        }
        paired(&c.time_minutes, &c.intensity)?;
    }
    Ok(())
}

/// Writes `run` as an mzML 1.1.0 document whose `run` ID is `id`, then checks it ([`check`]) and returns its bytes,
/// or why the run is withheld.
pub fn write(run: &MsRun, id: &ExportId, compression: Compression) -> Result<Vec<u8>, Withheld> {
    validate(run)?;
    let mut w = Writer {
        out: String::new(),
        compression,
    };
    w.document(run, id)?;
    let bytes = w.out.into_bytes();
    let checked = check(&bytes, id)?;
    let wrote = Checked {
        spectra: run
            .scans
            .iter()
            .map(|s| s.mz.len())
            .chain(run.absorption.iter().map(|a| a.wavelength_nm.len()))
            .collect(),
        chromatograms: run
            .chromatograms
            .iter()
            .map(|c| c.time_minutes.len())
            .collect(),
    };
    if checked != wrote {
        return Err(Withheld::SelfCheck {
            at: 0,
            why: "the counts read back differ from the run's",
        });
    }
    Ok(bytes)
}

/// A number as mzML text: Rust's shortest round-trip decimal, with no exponent, so only ASCII digits, `-` and `.`.
fn number(v: f64) -> String {
    format!("{v}")
}

struct Writer {
    out: String,
    compression: Compression,
}

impl Writer {
    fn line(&mut self, text: &str) {
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// A flag term: a `cvParam` with an empty value.
    fn param(&mut self, term: Term) {
        self.cv_param(term, "", None);
    }

    /// A term with a number as its value.
    fn valued(&mut self, term: Term, value: f64, unit: Option<Term>) {
        self.cv_param(term, &number(value), unit);
    }

    fn cv_param(&mut self, term: Term, value: &str, unit: Option<Term>) {
        let _ = write!(
            self.out,
            "<cvParam cvRef=\"{}\" accession=\"{}\" name=\"{}\" value=\"{value}\"",
            term.cv_ref(),
            term.accession,
            term.name,
        );
        if let Some(u) = unit {
            let _ = write!(
                self.out,
                " unitCvRef=\"{}\" unitAccession=\"{}\" unitName=\"{}\"",
                u.cv_ref(),
                u.accession,
                u.name
            );
        }
        self.out.push_str("/>\n");
    }

    fn polarity(&mut self, polarity: Option<Polarity>) {
        match polarity {
            Some(Polarity::Positive) => self.param(cv::POSITIVE_SCAN),
            Some(Polarity::Negative) => self.param(cv::NEGATIVE_SCAN),
            None => {}
        }
    }

    fn document(&mut self, run: &MsRun, id: &ExportId) -> Result<(), Withheld> {
        self.out.push_str(DECLARATION);
        let _ = writeln!(self.out, "<mzML xmlns=\"{NAMESPACE}\" version=\"1.1.0\">");
        self.line("<cvList count=\"2\">");
        for (id, full, uri) in [CV_MS, CV_UO] {
            let _ = writeln!(
                self.out,
                "<cv id=\"{id}\" fullName=\"{full}\" URI=\"{uri}\"/>"
            );
        }
        self.line("</cvList>");

        self.line("<fileDescription>");
        self.line("<fileContent>");
        if run.scans.iter().any(|s| s.ms_level == 1) {
            self.param(cv::MS1_SPECTRUM);
        }
        if run.scans.iter().any(|s| s.ms_level > 1) {
            self.param(cv::MSN_SPECTRUM);
        }
        if !run.absorption.is_empty() {
            self.param(cv::EMR_SPECTRUM);
        }
        let has = |f: fn(&ChromatogramKind) -> bool| run.chromatograms.iter().any(|c| f(&c.kind));
        if has(|k| matches!(k, ChromatogramKind::TotalIonCurrent)) {
            self.param(cv::TIC_CHROMATOGRAM);
        }
        if has(|k| matches!(k, ChromatogramKind::SelectedIon { .. })) {
            self.param(cv::SIC_CHROMATOGRAM);
        }
        if has(|k| matches!(k, ChromatogramKind::Absorbance { .. })) {
            self.param(cv::ABSORPTION_CHROMATOGRAM);
        }
        self.line("</fileContent>");
        self.line("<sourceFileList count=\"1\">");
        let _ = writeln!(
            self.out,
            "<sourceFile id=\"{SOURCE_FILE_ID}\" name=\"{SOURCE_FILE_ID}\" location=\"{SOURCE_LOCATION}\">"
        );
        self.param(cv::SCAN_NUMBER_NATIVE_ID);
        match run.source_format {
            Some(SourceFormat::ThermoRaw) => self.param(cv::THERMO_RAW_FORMAT),
            Some(SourceFormat::WatersRaw) => self.param(cv::WATERS_RAW_FORMAT),
            Some(SourceFormat::AgilentMassHunter) => self.param(cv::MASSHUNTER_FORMAT),
            None => {}
        }
        self.line("</sourceFile>");
        self.line("</sourceFileList>");
        self.line("</fileDescription>");

        self.line("<softwareList count=\"1\">");
        let _ = writeln!(
            self.out,
            "<software id=\"{SOFTWARE_ID}\" version=\"{SOFTWARE_VERSION}\">"
        );
        self.param(cv::CUSTOM_SOFTWARE);
        self.line("</software>");
        self.line("</softwareList>");

        self.line("<instrumentConfigurationList count=\"1\">");
        let _ = writeln!(
            self.out,
            "<instrumentConfiguration id=\"{INSTRUMENT_CONFIGURATION_ID}\">"
        );
        self.param(run.instrument.term());
        self.line("</instrumentConfiguration>");
        self.line("</instrumentConfigurationList>");

        self.line("<dataProcessingList count=\"1\">");
        let _ = writeln!(self.out, "<dataProcessing id=\"{DATA_PROCESSING_ID}\">");
        let _ = writeln!(
            self.out,
            "<processingMethod order=\"1\" softwareRef=\"{SOFTWARE_ID}\">"
        );
        self.param(cv::CONVERSION_TO_MZML);
        self.line("</processingMethod>");
        self.line("</dataProcessing>");
        self.line("</dataProcessingList>");

        let _ = writeln!(
            self.out,
            "<run id=\"{}\" defaultInstrumentConfigurationRef=\"{INSTRUMENT_CONFIGURATION_ID}\" defaultSourceFileRef=\"{SOURCE_FILE_ID}\">",
            id.as_str()
        );
        let _ = writeln!(
            self.out,
            "<spectrumList count=\"{}\" defaultDataProcessingRef=\"{DATA_PROCESSING_ID}\">",
            run.scans.len() + run.absorption.len()
        );
        for (index, scan) in run.scans.iter().enumerate() {
            self.spectrum(index, scan)?;
        }
        for (i, a) in run.absorption.iter().enumerate() {
            self.absorption(run.scans.len() + i, a)?;
        }
        self.line("</spectrumList>");
        if !run.chromatograms.is_empty() {
            let _ = writeln!(
                self.out,
                "<chromatogramList count=\"{}\" defaultDataProcessingRef=\"{DATA_PROCESSING_ID}\">",
                run.chromatograms.len()
            );
            for (index, c) in run.chromatograms.iter().enumerate() {
                self.chromatogram(index, c)?;
            }
            self.line("</chromatogramList>");
        }
        self.line("</run>");
        self.line("</mzML>");
        Ok(())
    }

    fn spectrum(&mut self, index: usize, scan: &Scan) -> Result<(), Withheld> {
        let _ = writeln!(
            self.out,
            "<spectrum index=\"{index}\" id=\"scan={}\" defaultArrayLength=\"{}\">",
            index + 1,
            scan.mz.len()
        );
        self.param(if scan.ms_level == 1 {
            cv::MS1_SPECTRUM
        } else {
            cv::MSN_SPECTRUM
        });
        self.valued(cv::MS_LEVEL, f64::from(scan.ms_level), None);
        self.polarity(scan.polarity);
        self.param(match scan.representation {
            Representation::Centroid => cv::CENTROID_SPECTRUM,
            Representation::Profile => cv::PROFILE_SPECTRUM,
        });
        self.line("<scanList count=\"1\">");
        self.param(cv::NO_COMBINATION);
        self.line("<scan>");
        self.valued(cv::SCAN_START_TIME, scan.rt_minutes, Some(cv::MINUTE));
        self.line("</scan>");
        self.line("</scanList>");
        if let Some(p) = scan.precursor {
            self.line("<precursorList count=\"1\">");
            self.line("<precursor>");
            if let Some(width) = p.isolation_width {
                self.line("<isolationWindow>");
                self.valued(cv::ISOLATION_TARGET_MZ, p.mz, Some(cv::MZ));
                self.valued(cv::ISOLATION_LOWER_OFFSET, width / 2.0, Some(cv::MZ));
                self.valued(cv::ISOLATION_UPPER_OFFSET, width / 2.0, Some(cv::MZ));
                self.line("</isolationWindow>");
            }
            self.line("<selectedIonList count=\"1\">");
            self.line("<selectedIon>");
            self.valued(cv::SELECTED_ION_MZ, p.mz, Some(cv::MZ));
            self.line("</selectedIon>");
            self.line("</selectedIonList>");
            self.line("<activation>");
            if let Some(energy) = p.collision_energy_ev {
                self.param(cv::CID);
                self.valued(cv::COLLISION_ENERGY, energy, Some(cv::ELECTRONVOLT));
            }
            self.line("</activation>");
            self.line("</precursor>");
            self.line("</precursorList>");
        }
        self.line("<binaryDataArrayList count=\"2\">");
        self.array(&scan.mz, cv::MZ_ARRAY, cv::MZ)?;
        self.array(&scan.intensity, cv::INTENSITY_ARRAY, cv::DETECTOR_COUNTS)?;
        self.line("</binaryDataArrayList>");
        self.line("</spectrum>");
        Ok(())
    }

    fn absorption(&mut self, index: usize, a: &AbsorptionSpectrum) -> Result<(), Withheld> {
        let _ = writeln!(
            self.out,
            "<spectrum index=\"{index}\" id=\"scan={}\" defaultArrayLength=\"{}\">",
            index + 1,
            a.wavelength_nm.len()
        );
        self.param(cv::EMR_SPECTRUM);
        self.param(cv::PROFILE_SPECTRUM);
        if let (Some(low), Some(high)) = (
            a.wavelength_nm.iter().copied().reduce(f64::min),
            a.wavelength_nm.iter().copied().reduce(f64::max),
        ) {
            self.valued(cv::LOWEST_OBSERVED_WAVELENGTH, low, Some(cv::NANOMETER));
            self.valued(cv::HIGHEST_OBSERVED_WAVELENGTH, high, Some(cv::NANOMETER));
        }
        self.line("<scanList count=\"1\">");
        self.param(cv::NO_COMBINATION);
        self.line("<scan>");
        self.valued(cv::SCAN_START_TIME, a.rt_minutes, Some(cv::MINUTE));
        self.line("</scan>");
        self.line("</scanList>");
        self.line("<binaryDataArrayList count=\"2\">");
        self.array(&a.wavelength_nm, cv::WAVELENGTH_ARRAY, cv::NANOMETER)?;
        self.array(&a.absorbance, cv::INTENSITY_ARRAY, cv::ABSORBANCE_UNIT)?;
        self.line("</binaryDataArrayList>");
        self.line("</spectrum>");
        Ok(())
    }

    fn chromatogram(&mut self, index: usize, c: &Chromatogram) -> Result<(), Withheld> {
        let _ = writeln!(
            self.out,
            "<chromatogram index=\"{index}\" id=\"chromatogram={}\" defaultArrayLength=\"{}\">",
            index + 1,
            c.time_minutes.len()
        );
        let mut product = None;
        let unit = match c.kind {
            ChromatogramKind::TotalIonCurrent => {
                self.param(cv::TIC_CHROMATOGRAM);
                cv::DETECTOR_COUNTS
            }
            ChromatogramKind::SelectedIon { mz } => {
                self.param(cv::SIC_CHROMATOGRAM);
                product = Some(mz);
                cv::DETECTOR_COUNTS
            }
            ChromatogramKind::Absorbance { wavelength_nm } => {
                self.param(cv::ABSORPTION_CHROMATOGRAM);
                if let Some(nm) = wavelength_nm {
                    self.valued(cv::DETECTION_WAVELENGTH, nm, Some(cv::NANOMETER));
                }
                cv::ABSORBANCE_UNIT
            }
        };
        self.polarity(c.polarity);
        if let Some(mz) = product {
            self.line("<product>");
            self.line("<isolationWindow>");
            self.valued(cv::ISOLATION_TARGET_MZ, mz, Some(cv::MZ));
            self.line("</isolationWindow>");
            self.line("</product>");
        }
        self.line("<binaryDataArrayList count=\"2\">");
        self.array(&c.time_minutes, cv::TIME_ARRAY, cv::MINUTE)?;
        self.array(&c.intensity, cv::INTENSITY_ARRAY, unit)?;
        self.line("</binaryDataArrayList>");
        self.line("</chromatogram>");
        Ok(())
    }

    fn array(&mut self, values: &[f64], kind: Term, unit: Term) -> Result<(), Withheld> {
        let mut raw = Vec::with_capacity(values.len() * 8);
        for v in values {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        let bytes = match self.compression {
            Compression::None => raw,
            Compression::Zlib => {
                let mut z =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                z.write_all(&raw).map_err(|_| Withheld::Compression)?;
                z.finish().map_err(|_| Withheld::Compression)?
            }
        };
        let _ = writeln!(
            self.out,
            "<binaryDataArray encodedLength=\"{}\">",
            bytes.len().div_ceil(3) * 4
        );
        self.param(cv::FLOAT_64);
        self.param(match self.compression {
            Compression::None => cv::NO_COMPRESSION,
            Compression::Zlib => cv::ZLIB_COMPRESSION,
        });
        self.cv_param(kind, "", Some(unit));
        self.out.push_str("<binary>");
        base64::encode_into(&bytes, &mut self.out);
        self.out.push_str("</binary>\n");
        self.line("</binaryDataArray>");
        Ok(())
    }
}
