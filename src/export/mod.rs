//! Writers that turn a neutral measurement into an open file format.
//!
//! A writer takes only a neutral struct of numbers and closed enums, never a vendor file, so no text from a lab
//! file can reach its output. See [`mzml`], [`andi`], [`jcamp_nmr`], [`jcamp_nmr_2d`] and [`jcamp_spectrum`]. Every
//! writer names its output with an [`id::ExportId`], the one ID scheme.

pub mod andi;
pub mod id;
pub mod jcamp;
pub mod jcamp_nmr;
pub mod jcamp_nmr_2d;
pub mod jcamp_spectrum;
pub mod mzml;

use crate::document::Measurement;
use id::{ExportId, NamePart};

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
    #[error("ANDI chromatography: {0}")]
    Channel(andi::Withheld),
    #[error("JCAMP-DX NMR: {0}")]
    Nmr(jcamp_nmr::Withheld),
    #[error("JCAMP-DX spectrum: {0}")]
    Spectrum(jcamp_spectrum::Withheld),
    /// Another measurement of the run already wrote a file of a name this one would write, such as a second mzML
    /// run, so writing it would overwrite that file.
    #[error("another measurement of the run already wrote a file of this name")]
    NameTaken,
    /// The measurement's open writer is not built yet. Every measurement has one now: the variant stays so the
    /// `contract` harness's `NO_OPEN_WRITER_YET` keeps working for the next one.
    #[error("no open writer for this measurement yet")]
    NoWriterYet,
}

/// File name of the mzML file [`write`] makes for a run.
pub const MZML_NAME: &str = "run.mzML";

/// The ID each of `measurements`' open files takes, in order: a detector channel's is `id` with
/// [`NamePart::Channel`], numbering the channels from 1, so each channel's file has its own name; every other
/// measurement's is `id`.
#[must_use]
pub fn ids(measurements: &[Measurement], id: &ExportId) -> Vec<ExportId> {
    let mut channel = 0;
    measurements
        .iter()
        .map(|m| match m {
            Measurement::Channel(_) => {
                channel += 1;
                id.with_part(NamePart::Channel(channel))
            }
            _ => id.clone(),
        })
        .collect()
}

/// What [`write_all`] made of a run: every open file it wrote, and every measurement it could not write, with why.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Written {
    pub files: Vec<OpenFile>,
    pub refused: Vec<Refused>,
}

/// A measurement [`write_all`] did not write: its position in the measurements it was given, the ID its files would
/// have taken, and the writer's reason, for the caller to report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub index: usize,
    pub id: ExportId,
    pub reason: NotWritten,
}

/// Writes every one of `measurements` in its open format, each named by [`ids`]. A measurement its writer refuses does
/// not stop the others: each is written if it can be, and each refusal is returned in [`Written::refused`], none
/// dropped. A measurement any of whose files has the name of a file already written, or of another of its own, is
/// refused whole as [`NotWritten::NameTaken`], so no file overwrites another.
#[must_use]
pub fn write_all(measurements: &[Measurement], id: &ExportId) -> Written {
    let mut out = Written::default();
    for (index, (m, m_id)) in measurements.iter().zip(ids(measurements, id)).enumerate() {
        let written = write(m, &m_id).and_then(|files| {
            let taken = files.iter().enumerate().any(|(i, f)| {
                out.files
                    .iter()
                    .chain(&files[..i])
                    .any(|g| g.name == f.name)
            });
            if taken {
                Err(NotWritten::NameTaken)
            } else {
                Ok(files)
            }
        });
        match written {
            Ok(files) => out.files.extend(files),
            Err(reason) => out.refused.push(Refused {
                index,
                id: m_id,
                reason,
            }),
        }
    }
    out
}

/// Writes `measurement` in its open format, named `id`. mzML arrays are uncompressed. A detector channel's file is
/// named by `id`, so a caller that writes several channels of one run gives each its own ID, as [`write_all`] does.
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
        Measurement::Channel(c) => Ok(vec![OpenFile {
            name: andi::file_name(id),
            bytes: andi::write(c, id).map_err(NotWritten::Channel)?,
        }]),
    }
}
