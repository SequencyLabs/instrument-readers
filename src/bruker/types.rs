use crate::document::{Encoding, contains_han};
use crate::error::{InstrumentError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRole {
    Owner,
    User,
    LoginStamp,
    AuditWho,
    XmlPerson,
    Path,
    AuditHost,
    DatasetName,
    SampleTitle,
    LabIdentifier,
    VendorHeader,
    VendorParam,
    AuditProcess,
    Timestamp,
    VendorConstant,
}

impl StringRole {
    #[must_use]
    pub const fn is_lab_text(self) -> bool {
        matches!(
            self,
            Self::Owner
                | Self::User
                | Self::LoginStamp
                | Self::AuditWho
                | Self::XmlPerson
                | Self::Path
                | Self::AuditHost
                | Self::DatasetName
                | Self::SampleTitle
                | Self::LabIdentifier
        )
    }

    #[must_use]
    pub const fn is_personal(self) -> bool {
        matches!(
            self,
            Self::Owner | Self::User | Self::LoginStamp | Self::AuditWho | Self::XmlPerson
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Fixed,
    Number,
    NumericArray,
    String(Encoding, StringRole),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringField {
    pub start: usize,
    pub end: usize,
    pub encoding: Encoding,
    pub role: StringRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrukerFileKind {
    Empty,
    VendorConstant,
    Jcamp,
    AuditTrail,
    Title,
    AuditComment,
    PrecompiledPulseProgram,
    EditPar,
    UxnmrInfo,
    VtcPidSettings,
    ShimValues,
    TopShimReport,
    AdcInfoXml,
    PeakListXml,
    RegionList,
    IntegralsTable,
    ParmTable,
    PeakTable,
    MultipletTable,
    Portfolio,
    Projection,
    NumericList,
    FreqList,
    SimfitReport,
    SimfitSummary,
    SimfitParams,
    SimfitPeaks,
    T1ElimText,
    T1TableText,
    ShapeToolCmd,
    Properties,
    PrecomOutput,
    WaterContent,
    BinaryT1Disp,
    BinaryT1Elim,
    BinaryT1Peaks,
    BinaryT1Ints,
    BinaryIntGap,
    BinaryInt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub key: String,
    pub start: usize,
}

#[derive(Debug, Clone)]
pub struct ParsedBrukerFile {
    pub kind: BrukerFileKind,
    pub spans: Vec<ByteSpan>,
    pub strings: Vec<StringField>,
    pub records: Vec<Record>,
}

const fn as_lab_text(role: StringRole) -> StringRole {
    if role.is_lab_text() {
        role
    } else {
        StringRole::LabIdentifier
    }
}

pub(crate) struct SpanBuilder<'a> {
    data: &'a [u8],
    pos: usize,
    spans: Vec<ByteSpan>,
    strings: Vec<StringField>,
    records: Vec<Record>,
    foreign: bool,
}

impl<'a> SpanBuilder<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            spans: Vec::new(),
            strings: Vec::new(),
            records: Vec::new(),
            foreign: false,
        }
    }

    pub(crate) const fn set_foreign(&mut self, foreign: bool) {
        self.foreign = foreign;
    }

    pub(crate) fn mark(&mut self, key: &str) {
        self.records.push(Record {
            key: key.to_owned(),
            start: self.pos,
        });
    }

    pub(crate) const fn pos(&self) -> usize {
        self.pos
    }

    pub(crate) fn emit_fixed(&mut self, expected: &[u8]) -> Result<()> {
        if !self.data[self.pos..].starts_with(expected) {
            return Err(InstrumentError::InvalidBruker(format!(
                "expected fixed literal at byte {}",
                self.pos
            )));
        }
        self.emit(self.pos + expected.len(), FieldKind::Fixed)
    }

    pub(crate) fn emit_whitespace(&mut self, end: usize) -> Result<()> {
        if end < self.pos || end > self.data.len() {
            return Err(InstrumentError::InvalidBruker(format!(
                "invalid whitespace span {}..{} for length {}",
                self.pos,
                end,
                self.data.len()
            )));
        }
        if !self.data[self.pos..end]
            .iter()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        {
            return Err(InstrumentError::InvalidBruker(format!(
                "unexpected non-whitespace bytes at byte {}",
                self.pos
            )));
        }
        self.emit(end, FieldKind::Fixed)
    }

    pub(crate) fn emit_rule_chars(&mut self, end: usize, allowed: &[u8]) -> Result<()> {
        if end < self.pos || end > self.data.len() {
            return Err(InstrumentError::InvalidBruker(format!(
                "invalid rule span {}..{} for length {}",
                self.pos,
                end,
                self.data.len()
            )));
        }
        if !self.data[self.pos..end]
            .iter()
            .all(|b| allowed.contains(b) || matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        {
            return Err(InstrumentError::InvalidBruker(format!(
                "unexpected character in rule span at byte {}",
                self.pos
            )));
        }
        self.emit(end, FieldKind::Fixed)
    }

    pub(crate) fn emit_number(&mut self, end: usize) -> Result<()> {
        self.emit(end, FieldKind::Number)
    }

    pub(crate) fn emit_numeric_array(&mut self, end: usize) -> Result<()> {
        self.emit(end, FieldKind::NumericArray)
    }

    pub(crate) fn emit_string(&mut self, end: usize, role: StringRole) -> Result<()> {
        if end == self.pos {
            return Ok(());
        }
        if end < self.pos || end > self.data.len() {
            return Err(InstrumentError::InvalidBruker(format!(
                "invalid string span {}..{} for length {}",
                self.pos,
                end,
                self.data.len()
            )));
        }
        let slice = &self.data[self.pos..end];
        let (encoding, role) = if slice.is_ascii() {
            (Encoding::Ascii, role)
        } else if self.foreign {
            (Encoding::detect(slice), as_lab_text(role))
        } else {
            let text = std::str::from_utf8(slice).map_err(|_| {
                InstrumentError::InvalidBruker(format!("invalid UTF-8 at byte {}", self.pos))
            })?;
            let role = if contains_han(text) {
                as_lab_text(role)
            } else {
                role
            };
            (Encoding::Utf8, role)
        };
        let start = self.pos;
        self.emit(end, FieldKind::String(encoding, role))?;
        self.strings.push(StringField {
            start,
            end,
            encoding,
            role,
        });
        Ok(())
    }

    fn emit(&mut self, end: usize, kind: FieldKind) -> Result<()> {
        if end == self.pos {
            return Ok(());
        }
        if end < self.pos || end > self.data.len() {
            return Err(InstrumentError::InvalidBruker(format!(
                "invalid span {}..{} for length {}",
                self.pos,
                end,
                self.data.len()
            )));
        }
        let start = self.pos;
        self.pos = end;
        if let Some(last) = self.spans.last_mut()
            && last.kind == kind
            && matches!(
                kind,
                FieldKind::Fixed | FieldKind::Number | FieldKind::NumericArray
            )
            && last.end == start
        {
            last.end = end;
        } else {
            self.spans.push(ByteSpan { start, end, kind });
        }
        Ok(())
    }

    pub(crate) fn finish(self, kind: BrukerFileKind) -> Result<ParsedBrukerFile> {
        if self.pos != self.data.len() {
            return Err(InstrumentError::InvalidBruker(format!(
                "unaccounted trailing bytes at offset {} of {}",
                self.pos,
                self.data.len()
            )));
        }
        Ok(ParsedBrukerFile {
            kind,
            spans: self.spans,
            strings: self.strings,
            records: self.records,
        })
    }
}

pub fn verify_byte_coverage(len: usize, spans: &[ByteSpan]) -> Result<()> {
    let mut cursor = 0usize;
    for span in spans {
        if span.start != cursor || span.end <= span.start || span.end > len {
            return Err(InstrumentError::InvalidBruker(format!(
                "byte coverage gap or overlap: expected start {cursor}, got {}..{} (len {len})",
                span.start, span.end
            )));
        }
        cursor = span.end;
    }
    if cursor != len {
        return Err(InstrumentError::InvalidBruker(format!(
            "byte coverage incomplete: reached {cursor} of {len}"
        )));
    }
    Ok(())
}
