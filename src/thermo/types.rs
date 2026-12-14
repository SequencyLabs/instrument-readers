use crate::error::Result;
use crate::span::MaskedField;
use crate::thermo::cursor::Cursor;

pub(crate) const MAGIC: &[u8; 18] = b"\x01\xa1F\0i\0n\0n\0i\0g\0a\0n\0";

pub(crate) const VERSION: u32 = 66;

pub(crate) const FILE_HEADER_LEN: usize = 1356;

pub(crate) const INJECTION_LEN: usize = 64;

pub(crate) const SEQ_ROW_STRING_COUNT: usize = 31;
pub(crate) const SEQ_ROW_MID_WORD_BEFORE_STRING: usize = 16;
pub(crate) const SEQ_ROW_MIN_LEN: usize = INJECTION_LEN + SEQ_ROW_STRING_COUNT * 4 + 4;

pub(crate) const RAW_FILE_INFO_FIXED_LEN: usize = 0x740;

pub(crate) const SCAN_ENTRY_LEN: usize = 88;

pub(crate) const PEAK_RECORD_LEN: usize = 56;

pub(crate) const RUN_HEADER_LEN: usize = 0x1D98;

pub(crate) const FILE_TYPE_SLD: u16 = 0x0002;
pub(crate) const FILE_TYPE_RAW: u16 = 0x0008;
pub(crate) const FILE_TYPE_METHOD: u16 = 0x0100;

pub(crate) const RUN_HEADER_SCAN_BOUNDS: usize = 8;
pub(crate) const RUN_HEADER_SCAN_POINTERS: usize = 0x1CF0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ControllerKind {
    MassSpectrometer,
    Auxiliary,
}

impl ControllerKind {
    #[must_use]
    pub(crate) const fn from_wire(code: u32) -> Option<Self> {
        match code {
            0 => Some(Self::MassSpectrometer),
            5 => Some(Self::Auxiliary),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) const fn wire(self) -> u32 {
        match self {
            Self::MassSpectrometer => 0,
            Self::Auxiliary => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FieldType {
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
    Ascii(usize),
    Utf16(usize),
}

impl FieldType {
    pub(crate) const fn from_wire(code: u32, length: usize) -> Option<Self> {
        Some(match code {
            0 => Self::Heading,
            1 => Self::Boolean,
            2 => Self::OnOff,
            3 => Self::YesNo,
            4 => Self::I8,
            5 => Self::U8,
            6 => Self::I16,
            7 => Self::U16,
            8 => Self::I32,
            9 => Self::U32,
            10 => Self::F32,
            11 => Self::F64,
            12 => Self::Ascii(length),
            13 => Self::Utf16(length),
            _ => return None,
        })
    }

    pub(crate) const fn record_len(self) -> Option<usize> {
        Some(match self {
            Self::Heading => 0,
            Self::Boolean | Self::OnOff | Self::YesNo | Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
            Self::Ascii(length) => length,
            Self::Utf16(length) => return length.checked_mul(2),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    pub label: String,
    pub kind: FieldType,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedInjectionData {
    pub row_number: u32,
    pub injection_volume: f64,
    pub sample_weight: f64,
    pub sample_volume: f64,
    pub istd_amount: f64,
    pub dilution_factor: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedSeqRow {
    pub injection: ParsedInjectionData,
    pub sample_name: String,
    pub sample_id: String,
    pub instrument_method: String,
    pub data_file: String,
    pub vial: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedController {
    pub number: u32,
    pub run_header_offset: usize,
    pub first_scan: u32,
    pub last_scan: u32,
    pub minutes: (f64, f64),
    pub low_mz: f64,
    pub high_mz: f64,
    pub max_ion_current: f64,
    pub inst_id: (String, String),
    pub ms: Option<ParsedMs>,
}

impl ParsedController {
    #[must_use]
    pub(crate) const fn kind(&self) -> ControllerKind {
        if self.ms.is_some() {
            ControllerKind::MassSpectrometer
        } else {
            ControllerKind::Auxiliary
        }
    }

    #[must_use]
    pub(crate) const fn scan_count(&self) -> u32 {
        scan_count(self.first_scan, self.last_scan)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedMs {
    pub scans: Vec<ParsedScan>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedScan {
    pub packet_type: u32,
    pub start_time_min: f64,
    pub total_ion_current: f64,
    pub peaks_at: usize,
    pub mz: Vec<f32>,
    pub intensity: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedFileHeader {
    pub version: u32,
    pub audit_first_ticks: u64,
    pub audit_second_ticks: u64,
    pub audit_logins: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedRaw {
    pub header: ParsedFileHeader,
    pub row: ParsedSeqRow,
    pub controllers: Vec<ParsedController>,
    pub persons: Vec<MaskedField>,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedSld {
    pub header: ParsedFileHeader,
    pub rows: Vec<ParsedSeqRow>,
    pub persons: Vec<MaskedField>,
}

#[derive(Debug, Clone)]
pub(crate) enum ParsedThermo {
    Raw(Box<ParsedRaw>),
    Sld(Box<ParsedSld>),
}

impl ParsedThermo {
    #[must_use]
    pub(crate) const fn header(&self) -> &ParsedFileHeader {
        match self {
            Self::Raw(raw) => &raw.header,
            Self::Sld(sld) => &sld.header,
        }
    }

    #[must_use]
    pub(crate) fn rows(&self) -> &[ParsedSeqRow] {
        match self {
            Self::Raw(raw) => std::slice::from_ref(&raw.row),
            Self::Sld(sld) => &sld.rows,
        }
    }

    #[must_use]
    pub(crate) fn controllers(&self) -> &[ParsedController] {
        match self {
            Self::Raw(raw) => &raw.controllers,
            Self::Sld(_) => &[],
        }
    }

    #[must_use]
    pub(crate) fn persons(&self) -> &[MaskedField] {
        match self {
            Self::Raw(raw) => &raw.persons,
            Self::Sld(sld) => &sld.persons,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct IndexEntry {
    pub packet_type: u32,
    pub start_time_min: f64,
    pub total_ion_current: f64,
    pub packet_offset: u64,
}

impl IndexEntry {
    pub(crate) fn read(cur: &mut Cursor<'_, '_>) -> Result<Self> {
        cur.skip(16, "ScanIndex.scan_number")?;
        let packet_type = cur.u32("ScanIndex.packet_type")?;
        cur.skip(4, "ScanIndex.packet_count")?;
        let start_time_min = cur.f64("ScanIndex.start_time_min")?;
        let total_ion_current = cur.f64("ScanIndex.total_ion_current")?;
        cur.skip(32, "ScanIndex.base_peak_and_mz_range")?;
        let packet_offset = cur.u64("ScanIndex.packet_offset")?;
        cur.skip(8, "ScanIndex.tail")?;
        Ok(Self {
            packet_type,
            start_time_min,
            total_ion_current,
            packet_offset,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PacketHeader {
    pub profile_size: u32,
    pub peaks_start: u32,
    pub peaks_bytes: u32,
}

impl PacketHeader {
    pub(crate) fn read(cur: &mut Cursor<'_, '_>) -> Result<Self> {
        let profile_size = cur.u32("PacketHeader.profile_size")?;
        cur.skip(16, "PacketHeader.mz_range")?;
        let peaks_start = cur.u32("PacketHeader.peaks_start")?;
        cur.skip(24, "PacketHeader.reserved_18")?;
        let peaks_bytes = cur.u32("PacketHeader.peaks_bytes")?;
        cur.skip(4, "PacketHeader.reserved_34")?;
        Ok(Self {
            profile_size,
            peaks_start,
            peaks_bytes,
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
    let (pairs, []) = bytes.as_chunks::<8>() else {
        return None;
    };
    Some(
        pairs
            .iter()
            .map(|p| {
                (
                    f32::from_le_bytes([p[0], p[1], p[2], p[3]]),
                    f32::from_le_bytes([p[4], p[5], p[6], p[7]]),
                )
            })
            .unzip(),
    )
}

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
            index_addr: cur.u64("RunHeader.scan_index_addr")?,
            data_addr: cur.u64("RunHeader.data_addr")?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SampleInfo {
    pub bounds: ScanBounds,
    pub inst_log_len: u32,
    pub max_ion_current: f64,
    pub low_mz: f64,
    pub high_mz: f64,
    pub start_time: f64,
    pub end_time: f64,
}

impl SampleInfo {
    pub(crate) fn read(cur: &mut Cursor<'_, '_>) -> Result<Self> {
        cur.skip(8, "RunHeader.SampleInfo.version")?;
        let bounds = ScanBounds::read(cur)?;
        let inst_log_len = cur.u32("RunHeader.SampleInfo.inst_log_length")?;
        cur.skip(28, "RunHeader.SampleInfo.error_log_length")?;
        Ok(Self {
            bounds,
            inst_log_len,
            max_ion_current: cur.f64("RunHeader.SampleInfo.max_ion_current")?,
            low_mz: cur.f64("RunHeader.SampleInfo.low_mz")?,
            high_mz: cur.f64("RunHeader.SampleInfo.high_mz")?,
            start_time: cur.f64("RunHeader.SampleInfo.start_time")?,
            end_time: cur.f64("RunHeader.SampleInfo.end_time")?,
        })
    }
}
