//! Typed records and byte-accounting structures for Waters MassLynx non-signal files
//! (`_HEADER.TXT`, `_extern.inf`, `_inlet.inf`, and `_HISTORY.INF`).

use crate::error::{InstrumentError, Result};

/// Semantic role of a string or raw-text field inside a Waters MassLynx file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StringRole {
    /// Fixed format version token (for example `"01.00"`).
    FormatVersion,
    /// Closed vendor instrument model identifier (`"SQ Detector 2"`, `"ZQ"`, `"QDa"`, `"SQD2"`).
    InstrumentModel,
    /// Acquisition or calibration date/time string (`"16-Apr-2025"`, `"11:10:56"`, `"11/15/24"`, `"18:31"`).
    Timestamp,
    /// Vendor calibration polynomial tag or reference token (`"T0"`, `"Naics2"`, `"NaFormatePosES"`, `"STAT"`, `"SCN"`, `"FAST"`).
    CalibrationToken,
    /// Vendor MS polarity, calibration mode, or state token (`"ES+"`, `"ES-"`, `"Dynamic 1"`, `"OFF"`).
    InstrumentEnum,
    /// Vendor inlet hardware state token (`"Normal"`, `"Off"`, `"On"`).
    InletEnum,
    /// Person / operator / submitter name (masked; `personal = true`).
    Person,
    /// Instrument workstation filesystem path for a method, calibration, or parameter file (masked).
    MethodPath,
    /// Lab-typed sample name, job/task code, description, laboratory name, conditions, plate, or spare text (masked).
    SampleText,
    /// Uninitialized Windows process heap slack in `_HISTORY.INF` slot 0 (`2052..2175`), which can
    /// hold stale paths or memory from earlier operations (masked).
    HeapSlack,
}

/// High-level byte classification assigned to every byte range of a parsed Waters file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKind {
    /// Structural framing: markers, keys, delimiters, whitespace, line endings, banner lines,
    /// fixed binary headers, and validated zero padding.
    Fixed,
    /// Scalar numeric field (ASCII integer/float or bounded binary integer/float).
    Number,
    /// Contiguous numeric array (binary `u16` lookup tables).
    NumericArray,
    /// Decoded string or raw slack payload bytes.
    String(StringRole),
}

/// One typed, non-empty byte span within a Waters MassLynx file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ByteSpan {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kind: FieldKind,
}

/// One typed string or slack field parsed from a Waters MassLynx file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StringField {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) role: StringRole,
}

/// Complete byte-for-byte structured parse of a Waters MassLynx non-signal file.
#[derive(Debug, Clone)]
pub(crate) struct ParsedWatersFile {
    pub(crate) file_len: usize,
    pub(crate) spans: Vec<ByteSpan>,
    pub(crate) strings: Vec<StringField>,
}

impl ParsedWatersFile {
    /// Verifies that `self.spans` partitions `[0..self.file_len)` with no gaps and no overlaps.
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
