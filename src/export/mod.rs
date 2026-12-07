//! Writers that turn a neutral measurement into an open file format.
//!
//! A writer takes only a neutral struct of numbers and closed enums, never a vendor file, so no text from a lab
//! file can reach its output. See [`mzml`], [`jcamp_nmr`], [`jcamp_nmr_2d`] and
//! [`jcamp_spectrum`]. [`andi`] holds the channel type the
//! ANDI writer will take. Every writer names its output with an [`id::ExportId`], the one ID scheme.

pub mod andi;
pub mod id;
pub mod jcamp;
pub mod jcamp_nmr;
pub mod jcamp_nmr_2d;
pub mod jcamp_spectrum;
pub mod mzml;

use crate::document::Measurement;
use id::ExportId;

/// One open file a writer made: its name, which the writer makes from constants and counts, and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Why a measurement's open files are withheld: the writer's own closed reason, or no writer yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotWritten {
    #[error("mzML: {0}")]
    MsRun(mzml::Withheld),
    #[error("JCAMP-DX NMR: {0}")]
    Nmr(jcamp_nmr::Withheld),
    #[error("JCAMP-DX spectrum: {0}")]
    Spectrum(jcamp_spectrum::Withheld),
    /// The measurement's open writer is not built yet: the ANDI chromatography writer.
    #[error("no open writer for this measurement yet")]
    NoWriterYet,
}

/// File name of the mzML file [`write`] makes for a run.
pub const MZML_NAME: &str = "run.mzML";

/// Writes `measurement` in its open format, named `id`. mzML arrays are uncompressed.
pub fn write(measurement: &Measurement, id: &ExportId) -> Result<Vec<OpenFile>, NotWritten> {
    match measurement {
        Measurement::MsRun(run) => Ok(vec![OpenFile {
            name: MZML_NAME.to_owned(),
            bytes: mzml::write(run, id, mzml::Compression::None).map_err(NotWritten::MsRun)?,
        }]),
        Measurement::Nmr(e) => jcamp_nmr::write(e, id).map_err(NotWritten::Nmr),
        Measurement::NmrNd(e) => jcamp_nmr_2d::write(e, id).map_err(NotWritten::Nmr),
        Measurement::Spectrum(s) => Ok(vec![OpenFile {
            name: jcamp_spectrum::FILE_NAME.to_owned(),
            bytes: jcamp_spectrum::write(s, id).map_err(NotWritten::Spectrum)?,
        }]),
        Measurement::Channel(_) => Err(NotWritten::NoWriterYet),
    }
}
