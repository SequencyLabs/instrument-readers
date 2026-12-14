use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Kind, Result};
use crate::types::VendorFormat;

pub(crate) fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::AndiCdf, kind)
}

pub(crate) fn malformed(text: impl Into<Cow<'static, str>>) -> Error {
    bad(Kind::malformed(text))
}

fn overflow(what: &str) -> Error {
    malformed(format!("{what} overflows"))
}

const MAGIC_CDF1: &[u8; 4] = b"CDF\x01";
const MAGIC_CDF2: &[u8; 4] = b"CDF\x02";

const TAG_ABSENT: u32 = 0;
const TAG_DIMENSION: u32 = 10;
const TAG_VARIABLE: u32 = 11;
const TAG_ATTRIBUTE: u32 = 12;

const STREAMING_NUMRECS: u32 = 0xFFFF_FFFF;

pub(crate) const FILL_FLOAT: f32 = f32::from_bits(0x7cf0_0000);

pub(crate) const FILL_LIMIT: f64 = 9.9e36;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum NetCdfVersion {
    Classic,
    Offset64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum NcType {
    Byte = 1,
    Char,
    Short,
    Int,
    Float,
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
            other => Err(bad(Kind::unsupported(format!("netCDF type code {other}")))),
        }
    }

    pub(crate) const fn code(self) -> u32 {
        self as u32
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
    n.checked_next_multiple_of(4)
        .ok_or_else(|| overflow("4-byte alignment"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DropKind {
    Padding,
    Gap,
    DosEofFiller,
    TrailingBytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DroppedRun {
    pub start: usize,
    pub end: usize,
    pub kind: DropKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub(crate) const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct WalkedAttr<'a> {
    pub name: &'a [u8],
    pub nc_type: NcType,
    pub value: &'a [u8],
    pub at: usize,
    pub span: Span,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Record<'a> {
    pub bytes: &'a [u8],
}

#[derive(Debug, Clone)]
pub(crate) struct WalkedVar<'a> {
    pub name: &'a [u8],
    pub dim_ids: Vec<usize>,
    pub attrs: Vec<WalkedAttr<'a>>,
    pub nc_type: NcType,
    pub vsize: u32,
    pub begin: u64,
    pub shape: Vec<usize>,
    pub records: Vec<Record<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Dim<'a> {
    pub name: &'a [u8],
    pub length: Option<u32>,
}

#[derive(Debug, Clone)]
pub(crate) struct Walk<'a> {
    pub version: NetCdfVersion,
    pub declared_numrecs: Option<u32>,
    pub dims: Vec<Dim<'a>>,
    pub globals: Vec<WalkedAttr<'a>>,
    pub vars: Vec<WalkedVar<'a>>,
    pub dropped: Vec<DroppedRun>,
    pub header_end: usize,
}

struct Walker<'a> {
    data: &'a [u8],
    pos: usize,
    dropped: Vec<DroppedRun>,
}

impl<'a> Walker<'a> {
    const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn require_at_least(&self, count: usize, min_elem_bytes: usize, listing: &str) -> Result<()> {
        let min_bytes = count
            .checked_mul(min_elem_bytes)
            .ok_or_else(|| overflow(&format!("{listing} count")))?;
        if min_bytes > self.remaining() {
            return Err(malformed(format!(
                "{listing} declares {count} items, exceeding the remaining {} bytes",
                self.remaining()
            ))
            .at(self.pos));
        }
        Ok(())
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| overflow("header cursor"))?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| self.truncated(len))?;
        self.pos = end;
        Ok(slice)
    }

    fn truncated(&self, need: usize) -> Error {
        let have = self.remaining();
        bad(Kind::Truncated { need, have }).at(self.pos)
    }

    fn word<const N: usize>(&mut self) -> Result<[u8; N]> {
        let bytes = *self
            .data
            .get(self.pos..)
            .and_then(<[u8]>::first_chunk)
            .ok_or_else(|| self.truncated(N))?;
        self.pos += N;
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32> {
        self.word().map(u32::from_be_bytes)
    }

    fn u64(&mut self) -> Result<u64> {
        self.word().map(u64::from_be_bytes)
    }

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

    fn drop_gap(&mut self, Span { start, end }: Span) {
        self.dropped.push(DroppedRun {
            start,
            end,
            kind: DropKind::Gap,
        });
    }

    fn padded(&mut self, len: usize) -> Result<(&'a [u8], usize)> {
        let at = self.pos;
        let full = self.read_bytes(round_up_4(len)?)?;
        self.drop_padding(at + len, at + full.len());
        Ok((&full[..len], at))
    }

    fn name(&mut self) -> Result<&'a [u8]> {
        let len = self.u32()? as usize;
        let (name, _) = self.padded(len)?;
        Ok(name)
    }

    fn list(&mut self, expected: u32, listing: &str, min_item_bytes: usize) -> Result<usize> {
        let at = self.pos;
        let tag = self.u32()?;
        let count = self.u32()? as usize;
        if tag == TAG_ABSENT {
            if count != 0 {
                return Err(malformed(format!("ABSENT {listing} has non-zero count")).at(at));
            }
            return Ok(0);
        }
        if tag != expected {
            return Err(malformed(format!("unexpected {listing} tag {tag}")).at(at));
        }
        self.require_at_least(count, min_item_bytes, listing)?;
        Ok(count)
    }

    fn version(&mut self) -> Result<NetCdfVersion> {
        let magic = self.read_bytes(4)?;
        match magic {
            m if m == MAGIC_CDF1 => Ok(NetCdfVersion::Classic),
            m if m == MAGIC_CDF2 => Ok(NetCdfVersion::Offset64),
            _ => Err(malformed("missing CDF\\x01 or CDF\\x02 magic header")),
        }
    }

    fn dims(&mut self) -> Result<Vec<Dim<'a>>> {
        let count = self.list(TAG_DIMENSION, "dimension list", 8)?;
        let mut dims: Vec<Dim<'a>> = Vec::with_capacity(count);
        for _ in 0..count {
            let start = self.pos;
            let name = self.name()?;
            let len = self.u32()?;
            if len == 0 && dims.iter().any(|d| d.length.is_none()) {
                return Err(malformed("multiple unlimited dimensions declared").at(start));
            }
            dims.push(Dim {
                name,
                length: (len != 0).then_some(len),
            });
        }
        Ok(dims)
    }

    fn attrs(&mut self) -> Result<Vec<WalkedAttr<'a>>> {
        let count = self.list(TAG_ATTRIBUTE, "attribute list", 12)?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let start = self.pos;
            let name = self.name()?;
            let nc_type = NcType::from_code(self.u32()?)?;
            let nelems = self.u32()? as usize;
            let len = nelems
                .checked_mul(nc_type.byte_size())
                .ok_or_else(|| overflow("attribute byte length"))?;
            let (value, at) = self.padded(len)?;
            out.push(WalkedAttr {
                name,
                nc_type,
                value,
                at,
                span: Span::new(start, self.pos),
            });
        }
        Ok(out)
    }

    fn vars(&mut self, version: NetCdfVersion, dims: &[Dim<'_>]) -> Result<Vec<WalkedVar<'a>>> {
        let count = self.list(TAG_VARIABLE, "variable list", 24)?;
        let mut vars = Vec::with_capacity(count);
        for _ in 0..count {
            let name = self.name()?;
            let rank = self.u32()? as usize;
            self.require_at_least(rank, 4, "variable dim_ids")?;
            let mut dim_ids = Vec::with_capacity(rank);
            for pos in 0..rank {
                let id = self.u32()? as usize;
                let dim = dims.get(id).ok_or_else(|| {
                    malformed(format!(
                        "variable references out-of-range dimension id {id}"
                    ))
                })?;
                if pos > 0 && dim.length.is_none() {
                    return Err(malformed(
                        "variable uses the unlimited dimension at a non-leading index",
                    ));
                }
                dim_ids.push(id);
            }
            let attrs = self.attrs()?;
            let nc_type = NcType::from_code(self.u32()?)?;
            let vsize = self.u32()?;
            let begin = match version {
                NetCdfVersion::Classic => u64::from(self.u32()?),
                NetCdfVersion::Offset64 => self.u64()?,
            };
            vars.push(WalkedVar {
                name,
                dim_ids,
                attrs,
                nc_type,
                vsize,
                begin,
                shape: Vec::new(),
                records: Vec::new(),
            });
        }
        Ok(vars)
    }
}

fn lossy(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

struct Layout {
    is_record: bool,
    start: usize,
    bytes: usize,
}

fn layout(var: &WalkedVar<'_>, dims: &[Dim<'_>], header_end: usize) -> Result<Layout> {
    let is_record = var
        .dim_ids
        .first()
        .is_some_and(|&id| dims[id].length.is_none());
    let inner = &var.dim_ids[usize::from(is_record)..];
    let bytes = inner
        .iter()
        .try_fold(var.nc_type.byte_size(), |n, &id| {
            n.checked_mul(dims[id].length.unwrap_or(0) as usize)
        })
        .ok_or_else(|| overflow("variable byte length"))?;
    let declared = u32::try_from(round_up_4(bytes)?).unwrap_or(u32::MAX);
    if var.vsize != declared {
        return Err(malformed(format!(
            "variable '{}' declares vsize {}, but its shape needs {bytes} bytes",
            lossy(var.name),
            var.vsize
        )));
    }
    let start = usize::try_from(var.begin)
        .map_err(|_| malformed("variable offset exceeds addressable range"))?;
    if start < header_end {
        return Err(malformed(format!(
            "variable '{}' begins at {start}, inside the header ending at {header_end}",
            lossy(var.name)
        )));
    }
    Ok(Layout {
        is_record,
        start,
        bytes,
    })
}

fn record_count(raw_numrecs: u32, layouts: &[Layout], data_len: usize) -> Result<(usize, usize)> {
    let records = || layouts.iter().filter(|l| l.is_record);
    let recsize = records().try_fold(0usize, |size, l| {
        size.checked_add(round_up_4(l.bytes)?)
            .ok_or_else(|| overflow("record size"))
    })?;
    let first_record = records().map(|l| l.start).min();
    if first_record.is_none() && raw_numrecs != 0 {
        return Err(malformed(format!(
            "the record count is {raw_numrecs}, but no variable has a record dimension, so it must be 0"
        ))
        .at(4));
    }
    let numrecs = match (raw_numrecs, first_record) {
        (STREAMING_NUMRECS, Some(start)) if recsize > 0 => data_len.saturating_sub(start) / recsize,
        (STREAMING_NUMRECS, _) => 0,
        (n, _) => n as usize,
    };
    if let [lone] = records().collect::<Vec<_>>().as_slice()
        && !lone.bytes.is_multiple_of(4)
    {
        return Err(bad(Kind::unsupported(
            "a lone record variable whose records are not a multiple of 4 bytes, which netCDF stores unpadded",
        )));
    }
    Ok((numrecs, recsize))
}

impl<'a> Walk<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Result<Self> {
        let mut w = Walker {
            data,
            pos: 0,
            dropped: Vec::new(),
        };
        let version = w.version()?;
        let raw_numrecs = w.u32()?;
        let dims = w.dims()?;
        let globals = w.attrs()?;
        let mut vars = w.vars(version, &dims)?;
        let header_end = w.pos;

        let layouts = vars
            .iter()
            .map(|v| layout(v, &dims, header_end))
            .collect::<Result<Vec<_>>>()?;
        let (numrecs, recsize) = record_count(raw_numrecs, &layouts, data.len())?;
        if numrecs > 0 {
            for (var, l) in vars.iter().zip(&layouts).filter(|(_, l)| l.is_record) {
                let end = (numrecs - 1)
                    .checked_mul(recsize)
                    .and_then(|n| n.checked_add(l.start))
                    .and_then(|n| n.checked_add(l.bytes))
                    .ok_or_else(|| overflow("record offset"))?;
                if end > data.len() {
                    return Err(malformed(format!(
                        "variable '{}' records end at {end}, past the file's {} bytes",
                        lossy(var.name),
                        data.len()
                    )));
                }
            }
        }

        let mut placed = vec![Span::new(0, header_end)];
        for (var, l) in vars.iter_mut().zip(&layouts) {
            var.shape = var
                .dim_ids
                .iter()
                .map(|&id| dims[id].length.map_or(numrecs, |n| n as usize))
                .collect();
            let (count, stride) = if l.is_record {
                (numrecs, recsize)
            } else {
                (1, 0)
            };
            let padded = round_up_4(l.bytes)?;
            var.records = Vec::with_capacity(count);
            for r in 0..count {
                let s = r
                    .checked_mul(stride)
                    .and_then(|n| n.checked_add(l.start))
                    .ok_or_else(|| overflow("record offset"))?;
                let end = s
                    .checked_add(padded)
                    .ok_or_else(|| overflow("variable end"))?;
                let bytes = data.get(s..s + l.bytes).ok_or_else(|| {
                    malformed(format!(
                        "variable '{}' data {s}..{} runs past the file's {} bytes",
                        lossy(var.name),
                        s + l.bytes,
                        data.len()
                    ))
                })?;
                let extent = Span::new(s, end.min(data.len()));
                w.drop_padding(s + l.bytes, extent.end);
                placed.push(extent);
                var.records.push(Record { bytes });
            }
        }
        w.cover_rest(placed)?;
        let mut dropped = w.dropped;
        dropped.sort_unstable_by_key(|d| (d.start, d.end));
        Ok(Self {
            version,
            declared_numrecs: (raw_numrecs != STREAMING_NUMRECS).then_some(raw_numrecs),
            dims,
            globals,
            vars,
            dropped,
            header_end,
        })
    }
}

impl Walker<'_> {
    fn cover_rest(&mut self, mut placed: Vec<Span>) -> Result<()> {
        let data = self.data;
        placed.sort_unstable();
        let mut cursor = 0;
        let mut gaps = Vec::new();
        for &Span { start, end } in &placed {
            if start < cursor {
                return Err(malformed(format!(
                    "variable data overlaps data or header ending at {cursor}"
                ))
                .at(start));
            }
            if cursor < start {
                gaps.push(Span::new(cursor, start));
            }
            cursor = end;
        }
        if cursor < data.len() {
            let boundary = (cursor / 128 + 1) * 128;
            let kind = if data[cursor..].iter().all(|&b| b == 0x1A) && data.len() <= boundary {
                DropKind::DosEofFiller
            } else {
                DropKind::TrailingBytes
            };
            self.dropped.push(DroppedRun {
                start: cursor,
                end: data.len(),
                kind,
            });
            placed.push(Span::new(cursor, data.len()));
        }
        for gap in gaps {
            self.drop_gap(gap);
            placed.push(gap);
        }
        crate::span::coverage_gap(placed.iter().map(|s| (s.start, s.end)), data.len())
            .map_or(Ok(()), |gap| Err(gap.invalid(VendorFormat::AndiCdf)))
    }
}

impl Walk<'_> {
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
        for d in &self.dims {
            name(&mut out, d.name);
            word(&mut out, d.length.unwrap_or(0));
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
