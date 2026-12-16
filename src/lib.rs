//! Readers for analytical chemistry instrument files, and writers for open formats.
//!
//! The crate reads a vendor file or folder into one type, [`InstrumentReading`].
//! [`export::write`] writes that reading to ANDI netCDF, JCAMP-DX or mzML.
//! [`written::clean`] masks the person fields of the original files.
//! It is pure Rust and has no unsafe code.
//!
//! # Formats
//!
//! | Vendor | Files | Technique |
//! | --- | --- | --- |
//! | Agilent ChemStation | `.ch`, `.ms` | HPLC, LC-MS |
//! | Agilent OpenLab CDS | `.acaml`, `.dx`, `.rx` | HPLC, GC |
//! | Agilent MassHunter | `.d` folder | LC-MS |
//! | ANDI | `.cdf` | HPLC |
//! | Bruker TopSpin | experiment folder | NMR |
//! | Mestrelab MestReNova | `.mnova` | NMR |
//! | Newstyle NU3000 | text export | HPLC |
//! | Shimadzu LabSolutions | `.lcd`, `.lcm` | HPLC, LC-MS |
//! | Thermo Chromeleon | signal and sequence exports | HPLC |
//! | Thermo Finnigan | `.raw`, `.sld` | LC-MS |
//! | Thermo OMNIC | `.spa` | IR |
//! | UV-Vis spectrophotometers | `.spe`, `.all`, text | UV |
//! | Waters MassLynx | `.raw` folder | LC-MS |
//!
//! # Entry points
//!
//! - [`detect`] finds the format of a file.
//! - [`read`] reads one file. [`read_files`] reads a run that is a folder of files.
//! - [`read_ranged`] and [`read_scan`] read large files through [`ReadAt`].
//! - [`export::write`] writes a reading to an open format.
//! - [`written::clean`] masks user names and other known person fields.
//!
//! # Example
//!
//! ```
//! use sequency_instruments::export::{ExportId, Stamp, write};
//! use sequency_instruments::{Technique, read};
//!
//! # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/andi/uv-absorbance.cdf");
//! let bytes = std::fs::read(path)?;
//! let reading = read(Some(path), &bytes)?;
//! assert_eq!(reading.technique, Technique::Hplc);
//! for trace in &reading.traces {
//!     println!("{}: {} points, {} by {}", trace.label, trace.points.len(), trace.x_unit, trace.y_unit);
//! }
//!
//! let id: ExportId = "prod_01h455vb4pex5vsknk084sn02q".parse()?;
//! let stamp = Stamp::new(id, "Example Lab", "Example Owner")?;
//! for file in write(&reading, &stamp)? {
//!     println!("{}: {} bytes", file.name, file.bytes.len());
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![cfg_attr(not(test), deny(clippy::panic))]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

macro_rules! pattern {
    ($ty:ty, $pat:expr) => {{
        static RE: std::sync::LazyLock<$ty> = std::sync::LazyLock::new(|| {
            #[allow(clippy::expect_used, reason = "constant pattern")]
            let re = <$ty>::new($pat).expect("constant pattern");
            re
        });
        &*RE
    }};
}
pub(crate) use pattern;

#[cfg(test)]
extern crate self as sequency_instruments;

mod andi;
mod binary;
mod bruker;
mod chemstation;
mod chromeleon;
mod deflate;
mod detect;
mod document;
mod error;
/// Writers for open formats.
pub mod export;
mod html;
/// Streaming access to Agilent MassHunter profile data.
pub mod masshunter;
/// MestReNova 2D spectra as JPEG 2000 frames.
pub mod mnova;
mod netcdf;
mod newstyle;
mod numpy;
mod ole;
mod omnic;
mod openlab;
mod shimadzu;
mod span;
#[cfg(test)]
#[path = "../tests/unit/mod.rs"]
mod tests;
mod thermo;
mod types;
mod uvspe;
mod uvtext;
/// Waters MassLynx MS matrices and folder readiness.
pub mod waters;
/// Masking of person fields in the original files.
pub mod written;
mod xml;
mod zip_archive;

pub use bruker::pick_peaks;
pub use detect::{detect, read, read_files, read_ranged, read_scan};
pub use error::{Error, Kind, Result};
pub use ole::ReadAt;
pub use openlab::SYSTEM_LOGINS;
pub use types::{
    GradientStep, InstrumentMethod, InstrumentReading, Peak, Polarity, Raw, Technique, Trace,
    VendorFormat, minmax_bins,
};
