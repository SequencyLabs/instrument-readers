//! Typed records and byte-accounting structures for Thermo Finnigan v66 `.raw` and `.sld` files.

use crate::error::{InstrumentError, Result};

/// The 18-byte magic header at byte 0 of every Thermo Finnigan v66 file:
/// `0x01 0xA1` followed by UTF-16LE `"Finnigan"`.
pub const MAGIC: &[u8; 18] = b"\x01\xa1F\0i\0n\0n\0i\0g\0a\0n\0";

/// Supported Finnigan file format version (version 66 only; other versions are refused).
pub const VERSION: u32 = 66;

/// Fixed length of a Finnigan `FileHeader` in bytes (`0x54C`).
pub const FILE_HEADER_LEN: usize = 1356;

/// Fixed length of a `SeqRow` `InjectionData` prefix in bytes.
pub const INJECTION_LEN: usize = 64;

/// Fixed length of a `ScanIndexEntry` in bytes.
pub const SCAN_ENTRY_LEN: usize = 88;

/// Fixed length of a `PacketHeader` (peak record) in bytes.
pub const PEAK_RECORD_LEN: usize = 56;

/// Fixed length of a v66 `RunHeader` up to `InstrumentID` (`0x1D98`).
pub const RUN_HEADER_LEN: usize = 0x1D98;

/// File-type discriminator at offset `0x22` in a Finnigan `FileHeader`.
pub const FILE_TYPE_SLD: u16 = 0x0002;
pub const FILE_TYPE_RAW: u16 = 0x0008;
pub const FILE_TYPE_METHOD: u16 = 0x0100;

/// Kind of Thermo Finnigan v66 container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermoKind {
    /// Acquisition run file (`.raw`, `file_type == 0x0008`).
    Raw,
    /// Sequence list file (`.sld`, `file_type == 0x0002`).
    Sld,
}

/// Text encoding of a typed string field inside a Thermo Finnigan file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringEncoding {
    /// Little-endian UTF-16 (`PascalString` or fixed-width NUL-padded UTF-16LE slot).
    Utf16Le,
    /// 8-bit UTF-8 (embedded XML inside OLE2 `SiiXcalibur/Data`).
    Utf8,
    /// 8-bit ASCII / Windows-1252 / Latin-1 (fixed-width `GenericDataDescriptor` type 12).
    Ascii,
    /// Unallocated OLE2 slack bytes: overwrite every byte with `0x00` to avoid `58 58` (`U+5858`).
    Zero,
}

/// Semantic role of a typed string field within a Thermo `.raw` or `.sld` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRole {
    /// Windows login slot in a Finnigan `FileHeader` (`0x30`, `0x62`, `0xA0`, `0xD2`) — outer,
    /// embedded `MethodFile`, or OLE2 `LCQ Header`.
    AuditLogin,
    /// Description/tag slot in a Finnigan `FileHeader` (`0x148..0x54C`, 514 UTF-16LE code units).
    FileHeaderTag,
    /// `SeqRow` sample name (string index 1).
    SeqRowSampleName,
    /// `SeqRow` sample ID (string index 2).
    SeqRowSampleId,
    /// `SeqRow` free-text comment (string index 3).
    SeqRowComment,
    /// `SeqRow` user label value (string indices 4..=8).
    SeqRowUserLabel,
    /// `SeqRow` path or file name (instrument method, processing method, data file, path,
    /// calibration file, reference file: string indices 9, 10, 11, 12, 14, 15).
    SeqRowPath,
    /// `SeqRow` vial identifier (string index 13 and `InjectionData` fixed 12-byte vial slot).
    SeqRowVial,
    /// `SeqRow` remaining lab-writable slots (string index 0 and indices 16..=30).
    SeqRowExtra,
    /// Five customizable user-label column headings (`.sld` preamble at `0x5B0` and `.raw`
    /// `RawFileInfo` at `+0x740`).
    UserLabelHeading,
    /// `AutoSamplerInfo` text string.
    AutoSamplerText,
    /// `RawFileInfo` 6th string (instrument workstation / host identifier).
    RawFileInfoHost,
    /// Embedded `MethodFile` original `.meth` Windows path.
    MethodPath,
    /// Embedded `MethodFile` instrument device display or OLE storage name.
    MethodDeviceName,
    /// `RunHeader` fixed-width channel tag (`+0xD4..+0x248`, for example `"C#000"`).
    RunHeaderChannelTag,
    /// `RunHeader` fixed-width `MAX_PATH` (520-byte) file path slot (13 slots; `+0x660` holds the
    /// `.raw` acquisition path and the others hold temporary file paths).
    RunHeaderPath,
    /// Controller `InstID` device name (string index 0; may embed the PC hostname in Chromeleon).
    InstIdName,
    /// Controller `InstID` vendor metadata (model, serial, software/hardware versions, axis units).
    InstIdVendor,
    /// `GenericDataHeader` field descriptor label (status log, trailer, or tune data schema).
    GenericHeaderLabel,
    /// `InstLog` string field labeled `"User"` (Windows login in SII audit log).
    StatusLogUser,
    /// `InstLog` string field labeled `"Message"` or `"Text"` (free-form SII audit trail text).
    StatusLogAuditText,
    /// Any other `InstLog` string value (`Device`, `Time`, `Property name`, `Ion gauge status`, etc.).
    StatusLogValue,
    /// `ErrorLog` entry message text.
    ErrorLogMessage,
    /// `ScanEvent` label text (for example `""` or `"Scan"`).
    ScanEventName,
    /// Sensitive attribute or value in embedded OLE2 `SiiXcalibur/Data` XML (server, computer name,
    /// home directory URI, user/operator/comment/URL properties).
    OleMethodXmlSensitive,
    /// Sensitive personal attribute in embedded OLE2 `SiiXcalibur/Data` XML (`User*`, `LastOperator`).
    OleMethodXmlPersonal,
    /// Sensitive value in embedded OLE2 `SiiXcalibur/Text` or `TSQ8/Text` (method name, comment,
    /// description, or instrument host after `" on "`).
    OleMethodTextSensitive,
}

/// High-level byte classification assigned to every byte range of a Thermo `.raw` or `.sld` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// Magic bytes, length prefixes, flags, reserved zeros, timestamps, and OLE2 framing/slack.
    Fixed,
    /// Scalar numeric field (`u8`, `i16`, `u16`, `i32`, `u32`, `u64`, `f32`, `f64`).
    Number,
    /// Contiguous numeric array (centroided `(f32 m/z, f32 intensity)` peaks and per-peak flags).
    NumericArray,
    /// Decoded string payload bytes.
    String(StringEncoding, StringRole),
    /// Embedded file payload (for example gzipped `TSQ8/Data` XML inside the OLE2 method container).
    EmbeddedFile,
    /// Embedded image bytes (unused by v66 Thermo files, kept for cross-format `FieldKind` parity).
    Image,
}

/// One typed, non-empty byte span within a Thermo file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

/// One typed string field recorded during parsing, with its physical byte range in the outer file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringField {
    /// Physical byte ranges in the outer file holding the active (non-NUL-padding) text bytes.
    /// Contiguous for direct fields; may be split across multiple extents inside OLE2 streams.
    pub extents: Vec<(usize, usize)>,
    pub encoding: StringEncoding,
    pub role: StringRole,
    pub text: String,
}

impl StringField {
    /// Convenience constructor for a contiguous string span in the outer file.
    #[must_use]
    pub fn contiguous(
        start: usize,
        end: usize,
        encoding: StringEncoding,
        role: StringRole,
        text: String,
    ) -> Self {
        let extents = if start < end {
            vec![(start, end)]
        } else {
            Vec::new()
        };
        Self {
            extents,
            encoding,
            role,
            text,
        }
    }
}

/// Parsed `InjectionData` numeric fields from one `SeqRow`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedInjectionData {
    pub unknown1: u32,
    pub row_number: u32,
    pub unknown2: u32,
    pub vial: String,
    pub injection_volume: f64,
    pub sample_weight: f64,
    pub sample_volume: f64,
    pub istd_amount: f64,
    pub dilution_factor: f64,
}

/// One fully parsed `SeqRow` from a `.raw` run or `.sld` sequence list.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSeqRow {
    pub injection: ParsedInjectionData,
    pub sample_name: String,
    pub sample_id: String,
    pub comment: String,
    pub user_labels: [String; 5],
    pub instrument_method: String,
    pub processing_method: String,
    pub data_file: String,
    pub path: String,
    pub vial: String,
    pub calibration_file: String,
    pub reference_file: String,
    pub mid_u32: u32,
    pub extra_strings: Vec<String>,
}

/// Summary of one parsed OLE2 stream inside an embedded `.raw` `MethodFile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedOleStream {
    pub name: String,
    pub size: usize,
    pub extents: Vec<(usize, usize)>,
}

/// Parsed embedded `MethodFile` (Finnigan header + device list + OLE2 compound container).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMethodFile {
    pub start: usize,
    pub end: usize,
    pub orig_method_path: String,
    pub devices: Vec<(String, String)>,
    pub ole_start: usize,
    pub ole_len: usize,
    pub ole_streams: Vec<ParsedOleStream>,
    /// Physical outer-file byte ranges of unallocated / slack regions inside the OLE2 container.
    pub ole_unallocated: Vec<(usize, usize)>,
}

/// One parsed controller inside a `.raw` file (MS controller type 0 or auxiliary controller type 5).
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedController {
    pub kind: u32,
    pub number: u32,
    pub run_header_offset: usize,
    pub first_scan: u32,
    pub last_scan: u32,
    pub scan_count: u32,
    pub inst_log_count: u32,
    pub error_log_count: u32,
    pub minutes: (f64, f64),
    pub low_mz: f64,
    pub high_mz: f64,
    pub max_ion_current: f64,
    pub inst_name: String,
    pub inst_model: String,
    pub scan_index_offset: usize,
    pub data_offset: usize,
    /// Per-scan `(retention_time_min, tic, peaks_byte_start, peaks_byte_len)` for MS controllers.
    pub scans: Vec<(f64, f64, usize, usize)>,
}

/// Complete byte-for-byte structured parse of a Thermo Finnigan v66 `.raw` or `.sld` file.
#[derive(Debug, Clone)]
pub struct ParsedThermo {
    pub kind: ThermoKind,
    pub version: u32,
    pub file_type: u16,
    pub file_len: usize,
    pub audit_first_ticks: u64,
    pub audit_second_ticks: u64,
    pub audit_logins: Vec<String>,
    pub raw_file_info_host: Option<String>,
    pub sld_version: Option<u32>,
    pub user_label_headings: [String; 5],
    pub rows: Vec<ParsedSeqRow>,
    pub method_file: Option<ParsedMethodFile>,
    pub controllers: Vec<ParsedController>,
    pub spans: Vec<ByteSpan>,
    pub strings: Vec<StringField>,
    /// Outer-file spans of non-measured binary fields (such as `.sld` column display widths and
    /// `FileHeader.audit1.value`) that the cleaner rewrites to zero via `MaskEncoding::Zero`.
    pub zero_masked: Vec<(usize, usize)>,
}

impl ParsedThermo {
    /// Verifies that `self.spans` partitions `[0..self.file_len)` with no gaps and no overlaps.
    pub fn verify_full_coverage(&self) -> Result<()> {
        let mut sorted = self.spans.clone();
        sorted.sort_unstable_by_key(|s| (s.start, s.end));
        let mut cursor = 0usize;
        for span in &sorted {
            if span.start > cursor {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {cursor}: unaccounted gap of {} bytes before offset {}",
                    span.start - cursor,
                    span.start
                )));
            }
            if span.start < cursor {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: overlapping typed span ({}..{} overlaps cursor {cursor})",
                    span.start, span.start, span.end
                )));
            }
            if span.end < span.start {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: inverted span {}..{}",
                    span.start, span.start, span.end
                )));
            }
            cursor = span.end;
        }
        if cursor != self.file_len {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {cursor}: unaccounted trailing {} bytes before EOF ({})",
                self.file_len.saturating_sub(cursor),
                self.file_len
            )));
        }
        Ok(())
    }

    /// Returns the primary mass spectrometer controller (kind == 0), if present.
    #[must_use]
    pub fn ms_controller(&self) -> Option<&ParsedController> {
        self.controllers.iter().find(|c| c.kind == 0)
    }
}
