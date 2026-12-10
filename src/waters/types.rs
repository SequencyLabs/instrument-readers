use crate::error::{InstrumentError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StringRole {
    FormatVersion,
    InstrumentModel,
    Timestamp,
    CalibrationToken,
    InstrumentEnum,
    Person,
    MethodPath,
    SampleText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKind {
    Fixed,
    Number,
    String(StringRole),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ByteSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kind: FieldKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StringField {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) role: StringRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) section: Option<u32>,
    pub(crate) key: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedWatersFile {
    pub(crate) file_len: usize,
    pub(crate) spans: Vec<ByteSpan>,
    pub(crate) strings: Vec<StringField>,
    pub(crate) sections: Vec<u32>,
    pub(crate) entries: Vec<Entry>,
}

impl ParsedWatersFile {
    pub(crate) fn verify_full_coverage(&self) -> Result<()> {
        let mut sorted = self.spans.clone();
        sorted.sort_unstable_by_key(|s| (s.start, s.end));
        let mut cursor = 0usize;
        for span in &sorted {
            if span.start > cursor {
                return Err(InstrumentError::InvalidWaters(format!(
                    "byte {cursor}: unaccounted gap of {} bytes before offset {}",
                    span.start - cursor,
                    span.start
                )));
            }
            if span.start < cursor {
                return Err(InstrumentError::InvalidWaters(format!(
                    "byte {}: overlapping typed span ({}..{} overlaps cursor {cursor})",
                    span.start, span.start, span.end
                )));
            }
            if span.end < span.start {
                return Err(InstrumentError::InvalidWaters(format!(
                    "byte {}: inverted span {}..{}",
                    span.start, span.start, span.end
                )));
            }
            cursor = span.end;
        }
        if cursor != self.file_len {
            return Err(InstrumentError::InvalidWaters(format!(
                "byte {cursor}: unaccounted trailing {} bytes before EOF ({})",
                self.file_len.saturating_sub(cursor),
                self.file_len
            )));
        }
        Ok(())
    }
}
