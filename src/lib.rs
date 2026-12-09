#![cfg_attr(not(test), deny(clippy::panic))]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod andi;
mod binary;
pub mod bruker;
pub mod chemstation;
pub mod chromeleon;
mod deflate;
pub mod detect;
pub mod document;
pub mod error;
pub mod export;
mod html;
pub mod masshunter;
pub mod mnova;
pub mod netcdf;
pub mod newstyle;
mod numpy;
pub mod ole;
pub mod omnic;
pub mod openlab;
pub mod shimadzu;
pub mod thermo;
pub mod types;
pub mod uvspe;
pub mod uvtext;
pub mod waters;
pub mod written;
mod xml;
pub mod zip_archive;

pub use detect::{detect, read, read_files};
pub use error::{InstrumentError, Result};
pub use types::{
    GradientStep, InstrumentMethod, InstrumentReading, Peak, Technique, Trace, VendorFormat,
    minmax_bins,
};
