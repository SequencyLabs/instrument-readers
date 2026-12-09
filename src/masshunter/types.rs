use crate::document::contains_han;
use crate::error::{InstrumentError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringEncoding {
    Utf8,
    RawBytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StringRole {
    VendorCode,
    NumericLabel,
    AssemblyName,
    ClassName,
    MemberName,
    LocalizedVendor,
    LabTyped,
    Path,
    TrailingSlack,
    Person,
}

impl StringRole {
    #[must_use]
    pub const fn is_personal(self) -> bool {
        matches!(self, Self::Person)
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Fixed,
    Number,
    NumericArray,
    String(StringEncoding, StringRole),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaskSpan {
    pub start: usize,
    pub end: usize,
    pub personal: bool,
}

#[derive(Debug, Clone)]
pub struct ParsedFile {
    pub len: usize,
    pub spans: Vec<ByteSpan>,
    pub mask_spans: Vec<MaskSpan>,
}

impl ParsedFile {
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
