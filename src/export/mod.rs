pub(crate) mod andi;
pub(crate) mod id;
mod jcamp;
pub(crate) mod jcamp_nmr;
pub(crate) mod jcamp_nmr_2d;
pub(crate) mod jcamp_spectrum;
pub(crate) mod mzml;

use crate::InstrumentReading;
use crate::document::{NmrExperiment, NmrNd};
pub use andi::Withheld as ChannelWithheld;
pub use id::{BadExportId, ExportId, NameKind, NamePart};
pub use jcamp_nmr::Withheld as NmrWithheld;
use jcamp_spectrum::Spectrum1D;
pub use jcamp_spectrum::Withheld as SpectrumWithheld;
pub use mzml::Withheld as RunWithheld;

/// Names that each written file states: the export id and two organizations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    /// Export id.
    pub id: ExportId,
    /// Organization that made the data.
    pub origin: Organization,
    /// Organization that owns the data.
    pub owner: Organization,
}

/// Organization name that every open format can hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Organization(String);

/// Why an organization name is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BadOrganization {
    /// The name is empty.
    #[error("the name is empty")]
    Empty,
    /// The name is too long.
    #[error("the name is longer than {} characters", Organization::MAX_LEN)]
    TooLong,
    /// The name has a character that is not printable ASCII.
    #[error("the name holds a character that is not printable ASCII")]
    NotPrintableAscii,
    /// The name starts or ends with a space.
    #[error("the name starts or ends with a space")]
    EdgeSpace,
    /// The name has `##` or `$$`.
    #[error("the name holds ## or $$, which JCAMP-DX reads as a label or a comment")]
    Marker,
}

impl Stamp {
    /// Makes a stamp.
    ///
    /// # Errors
    ///
    /// Returns [`BadOrganization`] when `origin` or `owner` is not a valid name.
    pub fn new(id: ExportId, origin: &str, owner: &str) -> Result<Self, BadOrganization> {
        Ok(Self {
            id,
            origin: Organization::new(origin)?,
            owner: Organization::new(owner)?,
        })
    }
}

impl Organization {
    pub(crate) const MAX_LEN: usize = 70;

    pub(crate) fn new(name: &str) -> Result<Self, BadOrganization> {
        if name.is_empty() {
            Err(BadOrganization::Empty)
        } else if name.len() > Self::MAX_LEN {
            Err(BadOrganization::TooLong)
        } else if !name.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            Err(BadOrganization::NotPrintableAscii)
        } else if name.starts_with(' ') || name.ends_with(' ') {
            Err(BadOrganization::EdgeSpace)
        } else if name.contains("##") || name.contains("$$") {
            Err(BadOrganization::Marker)
        } else {
            Ok(Self(name.to_owned()))
        }
    }

    #[must_use]
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// A file in an open format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    /// File name, such as `run.mzML`.
    pub name: String,
    /// File content.
    pub bytes: Vec<u8>,
}

/// Why [`write`](fn@write) gives no file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotWritten {
    /// The mzML writer refused the run.
    #[error("mzML: {0}")]
    AbsorbanceRun(mzml::Withheld),
    /// The ANDI writer refused the channel.
    #[error("ANDI chromatography: {0}")]
    Channel(andi::Withheld),
    /// The JCAMP-DX NMR writer refused the experiment.
    #[error("JCAMP-DX NMR: {0}")]
    Nmr(jcamp_nmr::Withheld),
    /// The JCAMP-DX writer refused the spectrum.
    #[error("JCAMP-DX spectrum: {0}")]
    Spectrum(jcamp_spectrum::Withheld),
}

pub(crate) fn as_f32(v: f64) -> Option<f32> {
    #[allow(clippy::cast_possible_truncation)]
    let f = v as f32;
    (f64::from(f).to_bits() == v.to_bits()).then_some(f)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stored {
    Channel(andi::Channel),
    Nmr(Box<NmrExperiment>),
    NmrNd(Box<NmrNd>),
    Spectrum(Spectrum1D),
}

/// Writes a reading to its open format.
///
/// - A chromatogram channel becomes ANDI netCDF.
/// - An NMR experiment becomes JCAMP-DX NMR files.
/// - An IR or UV spectrum becomes JCAMP-DX.
/// - Other runs become mzML with their absorbance chromatograms.
///
/// Each writer reads its output again and refuses a file that does not match the reading.
///
/// # Errors
///
/// Returns [`NotWritten`] when the format cannot hold the reading exactly.
pub fn write(reading: &InstrumentReading, stamp: &Stamp) -> Result<Vec<OpenFile>, NotWritten> {
    match &reading.raw.0 {
        Some(Stored::Channel(c)) => Ok(vec![OpenFile {
            name: andi::file_name(&stamp.id),
            bytes: andi::write(c, stamp).map_err(NotWritten::Channel)?,
        }]),
        Some(Stored::Nmr(e)) => jcamp_nmr::write(e, stamp).map_err(NotWritten::Nmr),
        Some(Stored::NmrNd(e)) => jcamp_nmr_2d::write(e, stamp).map_err(NotWritten::Nmr),
        Some(Stored::Spectrum(s)) => Ok(vec![OpenFile {
            name: jcamp_spectrum::FILE_NAME.to_owned(),
            bytes: jcamp_spectrum::write(s, stamp).map_err(NotWritten::Spectrum)?,
        }]),
        None => Ok(vec![OpenFile {
            name: mzml::FILE_NAME.to_owned(),
            bytes: mzml::write(reading, &stamp.id).map_err(NotWritten::AbsorbanceRun)?,
        }]),
    }
}
