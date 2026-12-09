use crate::error::{InstrumentError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringEncoding {
    Ascii,
    Gbk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRole {
    Title,
    Comment,
    History,
    PeakLabel,
    ExperimentPath,
    ExperimentName,
    ExperimentDescription,
    AccessoryName,
    SystemStatusRtf,
    SystemStatusText,
    PeakTableText,
    PeakTableRtf,
    SearchTableText,
    SearchTableRtf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Fixed,
    Number(Number),
    NumericArray,
    String(StringEncoding, StringRole),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Number {
    pub ty: NumberType,
    pub role: NumberRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberType {
    U16,
    U32,
    F32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NumberRole {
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
    BodyLength,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringField {
    pub start: usize,
    pub end: usize,
    pub encoding: StringEncoding,
    pub role: StringRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaBlock {
    pub key: u8,
    pub subtype: u8,
    pub offset: usize,
    pub length: usize,
    pub sequence: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XUnit {
    Wavenumber,
    DataPoints,
    Nanometers,
    Micrometers,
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
