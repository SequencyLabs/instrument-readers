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
    /// Scalar integer or IEEE 754 floating-point field: how it is stored and what it is.
    Number(Number),
    /// Contiguous little-endian `f32` spectrum or interferogram point array.
    NumericArray,
    /// Text string payload bytes with encoding and semantic role.
    String(StringEncoding, StringRole),
}

/// A number field: how it is stored and what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Number {
    pub ty: NumberType,
    pub role: NumberRole,
}

/// How a number field is stored, little-endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberType {
    U16,
    U32,
    F32,
}

/// What a number field is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NumberRole {
    /// Header bytes `292..294`: flags, 1 or 3.
    HeaderFlags,
    /// Header bytes `294..296`: how many directory entries follow.
    DirectoryEntryCount,
    /// Header bytes `296..300`: the acquisition time, seconds since 1899-12-31.
    AcquiredAt,
    /// Header bytes `300..304`: how many times the spectrum was edited.
    EditCount,
    /// Where a directory entry's block starts.
    BlockOffset,
    /// How long a directory entry's block is.
    BlockLength,
    /// A key 130 directory entry's sequence number.
    SubblockSequence,
    /// Key 2 word 1: how many points key 3 holds.
    PointCount,
    /// Key 2 word 2: the x-axis unit code.
    XUnit,
    /// Key 2 word 3: the y-axis unit code.
    YUnit,
    /// Key 2 word 4: the x value of the first point.
    FirstX,
    /// Key 2 word 5: the x value of the last point.
    LastX,
    /// Any other key 2 word: an acquisition or processing parameter.
    SpectrumHeader,
    /// Key 100 or 101 word 0: how many points the interferogram holds.
    InterferogramPointCount,
    /// Any other key 100 word: a sample interferogram parameter.
    SampleInterferogramHeader,
    /// Any other key 101 word: a background interferogram parameter.
    BackgroundInterferogramHeader,
    /// Key 104: how many peak labels follow.
    PeakCount,
    /// Key 104: a peak label's first x, second x or y.
    PeakPosition,
    /// Key 105 bytes `0..2`: the version, 2.
    AuxVersion,
    /// Key 105 bytes `2..4`: flags.
    AuxFlags,
    /// Key 105 bytes `4..8`: the mode.
    AuxMode,
    /// A key 106 word: a spectrometer bench parameter.
    Bench,
    /// A key 130 sub-block's declared length.
    SubblockLength,
    /// The 0x0079 experiment sub-block's version.
    ExperimentVersion,
    /// One of the 0x0079 experiment sub-block's two accessory codes.
    AccessoryCode,
    /// A 0x0079 experiment sub-block optical parameter word.
    Optical,
    /// The 0x009e system status sub-block's string count, 2.
    StringCount,
    /// A 0x009e system status string's length.
    StringLength,
    /// The 0x00ab report table sub-block's handle.
    ReportHandle,
    /// The 0x00ab report table body's length.
    BodyLength,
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

/// The x-axis unit code of the key 2 spectrum header, the word at offset 8, from SpectroChemPy's
/// `src/spectrochempy/core/readers/read_omnic.py` at commit 1db4e352, lines 1864 to 1885. OMNIC has no public format
/// specification. The parser refuses any other code, since a reader needs the unit to label the axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XUnit {
    /// Code 1, wavenumbers in cm⁻¹.
    Wavenumber,
    /// Code 2, data points, as an interferogram counts them.
    DataPoints,
    /// Code 3, wavelengths in nm.
    Nanometers,
    /// Code 4, wavelengths in µm.
    Micrometers,
    /// Code 32, Raman shift in cm⁻¹.
    RamanShift,
}

impl XUnit {
    const ALL: [Self; 5] = [
        Self::Wavenumber,
        Self::DataPoints,
        Self::Nanometers,
        Self::Micrometers,
        Self::RamanShift,
    ];

    /// The unit `code` names, or None for a code outside the table.
    #[must_use]
    pub fn from_code(code: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.code() == code)
    }

    #[must_use]
    pub const fn code(self) -> u32 {
        match self {
            Self::Wavenumber => 1,
            Self::DataPoints => 2,
            Self::Nanometers => 3,
            Self::Micrometers => 4,
            Self::RamanShift => 32,
        }
    }

    /// The axis label a reading gives: the unit, or `data points` for an axis with none.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Wavenumber | Self::RamanShift => "cm-1",
            Self::DataPoints => "data points",
            Self::Nanometers => "nm",
            Self::Micrometers => "um",
        }
    }
}

/// Complete byte-for-byte structured parse of an OMNIC `.spa` file.
#[derive(Debug, Clone)]
pub struct ParsedSpa {
    pub doc_len: usize,
    pub title: String,
    pub y_unit: Option<String>,
    pub x_unit: XUnit,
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

crate::document::file_free::enum_file_free!(NumberRole {
    HeaderFlags,
    DirectoryEntryCount,
    AcquiredAt,
    EditCount,
    BlockOffset,
    BlockLength,
    SubblockSequence,
    PointCount,
    XUnit,
    YUnit,
    FirstX,
    LastX,
    SpectrumHeader,
    InterferogramPointCount,
    SampleInterferogramHeader,
    BackgroundInterferogramHeader,
    PeakCount,
    PeakPosition,
    AuxVersion,
    AuxFlags,
    AuxMode,
    Bench,
    SubblockLength,
    ExperimentVersion,
    AccessoryCode,
    Optical,
    StringCount,
    StringLength,
    ReportHandle,
    BodyLength
});
