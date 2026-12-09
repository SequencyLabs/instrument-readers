mod domain;
pub(crate) mod file_free;
mod measurement;
mod nmr;
mod source;
mod text;
mod unit;

pub use domain::{Domain, Grammar, OutOfDomain, Quantity, Scalar, Value};
pub use file_free::FileFree;
pub use measurement::{Counts, Measurement};
pub use nmr::{
    DetectionMode, Fid, FnMode, FrequencyAxis, IndirectAxis, NmrExperiment, NmrNd, NmrParams,
    Nucleus, Part, Points, PulseProgram, Quadrant, Ser, Solvent, Spectrum, SpectrumNd,
};
pub use source::{Entry, Source};
pub use text::{Decoded, Encoding, ReviewTexts, Text, contains_han};
pub use unit::Unit;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileIndex(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Region {
    pub file: FileIndex,
    pub offset: usize,
    pub length: usize,
}

impl Region {
    #[must_use]
    pub const fn single(offset: usize, length: usize) -> Self {
        Self {
            file: FileIndex(0),
            offset,
            length,
        }
    }

    #[must_use]
    pub const fn end(self) -> usize {
        self.offset + self.length
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Measured,
    Number,
    Constant,
    Structure,
    CoderTail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub region: Region,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dropped {
    pub region: Region,
    pub name: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllowedDrop {
    pub name: &'static str,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithheldMeasurement {
    pub regions: Vec<Region>,
    pub name: &'static str,
    pub counts: Counts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllowedWithheldMeasurement {
    pub name: &'static str,
    pub reason: &'static str,
}

pub trait Document: PartialEq {
    const ALLOWED_DROPPED: &'static [AllowedDrop];

    fn fields(&self) -> Vec<Field>;

    fn text_slots(&self) -> Vec<Text>;

    fn dropped(&self) -> Vec<Dropped>;

    fn measurements(&self) -> Vec<Measurement>;

    const ALLOWED_WITHHELD: &'static [AllowedWithheldMeasurement] = &[];

    fn withheld(&self) -> Vec<WithheldMeasurement> {
        Vec::new()
    }
}
