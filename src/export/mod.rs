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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub id: ExportId,
    pub origin: Organization,
    pub owner: Organization,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Organization(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BadOrganization {
    #[error("the name is empty")]
    Empty,
    #[error("the name is longer than {} characters", Organization::MAX_LEN)]
    TooLong,
    #[error("the name holds a character that is not printable ASCII")]
    NotPrintableAscii,
    #[error("the name starts or ends with a space")]
    EdgeSpace,
    #[error("the name holds ## or $$, which JCAMP-DX reads as a label or a comment")]
    Marker,
}

impl Stamp {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotWritten {
    #[error("mzML: {0}")]
    AbsorbanceRun(mzml::Withheld),
    #[error("ANDI chromatography: {0}")]
    Channel(andi::Withheld),
    #[error("JCAMP-DX NMR: {0}")]
    Nmr(jcamp_nmr::Withheld),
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
