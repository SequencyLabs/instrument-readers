//! Pure-Rust netCDF-3 (`CDF\x01` and `CDF\x02`) binary container parser.
//!
//! Walks classic 32-bit offset and 64-bit offset netCDF-3 files with zero unsafe code and zero C
//! dependencies: every header field, every variable's elements, and the bytes neither places (`Walk`).
//! [`crate::andi::document`] types what a walk reads.

use serde::{Deserialize, Serialize};

use crate::binary::{read_u32_be, read_u64_be};
use crate::error::{InstrumentError, Result};

const MAGIC_CDF1: &[u8; 4] = b"CDF\x01";
const MAGIC_CDF2: &[u8; 4] = b"CDF\x02";

const TAG_ABSENT: u32 = 0;
const TAG_DIMENSION: u32 = 10;
const TAG_VARIABLE: u32 = 11;
const TAG_ATTRIBUTE: u32 = 12;

const STREAMING_NUMRECS: u32 = 0xFFFF_FFFF;

/// NetCDF-3 binary format version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NetCdfVersion {
    /// Classic 32-bit offset format (`CDF\x01`).
    Classic,
    /// 64-bit offset format (`CDF\x02`).
    Offset64,
}

/// NetCDF-3 primitive data type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NcType {
    /// Signed 8-bit integer (`NC_BYTE = 1`).
    Byte,
    /// 8-bit character (`NC_CHAR = 2`).
    Char,
    /// Signed 16-bit big-endian integer (`NC_SHORT = 3`).
    Short,
    /// Signed 32-bit big-endian integer (`NC_INT = 4`).
    Int,
    /// 32-bit big-endian IEEE 754 float (`NC_FLOAT = 5`).
    Float,
    /// 64-bit big-endian IEEE 754 double (`NC_DOUBLE = 6`).
    Double,
}

impl NcType {
    fn from_code(code: u32) -> Result<Self> {
        match code {
            1 => Ok(Self::Byte),
            2 => Ok(Self::Char),
            3 => Ok(Self::Short),
            4 => Ok(Self::Int),
            5 => Ok(Self::Float),
            6 => Ok(Self::Double),
            other => Err(invalid(format!("unknown netCDF type code {other}"))),
        }
    }

    /// The type's code in a netCDF header.
    pub(crate) const fn code(self) -> u32 {
        match self {
            Self::Byte => 1,
            Self::Char => 2,
            Self::Short => 3,
            Self::Int => 4,
            Self::Float => 5,
            Self::Double => 6,
        }
    }

    pub(crate) const fn byte_size(self) -> usize {
        match self {
            Self::Byte | Self::Char => 1,
            Self::Short => 2,
            Self::Int | Self::Float => 4,
            Self::Double => 8,
        }
    }
}

fn round_up_4(n: usize) -> Result<usize> {
    let rem = n % 4;
    if rem == 0 {
        Ok(n)
    } else {
        n.checked_add(4 - rem)
            .ok_or_else(|| invalid("4-byte alignment overflow"))
    }
}

pub(crate) fn invalid(msg: impl Into<String>) -> InstrumentError {
    InstrumentError::InvalidAndi(msg.into())
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn require_at_least(&self, count: usize, min_elem_bytes: usize, label: &str) -> Result<()> {
        let min_bytes = count
            .checked_mul(min_elem_bytes)
            .ok_or_else(|| invalid(format!("{label} count overflow")))?;
        if min_bytes > self.remaining() {
            return Err(invalid(format!(
                "{label} declares {count} items, exceeding remaining {} bytes",
                self.remaining()
            )));
        }
        Ok(())
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| invalid("header cursor overflow"))?;
        let slice = self.data.get(self.pos..end).ok_or_else(|| {
            invalid(format!(
                "unexpected end of file at offset {} (needed {len} bytes)",
                self.pos
            ))
        })?;
        self.pos = end;
        Ok(slice)
    }

    fn read_u32(&mut self) -> Result<u32> {
        let val = read_u32_be(self.data, self.pos).ok_or_else(|| {
            invalid(format!(
                "unexpected end of file reading u32 at offset {}",
                self.pos
            ))
        })?;
        self.pos += 4;
        Ok(val)
    }

    fn read_u64(&mut self) -> Result<u64> {
        let val = read_u64_be(self.data, self.pos).ok_or_else(|| {
            invalid(format!(
                "unexpected end of file reading u64 at offset {}",
                self.pos
            ))
        })?;
        self.pos += 8;
        Ok(val)
    }
}

/// Why a walk of a netCDF file does not keep a run of its bytes. Each kind is bounded: a walk refuses a non-zero byte
/// between the header and a variable or between two variables, since no field and no kind accounts for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DropKind {
    /// The bytes netCDF alignment reserves to pad a name, a value or a variable to a 4-byte boundary, at most 3 per
    /// slot, whatever their values.
    Padding,
    /// Zero bytes between the header and the first variable, or between two variables, where a netCDF library aligns
    /// the next variable or reserves room for the header to grow. A non-zero byte there is something the header does
    /// not account for, so it fails the walk.
    Gap,
    /// Bytes after the last variable, all `0x1A`, that end at or before the next 128-byte boundary: the end-of-file
    /// filler DOS tools wrote to fill a file to whole 128-byte records.
    DosEofFiller,
    /// Any other bytes after the last variable the header declares.
    TrailingBytes,
    /// An attribute or a `CHAR` variable whose name is not in the format's vocabulary: the attribute's header entry, or
    /// the variable's header entry and data.
    Unlisted,
    /// A dimension no variable uses: its header entry. A writer does not write it.
    UnusedDimension,
}

/// A run of a file's bytes a walk does not keep, and what kind of run it is. It holds no byte of the file, so no name
/// the file gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedRun {
    pub start: usize,
    pub end: usize,
    pub kind: DropKind,
}

/// What a header field a walk reads is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderPart {
    /// The magic number, `CDF\x01` or `CDF\x02`.
    Magic,
    /// The bytes of a dimension, attribute or variable name.
    Name,
    /// A count, length, tag, type code, dimension id, size or offset.
    Structure,
}

/// An attribute as a walk reads it: its name, type, element count, and the exact bytes its elements fill.
#[derive(Debug, Clone)]
pub(crate) struct WalkedAttr<'a> {
    pub name: &'a [u8],
    pub nc_type: NcType,
    pub value: &'a [u8],
    pub at: usize,
    /// The attribute's whole header entry: its name, type, count, value and padding.
    pub span: (usize, usize),
}

/// A variable's header entry, as the walk reads it before it places the variable's data.
struct VarHead<'a> {
    name: &'a [u8],
    dim_ids: Vec<usize>,
    attrs: Vec<WalkedAttr<'a>>,
    nc_type: NcType,
    vsize: u32,
    begin: u64,
    /// Whether its first dimension is the record dimension.
    is_record: bool,
    /// Where the header entry lies.
    span: (usize, usize),
}

/// A variable as a walk reads it, with each record's bytes (one slice for a variable with no record dimension).
#[derive(Debug, Clone)]
pub(crate) struct WalkedVar<'a> {
    pub name: &'a [u8],
    pub dim_ids: Vec<usize>,
    pub attrs: Vec<WalkedAttr<'a>>,
    pub nc_type: NcType,
    pub vsize: u32,
    pub begin: u64,
    /// The variable's shape, its record count first when it has a record dimension.
    pub shape: Vec<usize>,
    /// The bytes of its elements, in order: one slice, or one per record.
    pub slices: Vec<&'a [u8]>,
    /// Where each slice starts in the file.
    pub at: Vec<usize>,
    /// The variable's whole header entry, its attributes included.
    pub head: (usize, usize),
    /// Each slice's bytes in the file, its padding included.
    pub extents: Vec<(usize, usize)>,
}

/// A netCDF-3 file walked from byte 0 to its end: every header field, every variable's elements, and the runs of
/// bytes neither places (`dropped`). The walk refuses a variable whose data starts inside the header, overlaps
/// another's, or whose declared size disagrees with its shape.
#[derive(Debug, Clone)]
pub(crate) struct Walk<'a> {
    pub version: NetCdfVersion,
    /// The record count as written, `None` when streaming (`0xFFFFFFFF`).
    pub declared_numrecs: Option<u32>,
    pub numrecs: usize,
    pub dims: Vec<(&'a [u8], Option<u32>)>,
    /// Each dimension's header entry: its name, padding and length.
    pub dim_spans: Vec<(usize, usize)>,
    pub globals: Vec<WalkedAttr<'a>>,
    pub vars: Vec<WalkedVar<'a>>,
    pub dropped: Vec<DroppedRun>,
    /// Every header field read, each `(start, end, part)`: all of the header but the attribute values, which
    /// `globals` and each variable's `attrs` place, and the padding, which `dropped` places.
    pub header: Vec<(usize, usize, HeaderPart)>,
    /// Where the header ends: the byte after the last variable's header entry.
    pub header_end: usize,
}

struct Walker<'a> {
    cursor: Cursor<'a>,
    dropped: Vec<DroppedRun>,
    header: Vec<(usize, usize, HeaderPart)>,
}

impl<'a> Walker<'a> {
    /// A big-endian `u32` of the header, a structure field.
    fn u32(&mut self) -> Result<u32> {
        let at = self.cursor.pos;
        let v = self.cursor.read_u32()?;
        self.header.push((at, at + 4, HeaderPart::Structure));
        Ok(v)
    }

    /// A big-endian `u64` of the header, a structure field.
    fn u64(&mut self) -> Result<u64> {
        let at = self.cursor.pos;
        let v = self.cursor.read_u64()?;
        self.header.push((at, at + 8, HeaderPart::Structure));
        Ok(v)
    }

    /// Drops `start..end`, alignment padding of at most 3 bytes, whatever its bytes.
    fn drop_padding(&mut self, start: usize, end: usize) {
        debug_assert!(end - start < 4, "alignment pads at most 3 bytes");
        if start < end {
            self.dropped.push(DroppedRun {
                start,
                end,
                kind: DropKind::Padding,
            });
        }
    }

    /// Drops `start..end` as `kind`, which must be zero bytes.
    fn drop_zeros(&mut self, start: usize, end: usize, kind: DropKind) -> Result<()> {
        if start < end {
            if let Some(at) = self.cursor.data[start..end].iter().position(|&b| b != 0) {
                return Err(invalid(format!(
                    "non-zero byte at {} where netCDF places {kind:?}",
                    start + at
                )));
            }
            self.dropped.push(DroppedRun { start, end, kind });
        }
        Ok(())
    }

    /// `len` bytes, then the padding to a 4-byte boundary, which it drops.
    fn padded(&mut self, len: usize) -> Result<(&'a [u8], usize)> {
        let at = self.cursor.pos;
        let full = self.cursor.read_bytes(round_up_4(len)?)?;
        self.drop_padding(at + len, at + full.len());
        Ok((&full[..len], at))
    }

    fn name(&mut self) -> Result<&'a [u8]> {
        let len = self.u32()? as usize;
        let (name, at) = self.padded(len)?;
        if !name.is_empty() {
            self.header.push((at, at + name.len(), HeaderPart::Name));
        }
        Ok(name)
    }

    fn list(&mut self, expected: u32, label: &str) -> Result<usize> {
        let tag = self.u32()?;
        let count = self.u32()? as usize;
        if tag == TAG_ABSENT {
            if count != 0 {
                return Err(invalid(format!("ABSENT {label} list has non-zero count")));
            }
            return Ok(0);
        }
        if tag != expected {
            return Err(invalid(format!("unexpected {label} list tag {tag}")));
        }
        Ok(count)
    }

    fn attrs(&mut self) -> Result<Vec<WalkedAttr<'a>>> {
        let count = self.list(TAG_ATTRIBUTE, "attribute")?;
        self.cursor.require_at_least(count, 12, "attribute list")?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let start = self.cursor.pos;
            let name = self.name()?;
            let nc_type = NcType::from_code(self.u32()?)?;
            let nelems = self.u32()? as usize;
            let len = nelems
                .checked_mul(nc_type.byte_size())
                .ok_or_else(|| invalid("attribute byte length overflow"))?;
            let (value, at) = self.padded(len)?;
            out.push(WalkedAttr {
                name,
                nc_type,
                value,
                at,
                span: (start, self.cursor.pos),
            });
        }
        Ok(out)
    }
}

impl<'a> Walk<'a> {
    /// Walks `data`, a classic or 64-bit offset netCDF-3 file.
    pub(crate) fn new(data: &'a [u8]) -> Result<Self> {
        let mut w = Walker {
            cursor: Cursor::new(data),
            dropped: Vec::new(),
            header: Vec::new(),
        };
        let magic = w.cursor.read_bytes(4)?;
        w.header.push((0, 4, HeaderPart::Magic));
        let version = if magic == MAGIC_CDF1 {
            NetCdfVersion::Classic
        } else if magic == MAGIC_CDF2 {
            NetCdfVersion::Offset64
        } else {
            return Err(invalid("missing CDF\\x01 or CDF\\x02 magic header"));
        };
        let raw_numrecs = w.u32()?;

        let count = w.list(TAG_DIMENSION, "dimension")?;
        w.cursor.require_at_least(count, 8, "dimension list")?;
        let mut dims = Vec::with_capacity(count);
        let mut dim_spans = Vec::with_capacity(count);
        for _ in 0..count {
            let start = w.cursor.pos;
            let name = w.name()?;
            let len = w.u32()?;
            if len == 0 && dims.iter().any(|(_, l): &(&[u8], Option<u32>)| l.is_none()) {
                return Err(invalid("multiple unlimited dimensions declared"));
            }
            dims.push((name, (len != 0).then_some(len)));
            dim_spans.push((start, w.cursor.pos));
        }
        let globals = w.attrs()?;

        let count = w.list(TAG_VARIABLE, "variable")?;
        w.cursor.require_at_least(count, 24, "variable list")?;
        let mut heads = Vec::with_capacity(count);
        for _ in 0..count {
            let head_start = w.cursor.pos;
            let name = w.name()?;
            let rank = w.u32()? as usize;
            w.cursor.require_at_least(rank, 4, "variable dim_ids")?;
            let mut dim_ids = Vec::with_capacity(rank);
            for pos in 0..rank {
                let id = w.u32()? as usize;
                let Some(&(_, len)) = dims.get(id) else {
                    return Err(invalid(format!(
                        "variable references out-of-range dimension id {id}"
                    )));
                };
                if pos > 0 && len.is_none() {
                    return Err(invalid(
                        "variable uses the unlimited dimension at a non-leading index",
                    ));
                }
                dim_ids.push(id);
            }
            let attrs = w.attrs()?;
            let nc_type = NcType::from_code(w.u32()?)?;
            let vsize = w.u32()?;
            let begin = match version {
                NetCdfVersion::Classic => u64::from(w.u32()?),
                NetCdfVersion::Offset64 => w.u64()?,
            };
            let is_record = dim_ids.first().is_some_and(|&id| dims[id].1.is_none());
            heads.push(VarHead {
                name,
                dim_ids,
                attrs,
                nc_type,
                vsize,
                begin,
                is_record,
                span: (head_start, w.cursor.pos),
            });
        }
        let header_end = w.cursor.pos;

        let fixed = |ids: &[usize]| -> Result<usize> {
            ids.iter().try_fold(1usize, |n, &id| {
                n.checked_mul(dims[id].1.unwrap_or(0) as usize)
                    .ok_or_else(|| invalid("dimension product overflow"))
            })
        };
        let declared_size = |bytes: usize| -> Result<u32> {
            let padded = round_up_4(bytes)?;
            Ok(u32::try_from(padded).unwrap_or(u32::MAX))
        };
        let mut recsize = 0usize;
        let mut first_record = None::<usize>;
        let mut sizes = Vec::with_capacity(heads.len());
        for VarHead {
            name,
            dim_ids,
            nc_type,
            vsize,
            begin,
            is_record,
            ..
        } in &heads
        {
            let inner = if *is_record {
                &dim_ids[1..]
            } else {
                &dim_ids[..]
            };
            let bytes = fixed(inner)?
                .checked_mul(nc_type.byte_size())
                .ok_or_else(|| invalid("variable byte length overflow"))?;
            if *vsize != declared_size(bytes)? {
                return Err(invalid(format!(
                    "variable '{}' declares vsize {vsize}, but its shape needs {bytes} bytes",
                    String::from_utf8_lossy(name)
                )));
            }
            let begin = usize::try_from(*begin)
                .map_err(|_| invalid("variable offset exceeds addressable range"))?;
            if begin < header_end {
                return Err(invalid(format!(
                    "variable '{}' begins at {begin}, inside the header ending at {header_end}",
                    String::from_utf8_lossy(name)
                )));
            }
            if *is_record {
                recsize = recsize
                    .checked_add(round_up_4(bytes)?)
                    .ok_or_else(|| invalid("record size overflow"))?;
                first_record = Some(first_record.map_or(begin, |b| b.min(begin)));
            }
            sizes.push((begin, bytes));
        }
        if first_record.is_none() && raw_numrecs != 0 {
            return Err(invalid(format!(
                "the record count is {raw_numrecs}, but no variable has a record dimension, so it must be 0"
            )));
        }
        let numrecs = match (raw_numrecs, first_record) {
            (STREAMING_NUMRECS, Some(start)) if recsize > 0 => {
                data.len().saturating_sub(start) / recsize
            }
            (STREAMING_NUMRECS, _) => 0,
            (n, _) => n as usize,
        };

        let record_vars = heads.iter().filter(|h| h.is_record).count();
        if record_vars == 1
            && let Some(&(_, bytes)) = heads
                .iter()
                .zip(&sizes)
                .find(|(h, _)| h.is_record)
                .map(|(_, s)| s)
            && !bytes.is_multiple_of(4)
        {
            return Err(invalid(
                "a lone record variable whose records are not a multiple of 4 bytes, which netCDF stores unpadded",
            ));
        }
        for (
            VarHead {
                name, is_record, ..
            },
            &(start, bytes),
        ) in heads.iter().zip(&sizes)
        {
            if !*is_record || numrecs == 0 {
                continue;
            }
            let end = (numrecs - 1)
                .checked_mul(recsize)
                .and_then(|n| n.checked_add(start))
                .and_then(|n| n.checked_add(bytes))
                .ok_or_else(|| invalid("record offset overflow"))?;
            if end > data.len() {
                return Err(invalid(format!(
                    "variable '{}' records end at {end}, past the file's {} bytes",
                    String::from_utf8_lossy(name),
                    data.len()
                )));
            }
        }
        let mut vars = Vec::with_capacity(heads.len());
        let mut placed: Vec<(usize, usize)> = vec![(0, header_end)];
        for (
            VarHead {
                name,
                dim_ids,
                attrs,
                nc_type,
                vsize,
                begin,
                is_record,
                span: head,
            },
            (start, bytes),
        ) in heads.into_iter().zip(sizes)
        {
            let shape: Vec<usize> = dim_ids
                .iter()
                .map(|&id| dims[id].1.map_or(numrecs, |l| l as usize))
                .collect();
            let records = if is_record { numrecs } else { 1 };
            let stride = if is_record { recsize } else { 0 };
            let padded = round_up_4(bytes)?;
            let mut slices = Vec::with_capacity(records);
            let mut at = Vec::with_capacity(records);
            let mut extents = Vec::with_capacity(records);
            for r in 0..records {
                let s = start
                    .checked_add(
                        r.checked_mul(stride)
                            .ok_or_else(|| invalid("record offset overflow"))?,
                    )
                    .ok_or_else(|| invalid("record offset overflow"))?;
                let end = s
                    .checked_add(padded)
                    .ok_or_else(|| invalid("variable end overflow"))?;
                let Some(slice) = data.get(s..s + bytes) else {
                    return Err(invalid(format!(
                        "variable '{}' data {s}..{} runs past the file's {} bytes",
                        String::from_utf8_lossy(name),
                        s + bytes,
                        data.len()
                    )));
                };
                let pad_end = end.min(data.len());
                w.drop_padding(s + bytes, pad_end);
                placed.push((s, pad_end));
                slices.push(slice);
                at.push(s);
                extents.push((s, pad_end));
            }
            vars.push(WalkedVar {
                name,
                dim_ids,
                attrs,
                nc_type,
                vsize,
                begin,
                shape,
                slices,
                at,
                head,
                extents,
            });
        }
        placed.sort_unstable();
        let mut cursor = 0;
        let mut gaps = Vec::new();
        for &(s, e) in &placed {
            if s < cursor {
                return Err(invalid(format!(
                    "variable data at {s} overlaps data or header ending at {cursor}"
                )));
            }
            gaps.push((cursor, s));
            cursor = e;
        }
        if cursor < data.len() {
            let tail = &data[cursor..];
            let boundary = (cursor / 128 + 1) * 128;
            let kind = if tail.iter().all(|&b| b == 0x1A) && data.len() <= boundary {
                DropKind::DosEofFiller
            } else {
                DropKind::TrailingBytes
            };
            w.dropped.push(DroppedRun {
                start: cursor,
                end: data.len(),
                kind,
            });
            placed.push((cursor, data.len()));
        }
        for (s, e) in gaps.into_iter().filter(|(s, e)| s < e) {
            w.drop_zeros(s, e, DropKind::Gap)?;
            placed.push((s, e));
        }
        if let Some(why) = crate::binary::coverage_gap(placed, data.len()) {
            return Err(invalid(why));
        }
        let mut dropped = w.dropped;
        dropped.sort_unstable_by_key(|d| (d.start, d.end));
        Ok(Self {
            version,
            declared_numrecs: (raw_numrecs != STREAMING_NUMRECS).then_some(raw_numrecs),
            numrecs,
            dims,
            dim_spans,
            globals,
            vars,
            dropped,
            header: w.header,
            header_end,
        })
    }

    /// The header that encodes what the walk read, by the grammar of the netCDF classic and 64-bit offset format
    /// specification (<https://docs.unidata.ucar.edu/netcdf-c/current/file_format_specifications.html>): the magic,
    /// `numrecs` as written, then the dimension, global attribute and variable lists, each a tag and a count, or two
    /// zero words when empty. A name is its byte length and its bytes; an attribute is its name, type code, count and
    /// values; a variable is its name, rank, dimension IDs, attributes, type code, `vsize` and `begin`, 4 bytes in a
    /// classic file and 8 in a 64-bit offset one. Each name and value is padded to 4 bytes with zeros.
    ///
    /// A file's bytes up to [`Walk::header_end`] equal this exactly when its header holds nothing the walk does not
    /// read: every padding byte zero, and every list tag the one its count calls for. The walk keeps every entry in
    /// order, a name written twice included.
    pub(crate) fn encode_header(&self) -> Vec<u8> {
        fn word(out: &mut Vec<u8>, v: u32) {
            out.extend_from_slice(&v.to_be_bytes());
        }
        fn count(out: &mut Vec<u8>, n: usize) {
            word(out, u32::try_from(n).unwrap_or(u32::MAX));
        }
        fn padded(out: &mut Vec<u8>, bytes: &[u8]) {
            out.extend_from_slice(bytes);
            out.resize(
                out.len() + (bytes.len().next_multiple_of(4) - bytes.len()),
                0,
            );
        }
        fn name(out: &mut Vec<u8>, name: &[u8]) {
            count(out, name.len());
            padded(out, name);
        }
        fn list(out: &mut Vec<u8>, tag: u32, n: usize) {
            word(out, if n == 0 { TAG_ABSENT } else { tag });
            count(out, n);
        }
        fn attrs(out: &mut Vec<u8>, attrs: &[WalkedAttr<'_>]) {
            list(out, TAG_ATTRIBUTE, attrs.len());
            for a in attrs {
                name(out, a.name);
                word(out, a.nc_type.code());
                count(out, a.value.len() / a.nc_type.byte_size());
                padded(out, a.value);
            }
        }
        let mut out = match self.version {
            NetCdfVersion::Classic => MAGIC_CDF1,
            NetCdfVersion::Offset64 => MAGIC_CDF2,
        }
        .to_vec();
        word(&mut out, self.declared_numrecs.unwrap_or(STREAMING_NUMRECS));
        list(&mut out, TAG_DIMENSION, self.dims.len());
        for (n, len) in &self.dims {
            name(&mut out, n);
            word(&mut out, len.unwrap_or(0));
        }
        attrs(&mut out, &self.globals);
        list(&mut out, TAG_VARIABLE, self.vars.len());
        for v in &self.vars {
            name(&mut out, v.name);
            count(&mut out, v.dim_ids.len());
            for &id in &v.dim_ids {
                count(&mut out, id);
            }
            attrs(&mut out, &v.attrs);
            word(&mut out, v.nc_type.code());
            word(&mut out, v.vsize);
            match self.version {
                NetCdfVersion::Classic => {
                    word(&mut out, u32::try_from(v.begin).unwrap_or(u32::MAX))
                }
                NetCdfVersion::Offset64 => out.extend_from_slice(&v.begin.to_be_bytes()),
            }
        }
        out
    }
}

crate::document::file_free::enum_file_free!(NetCdfVersion { Classic, Offset64 });
crate::document::file_free::enum_file_free!(NcType {
    Byte,
    Char,
    Short,
    Int,
    Float,
    Double
});
crate::document::file_free::enum_file_free!(DropKind {
    Padding,
    Gap,
    DosEofFiller,
    TrailingBytes,
    Unlisted,
    UnusedDimension
});
crate::document::file_free::struct_file_free!(DroppedRun { start, end, kind });
