//! Typed records and byte-accounting structures for Bruker TopSpin non-signal files.

use crate::document::{Encoding, contains_han};
use crate::error::{InstrumentError, Result};

/// Semantic role of a string field within a Bruker TopSpin file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRole {
    /// JCAMP `##OWNER=` account name.
    Owner,
    /// User or login name (`##$USER*`, `ICON-NMR User ID`, table `USER=`, `uxnmr.info` `User`).
    User,
    /// Timestamp stamp attribution (`login@HOST`).
    LoginStamp,
    /// Audit trail actor (`<who>` tuple field or `by user '...'`).
    AuditWho,
    /// XML `creator` or `owner` attribute.
    XmlPerson,
    /// Filesystem, dataset, or preprocessor path.
    Path,
    /// Computer or host name (`<where>` tuple field, `(<host>)`, `uxnmr.info` `Host`).
    AuditHost,
    /// Dataset, sample, or custom shape name (`##$NAME*`, table `NAME=`, XML `name`, `.stc`).
    DatasetName,
    /// Free-text sample title or user comment (`title`, `##$TI=`, `auditc.txt`, `##$SAMPLEID=`).
    SampleTitle,
    /// Lab-defined identifier (`##$FQ*LIST`, `##$DETAILS`, `##$Location`, `##$USERA*`/`##$USERP*`).
    LabIdentifier,
    /// Standard JCAMP or TopSpin header string (`##TITLE=`, `##ORIGIN=`, `##DATATYPE=`, etc.).
    VendorHeader,
    /// Instrument, method, or hardware parameter string (`SOLVENT`, `NUC1`, etc.).
    VendorParam,
    /// Audit trail process name, TopSpin version, or structured command description.
    AuditProcess,
    /// Date or timestamp text.
    Timestamp,
    /// Hash-allowlisted vendor constant content (`.incl`, `lists/pp/*`, `au/src/*`, `lists/cpd/*`).
    VendorConstant,
}

impl StringRole {
    /// Whether a lab writes this role's text: a person, a path, a host, a dataset name, a title or an identifier,
    /// rather than the vendor. Only a person's is masked (`is_personal`).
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

    /// Whether bytes in this role identify a person and are recorded in `identity.taken_out`.
    #[must_use]
    pub const fn is_personal(self) -> bool {
        matches!(
            self,
            Self::Owner | Self::User | Self::LoginStamp | Self::AuditWho | Self::XmlPerson
        )
    }
}

/// High-level byte classification assigned to every byte range of a Bruker TopSpin file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// Structural framing, keywords, delimiters, line endings, tags, flags, or hashes.
    Fixed,
    /// Scalar numeric field (integer, float, or boolean literal).
    Number,
    /// Contiguous numeric array (JCAMP numeric vector, XY points, binary numeric table).
    NumericArray,
    /// Decoded string payload bytes with encoding and semantic role.
    String(Encoding, StringRole),
}

/// One typed, non-empty byte span within a Bruker TopSpin file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

/// One decoded string field located in a Bruker TopSpin file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringField {
    pub start: usize,
    pub end: usize,
    pub encoding: Encoding,
    pub role: StringRole,
}

/// TopSpin non-signal file class identified by the byte-complete reader.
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

/// Where one record of a JCAMP-DX file starts: a `##KEY=` or `##$KEY=` line, with `key` as written after `##` (so a
/// private key keeps its `$`), or a `$$` comment line, with `key` `$$`. A record runs to the next record's start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub key: String,
    pub start: usize,
}

/// Complete byte-accounted parse of a Bruker TopSpin non-signal file.
#[derive(Debug, Clone)]
pub struct ParsedBrukerFile {
    pub kind: BrukerFileKind,
    pub spans: Vec<ByteSpan>,
    pub strings: Vec<StringField>,
    /// The records of a JCAMP-DX file, in file order; empty for every other kind.
    pub records: Vec<Record>,
}

/// `role`, or a lab identifier when `role` is not lab text: the role of a string the parser cannot read as the vendor's,
/// such as Han text or text in an 8-bit encoding, which no closed table holds.
const fn as_lab_text(role: StringRole) -> StringRole {
    if role.is_lab_text() {
        role
    } else {
        StringRole::LabIdentifier
    }
}

/// Contiguous byte-span builder that guarantees every byte from `0..data.len()` is accounted for
/// with no gaps and no overlaps.
pub(crate) struct SpanBuilder<'a> {
    data: &'a [u8],
    pos: usize,
    spans: Vec<ByteSpan>,
    strings: Vec<StringField>,
    records: Vec<Record>,
    /// Whether the file is not UTF-8, so each string past ASCII is read in the encoding [`Encoding::detect`] finds for
    /// it alone.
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

    /// Notes that the file is not UTF-8, so each string past ASCII is read in the encoding detected for it alone.
    pub(crate) const fn set_foreign(&mut self, foreign: bool) {
        self.foreign = foreign;
    }

    /// Records that a JCAMP-DX record keyed `key` starts at the current position.
    pub(crate) fn mark(&mut self, key: &str) {
        self.records.push(Record {
            key: key.to_owned(),
            start: self.pos,
        });
    }

    pub(crate) const fn pos(&self) -> usize {
        self.pos
    }

    /// Emits `expected` as a `Fixed` span, refusing if the bytes at `self.pos` do not match exactly.
    pub(crate) fn emit_fixed(&mut self, expected: &[u8]) -> Result<()> {
        if !self.data[self.pos..].starts_with(expected) {
            return Err(InstrumentError::InvalidBruker(format!(
                "expected fixed literal at byte {}",
                self.pos
            )));
        }
        self.emit(self.pos + expected.len(), FieldKind::Fixed)
    }

    /// Emits `self.pos..end` as a `Fixed` span only if every byte is ASCII whitespace.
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

    /// Emits `self.pos..end` as a `Fixed` span only if every byte is in `allowed` or ASCII whitespace.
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

/// Verifies that `spans` partition `0..len` contiguously without gaps or overlaps.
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
