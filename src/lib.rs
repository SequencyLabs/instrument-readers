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

pub mod andi;
mod binary;
pub mod bruker;
mod chemstation;
pub mod chromeleon;
mod deflate;
mod detect;
mod document;
mod error;
pub mod export;
mod html;
pub mod masshunter;
pub mod mnova;
mod netcdf;
mod newstyle;
mod numpy;
pub mod ole;
mod omnic;
pub mod openlab;
pub mod shimadzu;
mod span;
#[cfg(test)]
#[path = "../tests/unit/mod.rs"]
mod tests;
pub mod thermo;
mod types;
mod uvspe;
mod uvtext;
pub mod waters;
pub mod written;
mod xml;
mod zip_archive;

pub use detect::{detect, read, read_files};
pub use error::{Error, Kind, Result};
pub use types::{
    GradientStep, InstrumentMethod, InstrumentReading, Peak, Polarity, Raw, Technique, Trace,
    VendorFormat, minmax_bins,
};
