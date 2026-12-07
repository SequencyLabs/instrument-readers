//! Typed records and byte-accounting structures for Thermo Finnigan v66 `.raw` and `.sld` files.

use crate::error::{InstrumentError, Result};
use crate::thermo::cursor::Cursor;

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
    /// Where the row starts, and where its `u32` before string 16 sits.
    pub start: usize,
    pub mid_at: usize,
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
    pub scan_index_offset: usize,
    pub data_offset: usize,
    /// Per-scan `(retention_time_min, tic, peaks_byte_start, peaks_byte_len)` for MS controllers.
    pub scans: Vec<(f64, f64, usize, usize)>,
    /// The `RunHeader` channel tag, its 13 path slots and its two timing parameters (+0xE80).
    pub channel_tag: String,
    pub run_header_paths: Vec<String>,
    pub timing: (f64, f64),
    /// The three `InstID` header words and its eight strings (name, model, serial, software
    /// version, hardware version, units 1, units 2, y-axis label).
    pub inst_id_words: [u32; 3],
    pub inst_id: [String; 8],
    /// The `StatusLog` descriptors and each `InstLog` record: its retention time and values.
    pub status_fields: Vec<GenericField>,
    pub status_log: Vec<(f32, Vec<GenericValue>)>,
    /// Each `ErrorLog` entry: its retention time and message.
    pub error_log: Vec<(f32, String)>,
    /// The MS controller's scan events, trailer, tune data and full scans; empty for others.
    pub events: Vec<ParsedScanEvent>,
    pub trailer_fields: Vec<GenericField>,
    pub tune_fields: Vec<GenericField>,
    pub tune_records: Vec<Vec<GenericValue>>,
    pub scan_records: Vec<ParsedScan>,
    /// One `ScanParams` record per scan, matching `trailer_fields`.
    pub scan_params: Vec<Vec<GenericValue>>,
}

/// One `GenericDataDescriptor`: its wire type, length and label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericField {
    pub dtype: u32,
    pub length: usize,
    pub label: String,
}

/// One decoded value of a generic record, in the descriptor's order.
#[derive(Debug, Clone, PartialEq)]
pub enum GenericValue {
    /// A section heading (descriptor type 0), which stores no value.
    Heading,
    Flag(bool),
    Integer(i64),
    Float(f64),
    /// Text, with the role the masker gives it.
    Text(StringRole, String),
}

/// One activation reaction of a scan event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParsedReaction {
    pub precursor_mz: f64,
    pub isolation_width: f64,
    pub collision_energy: f64,
    pub collision_energy_valid: bool,
}

/// One scan event of the MS controller's `ScanEventHierarchy`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedScanEvent {
    pub segment: u32,
    /// The 136-byte preamble and the outer-file offset it starts at.
    pub preamble_at: usize,
    pub preamble: Vec<u8>,
    pub reactions: Vec<ParsedReaction>,
    pub mass_ranges: Vec<(f64, f64)>,
    pub name: String,
}

/// One MS scan: its `ScanIndex` entry, `PacketHeader` and centroid arrays.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedScan {
    /// The `ScanIndex` scan type word: segment in the high 16 bits, event in the low 16 bits.
    pub scan_type: u32,
    pub scan_number: u32,
    pub packet_type: u32,
    pub packet_count: u32,
    pub start_time_min: f64,
    pub total_ion_current: f64,
    pub base_peak_intensity: f64,
    pub base_peak_mz: f64,
    pub low_mz: f64,
    pub high_mz: f64,
    pub packet_low_mz: f32,
    pub packet_high_mz: f32,
    pub packet_value_0c: f64,
    pub mz: Vec<f32>,
    pub intensity: Vec<f32>,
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
    /// A `.raw` run's `AutoSamplerInfo` text and `RawFileInfo` creation time (year, month, day of
    /// week, day, hour, minute, second, millisecond).
    pub autosampler_text: Option<String>,
    pub creation_time: Option<[u16; 8]>,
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

/// One 88-byte `ScanIndex` entry, read field by field. The parser and the ranged-read helpers
/// both read entries with this, so they cannot disagree on a value or an offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct IndexEntry {
    pub offset_32: u32,
    pub index: u32,
    pub scan_type: u32,
    pub scan_number: u32,
    pub packet_type: u32,
    pub packet_count: u32,
    pub start_time_min: f64,
    pub total_ion_current: f64,
    pub base_peak_intensity: f64,
    pub base_peak_mz: f64,
    pub low_mz: f64,
    pub high_mz: f64,
    pub packet_offset: u64,
    pub tail: u64,
}

impl IndexEntry {
    pub(crate) fn read(cur: &mut Cursor<'_, '_>) -> Result<Self> {
        Ok(Self {
            offset_32: cur.u32_fixed("ScanIndex.offset_32")?,
            index: cur.u32("ScanIndex.index")?,
            scan_type: cur.u32("ScanIndex.scan_event")?,
            scan_number: cur.u32("ScanIndex.scan_number")?,
            packet_type: cur.u32("ScanIndex.packet_size")?,
            packet_count: cur.u32("ScanIndex.unknown")?,
            start_time_min: cur.f64("ScanIndex.start_time_min")?,
            total_ion_current: cur.f64("ScanIndex.total_ion_current")?,
            base_peak_intensity: cur.f64("ScanIndex.base_peak_intensity")?,
            base_peak_mz: cur.f64("ScanIndex.base_peak_mz")?,
            low_mz: cur.f64("ScanIndex.low_mz")?,
            high_mz: cur.f64("ScanIndex.high_mz")?,
            packet_offset: cur.u64_fixed("ScanIndex.packet_offset")?,
            tail: cur.u64_fixed("ScanIndex.tail")?,
        })
    }
}

/// One 56-byte scan `PacketHeader`, read like [`IndexEntry`]. Its reserved bytes are kept for the
/// parser's zero check; the ranged-read helpers ignore them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PacketHeader {
    pub profile_size: u32,
    pub low_mz: f32,
    pub high_mz: f32,
    pub value_0c: f64,
    pub peaks_start: u32,
    pub reserved_18: [u8; 24],
    pub peaks_bytes: u32,
    pub reserved_34: [u8; 4],
}

impl PacketHeader {
    pub(crate) fn read(cur: &mut Cursor<'_, '_>) -> Result<Self> {
        Ok(Self {
            profile_size: cur.u32("PacketHeader.profile_size")?,
            low_mz: cur.f32("PacketHeader.low_mz")?,
            high_mz: cur.f32("PacketHeader.high_mz")?,
            value_0c: cur.f64("PacketHeader.unknown_0c")?,
            peaks_start: cur.u32_fixed("PacketHeader.peaks_start")?,
            reserved_18: cur.array("PacketHeader.reserved_18")?,
            peaks_bytes: cur.u32("PacketHeader.peaks_bytes")?,
            reserved_34: cur.array("PacketHeader.reserved_34")?,
        })
    }
}

/// The scan count a `RunHeader`'s first and last scan numbers declare, saturating at `u32::MAX`
/// so a bound of 0 to `u32::MAX` stays a huge count that fails its section check, not zero.
pub(crate) const fn scan_count(first: u32, last: u32) -> u32 {
    if last != 0 && last >= first {
        (last - first).saturating_add(1)
    } else {
        0
    }
}

/// Packed little-endian `(f32 m/z, f32 intensity)` pairs as two arrays, or `None` when the length
/// is not a multiple of 8.
pub(crate) fn peak_pairs(bytes: &[u8]) -> Option<(Vec<f32>, Vec<f32>)> {
    if !bytes.len().is_multiple_of(8) {
        return None;
    }
    let (pairs, _) = bytes.as_chunks::<8>();
    let mut mz = Vec::with_capacity(pairs.len());
    let mut intensity = Vec::with_capacity(pairs.len());
    for p in pairs {
        mz.push(f32::from_le_bytes([p[0], p[1], p[2], p[3]]));
        intensity.push(f32::from_le_bytes([p[4], p[5], p[6], p[7]]));
    }
    Some((mz, intensity))
}

/// The allowed values of a scalar number: zero, or a finite magnitude from `min` to `max`, of
/// either sign when `signed`. It maps onto the shared `crate::document::Domain` decimal range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Domain {
    pub min: f64,
    pub max: f64,
    pub signed: bool,
}

impl Domain {
    const fn magnitude(min: f64, max: f64) -> Self {
        Self {
            min,
            max,
            signed: false,
        }
    }

    /// Whether `v` lies in the domain.
    #[must_use]
    pub fn contains(self, v: f64) -> bool {
        let m = if self.signed { v.abs() } else { v };
        v.is_finite() && (v == 0.0 || (self.min..=self.max).contains(&m))
    }

    /// `v`, or an error naming `what` and the byte it was read at when it lies outside.
    pub(crate) fn check(self, v: f64, at: usize, what: &str) -> Result<f64> {
        if self.contains(v) {
            Ok(v)
        } else {
            Err(InstrumentError::InvalidThermo(format!(
                "byte {at}: out-of-range {what} value {v}"
            )))
        }
    }
}

/// The domains the parser checks and the document declares, one per kind of field.
pub mod domain {
    use super::Domain;

    /// `InjectionData` volumes, amounts, weight and dilution factor.
    pub const INJECTION: Domain = Domain::magnitude(1e-9, 1e9);
    /// Retention times in minutes: run bounds, scan times and log times.
    pub const MINUTES: Domain = Domain::magnitude(1e-6, 1e5);
    /// m/z values: run, scan, packet and scan event ranges, base peaks and precursors.
    pub const MZ: Domain = Domain::magnitude(1e-6, 1e5);
    /// The run's maximum ion current.
    pub const ION_CURRENT: Domain = Domain::magnitude(1e-6, 1e15);
    /// A scan's total ion current and base peak intensity, which may be negative.
    pub const SIGNED_ION_CURRENT: Domain = Domain {
        min: 1e-6,
        max: 1e15,
        signed: true,
    };
    /// A reaction's isolation width.
    pub const ISOLATION_WIDTH: Domain = Domain::magnitude(1e-6, 1e4);
    /// A reaction's collision energy.
    pub const COLLISION_ENERGY: Domain = Domain::magnitude(1e-6, 1e4);
    /// The `PacketHeader` f64 at +0x0C.
    pub const PACKET_VALUE: Domain = Domain::magnitude(1e-6, 1e4);
    /// The `RunHeader` f64 pair at +0xE80.
    pub const RUN_HEADER_PARAMETER: Domain = Domain::magnitude(1e-6, 1e5);
}

/// Where a `RunHeader` holds its first and last scan numbers, and its scan index and scan data
/// addresses. The parser checks its walk reaches each, and the ranged-read helpers read them.
pub const RUN_HEADER_SCAN_BOUNDS: usize = 8;
pub const RUN_HEADER_SCAN_POINTERS: usize = 0x1CF0;

/// A `RunHeader`'s first and last scan numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScanBounds {
    pub first: u32,
    pub last: u32,
}

impl ScanBounds {
    pub(crate) fn read(cur: &mut Cursor<'_, '_>) -> Result<Self> {
        Ok(Self {
            first: cur.u32("RunHeader.SampleInfo.first_scan")?,
            last: cur.u32("RunHeader.SampleInfo.last_scan")?,
        })
    }

    pub(crate) const fn count(self) -> u32 {
        scan_count(self.first, self.last)
    }
}

/// A `RunHeader`'s scan index and scan data addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScanPointers {
    pub index_addr: u64,
    pub data_addr: u64,
}

impl ScanPointers {
    pub(crate) fn read(cur: &mut Cursor<'_, '_>) -> Result<Self> {
        Ok(Self {
            index_addr: cur.u64_fixed("RunHeader.scan_index_addr")?,
            data_addr: cur.u64_fixed("RunHeader.data_addr")?,
        })
    }
}

/// The 88-byte `SampleInfo` that opens a `RunHeader`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SampleInfo {
    pub version: u32,
    pub flag: u32,
    pub bounds: ScanBounds,
    pub inst_log_len: u32,
    pub error_log_len: u32,
    pub reserved_18: [u8; 16],
    pub unknown_28: f64,
    pub max_ion_current: f64,
    pub low_mz: f64,
    pub high_mz: f64,
    pub start_time: f64,
    pub end_time: f64,
}

impl SampleInfo {
    pub(crate) fn read(cur: &mut Cursor<'_, '_>) -> Result<Self> {
        let start = cur.pos;
        let version = cur.u32_fixed("RunHeader.SampleInfo.unknown0")?;
        let flag = cur.u32_fixed("RunHeader.SampleInfo.unknown1")?;
        if cur.pos - start != RUN_HEADER_SCAN_BOUNDS {
            return Err(cur.err(start, "RunHeader scan bounds are not at their offset"));
        }
        Ok(Self {
            version,
            flag,
            bounds: ScanBounds::read(cur)?,
            inst_log_len: cur.u32("RunHeader.SampleInfo.inst_log_length")?,
            error_log_len: cur.u32("RunHeader.SampleInfo.error_log_length")?,
            reserved_18: cur.array("RunHeader.SampleInfo.reserved_18")?,
            unknown_28: cur.f64("RunHeader.SampleInfo.unknown_28")?,
            max_ion_current: cur.f64("RunHeader.SampleInfo.max_ion_current")?,
            low_mz: cur.f64("RunHeader.SampleInfo.low_mz")?,
            high_mz: cur.f64("RunHeader.SampleInfo.high_mz")?,
            start_time: cur.f64("RunHeader.SampleInfo.start_time")?,
            end_time: cur.f64("RunHeader.SampleInfo.end_time")?,
        })
    }
}
