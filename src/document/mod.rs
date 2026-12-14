mod domain;
mod nmr;
mod text;
mod unit;

pub(crate) use domain::{Domain, Grammar, Quantity, Scalar, Value};
pub(crate) use nmr::{
    DetectionMode, Fid, FnMode, FrequencyAxis, IndirectAxis, NmrExperiment, NmrNd, NmrParams,
    Nucleus, Part, Points, PulseProgram, Quadrant, Ser, Solvent, Spectrum, SpectrumNd,
};
pub use text::Encoding;
pub(crate) use unit::Unit;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FileIndex(pub u32);
