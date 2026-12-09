pub mod andi;
pub mod id;
pub mod jcamp;
pub mod jcamp_nmr;
pub mod jcamp_nmr_2d;
pub mod jcamp_spectrum;
pub mod mzml;

use crate::document::Measurement;
use id::{ExportId, NamePart};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotWritten {
    #[error("mzML: {0}")]
    AbsorbanceRun(mzml::Withheld),
    #[error("ANDI chromatography: {0}")]
    Channel(andi::Withheld),
    #[error("JCAMP-DX NMR: {0}")]
    Nmr(jcamp_nmr::Withheld),
    #[error("JCAMP-DX spectrum: {0}")]
    Spectrum(jcamp_spectrum::Withheld),
    #[error("another measurement of the run already wrote a file of this name")]
    NameTaken,
    #[error("no open writer for this measurement yet")]
    NoWriterYet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbsorbanceRoute {
    Andi,
    Mzml,
}

#[must_use]
pub fn absorbance_route(
    wavelength_nm: Option<f64>,
    values: &[f64],
    times: &[f64],
) -> AbsorbanceRoute {
    #[allow(clippy::cast_possible_truncation)]
    let f32_exact = |v: &f64| v.is_nan() || f64::from(*v as f32).to_bits() == v.to_bits();
    if wavelength_nm.is_none() && values.iter().chain(times).all(f32_exact) {
        AbsorbanceRoute::Andi
    } else {
        AbsorbanceRoute::Mzml
    }
}

pub const MZML_NAME: &str = "run.mzML";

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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Written {
    pub files: Vec<OpenFile>,
    pub refused: Vec<Refused>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub index: usize,
    pub id: ExportId,
    pub reason: NotWritten,
}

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

pub fn write(measurement: &Measurement, id: &ExportId) -> Result<Vec<OpenFile>, NotWritten> {
    match measurement {
        Measurement::AbsorbanceRun(run) => Ok(vec![OpenFile {
            name: MZML_NAME.to_owned(),
            bytes: mzml::write(run, id, mzml::Compression::None)
                .map_err(NotWritten::AbsorbanceRun)?,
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
