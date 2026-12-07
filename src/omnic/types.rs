//! Typed records and byte-accounting structures for Thermo Nicolet OMNIC (`.spa`) infrared spectra.

use crate::error::{InstrumentError, Result};

/// Text encoding of a string field inside an OMNIC `.spa` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringEncoding {
    /// Pure 7-bit ASCII text.
    Ascii,
    /// Legacy 8-bit Windows code page text (ASCII, Windows-1252, or GBK on Chinese workstations).
    Gbk,
}

/// Semantic role of a string field within an OMNIC `.spa` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRole {
    /// Spectrum sample title in the file header (bytes `30..285`).
    Title,
    /// Optional user comments block (key `4`).
    Comment,
    /// Collection and processing history text block (key `27`).
    History,
    /// Peak marker annotation label in key `104`.
    PeakLabel,
    /// Windows `.exp` path in key `130` sub-block `0x0079` (short 8.3 or long `MAX_PATH`).
    ExperimentPath,
    /// Experiment name in key `130` sub-block `0x0079`.
    ExperimentName,
    /// Experiment description in key `130` sub-block `0x0079`.
    ExperimentDescription,
    /// Sampling accessory short name in key `130` sub-block `0x0079`.
    AccessoryName,
    /// RTF system status report in key `130` sub-block `0x009e`.
    SystemStatusRtf,
    /// Plain-text system status report in key `130` sub-block `0x009e`.
    SystemStatusText,
    /// Fixed table identifier (`PEAKTABLE` or `SEARCHTABLE`) in key `130` sub-block `0x00ab`.
    TableName,
    /// Plain-text `PEAKTABLE` report body in key `130` sub-block `0x00ab`.
    PeakTableText,
    /// RTF `PEAKTABLE` report body in key `130` sub-block `0x00ab`.
    PeakTableRtf,
    /// Plain-text `SEARCHTABLE` report body in key `130` sub-block `0x00ab`.
    SearchTableText,
    /// RTF `SEARCHTABLE` report body in key `130` sub-block `0x00ab`.
    SearchTableRtf,
}

/// High-level byte classification assigned to every byte range of an OMNIC `.spa` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// Magic signature, block tags, NUL terminators, alignment padding, or reserved zeros.
    Fixed,
    /// Scalar integer or IEEE 754 floating-point field.
    Number,
    /// Contiguous little-endian `f32` spectrum or interferogram point array.
    NumericArray,
    /// Text string payload bytes with encoding and semantic role.
    String(StringEncoding, StringRole),
}

/// One typed, non-empty byte span within an OMNIC `.spa` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

/// One typed string field extracted during parsing, with exact byte offsets in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringField {
    pub start: usize,
    pub end: usize,
    pub encoding: StringEncoding,
    pub role: StringRole,
}

/// One directory entry in an OMNIC `.spa` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaBlock {
    pub key: u8,
    pub subtype: u8,
    pub offset: usize,
    pub length: usize,
    pub sequence: u16,
}

/// Complete byte-for-byte structured parse of an OMNIC `.spa` file.
#[derive(Debug, Clone)]
pub struct ParsedSpa {
    pub doc_len: usize,
    pub title: String,
    pub y_unit: Option<String>,
    pub acquired_epoch_secs: u32,
    pub npts: usize,
    pub wmax: f64,
    pub wmin: f64,
    pub blocks: Vec<SpaBlock>,
    pub spans: Vec<ByteSpan>,
    pub strings: Vec<StringField>,
}

impl ParsedSpa {
    /// Verifies that `self.spans` partitions `[0..self.doc_len)` with no gaps and no overlaps.
    pub fn verify_full_coverage(&self) -> Result<()> {
        match crate::binary::coverage_gap(self.spans.iter().map(|s| (s.start, s.end)), self.doc_len)
        {
            Some(why) => Err(InstrumentError::InvalidOmnic(why)),
            None => Ok(()),
        }
    }
}
