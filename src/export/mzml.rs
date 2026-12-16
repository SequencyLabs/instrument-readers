mod base64;
mod check;
pub(crate) mod cv;

use std::fmt::Write as _;

pub(crate) use check::check;
use cv::Term;

use crate::export::id::ExportId;
use crate::{InstrumentReading, Trace, VendorFormat};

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

pub(crate) const FILE_NAME: &str = "run.mzML";

const MAX_ARRAY_LENGTH: usize = i32::MAX as usize;

/// Why the mzML writer refuses a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Withheld {
    /// The run has no absorbance chromatograms.
    #[error("empty: the run has no absorbance chromatograms")]
    Empty,
    /// A value is not finite.
    #[error("non_finite: a scalar value is not finite")]
    NonFinite,
    /// The run is too large to write and check.
    #[error("too_large: an array or the document is larger than the writer can write and check")]
    TooLarge,
    /// The written file failed the self-check.
    #[error("self_check: the document fails the self-check at byte {at}: {why}")]
    SelfCheck {
        /// Byte offset of the problem.
        at: usize,
        /// What is wrong.
        why: &'static str,
    },
}

const fn vendor_terms(vendor: VendorFormat) -> (Term, Option<Term>) {
    match vendor {
        VendorFormat::ThermoRaw => (cv::THERMO_MODEL, Some(cv::THERMO_RAW_FORMAT)),
        VendorFormat::WatersRaw => (cv::WATERS_MODEL, Some(cv::WATERS_RAW_FORMAT)),
        VendorFormat::AgilentMassHunter => (cv::AGILENT_MODEL, Some(cv::MASSHUNTER_FORMAT)),
        _ => (cv::INSTRUMENT_MODEL, None),
    }
}

pub(crate) fn write(reading: &InstrumentReading, id: &ExportId) -> Result<Vec<u8>, Withheld> {
    let chromatograms: Vec<&Trace> = reading
        .traces
        .iter()
        .filter(|t| t.y_unit == "AU" && t.x_unit == "min")
        .collect();
    if chromatograms.is_empty() {
        return Err(Withheld::Empty);
    }
    if chromatograms.len() > MAX_ARRAY_LENGTH
        || chromatograms
            .iter()
            .any(|c| c.points.len() > MAX_ARRAY_LENGTH)
    {
        return Err(Withheld::TooLarge);
    }
    if chromatograms
        .iter()
        .any(|c| c.wavelength_nm.is_some_and(|nm| !nm.is_finite()))
    {
        return Err(Withheld::NonFinite);
    }
    let mut w = Writer { out: String::new() };
    w.document(vendor_terms(reading.vendor_format), &chromatograms, id);
    let bytes = w.out.into_bytes();
    let lengths: Vec<usize> = chromatograms.iter().map(|c| c.points.len()).collect();
    if check(&bytes, id)? != lengths {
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

    fn document(
        &mut self,
        (model, source_format): (Term, Option<Term>),
        chromatograms: &[&Trace],
        id: &ExportId,
    ) {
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
        self.param(cv::ABSORPTION_CHROMATOGRAM);
        self.line("</fileContent>");
        self.line("<sourceFileList count=\"1\">");
        let _ = writeln!(
            self.out,
            "<sourceFile id=\"{SOURCE_FILE_ID}\" name=\"{SOURCE_FILE_ID}\" location=\"{SOURCE_LOCATION}\">"
        );
        self.param(cv::SCAN_NUMBER_NATIVE_ID);
        if let Some(format) = source_format {
            self.param(format);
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
        self.param(model);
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
            "<spectrumList count=\"0\" defaultDataProcessingRef=\"{DATA_PROCESSING_ID}\">"
        );
        self.line("</spectrumList>");
        let _ = writeln!(
            self.out,
            "<chromatogramList count=\"{}\" defaultDataProcessingRef=\"{DATA_PROCESSING_ID}\">",
            chromatograms.len()
        );
        for (index, c) in chromatograms.iter().enumerate() {
            self.chromatogram(index, c);
        }
        self.line("</chromatogramList>");
        self.line("</run>");
        self.line("</mzML>");
    }

    fn chromatogram(&mut self, index: usize, c: &Trace) {
        let _ = writeln!(
            self.out,
            "<chromatogram index=\"{index}\" id=\"chromatogram={}\" defaultArrayLength=\"{}\">",
            index + 1,
            c.points.len()
        );
        self.param(cv::ABSORPTION_CHROMATOGRAM);
        if let Some(nm) = c.wavelength_nm {
            self.valued(cv::DETECTION_WAVELENGTH, nm, cv::NANOMETER);
        }
        self.line("<binaryDataArrayList count=\"2\">");
        self.array(c.points.iter().map(|p| p.0), cv::TIME_ARRAY, cv::MINUTE);
        self.array(
            c.points.iter().map(|p| p.1),
            cv::INTENSITY_ARRAY,
            cv::ABSORBANCE_UNIT,
        );
        self.line("</binaryDataArrayList>");
        self.line("</chromatogram>");
    }

    fn array(&mut self, values: impl Iterator<Item = f64>, kind: Term, unit: Term) {
        let bytes: Vec<u8> = values.flat_map(f64::to_le_bytes).collect();
        let _ = writeln!(
            self.out,
            "<binaryDataArray encodedLength=\"{}\">",
            bytes.len().div_ceil(3) * 4
        );
        self.param(cv::FLOAT_64);
        self.param(cv::NO_COMPRESSION);
        self.cv_param(kind, "", Some(unit));
        self.out.push_str("<binary>");
        base64::encode_into(&bytes, &mut self.out);
        self.out.push_str("</binary>\n");
        self.line("</binaryDataArray>");
    }
}
