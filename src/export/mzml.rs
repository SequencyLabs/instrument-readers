mod base64;
mod check;
pub(crate) mod cv;

use std::fmt::Write as _;
use std::io::Write as _;

pub use check::{Checked, MAX_DOCUMENT_BYTES, check};
use cv::Term;

use crate::export::id::ExportId;

pub(crate) const NAMESPACE: &str = "http://psi.hupo.org/ms/mzml";
pub(crate) const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n";
pub(crate) const INSTRUMENT_CONFIGURATION_ID: &str = "ic_1";
pub(crate) const DATA_PROCESSING_ID: &str = "dp_1";
pub(crate) const SOURCE_FILE_ID: &str = "source_1";
pub(crate) const SOFTWARE_ID: &str = "sequency_instruments";
pub(crate) const SOFTWARE_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const SOURCE_LOCATION: &str = "file:///";
pub(crate) const CV_MS: (&str, &str, &str) = (
    "MS",
    "Proteomics Standards Initiative Mass Spectrometry Ontology",
    "https://raw.githubusercontent.com/HUPO-PSI/psi-ms-CV/master/psi-ms.obo",
);
pub(crate) const CV_UO: (&str, &str, &str) = (
    "UO",
    "Unit Ontology",
    "http://ontologies.berkeleybop.org/uo.obo",
);

pub const MAX_ARRAY_LENGTH: usize = i32::MAX as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    ThermoRaw,
    WatersRaw,
    AgilentMassHunter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstrumentModel {
    Unknown,
    Thermo,
    Waters,
    Agilent,
}

impl InstrumentModel {
    const fn term(self) -> Term {
        match self {
            Self::Unknown => cv::INSTRUMENT_MODEL,
            Self::Thermo => cv::THERMO_MODEL,
            Self::Waters => cv::WATERS_MODEL,
            Self::Agilent => cv::AGILENT_MODEL,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AbsorptionChromatogram {
    pub wavelength_nm: Option<f64>,
    pub time_minutes: Vec<f64>,
    pub absorbance: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AbsorptionSpectrum {
    pub rt_minutes: f64,
    pub wavelength_nm: Vec<f64>,
    pub absorbance: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AbsorbanceRun {
    pub instrument: InstrumentModel,
    pub source_format: Option<SourceFormat>,
    pub absorption: Vec<AbsorptionSpectrum>,
    pub chromatograms: Vec<AbsorptionChromatogram>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    #[default]
    None,
    Zlib,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Withheld {
    #[error("empty: the run has no absorption spectra and no chromatograms")]
    Empty,
    #[error("non_finite: a scalar value is not finite")]
    NonFinite,
    #[error("array_length_mismatch: paired arrays differ in length")]
    ArrayLengthMismatch,
    #[error("too_large: an array or the document is larger than the writer can write and check")]
    TooLarge,
    #[error("compression: zlib compression failed")]
    Compression,
    #[error("self_check: the document fails the self-check at byte {at}: {why}")]
    SelfCheck { at: usize, why: &'static str },
}

impl Withheld {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::NonFinite => "non_finite",
            Self::ArrayLengthMismatch => "array_length_mismatch",
            Self::TooLarge => "too_large",
            Self::Compression => "compression",
            Self::SelfCheck { .. } => "self_check",
        }
    }
}

fn validate(run: &AbsorbanceRun) -> Result<(), Withheld> {
    if run.absorption.is_empty() && run.chromatograms.is_empty() {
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
    if run.absorption.len() > MAX_ARRAY_LENGTH || run.chromatograms.len() > MAX_ARRAY_LENGTH {
        return Err(Withheld::TooLarge);
    }
    for a in &run.absorption {
        finite(a.rt_minutes)?;
        for &nm in &a.wavelength_nm {
            finite(nm)?;
        }
        paired(&a.wavelength_nm, &a.absorbance)?;
    }
    for c in &run.chromatograms {
        if let Some(nm) = c.wavelength_nm {
            finite(nm)?;
        }
        paired(&c.time_minutes, &c.absorbance)?;
    }
    Ok(())
}

pub fn write(
    run: &AbsorbanceRun,
    id: &ExportId,
    compression: Compression,
) -> Result<Vec<u8>, Withheld> {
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
            .absorption
            .iter()
            .map(|a| a.wavelength_nm.len())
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

    fn param(&mut self, term: Term) {
        self.cv_param(term, "", None);
    }

    fn valued(&mut self, term: Term, value: f64, unit: Term) {
        self.cv_param(term, &number(value), Some(unit));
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

    fn document(&mut self, run: &AbsorbanceRun, id: &ExportId) -> Result<(), Withheld> {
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
        if !run.absorption.is_empty() {
            self.param(cv::EMR_SPECTRUM);
        }
        if !run.chromatograms.is_empty() {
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
            run.absorption.len()
        );
        for (index, a) in run.absorption.iter().enumerate() {
            self.absorption(index, a)?;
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
            self.valued(cv::LOWEST_OBSERVED_WAVELENGTH, low, cv::NANOMETER);
            self.valued(cv::HIGHEST_OBSERVED_WAVELENGTH, high, cv::NANOMETER);
        }
        self.line("<scanList count=\"1\">");
        self.param(cv::NO_COMBINATION);
        self.line("<scan>");
        self.valued(cv::SCAN_START_TIME, a.rt_minutes, cv::MINUTE);
        self.line("</scan>");
        self.line("</scanList>");
        self.line("<binaryDataArrayList count=\"2\">");
        self.array(&a.wavelength_nm, cv::WAVELENGTH_ARRAY, cv::NANOMETER)?;
        self.array(&a.absorbance, cv::INTENSITY_ARRAY, cv::ABSORBANCE_UNIT)?;
        self.line("</binaryDataArrayList>");
        self.line("</spectrum>");
        Ok(())
    }

    fn chromatogram(&mut self, index: usize, c: &AbsorptionChromatogram) -> Result<(), Withheld> {
        let _ = writeln!(
            self.out,
            "<chromatogram index=\"{index}\" id=\"chromatogram={}\" defaultArrayLength=\"{}\">",
            index + 1,
            c.time_minutes.len()
        );
        self.param(cv::ABSORPTION_CHROMATOGRAM);
        if let Some(nm) = c.wavelength_nm {
            self.valued(cv::DETECTION_WAVELENGTH, nm, cv::NANOMETER);
        }
        self.line("<binaryDataArrayList count=\"2\">");
        self.array(&c.time_minutes, cv::TIME_ARRAY, cv::MINUTE)?;
        self.array(&c.absorbance, cv::INTENSITY_ARRAY, cv::ABSORBANCE_UNIT)?;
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
