//! Byte-complete parser for Agilent MassHunter OLE2 method (`*.stg`) files.
//!
//! Every MassHunter `.m` acquisition method folder contains an OLE2 Compound File (`<id>_<n>.stg`,
//! such as `191_1.stg`) holding two streams:
//! - `\x01CompObj` (92-byte Agilent `AgtMSMethod0.0` vendor constant, in the mini-stream)
//! - `MSMETHOD` (regular FAT stream holding a 56-byte header, `n` Table-1 time segments of 280 COM
//!   `VARIANT`s, `n` Table-2 time segments of 120 COM `VARIANT`s, and a 15-variant real-time plot
//!   tail section)
//!
//! Every byte from 0 to EOF is accounted for: OLE2 header, FAT, MiniFAT, directory entries,
//! mini-stream container, `\x01CompObj`, every header/variant byte of `MSMETHOD`, zero stream
//! slack, and unallocated (`FREESECT`) sectors. Unknown OLE2 structure, unexpected streams,
//! non-zero stream slack, unknown variant tags, or strings in unknown variant slots are refused.
//!
//! [`select_fields_to_mask`] selects:
//! - any non-vendor or path/Han `TuneFile` string (`Table 1`, slot 37) for UTF-16LE in-place
//!   masking (preserving length and trailing NUL)
//! - all non-zero unallocated (`FREESECT`) sectors so deleted method copies from Windows COM
//!   transactional saves cannot leak

use crate::binary::{read_f64_le, read_i16_le, read_i32_le, read_u16_le, read_u32_le, read_u64_le};
use crate::error::{InstrumentError, Result};
use crate::ole::{self, OLE_MAGIC};
use crate::written::{Encoding, Kept, Kind};

const SECTOR_SIZE: usize = 512;
const MINI_SECTOR_SIZE: usize = 64;
const DIR_ENTRY_SIZE: usize = 128;
const MAX_REG_SECTOR: u32 = 0xFFFF_FFFA;
const DIFAT_SECTOR: u32 = 0xFFFF_FFFC;
const FAT_SECTOR: u32 = 0xFFFF_FFFD;
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE_SECTOR: u32 = 0xFFFF_FFFF;

const ENTRY_EMPTY: u8 = 0;
const ENTRY_STREAM: u8 = 2;
const ENTRY_ROOT: u8 = 5;

const MINI_CUTOFF: u32 = 4096;

/// Windows FILETIME bounds (1995-01-01 to 2100-01-01 UTC) accepted for Root Entry `mtime`.
const FILETIME_1995: u64 = 124_333_920_000_000_000;
const FILETIME_2100: u64 = 157_469_184_000_000_000;

/// Root storage CLSID `{47D84106-639C-496B-A3D8-3C05E68B8982}` (`AgtMSMethod0.0`).
const ROOT_CLSID: [u8; 16] = [
    0x06, 0x41, 0xD8, 0x47, 0x9C, 0x63, 0x6B, 0x49, 0xA3, 0xD8, 0x3C, 0x05, 0xE6, 0x8B, 0x89, 0x82,
];

/// Exact 92-byte `\x01CompObj` stream written by Agilent MassHunter `AgtMSMethod0.0`.
const COMP_OBJ_BYTES: [u8; 92] = [
    0x01, 0x00, 0xFE, 0xFF, 0x03, 0x0A, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x06, 0x41, 0xD8, 0x47,
    0x9C, 0x63, 0x6B, 0x49, 0xA3, 0xD8, 0x3C, 0x05, 0xE6, 0x8B, 0x89, 0x82, 0x0F, 0x00, 0x00, 0x00,
    b'A', b'g', b't', b'M', b'S', b'M', b'e', b't', b'h', b'o', b'd', b'0', b'.', b'0', 0x00, 0x00,
    0x00, 0x00, 0x00, 0x15, 0x00, 0x00, 0x00, b'A', b'g', b't', b'm', b's', b's', b'p', b'i', b'm',
    b'o', b'.', b'A', b'g', b't', b'M', b'S', b'S', b'p', b'.', b'1', 0x00, 0xF4, 0x39, 0xB2, 0x71,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

const MSMETHOD_HEADER_LEN: usize = 56;
const MSMETHOD_TABLE1_VARS: u32 = 280;
const MSMETHOD_TABLE2_VARS: u32 = 120;
const MSMETHOD_TAIL_VARS: usize = 15;
const MSMETHOD_SCHEMA_STAMP: [u32; 6] = [2004, 11, 30, 14, 20, 0];

const VT_EMPTY: u16 = 0;
const VT_I2: u16 = 2;
const VT_I4: u16 = 3;
const VT_R8: u16 = 5;
const VT_BSTR: u16 = 8;
const VT_BOOL: u16 = 11;
const VT_ARRAY_FLAG: u16 = 0x2000;
const VT_TYPE_MASK: u16 = 0x1FFF;

const MIN_NONZERO_R8: f64 = 1e-4;
const SCALAR_R8_MIN: f64 = -100_000.0;
const SCALAR_R8_MAX: f64 = 100_000_000.0;
const ARRAY_R8_MIN: f64 = -100_000.0;
const ARRAY_R8_MAX: f64 = 100_000.0;
const SEG_START_TIME_MAX: f64 = 10_000.0;

const KNOWN_TUNE_FILES: &[&str] = &[
    "TOFMassCalibration-3200mzRange.tun",
    "Q-TOFCheckTune-3200mzRange.tun",
];

const KNOWN_REF_OPTIONS: &[&str] = &["None"];
const KNOWN_COLLISION_GASES: &[&str] = &["N2"];
const KNOWN_MODELS: &[&str] = &["G6530A"];
const KNOWN_CHROM_TYPES: &[&str] = &["TIC"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StgStringRole {
    TuneFile,
    ReferenceOption,
    CollisionGas,
    InstrumentModel,
    ChromatogramType,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StgStringField {
    file_runs: Vec<(usize, usize)>,
    role: StgStringRole,
    text: String,
    masked: bool,
}

/// Fully parsed `.stg` compound file with byte-for-byte coverage accounting.
#[derive(Debug, Clone)]
pub struct ParsedStg {
    file_len: usize,
    segment_count: u32,
    root_mtime_span: Option<(usize, usize)>,
    strings: Vec<StgStringField>,
    unallocated_sectors: Vec<(usize, usize)>,
    spans: Vec<(usize, usize)>,
}

impl ParsedStg {
    /// Number of time segments declared in `MSMETHOD`.
    #[must_use]
    pub fn segment_count(&self) -> u32 {
        self.segment_count
    }

    /// Returns the `TuneFile` string values across all time segments.
    pub fn tune_files(&self) -> impl Iterator<Item = &str> {
        self.strings
            .iter()
            .filter(|s| s.role == StgStringRole::TuneFile)
            .map(|s| s.text.as_str())
    }

    /// Returns all parsed string texts in `MSMETHOD` order.
    pub fn string_texts(&self) -> impl Iterator<Item = &str> {
        self.strings.iter().map(|s| s.text.as_str())
    }

    fn verify_full_coverage(&self) -> Result<()> {
        let mut cursor = 0usize;
        for &(start, end) in &self.spans {
            if start != cursor || end < start {
                return Err(invalid(format!(
                    "*.stg coverage gap or overlap at byte {cursor} (span {start}..{end})"
                )));
            }
            cursor = end;
        }
        if cursor != self.file_len {
            return Err(invalid(format!(
                "*.stg coverage ended at byte {cursor}, expected {}",
                self.file_len
            )));
        }
        Ok(())
    }
}

fn invalid(msg: impl Into<String>) -> InstrumentError {
    InstrumentError::InvalidMassHunter(msg.into())
}

fn is_all_masked_utf16_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return false;
    }
    let pairs = bytes.as_chunks::<2>().0;
    pairs
        .iter()
        .all(|&[lo, hi]| (lo == b'X' || lo == 0) && hi == 0)
        && pairs.iter().any(|&[lo, _]| lo == b'X')
}

fn push_stream_spans(
    spans: &mut Vec<(usize, usize)>,
    extents: &[(usize, usize)],
    stream_start: usize,
    stream_end: usize,
) {
    spans.extend(ole::place(extents, stream_start, stream_end));
}

fn sector_offset(file_len: usize, sector: u32) -> Result<usize> {
    let at = (sector as usize)
        .checked_add(1)
        .and_then(|n| n.checked_mul(SECTOR_SIZE))
        .ok_or_else(|| invalid("*.stg sector offset overflow"))?;
    if at.checked_add(SECTOR_SIZE).is_none_or(|end| end > file_len) {
        return Err(invalid(format!(
            "*.stg sector {sector} exceeds file length {file_len}"
        )));
    }
    Ok(at)
}

fn follow_chain(table: &[u32], start: u32, label: &str) -> Result<Vec<u32>> {
    let mut chain = Vec::new();
    let mut cur = start;
    while cur < MAX_REG_SECTOR {
        let &next = table
            .get(cur as usize)
            .ok_or_else(|| invalid(format!("*.stg {label} sector {cur} out of FAT bounds")))?;
        if chain.len() >= table.len() {
            return Err(invalid(format!(
                "*.stg {label} sector chain cycle at {cur}"
            )));
        }
        chain.push(cur);
        cur = next;
    }
    if cur != END_OF_CHAIN {
        return Err(invalid(format!(
            "*.stg {label} chain ended with unexpected marker 0x{cur:08x}"
        )));
    }
    Ok(chain)
}

fn validate_ole_header(
    data: &[u8],
    spans: &mut Vec<(usize, usize)>,
) -> Result<(Vec<u32>, u32, u32, u32)> {
    if data.len() < SECTOR_SIZE || !data.len().is_multiple_of(SECTOR_SIZE) {
        return Err(invalid(format!(
            "*.stg size {} is not a positive multiple of 512 bytes",
            data.len()
        )));
    }
    if data[..8] != OLE_MAGIC {
        return Err(invalid("*.stg missing OLE2 magic header"));
    }
    if data[8..24].iter().any(|&b| b != 0) {
        return Err(invalid("*.stg non-zero header CLSID"));
    }
    let minor = read_u16_le(data, 24).ok_or_else(|| invalid("*.stg truncated header"))?;
    let major = read_u16_le(data, 26).ok_or_else(|| invalid("*.stg truncated header"))?;
    let bom = read_u16_le(data, 28).ok_or_else(|| invalid("*.stg truncated header"))?;
    let sec_shift = read_u16_le(data, 30).ok_or_else(|| invalid("*.stg truncated header"))?;
    let mini_shift = read_u16_le(data, 32).ok_or_else(|| invalid("*.stg truncated header"))?;
    if (minor, major, bom, sec_shift, mini_shift) != (0x003E, 0x0003, 0xFFFE, 9, 6) {
        return Err(invalid(format!(
            "*.stg unsupported OLE2 header parameters ({minor:#x}, {major:#x}, {bom:#x}, {sec_shift}, {mini_shift})"
        )));
    }
    if data[34..44].iter().any(|&b| b != 0) {
        return Err(invalid("*.stg non-zero header reserved bytes"));
    }
    let num_fat = read_u32_le(data, 44).ok_or_else(|| invalid("*.stg truncated header"))? as usize;
    let first_dir = read_u32_le(data, 48).ok_or_else(|| invalid("*.stg truncated header"))?;
    let txn = read_u32_le(data, 52).ok_or_else(|| invalid("*.stg truncated header"))?;
    let mini_cutoff = read_u32_le(data, 56).ok_or_else(|| invalid("*.stg truncated header"))?;
    let first_minifat = read_u32_le(data, 60).ok_or_else(|| invalid("*.stg truncated header"))?;
    let num_minifat = read_u32_le(data, 64).ok_or_else(|| invalid("*.stg truncated header"))?;
    let first_difat = read_u32_le(data, 68).ok_or_else(|| invalid("*.stg truncated header"))?;
    let num_difat = read_u32_le(data, 72).ok_or_else(|| invalid("*.stg truncated header"))?;
    if txn != 0
        || mini_cutoff != MINI_CUTOFF
        || first_difat != END_OF_CHAIN
        || num_difat != 0
        || num_fat == 0
        || num_fat > 109
    {
        return Err(invalid("*.stg unsupported OLE2 header table settings"));
    }

    let mut fat_sectors = Vec::with_capacity(num_fat);
    for idx in 0..109 {
        let entry = read_u32_le(data, 76 + idx * 4)
            .ok_or_else(|| invalid("*.stg truncated DIFAT header array"))?;
        if idx < num_fat {
            if entry >= MAX_REG_SECTOR {
                return Err(invalid(format!(
                    "*.stg invalid FAT sector {entry} in header"
                )));
            }
            fat_sectors.push(entry);
        } else if entry != FREE_SECTOR {
            return Err(invalid(format!(
                "*.stg non-empty unused DIFAT slot {idx} (0x{entry:08x})"
            )));
        }
    }

    spans.push((0, SECTOR_SIZE));
    Ok((fat_sectors, first_dir, first_minifat, num_minifat))
}

struct DirSlot {
    name: String,
    entry_type: u8,
    left: u32,
    right: u32,
    child: u32,
    mtime_span: Option<(usize, usize)>,
    start_sector: u32,
    size: usize,
}

fn parse_directory_slot(
    slot: &[u8],
    file_off: usize,
    spans: &mut Vec<(usize, usize)>,
) -> Result<DirSlot> {
    let entry_type = slot[66];
    let color = slot[67];
    let left = read_u32_le(slot, 68).ok_or_else(|| invalid("*.stg truncated dir entry"))?;
    let right = read_u32_le(slot, 72).ok_or_else(|| invalid("*.stg truncated dir entry"))?;
    let child = read_u32_le(slot, 76).ok_or_else(|| invalid("*.stg truncated dir entry"))?;
    let clsid = &slot[80..96];
    let state_bits = read_u32_le(slot, 96).ok_or_else(|| invalid("*.stg truncated dir entry"))?;
    let ctime = read_u64_le(slot, 100).ok_or_else(|| invalid("*.stg truncated dir entry"))?;
    let mtime = read_u64_le(slot, 108).ok_or_else(|| invalid("*.stg truncated dir entry"))?;
    let start_sector =
        read_u32_le(slot, 116).ok_or_else(|| invalid("*.stg truncated dir entry"))?;
    let size = read_u32_le(slot, 120).ok_or_else(|| invalid("*.stg truncated dir entry"))? as usize;
    let size_hi = read_u32_le(slot, 124).ok_or_else(|| invalid("*.stg truncated dir entry"))?;

    if size_hi != 0 || state_bits != 0 {
        return Err(invalid(format!(
            "*.stg unexpected directory state or high size at byte {file_off}"
        )));
    }

    if entry_type == ENTRY_EMPTY {
        let valid_empty = slot[..68].iter().all(|&b| b == 0)
            && left == FREE_SECTOR
            && right == FREE_SECTOR
            && child == FREE_SECTOR
            && slot[80..128].iter().all(|&b| b == 0);
        if !valid_empty {
            return Err(invalid(format!(
                "*.stg non-standard empty directory slot at byte {file_off}"
            )));
        }
        spans.push((file_off, file_off + DIR_ENTRY_SIZE));
        return Ok(DirSlot {
            name: String::new(),
            entry_type,
            left,
            right,
            child,
            mtime_span: None,
            start_sector,
            size,
        });
    }

    if color > 1 {
        return Err(invalid(format!(
            "*.stg invalid directory color {color} at byte {file_off}"
        )));
    }

    let raw_name_len =
        read_u16_le(slot, 64).ok_or_else(|| invalid("*.stg truncated dir name length"))? as usize;
    if !(2..=64).contains(&raw_name_len) || !raw_name_len.is_multiple_of(2) {
        return Err(invalid(format!(
            "*.stg invalid directory name length {raw_name_len} at byte {file_off}"
        )));
    }
    if slot[raw_name_len..64].iter().any(|&b| b != 0) {
        return Err(invalid(format!(
            "*.stg non-zero directory name padding at byte {file_off}"
        )));
    }
    if slot[raw_name_len - 2..raw_name_len] != [0, 0] {
        return Err(invalid(format!(
            "*.stg directory name missing NUL terminator at byte {file_off}"
        )));
    }
    let units: Vec<u16> = slot[..raw_name_len - 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .collect();
    let name = String::from_utf16(&units).map_err(|_| {
        invalid(format!(
            "*.stg invalid UTF-16LE directory name at byte {file_off}"
        ))
    })?;

    let mtime_span = match entry_type {
        ENTRY_ROOT => {
            let valid_mtime = mtime == 0
                || is_all_masked_utf16_bytes(&slot[108..116])
                || (FILETIME_1995..=FILETIME_2100).contains(&mtime);
            if name != "Root Entry" || clsid != ROOT_CLSID || ctime != 0 || !valid_mtime {
                return Err(invalid(format!(
                    "*.stg unexpected root directory entry at byte {file_off}"
                )));
            }
            (mtime != 0).then_some((file_off + 108, file_off + 116))
        }
        ENTRY_STREAM => {
            if clsid.iter().any(|&b| b != 0) || ctime != 0 || mtime != 0 {
                return Err(invalid(format!(
                    "*.stg unexpected stream CLSID or timestamp at byte {file_off}"
                )));
            }
            if name != "\x01CompObj" && name != "MSMETHOD" {
                return Err(invalid(format!(
                    "*.stg unexpected stream {name:?} at byte {file_off}"
                )));
            }
            None
        }
        _ => {
            return Err(invalid(format!(
                "*.stg unsupported directory entry type {entry_type} at byte {file_off}"
            )));
        }
    };

    spans.push((file_off, file_off + DIR_ENTRY_SIZE));
    Ok(DirSlot {
        name,
        entry_type,
        left,
        right,
        child,
        mtime_span,
        start_sector,
        size,
    })
}

fn validate_directory_tree(entries: &[DirSlot]) -> Result<()> {
    let valid_stream_ref = |id: u32, self_idx: usize| -> bool {
        if id == FREE_SECTOR {
            return true;
        }
        let idx = id as usize;
        idx != self_idx
            && entries
                .get(idx)
                .is_some_and(|e| e.entry_type == ENTRY_STREAM)
    };

    for (idx, entry) in entries.iter().enumerate() {
        match entry.entry_type {
            ENTRY_EMPTY => {}
            ENTRY_ROOT => {
                if idx != 0 {
                    return Err(invalid(format!(
                        "*.stg duplicate Root Entry in directory slot {idx}"
                    )));
                }
                if entry.left != FREE_SECTOR
                    || entry.right != FREE_SECTOR
                    || entry.child == FREE_SECTOR
                    || !valid_stream_ref(entry.child, idx)
                {
                    return Err(invalid("*.stg invalid Root Entry directory links"));
                }
            }
            ENTRY_STREAM => {
                if entry.child != FREE_SECTOR
                    || !valid_stream_ref(entry.left, idx)
                    || !valid_stream_ref(entry.right, idx)
                {
                    return Err(invalid(format!(
                        "*.stg invalid stream directory links in slot {idx}"
                    )));
                }
            }
            other => {
                return Err(invalid(format!(
                    "*.stg unsupported directory entry type {other} in slot {idx}"
                )));
            }
        }
    }
    Ok(())
}

fn is_valid_r8(v: f64, min: f64, max: f64) -> bool {
    if v.to_bits() == 0 {
        return true;
    }
    v.is_finite() && (min..=max).contains(&v) && v.abs() >= MIN_NONZERO_R8
}

#[derive(Clone, Copy)]
enum ArrayShape {
    Dim1(usize),
    Dim1Range(usize, usize),
    Dim2 {
        rows_min: usize,
        rows_max: usize,
        cols: usize,
    },
}

impl ArrayShape {
    fn matches(self, dims: &[usize]) -> bool {
        match self {
            Self::Dim1(n) => dims == [n],
            Self::Dim1Range(lo, hi) => dims.len() == 1 && (lo..=hi).contains(&dims[0]),
            Self::Dim2 {
                rows_min,
                rows_max,
                cols,
            } => dims.len() == 2 && (rows_min..=rows_max).contains(&dims[0]) && dims[1] == cols,
        }
    }
}

#[derive(Clone, Copy)]
enum ArrayElem {
    I2(i16, i16),
    I4(i32, i32),
    R8,
}

impl ArrayElem {
    const fn vt_base(self) -> u16 {
        match self {
            Self::I2(_, _) => VT_I2,
            Self::I4(_, _) => VT_I4,
            Self::R8 => VT_R8,
        }
    }

    const fn elem_size(self) -> usize {
        match self {
            Self::I2(_, _) => 2,
            Self::I4(_, _) => 4,
            Self::R8 => 8,
        }
    }
}

#[derive(Clone, Copy)]
struct ArraySpec {
    elem: ArrayElem,
    shape: ArrayShape,
}

#[derive(Clone, Copy)]
enum SlotSpec {
    Empty,
    I2(i16, i16),
    I4(i32, i32),
    R8,
    Bool,
    Bstr(StgStringRole),
    Array { optional: bool, spec: ArraySpec },
}

fn slot_spec(section: &str, slot: usize) -> Result<SlotSpec> {
    let spec = match (section, slot) {
        (
            "t1",
            8
            | 43
            | 49
            | 55
            | 76
            | 88
            | 98
            | 185
            | 186
            | 202..=205
            | 207..=209
            | 235
            | 236
            | 251
            | 264
            | 277..=279,
        ) => SlotSpec::Empty,
        ("t1", 24 | 35 | 110 | 137 | 144 | 210 | 233 | 246 | 252 | 270) => SlotSpec::I2(0, 0),
        ("t1", 28 | 94 | 128) => SlotSpec::I2(1, 1),
        ("t1", 15 | 20 | 25 | 29 | 30 | 36 | 115 | 119) => SlotSpec::I2(0, 1),
        ("t1", 18) => SlotSpec::I2(2, 3),
        ("t1", 21 | 149) => SlotSpec::I2(0, 3),
        ("t1", 19 | 117) => SlotSpec::I2(11, 11),
        ("t1", 265 | 274) => SlotSpec::I4(0, 0),
        ("t1", 272) => SlotSpec::I4(1, 1),
        ("t1", 275) => SlotSpec::I4(-1, -1),
        ("t1", 276) => SlotSpec::I4(3, 3),
        ("t1", 261) => SlotSpec::I4(10, 10),
        ("t1", 170) => SlotSpec::I4(1000, 1000),
        ("t1", 109 | 143 | 171) => SlotSpec::I4(2000, 2000),
        ("t1", 44 | 96 | 150 | 162) => SlotSpec::Bool,
        ("t1", 37) => SlotSpec::Bstr(StgStringRole::TuneFile),
        ("t1", 118) => SlotSpec::Bstr(StgStringRole::ReferenceOption),
        ("t1", 255) => SlotSpec::Bstr(StgStringRole::CollisionGas),
        ("t1", 273) => SlotSpec::Bstr(StgStringRole::InstrumentModel),
        ("t1", 180) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::I4(0, 0),
                shape: ArrayShape::Dim1(2),
            },
        },
        (
            "t1",
            212
            | 213
            | 214
            | 215
            | 217
            | 219
            | 221..=225
            | 229
            | 231
            | 232
            | 234
            | 237..=245
            | 249
            | 253
            | 254
            | 268
            | 269,
        ) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim1(1),
            },
        },
        ("t1", 216 | 218 | 220 | 226..=228 | 230) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim1(2),
            },
        },
        ("t1", 78..=81 | 83 | 129..=136 | 138 | 139 | 145..=147) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim1(3),
            },
        },
        ("t1", 141 | 142 | 197 | 198) => SlotSpec::Array {
            optional: true,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim1(6),
            },
        },
        ("t1", 0..280) => SlotSpec::R8,

        ("t2", 6 | 24 | 26..=29 | 41 | 117..=119) => SlotSpec::Empty,
        ("t2", 5 | 40 | 96) => SlotSpec::I2(0, 0),
        ("t2", 12 | 35 | 78) => SlotSpec::I2(1, 1),
        ("t2", 92) => SlotSpec::I2(2, 2),
        ("t2", 110) => SlotSpec::I2(1, 2),
        ("t2", 84 | 111 | 116) => SlotSpec::I4(0, 0),
        ("t2", 14 | 77) => SlotSpec::I4(1, 1),
        ("t2", 3 | 36 | 38) => SlotSpec::I4(2, 2),
        ("t2", 112) => SlotSpec::I4(20, 20),
        ("t2", 13 | 37 | 76 | 83 | 89..=91 | 100 | 101) => SlotSpec::Bool,
        ("t2", 0) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::I2(0, 0),
                shape: ArrayShape::Dim1(1),
            },
        },
        ("t2", 25) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::I2(1, 1),
                shape: ArrayShape::Dim1(1),
            },
        },
        ("t2", 22) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::I2(1, 1),
                shape: ArrayShape::Dim1Range(1, 4),
            },
        },
        ("t2", 23) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::I2(-1, 0),
                shape: ArrayShape::Dim1Range(1, 4),
            },
        },
        ("t2", 51) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::I2(0, 4),
                shape: ArrayShape::Dim1(3),
            },
        },
        ("t2", 21) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::I4(9652, 9652),
                shape: ArrayShape::Dim1(1),
            },
        },
        ("t2", 46) => SlotSpec::Array {
            optional: true,
            spec: ArraySpec {
                elem: ArrayElem::I4(1, 1),
                shape: ArrayShape::Dim1Range(1, 4),
            },
        },
        ("t2", 18..=20 | 30 | 50 | 54 | 95 | 97 | 98 | 102..=107) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim1(1),
            },
        },
        ("t2", 45) => SlotSpec::Array {
            optional: true,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim1Range(1, 4),
            },
        },
        ("t2", 47..=49 | 74 | 115) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim1Range(1, 4),
            },
        },
        ("t2", 79..=82) => SlotSpec::Array {
            optional: false,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim1(3),
            },
        },
        ("t2", 0..120) => SlotSpec::R8,

        ("tail", 0 | 11) => SlotSpec::I4(1, 1),
        ("tail", 1 | 2) => SlotSpec::I2(-1, -1),
        ("tail", 3 | 4 | 6) => SlotSpec::I2(0, 0),
        ("tail", 5) => SlotSpec::Bstr(StgStringRole::ChromatogramType),
        ("tail", 7 | 8) => SlotSpec::R8,
        ("tail", 9 | 10) => SlotSpec::I4(-1, -1),
        ("tail", 12) => SlotSpec::I4(0, 2),
        ("tail", 13 | 14) => SlotSpec::Array {
            optional: true,
            spec: ArraySpec {
                elem: ArrayElem::R8,
                shape: ArrayShape::Dim2 {
                    rows_min: 1,
                    rows_max: 16,
                    cols: 2,
                },
            },
        },
        _ => {
            return Err(invalid(format!(
                "*.stg unknown MSMETHOD slot ({section}, {slot})"
            )));
        }
    };
    Ok(spec)
}

fn parse_variant(
    ms: &[u8],
    pos: &mut usize,
    section: &str,
    slot: usize,
    extents: &[(usize, usize)],
    spans: &mut Vec<(usize, usize)>,
    strings: &mut Vec<StgStringField>,
) -> Result<()> {
    let expected = slot_spec(section, slot)?;
    let tag_at = *pos;
    let vt = read_u16_le(ms, tag_at).ok_or_else(|| {
        invalid(format!(
            "*.stg truncated VARIANT tag at MSMETHOD byte {tag_at}"
        ))
    })?;
    *pos += 2;
    push_stream_spans(spans, extents, tag_at, *pos);

    match (expected, vt) {
        (SlotSpec::Empty, VT_EMPTY) | (SlotSpec::Array { optional: true, .. }, VT_EMPTY) => Ok(()),
        (SlotSpec::I2(lo, hi), VT_I2) => {
            let start = *pos;
            let v = read_i16_le(ms, start).ok_or_else(|| {
                invalid(format!("*.stg truncated VT_I2 at MSMETHOD byte {start}"))
            })?;
            if !(lo..=hi).contains(&v) {
                return Err(invalid(format!(
                    "*.stg out-of-range VT_I2 value {v} in {section} slot {slot} (expected {lo}..={hi})"
                )));
            }
            *pos = start + 2;
            push_stream_spans(spans, extents, start, *pos);
            Ok(())
        }
        (SlotSpec::I4(lo, hi), VT_I4) => {
            let start = *pos;
            let v = read_i32_le(ms, start).ok_or_else(|| {
                invalid(format!("*.stg truncated VT_I4 at MSMETHOD byte {start}"))
            })?;
            if !(lo..=hi).contains(&v) {
                return Err(invalid(format!(
                    "*.stg out-of-range VT_I4 value {v} in {section} slot {slot} (expected {lo}..={hi})"
                )));
            }
            *pos = start + 4;
            push_stream_spans(spans, extents, start, *pos);
            Ok(())
        }
        (SlotSpec::R8, VT_R8) => {
            let start = *pos;
            let v = read_f64_le(ms, start).ok_or_else(|| {
                invalid(format!("*.stg truncated VT_R8 at MSMETHOD byte {start}"))
            })?;
            if !is_valid_r8(v, SCALAR_R8_MIN, SCALAR_R8_MAX) {
                return Err(invalid(format!(
                    "*.stg out-of-range VT_R8 value {v} in {section} slot {slot}"
                )));
            }
            *pos = start + 8;
            push_stream_spans(spans, extents, start, *pos);
            Ok(())
        }
        (SlotSpec::Bstr(role), VT_BSTR) => {
            let len_at = *pos;
            let nchars = read_u16_le(ms, len_at).ok_or_else(|| {
                invalid(format!(
                    "*.stg truncated VT_BSTR length at MSMETHOD byte {len_at}"
                ))
            })? as usize;
            *pos = len_at + 2;
            push_stream_spans(spans, extents, len_at, *pos);

            let byte_len = nchars
                .checked_mul(2)
                .ok_or_else(|| invalid("*.stg VT_BSTR length overflow"))?;
            let str_start = *pos;
            let str_end = str_start
                .checked_add(byte_len)
                .filter(|&e| e <= ms.len())
                .ok_or_else(|| {
                    invalid(format!(
                        "*.stg truncated VT_BSTR payload at MSMETHOD byte {str_start}"
                    ))
                })?;
            *pos = str_end;

            let raw = &ms[str_start..str_end];
            let (payload_end, has_nul) = if raw.len() >= 2 && raw[raw.len() - 2..] == [0, 0] {
                (str_end - 2, true)
            } else if raw.is_empty() {
                (str_start, false)
            } else {
                return Err(invalid(format!(
                    "*.stg VT_BSTR missing NUL terminator at MSMETHOD byte {str_start}"
                )));
            };

            let payload = &ms[str_start..payload_end];
            let units: Vec<u16> = payload
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| u16::from_le_bytes(b))
                .collect();
            let text = String::from_utf16(&units).map_err(|_| {
                invalid(format!(
                    "*.stg invalid UTF-16LE VT_BSTR at MSMETHOD byte {str_start}"
                ))
            })?;
            let masked = is_all_masked_utf16_bytes(payload);

            let allowed = match role {
                StgStringRole::TuneFile => true,
                StgStringRole::ReferenceOption => {
                    masked || KNOWN_REF_OPTIONS.contains(&text.as_str())
                }
                StgStringRole::CollisionGas => {
                    masked || KNOWN_COLLISION_GASES.contains(&text.as_str())
                }
                StgStringRole::InstrumentModel => masked || KNOWN_MODELS.contains(&text.as_str()),
                StgStringRole::ChromatogramType => {
                    masked || KNOWN_CHROM_TYPES.contains(&text.as_str())
                }
            };
            if !allowed {
                return Err(invalid(format!(
                    "*.stg unexpected string in {role:?} at MSMETHOD byte {str_start}"
                )));
            }

            if payload_end > str_start {
                push_stream_spans(spans, extents, str_start, payload_end);
            }
            if has_nul {
                push_stream_spans(spans, extents, payload_end, str_end);
            }

            strings.push(StgStringField {
                file_runs: ole::place(extents, str_start, payload_end),
                role,
                text,
                masked,
            });
            Ok(())
        }
        (SlotSpec::Bool, VT_BOOL) => {
            let start = *pos;
            let v = read_i16_le(ms, start).ok_or_else(|| {
                invalid(format!("*.stg truncated VT_BOOL at MSMETHOD byte {start}"))
            })?;
            if v != 0 && v != -1 {
                return Err(invalid(format!(
                    "*.stg invalid VT_BOOL value {v} at MSMETHOD byte {start}"
                )));
            }
            *pos = start + 2;
            push_stream_spans(spans, extents, start, *pos);
            Ok(())
        }
        (SlotSpec::Array { spec, .. }, vt) if (vt & VT_ARRAY_FLAG) != 0 => {
            let base = vt & VT_TYPE_MASK;
            if base != spec.elem.vt_base() {
                return Err(invalid(format!(
                    "*.stg unexpected SAFEARRAY base 0x{base:04x} in {section} slot {slot}, expected 0x{:04x}",
                    spec.elem.vt_base()
                )));
            }
            let dims_at = *pos;
            let ndims = read_u32_le(ms, dims_at).ok_or_else(|| {
                invalid(format!(
                    "*.stg truncated SAFEARRAY ndims at MSMETHOD byte {dims_at}"
                ))
            })? as usize;
            if ndims == 0 || ndims > 2 {
                return Err(invalid(format!(
                    "*.stg unsupported SAFEARRAY ndims {ndims} at MSMETHOD byte {dims_at}"
                )));
            }
            *pos = dims_at + 4;
            let mut dims = Vec::with_capacity(ndims);
            let mut total = 1usize;
            for _ in 0..ndims {
                let d = read_u32_le(ms, *pos).ok_or_else(|| {
                    invalid(format!(
                        "*.stg truncated SAFEARRAY dim at MSMETHOD byte {}",
                        *pos
                    ))
                })? as usize;
                *pos += 4;
                dims.push(d);
                total = total
                    .checked_mul(d)
                    .ok_or_else(|| invalid("*.stg SAFEARRAY dimension overflow"))?;
            }
            if !spec.shape.matches(&dims) {
                return Err(invalid(format!(
                    "*.stg unexpected SAFEARRAY shape {dims:?} in {section} slot {slot}"
                )));
            }
            push_stream_spans(spans, extents, dims_at, *pos);

            let byte_len = total
                .checked_mul(spec.elem.elem_size())
                .ok_or_else(|| invalid("*.stg SAFEARRAY byte length overflow"))?;
            let arr_start = *pos;
            let arr_end = arr_start
                .checked_add(byte_len)
                .filter(|&e| e <= ms.len())
                .ok_or_else(|| {
                    invalid(format!(
                        "*.stg truncated SAFEARRAY payload at MSMETHOD byte {arr_start}"
                    ))
                })?;
            match spec.elem {
                ArrayElem::I2(lo, hi) => {
                    for i in 0..total {
                        let at = arr_start + i * 2;
                        let v = read_i16_le(ms, at)
                            .ok_or_else(|| invalid("*.stg truncated SAFEARRAY VT_I2 element"))?;
                        if !(lo..=hi).contains(&v) {
                            return Err(invalid(format!(
                                "*.stg out-of-range SAFEARRAY VT_I2 value {v} in {section} slot {slot} (expected {lo}..={hi})"
                            )));
                        }
                    }
                }
                ArrayElem::I4(lo, hi) => {
                    for i in 0..total {
                        let at = arr_start + i * 4;
                        let v = read_i32_le(ms, at)
                            .ok_or_else(|| invalid("*.stg truncated SAFEARRAY VT_I4 element"))?;
                        if !(lo..=hi).contains(&v) {
                            return Err(invalid(format!(
                                "*.stg out-of-range SAFEARRAY VT_I4 value {v} in {section} slot {slot} (expected {lo}..={hi})"
                            )));
                        }
                    }
                }
                ArrayElem::R8 => {
                    for i in 0..total {
                        let at = arr_start + i * 8;
                        let v = read_f64_le(ms, at)
                            .ok_or_else(|| invalid("*.stg truncated SAFEARRAY VT_R8 element"))?;
                        if !is_valid_r8(v, ARRAY_R8_MIN, ARRAY_R8_MAX) {
                            return Err(invalid(format!(
                                "*.stg out-of-range SAFEARRAY VT_R8 value {v} in {section} slot {slot}"
                            )));
                        }
                    }
                }
            }
            *pos = arr_end;
            if arr_end > arr_start {
                push_stream_spans(spans, extents, arr_start, arr_end);
            }
            Ok(())
        }
        (_, other) => Err(invalid(format!(
            "*.stg unexpected VARIANT type 0x{other:04x} in {section} slot {slot} at MSMETHOD byte {tag_at}"
        ))),
    }
}

fn parse_msmethod(
    ms: &[u8],
    extents: &[(usize, usize)],
    spans: &mut Vec<(usize, usize)>,
    strings: &mut Vec<StgStringField>,
) -> Result<u32> {
    if ms.len() < MSMETHOD_HEADER_LEN {
        return Err(invalid(format!(
            "*.stg MSMETHOD shorter than 56-byte header ({} bytes)",
            ms.len()
        )));
    }
    let mut hdr = [0u32; 14];
    for (i, slot) in hdr.iter_mut().enumerate() {
        *slot = read_u32_le(ms, i * 4).ok_or_else(|| invalid("*.stg truncated MSMETHOD header"))?;
    }
    let n1 = hdr[2];
    let n2 = hdr[6];
    if hdr[0] != 1
        || hdr[1] != 0
        || n1 == 0
        || n1 != n2
        || hdr[3] != MSMETHOD_TABLE1_VARS
        || hdr[4] != 4
        || hdr[5] != 1
        || hdr[7] != MSMETHOD_TABLE2_VARS
        || hdr[8..14] != MSMETHOD_SCHEMA_STAMP
    {
        return Err(invalid(format!("*.stg unexpected MSMETHOD header {hdr:?}")));
    }
    push_stream_spans(spans, extents, 0, MSMETHOD_HEADER_LEN);

    let mut pos = MSMETHOD_HEADER_LEN;
    for (section, expected_vars) in [("t1", MSMETHOD_TABLE1_VARS), ("t2", MSMETHOD_TABLE2_VARS)] {
        for _ in 0..n1 {
            let seg_at = pos;
            let count = read_u32_le(ms, seg_at).ok_or_else(|| {
                invalid(format!(
                    "*.stg truncated {section} segment header at MSMETHOD byte {seg_at}"
                ))
            })?;
            let ver = read_u32_le(ms, seg_at + 4).ok_or_else(|| {
                invalid(format!(
                    "*.stg truncated {section} segment header at MSMETHOD byte {seg_at}"
                ))
            })?;
            let start_time = read_f64_le(ms, seg_at + 8).ok_or_else(|| {
                invalid(format!(
                    "*.stg truncated {section} segment header at MSMETHOD byte {seg_at}"
                ))
            })?;
            if count != expected_vars
                || ver != 1
                || !is_valid_r8(start_time, 0.0, SEG_START_TIME_MAX)
            {
                return Err(invalid(format!(
                    "*.stg unexpected {section} segment header (count={count}, ver={ver}, time={start_time}) at MSMETHOD byte {seg_at}"
                )));
            }
            push_stream_spans(spans, extents, seg_at, seg_at + 16);
            pos = seg_at + 16;

            for slot in 0..(count as usize) {
                parse_variant(ms, &mut pos, section, slot, extents, spans, strings)?;
            }
        }
    }

    for slot in 0..MSMETHOD_TAIL_VARS {
        parse_variant(ms, &mut pos, "tail", slot, extents, spans, strings)?;
    }

    if pos != ms.len() {
        return Err(invalid(format!(
            "*.stg trailing {} bytes in MSMETHOD at byte {pos}",
            ms.len() - pos
        )));
    }
    Ok(n1)
}

/// Parses an Agilent MassHunter `*.stg` OLE2 file byte for byte from 0 to EOF, failing closed on
/// any unknown OLE2 structure, unexpected stream, non-zero stream slack, unknown variant type, or
/// string in an unknown slot.
pub fn parse_stg(data: &[u8]) -> Result<ParsedStg> {
    let mut spans = Vec::new();
    let (fat_sectors, first_dir, first_minifat, num_minifat) =
        validate_ole_header(data, &mut spans)?;

    let total_sectors = (data.len() - SECTOR_SIZE) / SECTOR_SIZE;
    let mut fat = Vec::with_capacity(fat_sectors.len() * (SECTOR_SIZE / 4));
    for &sec in &fat_sectors {
        let off = sector_offset(data.len(), sec)?;
        spans.push((off, off + SECTOR_SIZE));
        for &chunk in data[off..off + SECTOR_SIZE].as_chunks::<4>().0 {
            fat.push(u32::from_le_bytes(chunk));
        }
    }
    if fat.len() < total_sectors {
        return Err(invalid("*.stg FAT table shorter than file sector count"));
    }
    for &sec in &fat_sectors {
        if fat.get(sec as usize) != Some(&FAT_SECTOR) {
            return Err(invalid(format!(
                "*.stg FAT sector {sec} does not hold FATSECT in FAT"
            )));
        }
    }
    if fat[total_sectors..].iter().any(|&e| e != FREE_SECTOR) {
        return Err(invalid(
            "*.stg non-empty FAT entries past file sector count",
        ));
    }

    let dir_sectors = follow_chain(&fat, first_dir, "directory")?;
    let mut entries = Vec::new();
    for &sec in &dir_sectors {
        let off = sector_offset(data.len(), sec)?;
        for k in 0..(SECTOR_SIZE / DIR_ENTRY_SIZE) {
            let slot_off = off + k * DIR_ENTRY_SIZE;
            let entry = parse_directory_slot(
                &data[slot_off..slot_off + DIR_ENTRY_SIZE],
                slot_off,
                &mut spans,
            )?;
            entries.push(entry);
        }
    }

    let root = entries
        .first()
        .filter(|e| e.entry_type == ENTRY_ROOT)
        .ok_or_else(|| invalid("*.stg missing Root Entry"))?;
    validate_directory_tree(&entries)?;
    let comp_obj_entry = entries
        .iter()
        .find(|e| e.entry_type == ENTRY_STREAM && e.name == "\x01CompObj")
        .ok_or_else(|| invalid("*.stg missing \\x01CompObj stream"))?;
    let msmethod_entry = entries
        .iter()
        .find(|e| e.entry_type == ENTRY_STREAM && e.name == "MSMETHOD")
        .ok_or_else(|| invalid("*.stg missing MSMETHOD stream"))?;
    let stream_count = entries
        .iter()
        .filter(|e| e.entry_type == ENTRY_STREAM)
        .count();
    if stream_count != 2 {
        return Err(invalid(format!(
            "*.stg expected exactly 2 streams, found {stream_count}"
        )));
    }
    if comp_obj_entry.size != COMP_OBJ_BYTES.len() {
        return Err(invalid(format!(
            "*.stg unexpected \\x01CompObj size {}",
            comp_obj_entry.size
        )));
    }

    if first_minifat >= MAX_REG_SECTOR || num_minifat == 0 {
        return Err(invalid("*.stg missing MiniFAT"));
    }
    let minifat_sectors = follow_chain(&fat, first_minifat, "MiniFAT")?;
    if minifat_sectors.len() != num_minifat as usize {
        return Err(invalid("*.stg MiniFAT sector count mismatch"));
    }
    let mut minifat = Vec::with_capacity(minifat_sectors.len() * (SECTOR_SIZE / 4));
    for &sec in &minifat_sectors {
        let off = sector_offset(data.len(), sec)?;
        spans.push((off, off + SECTOR_SIZE));
        for &chunk in data[off..off + SECTOR_SIZE].as_chunks::<4>().0 {
            minifat.push(u32::from_le_bytes(chunk));
        }
    }

    let mini_container_sectors = follow_chain(&fat, root.start_sector, "mini-stream")?;
    if root.size == 0
        || !root.size.is_multiple_of(MINI_SECTOR_SIZE)
        || mini_container_sectors.len() != root.size.div_ceil(SECTOR_SIZE)
    {
        return Err(invalid(format!(
            "*.stg invalid mini-stream container size {} for {} sectors",
            root.size,
            mini_container_sectors.len()
        )));
    }
    let comp_mini_chain = follow_chain(&minifat, comp_obj_entry.start_sector, "CompObj")?;
    let used_mini_sectors = root.size / MINI_SECTOR_SIZE;
    if comp_mini_chain.len() != comp_obj_entry.size.div_ceil(MINI_SECTOR_SIZE) {
        return Err(invalid("*.stg CompObj mini-sector chain length mismatch"));
    }
    if minifat
        .get(used_mini_sectors..)
        .is_some_and(|rest| rest.iter().any(|&e| e != FREE_SECTOR))
    {
        return Err(invalid(
            "*.stg unexpected MiniFAT entries past mini-stream size",
        ));
    }

    let mut comp_bytes = Vec::with_capacity(comp_obj_entry.size);
    let mut mini_used = vec![false; used_mini_sectors];
    for (i, &ms_idx) in comp_mini_chain.iter().enumerate() {
        let idx = ms_idx as usize;
        if idx >= used_mini_sectors || mini_used[idx] {
            return Err(invalid(
                "*.stg CompObj mini-sector out of bounds or duplicate",
            ));
        }
        mini_used[idx] = true;
        let byte_in_container = idx * MINI_SECTOR_SIZE;
        let sec = mini_container_sectors[byte_in_container / SECTOR_SIZE];
        let file_off = sector_offset(data.len(), sec)? + (byte_in_container % SECTOR_SIZE);
        let take = MINI_SECTOR_SIZE.min(comp_obj_entry.size - i * MINI_SECTOR_SIZE);
        comp_bytes.extend_from_slice(&data[file_off..file_off + take]);
        if take < MINI_SECTOR_SIZE
            && data[file_off + take..file_off + MINI_SECTOR_SIZE]
                .iter()
                .any(|&b| b != 0)
        {
            return Err(invalid("*.stg non-zero slack inside CompObj mini-sector"));
        }
    }
    if comp_bytes != COMP_OBJ_BYTES {
        return Err(invalid(
            "*.stg \\x01CompObj does not match AgtMSMethod0.0 constant",
        ));
    }
    for (idx, &used) in mini_used.iter().enumerate() {
        if !used {
            if minifat.get(idx) != Some(&FREE_SECTOR) {
                return Err(invalid(format!(
                    "*.stg unused mini-sector {idx} is not FREESECT in MiniFAT"
                )));
            }
            let byte_in_container = idx * MINI_SECTOR_SIZE;
            let sec = mini_container_sectors[byte_in_container / SECTOR_SIZE];
            let file_off = sector_offset(data.len(), sec)? + (byte_in_container % SECTOR_SIZE);
            if data[file_off..file_off + MINI_SECTOR_SIZE]
                .iter()
                .any(|&b| b != 0)
            {
                return Err(invalid("*.stg non-zero unused mini-sector in mini-stream"));
            }
        }
    }
    let rem_mini_sec = root.size % SECTOR_SIZE;
    if rem_mini_sec != 0 {
        let last_sec = *mini_container_sectors
            .last()
            .ok_or_else(|| invalid("*.stg empty mini-stream container"))?;
        let off = sector_offset(data.len(), last_sec)?;
        if data[off + rem_mini_sec..off + SECTOR_SIZE]
            .iter()
            .any(|&b| b != 0)
        {
            return Err(invalid("*.stg non-zero slack after mini-stream container"));
        }
    }
    for &sec in &mini_container_sectors {
        let off = sector_offset(data.len(), sec)?;
        spans.push((off, off + SECTOR_SIZE));
    }

    if msmethod_entry.size < MINI_CUTOFF as usize {
        return Err(invalid(format!(
            "*.stg MSMETHOD smaller than mini-stream cutoff ({} bytes)",
            msmethod_entry.size
        )));
    }
    let ms_sectors = follow_chain(&fat, msmethod_entry.start_sector, "MSMETHOD")?;
    let needed_secs = msmethod_entry.size.div_ceil(SECTOR_SIZE);
    if ms_sectors.len() != needed_secs {
        return Err(invalid("*.stg MSMETHOD sector chain length mismatch"));
    }
    let mut ms_extents: Vec<(usize, usize)> = Vec::new();
    let mut ms_bytes = Vec::with_capacity(msmethod_entry.size);
    for (i, &sec) in ms_sectors.iter().enumerate() {
        let off = sector_offset(data.len(), sec)?;
        let take = SECTOR_SIZE.min(msmethod_entry.size - i * SECTOR_SIZE);
        ms_bytes.extend_from_slice(&data[off..off + take]);
        if let Some(last) = ms_extents.last_mut()
            && last.1 == off
        {
            last.1 = off + take;
        } else {
            ms_extents.push((off, off + take));
        }
        if take < SECTOR_SIZE {
            let slack_start = off + take;
            let slack_end = off + SECTOR_SIZE;
            if data[slack_start..slack_end].iter().any(|&b| b != 0) {
                return Err(invalid(format!(
                    "*.stg non-zero MSMETHOD tail slack at byte {slack_start}"
                )));
            }
            spans.push((slack_start, slack_end));
        }
    }

    let mut strings = Vec::new();
    let segment_count = parse_msmethod(&ms_bytes, &ms_extents, &mut spans, &mut strings)?;

    let mut accounted = vec![false; total_sectors];
    for &sec in fat_sectors
        .iter()
        .chain(&dir_sectors)
        .chain(&minifat_sectors)
        .chain(&mini_container_sectors)
        .chain(&ms_sectors)
    {
        let idx = sec as usize;
        if idx >= total_sectors || accounted[idx] {
            return Err(invalid(format!(
                "*.stg sector {sec} allocated more than once or out of bounds"
            )));
        }
        accounted[idx] = true;
    }

    let mut unallocated_sectors = Vec::new();
    for (idx, &used) in accounted.iter().enumerate() {
        if used {
            continue;
        }
        if fat[idx] != FREE_SECTOR {
            let entry = fat[idx];
            if entry == FAT_SECTOR || entry == DIFAT_SECTOR {
                return Err(invalid(format!(
                    "*.stg unreferenced FAT/DIFAT sector {idx}"
                )));
            }
            return Err(invalid(format!(
                "*.stg orphan allocated sector {idx} (FAT=0x{entry:08x})"
            )));
        }
        let start = (idx + 1) * SECTOR_SIZE;
        let end = start + SECTOR_SIZE;
        unallocated_sectors.push((start, end));
        spans.push((start, end));
    }

    spans.sort_unstable();
    let parsed = ParsedStg {
        file_len: data.len(),
        segment_count,
        root_mtime_span: root.mtime_span,
        strings,
        unallocated_sectors,
        spans,
    };
    parsed.verify_full_coverage()?;
    Ok(parsed)
}

fn should_mask_string(field: &StgStringField) -> bool {
    if field.masked || crate::document::contains_han(&field.text) {
        return true;
    }
    match field.role {
        StgStringRole::TuneFile => !KNOWN_TUNE_FILES.contains(&field.text.as_str()),
        StgStringRole::ReferenceOption
        | StgStringRole::CollisionGas
        | StgStringRole::InstrumentModel
        | StgStringRole::ChromatogramType => false,
    }
}

/// Selects every physical `(start, end)` byte range in a parsed `*.stg` file that should be masked:
/// - non-zero `Root Entry` modification timestamp (`mtime`, 8 bytes)
/// - custom/path/Han `TuneFile` strings in `MSMETHOD` (keeping Agilent standard vendor tune names)
/// - unallocated (`FREESECT`) OLE2 sectors (to remove stale data from Windows COM transactional saves)
#[must_use]
pub(crate) fn select_fields_to_mask(data: &[u8], doc: &ParsedStg) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if let Some(span) = doc.root_mtime_span {
        out.push(span);
    }
    for s in &doc.strings {
        if should_mask_string(s) {
            for &(start, end) in &s.file_runs {
                if start < end {
                    out.push((start, end));
                }
            }
        }
    }
    for &(start, end) in &doc.unallocated_sectors {
        if data[start..end].iter().any(|&b| b != 0) {
            out.push((start, end));
        }
    }
    out.sort_unstable();
    out
}

/// Returns every byte of a `*.stg` file with all maskable string spans and unallocated sectors
/// zeroed out, for invariant measurement comparison (`written::measure::masshunter_stg`).
pub(crate) fn measured_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let doc = parse_stg(data)?;
    let mut out = data.to_vec();
    for (start, end) in select_fields_to_mask(data, &doc) {
        out[start..end].fill(0);
    }
    Ok(out)
}

/// What each `MSMETHOD` string is, for the cleaner (`written::Kind`): one it masks, or a vendor constant the parser
/// found in its closed table, such as a standard tune file, a collision gas or a model, in UTF-16.
#[must_use]
pub(crate) fn classify_strings(doc: &ParsedStg) -> Vec<Kept> {
    doc.strings
        .iter()
        .map(|s| Kept {
            field: format!("{:?}", s.role),
            pieces: s.file_runs.iter().copied().filter(|(a, b)| a < b).collect(),
            encoding: Encoding::Utf16Le,
            xml: false,
            kind: if should_mask_string(s) {
                Kind::Masked
            } else {
                Kind::Constant
            },
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn push_vt_bstr(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&VT_BSTR.to_le_bytes());
        let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        buf.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
    }

    fn push_default_variant(buf: &mut Vec<u8>, section: &str, slot: usize, tune_file: &str) {
        match slot_spec(section, slot).unwrap() {
            SlotSpec::Empty => buf.extend_from_slice(&VT_EMPTY.to_le_bytes()),
            SlotSpec::I2(lo, _) => {
                buf.extend_from_slice(&VT_I2.to_le_bytes());
                buf.extend_from_slice(&lo.to_le_bytes());
            }
            SlotSpec::I4(lo, _) => {
                buf.extend_from_slice(&VT_I4.to_le_bytes());
                buf.extend_from_slice(&lo.to_le_bytes());
            }
            SlotSpec::R8 => {
                buf.extend_from_slice(&VT_R8.to_le_bytes());
                buf.extend_from_slice(&(slot as f64).to_le_bytes());
            }
            SlotSpec::Bool => {
                buf.extend_from_slice(&VT_BOOL.to_le_bytes());
                buf.extend_from_slice(&(-1i16).to_le_bytes());
            }
            SlotSpec::Bstr(role) => {
                let s = match role {
                    StgStringRole::TuneFile => tune_file,
                    StgStringRole::ReferenceOption => "None",
                    StgStringRole::CollisionGas => "N2",
                    StgStringRole::InstrumentModel => "G6530A",
                    StgStringRole::ChromatogramType => "TIC",
                };
                push_vt_bstr(buf, s);
            }
            SlotSpec::Array { spec, .. } => {
                buf.extend_from_slice(&(VT_ARRAY_FLAG | spec.elem.vt_base()).to_le_bytes());
                let total = match spec.shape {
                    ArrayShape::Dim1(n) => {
                        buf.extend_from_slice(&1u32.to_le_bytes());
                        buf.extend_from_slice(&(n as u32).to_le_bytes());
                        n
                    }
                    ArrayShape::Dim1Range(lo, _) => {
                        buf.extend_from_slice(&1u32.to_le_bytes());
                        buf.extend_from_slice(&(lo as u32).to_le_bytes());
                        lo
                    }
                    ArrayShape::Dim2 { rows_min, cols, .. } => {
                        let rows = rows_min.max(2);
                        buf.extend_from_slice(&2u32.to_le_bytes());
                        buf.extend_from_slice(&(rows as u32).to_le_bytes());
                        buf.extend_from_slice(&(cols as u32).to_le_bytes());
                        rows * cols
                    }
                };
                match spec.elem {
                    ArrayElem::I2(lo, _) => {
                        for _ in 0..total {
                            buf.extend_from_slice(&lo.to_le_bytes());
                        }
                    }
                    ArrayElem::I4(lo, _) => {
                        for _ in 0..total {
                            buf.extend_from_slice(&lo.to_le_bytes());
                        }
                    }
                    ArrayElem::R8 => {
                        for k in 0..total {
                            buf.extend_from_slice(&((k + 1) as f64 * 10.0).to_le_bytes());
                        }
                    }
                }
            }
        }
    }

    fn build_msmethod(tune_file: &str) -> Vec<u8> {
        let mut ms = Vec::new();
        let hdr: [u32; 14] = [
            1,
            0,
            1,
            MSMETHOD_TABLE1_VARS,
            4,
            1,
            1,
            MSMETHOD_TABLE2_VARS,
            2004,
            11,
            30,
            14,
            20,
            0,
        ];
        for v in hdr {
            ms.extend_from_slice(&v.to_le_bytes());
        }
        ms.extend_from_slice(&MSMETHOD_TABLE1_VARS.to_le_bytes());
        ms.extend_from_slice(&1u32.to_le_bytes());
        ms.extend_from_slice(&0.0f64.to_le_bytes());
        for slot in 0..MSMETHOD_TABLE1_VARS as usize {
            push_default_variant(&mut ms, "t1", slot, tune_file);
        }
        ms.extend_from_slice(&MSMETHOD_TABLE2_VARS.to_le_bytes());
        ms.extend_from_slice(&1u32.to_le_bytes());
        ms.extend_from_slice(&0.0f64.to_le_bytes());
        for slot in 0..MSMETHOD_TABLE2_VARS as usize {
            push_default_variant(&mut ms, "t2", slot, tune_file);
        }
        for slot in 0..MSMETHOD_TAIL_VARS {
            push_default_variant(&mut ms, "tail", slot, tune_file);
        }
        assert!(ms.len() >= MINI_CUTOFF as usize);
        ms
    }

    struct TestDirSpec<'a> {
        name: &'a str,
        entry_type: u8,
        left: u32,
        right: u32,
        child: u32,
        clsid: [u8; 16],
        mtime: u64,
        start_sector: u32,
        size: u32,
    }

    fn write_dir_entry(buf: &mut [u8], spec: &TestDirSpec<'_>) {
        buf.fill(0);
        if spec.entry_type != ENTRY_EMPTY {
            let units: Vec<u16> = spec.name.encode_utf16().chain(std::iter::once(0)).collect();
            for (i, u) in units.iter().enumerate() {
                buf[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            buf[64..66].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
        }
        buf[66] = spec.entry_type;
        buf[67] = u8::from(spec.entry_type != ENTRY_EMPTY);
        buf[68..72].copy_from_slice(&spec.left.to_le_bytes());
        buf[72..76].copy_from_slice(&spec.right.to_le_bytes());
        buf[76..80].copy_from_slice(&spec.child.to_le_bytes());
        buf[80..96].copy_from_slice(&spec.clsid);
        buf[108..116].copy_from_slice(&spec.mtime.to_le_bytes());
        buf[116..120].copy_from_slice(&spec.start_sector.to_le_bytes());
        buf[120..124].copy_from_slice(&spec.size.to_le_bytes());
    }

    fn build_stg(tune_file: &str, free_sector_payload: Option<&[u8]>) -> Vec<u8> {
        let ms = build_msmethod(tune_file);
        let ms_secs = ms.len().div_ceil(SECTOR_SIZE);
        let free_secs = usize::from(free_sector_payload.is_some());
        let total_secs = 4 + ms_secs + free_secs;
        let mut out = vec![0u8; (total_secs + 1) * SECTOR_SIZE];

        out[0..8].copy_from_slice(&OLE_MAGIC);
        out[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
        out[26..28].copy_from_slice(&0x0003u16.to_le_bytes());
        out[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
        out[30..32].copy_from_slice(&9u16.to_le_bytes());
        out[32..34].copy_from_slice(&6u16.to_le_bytes());
        out[44..48].copy_from_slice(&1u32.to_le_bytes());
        out[48..52].copy_from_slice(&1u32.to_le_bytes());
        out[56..60].copy_from_slice(&MINI_CUTOFF.to_le_bytes());
        out[60..64].copy_from_slice(&2u32.to_le_bytes());
        out[64..68].copy_from_slice(&1u32.to_le_bytes());
        out[68..72].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        out[76..80].copy_from_slice(&0u32.to_le_bytes());
        for i in 1..109 {
            out[76 + i * 4..80 + i * 4].copy_from_slice(&FREE_SECTOR.to_le_bytes());
        }

        let fat_off = SECTOR_SIZE;
        let mut fat = [FREE_SECTOR; 128];
        fat[0] = FAT_SECTOR;
        fat[1] = END_OF_CHAIN;
        fat[2] = END_OF_CHAIN;
        fat[3] = END_OF_CHAIN;
        for i in 0..ms_secs {
            fat[4 + i] = if i + 1 == ms_secs {
                END_OF_CHAIN
            } else {
                (4 + i + 1) as u32
            };
        }
        for (i, v) in fat.iter().enumerate() {
            out[fat_off + i * 4..fat_off + (i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }

        let dir_off = 2 * SECTOR_SIZE;
        write_dir_entry(
            &mut out[dir_off..dir_off + 128],
            &TestDirSpec {
                name: "Root Entry",
                entry_type: ENTRY_ROOT,
                left: FREE_SECTOR,
                right: FREE_SECTOR,
                child: 1,
                clsid: ROOT_CLSID,
                mtime: 0x01DB_0000_0000_0000,
                start_sector: 3,
                size: 128,
            },
        );
        write_dir_entry(
            &mut out[dir_off + 128..dir_off + 256],
            &TestDirSpec {
                name: "\x01CompObj",
                entry_type: ENTRY_STREAM,
                left: FREE_SECTOR,
                right: 2,
                child: FREE_SECTOR,
                clsid: [0; 16],
                mtime: 0,
                start_sector: 0,
                size: COMP_OBJ_BYTES.len() as u32,
            },
        );
        write_dir_entry(
            &mut out[dir_off + 256..dir_off + 384],
            &TestDirSpec {
                name: "MSMETHOD",
                entry_type: ENTRY_STREAM,
                left: FREE_SECTOR,
                right: FREE_SECTOR,
                child: FREE_SECTOR,
                clsid: [0; 16],
                mtime: 0,
                start_sector: 4,
                size: ms.len() as u32,
            },
        );
        write_dir_entry(
            &mut out[dir_off + 384..dir_off + 512],
            &TestDirSpec {
                name: "",
                entry_type: ENTRY_EMPTY,
                left: FREE_SECTOR,
                right: FREE_SECTOR,
                child: FREE_SECTOR,
                clsid: [0; 16],
                mtime: 0,
                start_sector: 0,
                size: 0,
            },
        );

        let mf_off = 3 * SECTOR_SIZE;
        let mut mf = [FREE_SECTOR; 128];
        mf[0] = 1;
        mf[1] = END_OF_CHAIN;
        for (i, v) in mf.iter().enumerate() {
            out[mf_off + i * 4..mf_off + (i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }

        let mini_off = 4 * SECTOR_SIZE;
        out[mini_off..mini_off + COMP_OBJ_BYTES.len()].copy_from_slice(&COMP_OBJ_BYTES);

        let ms_off = 5 * SECTOR_SIZE;
        out[ms_off..ms_off + ms.len()].copy_from_slice(&ms);

        if let Some(payload) = free_sector_payload {
            let free_off = (5 + ms_secs) * SECTOR_SIZE;
            let n = payload.len().min(SECTOR_SIZE);
            out[free_off..free_off + n].copy_from_slice(&payload[..n]);
        }
        out
    }

    #[test]
    fn parses_standard_stg_and_selects_custom_tune_and_free_sectors() {
        let vendor = build_stg("TOFMassCalibration-3200mzRange.tun", None);
        let parsed = parse_stg(&vendor).unwrap();
        assert_eq!(parsed.segment_count(), 1);
        assert_eq!(parsed.string_texts().count(), 5);
        assert_eq!(
            select_fields_to_mask(&vendor, &parsed),
            [(2 * SECTOR_SIZE + 108, 2 * SECTOR_SIZE + 116)]
        );

        let mut zero_mtime = vendor.clone();
        zero_mtime[2 * SECTOR_SIZE + 108..2 * SECTOR_SIZE + 116].fill(0);
        let zero_parsed = parse_stg(&zero_mtime).unwrap();
        assert!(select_fields_to_mask(&zero_mtime, &zero_parsed).is_empty());

        let custom = build_stg(
            r"D:\MassHunter\Tune\李四.tun",
            Some(b"stale operator ZhangSan"),
        );
        let custom_parsed = parse_stg(&custom).unwrap();
        assert_eq!(select_fields_to_mask(&custom, &custom_parsed).len(), 3);
        assert!(!is_all_masked_utf16_bytes(b"XX"));
        assert!(is_all_masked_utf16_bytes(b"X\0X\0"));
    }

    #[test]
    fn refuses_non_zero_slack_and_all_unvalidated_ole_probes() {
        let base = build_stg("TOFMassCalibration-3200mzRange.tun", None);
        let dir_off = 2 * SECTOR_SIZE;
        let mf_off = 3 * SECTOR_SIZE;

        let mut bad_slack = base.clone();
        *bad_slack.last_mut().unwrap() = b'Z';
        assert!(parse_stg(&bad_slack).is_err());

        let mut bad_comp = base.clone();
        bad_comp[4 * SECTOR_SIZE + 40] ^= 1;
        assert!(parse_stg(&bad_comp).is_err());

        let mut bad_color = base.clone();
        bad_color[dir_off + 256 + 67] = b'W';
        assert!(parse_stg(&bad_color).is_err());

        let mut bad_left = base.clone();
        bad_left[dir_off + 256 + 68..dir_off + 256 + 72].copy_from_slice(b"Wang");
        assert!(parse_stg(&bad_left).is_err());

        let mut bad_mtime = base.clone();
        bad_mtime[dir_off + 108..dir_off + 116].copy_from_slice(b"WangWei!");
        assert!(parse_stg(&bad_mtime).is_err());

        let mut bad_fat_self = base.clone();
        bad_fat_self[SECTOR_SIZE..SECTOR_SIZE + 4].copy_from_slice(b"Wang");
        assert!(parse_stg(&bad_fat_self).is_err());

        let mut bad_minifat = base.clone();
        bad_minifat[dir_off + 120..dir_off + 124].copy_from_slice(&512u32.to_le_bytes());
        bad_minifat[mf_off + 8..mf_off + 12].copy_from_slice(b"Wang");
        assert!(parse_stg(&bad_minifat).is_err());

        let mut second_root = base.clone();
        write_dir_entry(
            &mut second_root[dir_off + 384..dir_off + 512],
            &TestDirSpec {
                name: "Root Entry",
                entry_type: ENTRY_ROOT,
                left: FREE_SECTOR,
                right: FREE_SECTOR,
                child: 1,
                clsid: ROOT_CLSID,
                mtime: 0x01DB_0000_0000_0000,
                start_sector: 3,
                size: 128,
            },
        );
        assert!(parse_stg(&second_root).is_err());

        let mut extra_mini_sec = build_stg("TOFMassCalibration-3200mzRange.tun", Some(b"WangWei!"));
        let extra_sec = ((extra_mini_sec.len() / SECTOR_SIZE) - 2) as u32;
        extra_mini_sec[SECTOR_SIZE + 3 * 4..SECTOR_SIZE + 4 * 4]
            .copy_from_slice(&extra_sec.to_le_bytes());
        extra_mini_sec
            [SECTOR_SIZE + (extra_sec as usize) * 4..SECTOR_SIZE + (extra_sec as usize + 1) * 4]
            .copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        assert!(parse_stg(&extra_mini_sec).is_err());
    }
}
