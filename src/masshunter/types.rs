//! Typed byte-accounting structures shared by the Agilent MassHunter XML and `QualResult.bin` readers.

use crate::error::{InstrumentError, Result};
use crate::written::{Encoding, Kept, Kind};

/// Whether `s` holds a character of the Unicode Han script. This crate is mirrored on its own, so it reads the
/// script from Unicode rather than from sequency-chinese.
pub(crate) fn contains_han(s: &str) -> bool {
    crate::written::pattern!(regex::Regex, r"\p{Han}").is_match(s)
}

/// Encoding of a string or raw payload span inside a MassHunter file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringEncoding {
    /// UTF-8 (including ASCII) text.
    Utf8,
    /// Unparsed raw bytes (for example, trailing overwrite slack after the last MS-NRBF stream).
    RawBytes,
}

/// Semantic role of a string field within a MassHunter XML document or `QualResult.bin` stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StringRole {
    /// Fixed vendor vocabulary, identifier, enum name, model number, firmware, or checksum hex.
    VendorCode,
    /// Formatted numeric measurement label (for example `"192.9861"` or `"* 12.400"`).
    NumericLabel,
    /// .NET assembly name in an MS-NRBF `BinaryLibrary` or serialization holder.
    AssemblyName,
    /// .NET class name in an MS-NRBF class metadata record.
    ClassName,
    /// .NET member name in an MS-NRBF class metadata record.
    MemberName,
    /// Vendor UI label that Agilent localizes (kept when ASCII, masked when containing Han/CJK).
    LocalizedVendor,
    /// Sample name, method name, solvent label, annotation, or other lab-typed free text (always masked).
    LabTyped,
    /// File system path (always masked).
    Path,
    /// Trailing stale bytes left after the last MS-NRBF `MessageEnd` by a shorter overwrite (always masked).
    TrailingSlack,
    /// Person / operator / login name (always masked with `personal = true`).
    Person,
}

impl StringRole {
    /// Whether this role is a person/login field.
    #[must_use]
    pub const fn is_personal(self) -> bool {
        matches!(self, Self::Person)
    }

    /// Whether a value with this role and decoded text should be masked.
    #[must_use]
    pub fn should_mask(self, text: &str) -> bool {
        match self {
            Self::Person | Self::Path | Self::LabTyped | Self::TrailingSlack => true,
            Self::LocalizedVendor => contains_han(text),
            Self::VendorCode
            | Self::NumericLabel
            | Self::AssemblyName
            | Self::ClassName
            | Self::MemberName => false,
        }
    }
}

/// High-level byte classification assigned to every byte range of a MassHunter file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// Framing, headers, XML markup, whitespace, vendor comments, record tags, IDs, or length prefixes.
    Fixed,
    /// Scalar numeric, boolean, or timestamp value.
    Number,
    /// Contiguous numeric array (for example, MS-NRBF `ArraySinglePrimitive` spectrum points).
    NumericArray,
    /// Decoded string payload or trailing slack bytes.
    String(StringEncoding, StringRole),
}

/// One typed, non-empty byte span within a MassHunter file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

/// One byte range selected for in-place `'X'` masking by field role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaskSpan {
    pub start: usize,
    pub end: usize,
    pub personal: bool,
}

/// Byte-complete parse result for a MassHunter XML file or `QualResult.bin`.
#[derive(Debug, Clone)]
pub struct ParsedFile {
    pub len: usize,
    pub spans: Vec<ByteSpan>,
    pub mask_spans: Vec<MaskSpan>,
    /// Kept localized text fields as `(start, end, xml_escape_depth)` byte offsets in the file,
    /// where `xml_escape_depth` is 1 for outer XML and 2 for embedded escaped XML.
    pub text_spans: Vec<(usize, usize, u8)>,
}

impl ParsedFile {
    /// Verifies that `self.spans` partitions `[0..self.len)` with no gaps and no overlaps.
    pub fn verify_full_coverage(&self) -> Result<()> {
        let mut sorted = self.spans.clone();
        sorted.sort_unstable_by_key(|s| (s.start, s.end));
        let mut cursor = 0usize;
        for span in &sorted {
            if span.start > cursor {
                return Err(InstrumentError::InvalidMassHunter(format!(
                    "byte {cursor}: unaccounted gap of {} bytes before offset {}",
                    span.start - cursor,
                    span.start
                )));
            }
            if span.start < cursor {
                return Err(InstrumentError::InvalidMassHunter(format!(
                    "byte {}: overlapping typed span ({}..{} overlaps cursor {cursor})",
                    span.start, span.start, span.end
                )));
            }
            if span.end < span.start {
                return Err(InstrumentError::InvalidMassHunter(format!(
                    "byte {}: inverted span {}..{}",
                    span.start, span.start, span.end
                )));
            }
            cursor = span.end;
        }
        if cursor != self.len {
            return Err(InstrumentError::InvalidMassHunter(format!(
                "byte {cursor}: unaccounted trailing {} bytes before EOF ({})",
                self.len.saturating_sub(cursor),
                self.len
            )));
        }
        Ok(())
    }
}

impl ParsedFile {
    /// What each string span is, for the cleaner's check of the strings it keeps (`written::kept`): masked where
    /// a mask span covers it, and a number where it is a numeric peak label the parser read by its grammar. A
    /// vendor constant is a string the parser refuses the file for unless it is in a closed table: a vendor code
    /// (`is_valid_qual_vendor_value`, or the XML schema's vendor values), an assembly name (`KNOWN_LIBRARIES`), a
    /// class name (`KNOWN_CLASSES`, or `KNOWN_SYSTEM_TYPES` and `KNOWN_TYPES` where a member's type names it), a
    /// member name (`KNOWN_CLASS_MEMBERS`, or a dictionary entry's numbered grammar), or a localized vendor label.
    /// Any other string left unmasked is text.
    #[must_use]
    pub(crate) fn classify_strings(&self, xml: bool) -> Vec<Kept> {
        self.spans
            .iter()
            .filter_map(|s| match s.kind {
                FieldKind::String(_, role) if s.start < s.end => Some((s, role)),
                _ => None,
            })
            .map(|(s, role)| {
                let masked = self
                    .mask_spans
                    .iter()
                    .any(|m| m.start <= s.start && s.end <= m.end);
                let kind = match role {
                    _ if masked => Kind::Masked,
                    StringRole::NumericLabel => Kind::Number,
                    StringRole::VendorCode
                    | StringRole::AssemblyName
                    | StringRole::ClassName
                    | StringRole::LocalizedVendor
                    | StringRole::MemberName => Kind::Constant,
                    StringRole::LabTyped
                    | StringRole::Path
                    | StringRole::TrailingSlack
                    | StringRole::Person => Kind::Text,
                };
                Kept {
                    xml,
                    ..Kept::new(format!("{role:?}"), s.start, s.end, Encoding::Utf8).of(kind)
                }
            })
            .collect()
    }
}

/// Whether `s` contains a Windows drive path (`C:\...`) or UNC path (`\\server\...`).
#[must_use]
pub fn contains_windows_path(s: &str) -> bool {
    if s.contains("\\\\") {
        return true;
    }
    let b = s.as_bytes();
    for i in 0..b.len().saturating_sub(2) {
        if b[i].is_ascii_alphabetic()
            && b[i + 1] == b':'
            && b[i + 2] == b'\\'
            && (i == 0 || !b[i - 1].is_ascii_alphabetic())
        {
            return true;
        }
    }
    false
}
