use crate::error::{InstrumentError, Result};
use crate::thermo::cursor::Cursor;

pub const MAGIC: &[u8; 18] = b"\x01\xa1F\0i\0n\0n\0i\0g\0a\0n\0";

pub const VERSION: u32 = 66;

pub const FILE_HEADER_LEN: usize = 1356;

pub const INJECTION_LEN: usize = 64;

pub const SEQ_ROW_STRING_COUNT: usize = 31;
pub const SEQ_ROW_MID_WORD_BEFORE_STRING: usize = 16;
pub const SEQ_ROW_MIN_LEN: usize = INJECTION_LEN + SEQ_ROW_STRING_COUNT * 4 + 4;

pub const RAW_FILE_INFO_FIXED_LEN: usize = 0x740;

pub const SCAN_EVENT_PREAMBLE_LEN: usize = 136;

pub const SCAN_ENTRY_LEN: usize = 88;

pub const PEAK_RECORD_LEN: usize = 56;

pub const RUN_HEADER_LEN: usize = 0x1D98;

pub const FILE_TYPE_SLD: u16 = 0x0002;
pub const FILE_TYPE_RAW: u16 = 0x0008;
pub const FILE_TYPE_METHOD: u16 = 0x0100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermoKind {
    Raw,
    Sld,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringEncoding {
    Utf16Le,
    Utf8,
    Ascii,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRole {
    AuditLogin,
    FileHeaderTag,
    SeqRowSampleName,
    SeqRowSampleId,
    SeqRowComment,
    SeqRowUserLabel,
    SeqRowPath,
    SeqRowVial,
    SeqRowExtra,
    UserLabelHeading,
    AutoSamplerText,
    RawFileInfoHost,
    MethodPath,
    MethodDeviceName,
    RunHeaderChannelTag,
    RunHeaderPath,
    InstIdName,
    InstIdVendor,
    GenericHeaderLabel,
    StatusLogUser,
    StatusLogAuditText,
    StatusLogValue,
    ErrorLogMessage,
    ScanEventName,
    OleMethodXmlSensitive,
    OleMethodXmlPersonal,
    OleMethodTextSensitive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Fixed,
    Number,
    NumericArray,
    String(StringEncoding, StringRole),
    EmbeddedFile,
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringField {
    pub extents: Vec<(usize, usize)>,
    pub encoding: StringEncoding,
    pub role: StringRole,
    pub text: String,
}

impl StringField {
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

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSeqRow {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedOleStream {
    pub name: String,
    pub size: usize,
    pub extents: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMethodFile {
    pub start: usize,
    pub end: usize,
    pub orig_method_path: String,
    pub devices: Vec<(String, String)>,
    pub ole_start: usize,
    pub ole_len: usize,
    pub ole_streams: Vec<ParsedOleStream>,
}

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
    pub scans: Vec<(f64, f64, usize, usize)>,
    pub channel_tag: String,
    pub run_header_paths: Vec<String>,
    pub timing: (f64, f64),
    pub inst_id_words: [u32; 3],
    pub inst_id: [String; 8],
    pub status_fields: Vec<GenericField>,
    pub status_log: Vec<(f32, Vec<GenericValue>)>,
    pub error_log: Vec<(f32, String)>,
    pub events: Vec<ParsedScanEvent>,
    pub trailer_fields: Vec<GenericField>,
    pub tune_fields: Vec<GenericField>,
    pub tune_records: Vec<Vec<GenericValue>>,
    pub scan_records: Vec<ParsedScan>,
    pub scan_params: Vec<Vec<GenericValue>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GdhType {
    Heading,
    Boolean,
    OnOff,
    YesNo,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
    Ascii,
    Utf16,
}

impl GdhType {
    const WIRE: [Self; 14] = [
        Self::Heading,
        Self::Boolean,
        Self::OnOff,
        Self::YesNo,
        Self::I8,
        Self::U8,
        Self::I16,
        Self::U16,
        Self::I32,
        Self::U32,
        Self::F32,
        Self::F64,
        Self::Ascii,
        Self::Utf16,
    ];

    #[must_use]
    pub fn from_wire(dtype: u32) -> Option<Self> {
        Self::WIRE.get(usize::try_from(dtype).ok()?).copied()
    }

    #[must_use]
    pub fn record_len(self, length: usize) -> Option<usize> {
        Some(match self {
            Self::Heading => 0,
            Self::Boolean | Self::OnOff | Self::YesNo | Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
            Self::Ascii => length,
            Self::Utf16 => length.checked_mul(2)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericField {
    pub dtype: GdhType,
    pub length: usize,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GenericValue {
    Heading,
    Flag(bool),
    Integer(i64),
    Float(f64),
    Text(StringRole, String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParsedReaction {
    pub precursor_mz: f64,
    pub isolation_width: f64,
    pub collision_energy: f64,
    pub collision_energy_valid: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedScanEvent {
    pub segment: u32,
    pub preamble_at: usize,
    pub preamble: Vec<u8>,
    pub reactions: Vec<ParsedReaction>,
    pub mass_ranges: Vec<(f64, f64)>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedScan {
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
    pub autosampler_text: Option<String>,
    pub creation_time: Option<[u16; 8]>,
    pub sld_version: Option<u32>,
    pub user_label_headings: [String; 5],
    pub rows: Vec<ParsedSeqRow>,
    pub method_file: Option<ParsedMethodFile>,
    pub controllers: Vec<ParsedController>,
    pub spans: Vec<ByteSpan>,
    pub strings: Vec<StringField>,
}

impl ParsedThermo {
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

    #[must_use]
    pub fn ms_controller(&self) -> Option<&ParsedController> {
        self.controllers.iter().find(|c| c.kind == 0)
    }
}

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

pub(crate) const fn scan_count(first: u32, last: u32) -> u32 {
    if last != 0 && last >= first {
        (last - first).saturating_add(1)
    } else {
        0
    }
}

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

    #[must_use]
    pub fn contains(self, v: f64) -> bool {
        let m = if self.signed { v.abs() } else { v };
        v.is_finite() && (v == 0.0 || (self.min..=self.max).contains(&m))
    }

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

pub mod domain {
    use super::Domain;

    pub const INJECTION: Domain = Domain::magnitude(1e-9, 1e9);
    pub const MINUTES: Domain = Domain::magnitude(1e-6, 1e5);
    pub const MZ: Domain = Domain::magnitude(1e-6, 1e5);
    pub const ION_CURRENT: Domain = Domain::magnitude(1e-6, 1e15);
    pub const SIGNED_ION_CURRENT: Domain = Domain {
        min: 1e-6,
        max: 1e15,
        signed: true,
    };
    pub const ISOLATION_WIDTH: Domain = Domain::magnitude(1e-6, 1e4);
    pub const COLLISION_ENERGY: Domain = Domain::magnitude(1e-6, 1e4);
    pub const PACKET_VALUE: Domain = Domain::magnitude(1e-6, 1e4);
    pub const RUN_HEADER_PARAMETER: Domain = Domain::magnitude(1e-6, 1e5);
}

pub const RUN_HEADER_SCAN_BOUNDS: usize = 8;
pub const RUN_HEADER_SCAN_POINTERS: usize = 0x1CF0;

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
