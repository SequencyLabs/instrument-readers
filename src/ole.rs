pub(crate) mod cfb;

use std::borrow::Cow;

use crate::binary::decode_utf16le;
use crate::error::{Error, Kind, Result};
use crate::types::VendorFormat;
pub(crate) use cfb::Header;
use cfb::{
    DIR_ENTRY_LEN, DirEntry, HEADER_LEN, MAX_REG_SECTOR, MINI_SECTOR_LEN, MINI_SECTOR_SHIFT,
    NO_STREAM, ObjectKind, sector_offset, u32s,
};

pub(crate) const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAX_DEPTH: usize = 32;

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::Ole2, kind)
}

fn broken_chain(sector: u32) -> Error {
    bad(Kind::malformed(format!(
        "broken sector chain at sector {sector}"
    )))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamInfo {
    pub(crate) name: String,
    pub(crate) size: usize,
    pub(crate) extents: Vec<(usize, usize)>,
}

#[derive(Debug)]
pub(crate) struct CompoundFile<'a> {
    data: &'a [u8],
    streams: Vec<StreamInfo>,
}

impl<'a> CompoundFile<'a> {
    pub(crate) fn parse(data: &'a [u8]) -> Result<Self> {
        Ok(Self {
            data,
            streams: read_streams(&mut { data })?,
        })
    }

    #[must_use]
    pub(crate) fn streams(&self) -> &[StreamInfo] {
        &self.streams
    }

    #[must_use]
    pub(crate) fn stream(&self, path: &str) -> Option<Cow<'a, [u8]>> {
        let info = self.streams.iter().rfind(|s| s.name == path)?;
        Some(self.bytes(info))
    }

    #[must_use]
    pub(crate) fn bytes(&self, info: &StreamInfo) -> Cow<'a, [u8]> {
        let data = self.data;
        match info.extents.as_slice() {
            &[(start, end)] => Cow::Borrowed(&data[start..end]),
            many => Cow::Owned(
                many.iter()
                    .flat_map(|&(a, b)| &data[a..b])
                    .copied()
                    .collect(),
            ),
        }
    }
}

/// Random access to the bytes of a file.
///
/// Implement it to read large files from disk or from object storage.
/// `&[u8]` implements it.
pub trait ReadAt {
    /// Bytes that [`read_at`](Self::read_at) returns.
    type Bytes: AsRef<[u8]>;

    /// Returns the length of the file, in bytes.
    fn file_len(&self) -> usize;

    /// Returns `len` bytes from offset `start`.
    ///
    /// # Errors
    ///
    /// Returns an error when the range is not in the file or the read fails.
    fn read_at(&mut self, start: usize, len: usize) -> Result<Self::Bytes>;

    /// Tells the source which `(start, end)` ranges come next. The default does nothing.
    ///
    /// # Errors
    ///
    /// Returns an error when the source fails.
    fn prefetch(&mut self, _extents: &[(usize, usize)]) -> Result<()> {
        Ok(())
    }
}

impl<'a> ReadAt for &'a [u8] {
    type Bytes = &'a [u8];

    fn file_len(&self) -> usize {
        self.len()
    }

    fn read_at(&mut self, start: usize, len: usize) -> Result<&'a [u8]> {
        let data: &'a [u8] = self;
        start
            .checked_add(len)
            .and_then(|end| data.get(start..end))
            .ok_or_else(|| {
                bad(Kind::Truncated {
                    need: len,
                    have: data.len().saturating_sub(start),
                })
                .at(start)
            })
    }
}

pub(crate) fn read_stream<R: ReadAt>(src: &mut R, info: &StreamInfo) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(info.size);
    for &(start, end) in &info.extents {
        bytes.extend_from_slice(src.read_at(start, end - start)?.as_ref());
    }
    Ok(bytes)
}

#[must_use]
pub(crate) fn place(extents: &[(usize, usize)], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    for &(a, b) in extents {
        if offset >= end {
            break;
        }
        let span = b.saturating_sub(a);
        let lo = start.max(offset);
        let hi = end.min(offset + span);
        if lo < hi {
            out.push((a + (lo - offset), a + (hi - offset)));
        }
        offset += span;
    }
    out
}

struct Sectors<'r, R> {
    src: &'r mut R,
    size: usize,
}

impl<R: ReadAt> Sectors<'_, R> {
    fn offset(&self, sector: u32) -> Result<usize> {
        sector_offset(self.src.file_len(), self.size, sector).ok_or_else(|| broken_chain(sector))
    }

    fn offsets(&self, sectors: &[u32]) -> Result<Vec<usize>> {
        sectors.iter().map(|&s| self.offset(s)).collect()
    }

    fn read(&mut self, sector: u32) -> Result<R::Bytes> {
        let at = self.offset(sector)?;
        self.src.read_at(at, self.size)
    }

    fn read_table(&mut self, sectors: &[u32]) -> Result<Vec<u32>> {
        let mut table = Vec::with_capacity(sectors.len() * (self.size / 4));
        for &sec in sectors {
            table.extend(u32s(self.read(sec)?.as_ref()));
        }
        Ok(table)
    }

    fn prefetch(&mut self, sectors: impl IntoIterator<Item = u32>) -> Result<()> {
        let extents: Vec<_> = sectors
            .into_iter()
            .filter_map(|s| self.offset(s).ok())
            .map(|at| (at, at + self.size))
            .collect();
        self.src.prefetch(&extents)
    }
}

fn check_header(header: &Header, file_len: usize) -> Result<()> {
    if header.signature != OLE_MAGIC {
        return Err(bad(Kind::malformed("bad OLE2 header signature")).at(0));
    }
    if header.byte_order != 0xFFFE {
        return Err(bad(Kind::malformed(format!(
            "byte-order mark {:#06x}",
            header.byte_order
        )))
        .at(28));
    }
    if !matches!(header.sector_shift, 9 | 12) {
        return Err(bad(Kind::unsupported(format!(
            "sector shift {}",
            header.sector_shift
        )))
        .at(30));
    }
    if header.mini_sector_shift != MINI_SECTOR_SHIFT {
        return Err(bad(Kind::unsupported(format!(
            "mini-sector shift {}",
            header.mini_sector_shift
        )))
        .at(32));
    }
    let sector_size = header.sector_size();
    if file_len < sector_size {
        return Err(bad(Kind::Truncated {
            need: sector_size,
            have: file_len,
        })
        .at(0));
    }
    if header.fat_sector_count as usize > file_len / sector_size {
        return Err(bad(Kind::malformed(format!(
            "{} FAT sectors do not fit in {file_len} bytes",
            header.fat_sector_count
        )))
        .at(44));
    }
    Ok(())
}

struct Chains<'a> {
    table: &'a [u32],
    walked_by: Vec<usize>,
    walks: usize,
    budget: usize,
}

impl<'a> Chains<'a> {
    fn new(table: &'a [u32]) -> Self {
        Self {
            table,
            walked_by: vec![0; table.len()],
            walks: 0,
            budget: table.len(),
        }
    }

    fn prefix(&mut self, start: u32, needed: usize) -> Result<Vec<u32>> {
        self.walks += 1;
        let walk = self.walks;
        let mut sectors = Vec::new();
        let mut at = start;
        while at < MAX_REG_SECTOR && sectors.len() < needed {
            let by = self
                .walked_by
                .get_mut(at as usize)
                .filter(|by| **by != walk)
                .ok_or_else(|| broken_chain(at))?;
            *by = walk;
            self.budget = self.budget.checked_sub(1).ok_or_else(|| {
                bad(Kind::malformed(
                    "streams claim more sectors than their table holds",
                ))
            })?;
            sectors.push(at);
            at = self.table[at as usize];
        }
        Ok(sectors)
    }
}

fn follow(table: &[u32], start: u32) -> Result<Vec<u32>> {
    Chains::new(table).prefix(start, usize::MAX)
}

fn regular_sectors(ids: &[u32]) -> impl Iterator<Item = u32> + '_ {
    ids.iter().copied().filter(|&sec| sec < MAX_REG_SECTOR)
}

fn fat_sectors<R: ReadAt>(header: &Header, sectors: &mut Sectors<'_, R>) -> Result<Vec<u32>> {
    let wanted = header.fat_sector_count as usize;
    let max_sectors = sectors.src.file_len() / sectors.size;
    let mut out: Vec<u32> = regular_sectors(&header.difat).take(wanted).collect();
    let mut difat = header.first_difat_sector;
    let mut seen = 0usize;
    while difat < MAX_REG_SECTOR && seen < header.difat_sector_count as usize && out.len() < wanted
    {
        if seen > max_sectors {
            return Err(broken_chain(difat));
        }
        let block: Vec<u32> = u32s(sectors.read(difat)?.as_ref()).collect();
        let (next, ids) = block
            .split_last()
            .map_or((NO_STREAM, &[][..]), |(&n, ids)| (n, ids));
        out.extend(regular_sectors(ids).take(wanted - out.len()));
        difat = next;
        seen += 1;
    }
    Ok(out)
}

pub(crate) fn read_streams<R: ReadAt>(src: &mut R) -> Result<Vec<StreamInfo>> {
    let file_len = src.file_len();
    if file_len < HEADER_LEN {
        return Err(bad(Kind::Truncated {
            need: HEADER_LEN,
            have: file_len,
        }));
    }
    let header_bytes = src.read_at(0, HEADER_LEN)?;
    let header_bytes = header_bytes.as_ref();
    let header = Header::decode(header_bytes.first_chunk().ok_or_else(|| {
        bad(Kind::Truncated {
            need: HEADER_LEN,
            have: header_bytes.len(),
        })
    })?);
    check_header(&header, file_len)?;
    let sector_size = header.sector_size();
    let mut sectors = Sectors {
        src,
        size: sector_size,
    };

    let fat_sectors = fat_sectors(&header, &mut sectors)?;
    sectors.prefetch(
        fat_sectors
            .iter()
            .copied()
            .chain([header.first_dir_sector, header.first_minifat_sector]),
    )?;
    let fat = sectors.read_table(&fat_sectors)?;
    if fat.is_empty() {
        return Err(bad(Kind::missing("FAT")));
    }

    let dir_sectors = follow(&fat, header.first_dir_sector)?;
    if dir_sectors.is_empty() {
        return Err(bad(Kind::missing("directory")));
    }
    sectors.prefetch(dir_sectors.iter().copied())?;
    let mut entries = Vec::with_capacity(dir_sectors.len() * (sector_size / DIR_ENTRY_LEN));
    let mut sizes = Vec::with_capacity(entries.capacity());
    for &sec in &dir_sectors {
        for entry in DirEntry::decode_all(sectors.read(sec)?.as_ref()) {
            sizes.push(stream_len(&entry, header.sector_shift)?);
            entries.push(entry);
        }
    }
    let root = entries
        .first()
        .filter(|e| e.kind == ObjectKind::Root)
        .ok_or_else(|| bad(Kind::missing("root directory entry")))?;

    let (container_offsets, minifat) = if sizes[0] > 0 {
        let offsets = sectors.offsets(&follow(&fat, root.start_sector)?)?;
        let minifat_sectors = if header.first_minifat_sector < MAX_REG_SECTOR {
            follow(&fat, header.first_minifat_sector)?
        } else {
            Vec::new()
        };
        sectors.prefetch(minifat_sectors.iter().copied())?;
        let minifat = sectors.read_table(&minifat_sectors)?;
        (offsets, minifat)
    } else {
        (Vec::new(), Vec::new())
    };

    let mut tree = Tree {
        entries: &entries,
        sizes: &sizes,
        file_len,
        sector_size,
        mini_cutoff: header.mini_stream_cutoff as usize,
        fat: Chains::new(&fat),
        minifat: Chains::new(&minifat),
        container_offsets: &container_offsets,
    };
    let mut visited = vec![false; entries.len()];
    visited[0] = true;
    let streams = tree.streams(root.child, "", 0, &mut visited)?;

    Ok(streams)
}

fn stream_len(entry: &DirEntry, sector_shift: u16) -> Result<usize> {
    if sector_shift == 9 {
        Ok(entry.size_low() as usize)
    } else {
        usize::try_from(entry.size).map_err(|_| {
            bad(Kind::malformed(format!(
                "stream size {} overflows",
                entry.size
            )))
        })
    }
}

struct Tree<'a> {
    entries: &'a [DirEntry],
    sizes: &'a [usize],
    file_len: usize,
    sector_size: usize,
    mini_cutoff: usize,
    fat: Chains<'a>,
    minifat: Chains<'a>,
    container_offsets: &'a [usize],
}

impl Tree<'_> {
    fn streams(
        &mut self,
        first_child: u32,
        prefix: &str,
        depth: usize,
        visited: &mut [bool],
    ) -> Result<Vec<StreamInfo>> {
        if depth > MAX_DEPTH {
            return Err(bad(Kind::malformed(format!(
                "storages nest deeper than {MAX_DEPTH}"
            ))));
        }
        let mut out = Vec::new();
        for idx in self.siblings(first_child, visited)? {
            let entry = &self.entries[idx];
            let name = decode_utf16le(&entry.name[..usize::from(entry.name_len).min(64)]);
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            match entry.kind {
                ObjectKind::Stream => {
                    let size = self.sizes[idx];
                    out.push(StreamInfo {
                        extents: self.extents(size, entry.start_sector)?,
                        name: path,
                        size,
                    });
                }
                ObjectKind::Storage => {
                    out.extend(self.streams(entry.child, &path, depth + 1, visited)?);
                }
                ObjectKind::Unused | ObjectKind::Root | ObjectKind::Unknown(_) => {}
            }
        }
        Ok(out)
    }

    fn siblings(&self, root_id: u32, visited: &mut [bool]) -> Result<Vec<usize>> {
        let mut order = Vec::new();
        let mut stack = vec![(root_id, false)];
        while let Some((id, expanded)) = stack.pop() {
            if id == NO_STREAM {
                continue;
            }
            let idx = id as usize;
            let entry = self.entries.get(idx).ok_or_else(|| broken_chain(id))?;
            if expanded {
                order.push(idx);
                continue;
            }
            if std::mem::replace(&mut visited[idx], true) {
                return Err(broken_chain(id));
            }
            stack.extend([(entry.right, false), (id, true), (entry.left, false)]);
        }
        Ok(order)
    }

    fn extents(&mut self, size: usize, start: u32) -> Result<Vec<(usize, usize)>> {
        if size == 0 {
            return Ok(Vec::new());
        }
        if size >= self.mini_cutoff {
            let offsets = self
                .fat
                .prefix(start, size.div_ceil(self.sector_size))?
                .into_iter()
                .map(|s| {
                    sector_offset(self.file_len, self.sector_size, s).ok_or_else(|| broken_chain(s))
                })
                .collect::<Result<Vec<_>>>()?;
            return merge_runs(&offsets, self.sector_size, size, self.file_len);
        }
        let offsets = self
            .minifat
            .prefix(start, size.div_ceil(MINI_SECTOR_LEN))?
            .into_iter()
            .map(|m| {
                let at = (m as usize)
                    .checked_mul(MINI_SECTOR_LEN)
                    .ok_or_else(|| broken_chain(m))?;
                let base = self
                    .container_offsets
                    .get(at / self.sector_size)
                    .ok_or_else(|| broken_chain(m))?;
                Ok(base + at % self.sector_size)
            })
            .collect::<Result<Vec<_>>>()?;
        merge_runs(&offsets, MINI_SECTOR_LEN, size, self.file_len)
    }
}

fn merge_runs(
    offsets: &[usize],
    unit: usize,
    len: usize,
    file_len: usize,
) -> Result<Vec<(usize, usize)>> {
    let needed = len.div_ceil(unit);
    let offsets = offsets.get(..needed).ok_or_else(|| {
        bad(Kind::malformed(format!(
            "stream of {len} bytes has a chain of {} sectors",
            offsets.len()
        )))
    })?;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, &at) in offsets.iter().enumerate() {
        let end = at
            .checked_add(unit.min(len - i * unit))
            .filter(|&e| e <= file_len)
            .ok_or_else(|| {
                bad(Kind::malformed(format!(
                    "stream sector at {at} runs past the end of the file"
                )))
            })?;
        match runs.last_mut() {
            Some(last) if last.1 == at => last.1 = end,
            _ => runs.push((at, end)),
        }
    }
    Ok(runs)
}

#[cfg(test)]
mod tests {
    use super::cfb::HEADER_DIFAT_AT;
    use super::*;
    use crate::tests::common::{END_OF_CHAIN, FAT_SECT, FREE_SECT};

    fn header(sector_shift: u16, num_fat: u32, fat_ids: &[u32]) -> Vec<u8> {
        let mut h = vec![0xFF; HEADER_LEN];
        h[..8].copy_from_slice(&OLE_MAGIC);
        h[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
        h[30..32].copy_from_slice(&sector_shift.to_le_bytes());
        h[32..34].copy_from_slice(&MINI_SECTOR_SHIFT.to_le_bytes());
        h[44..48].copy_from_slice(&num_fat.to_le_bytes());
        h[56..60].copy_from_slice(&4096u32.to_le_bytes());
        h[72..76].copy_from_slice(&0u32.to_le_bytes());
        for (i, id) in fat_ids.iter().enumerate() {
            let at = HEADER_DIFAT_AT + i * 4;
            h[at..at + 4].copy_from_slice(&id.to_le_bytes());
        }
        h
    }

    #[test]
    fn check_header_rejects_bad_fields_in_order() {
        let err = |h: &[u8], len| {
            check_header(&Header::decode(h.first_chunk().unwrap()), len)
                .unwrap_err()
                .kind()
                .cloned()
        };
        let mut bad_magic = header(9, 0, &[]);
        bad_magic[0] = 0;
        assert_eq!(
            err(&bad_magic, 4096),
            Some(Kind::malformed("bad OLE2 header signature"))
        );
        assert!(matches!(
            err(&header(10, 0, &[]), 4096),
            Some(Kind::Unsupported(_))
        ));
        assert_eq!(
            err(&header(12, 0, &[]), 1024),
            Some(Kind::Truncated {
                need: 4096,
                have: 1024
            })
        );
        assert!(matches!(
            err(&header(9, 9, &[]), 4096),
            Some(Kind::Malformed(_))
        ));
    }

    #[test]
    fn merge_runs_joins_adjacent_units_and_trims_the_tail() {
        assert_eq!(
            merge_runs(&[512, 1024, 2048], 512, 1100, 4096).unwrap(),
            vec![(512, 1536), (2048, 2124)]
        );
        assert!(merge_runs(&[512], 512, 600, 4096).is_err());
    }

    #[test]
    fn storages_nest_at_most_max_depth_deep() {
        let nested = |storages: usize| {
            let dir_sectors = (storages + 1).div_ceil(4);
            let mut f = header(9, 1, &[0]);
            f[48..52].copy_from_slice(&1u32.to_le_bytes());
            f.resize(HEADER_LEN + (1 + dir_sectors) * 512, 0);
            let fat = (0..128u32).map(|s| match s {
                0 => FAT_SECT,
                s if (s as usize) < dir_sectors => s + 1,
                s if s as usize == dir_sectors => END_OF_CHAIN,
                _ => FREE_SECT,
            });
            f[512..1024].copy_from_slice(&fat.flat_map(u32::to_le_bytes).collect::<Vec<_>>());
            for e in 0..=storages {
                let at = 1024 + e * DIR_ENTRY_LEN;
                let child = if e < storages {
                    e as u32 + 1
                } else {
                    NO_STREAM
                };
                f[at..at + 2].copy_from_slice(b"A\0");
                f[at + 64] = 4;
                f[at + 66] = if e == 0 { 5 } else { 1 };
                f[at + 68..at + 80]
                    .copy_from_slice(&[NO_STREAM, NO_STREAM, child].map(u32::to_le_bytes).concat());
            }
            for e in storages + 1..dir_sectors * 4 {
                let at = 1024 + e * DIR_ENTRY_LEN;
                f[at + 68..at + 80].fill(0xFF);
            }
            CompoundFile::parse(&f).map(|ole| ole.streams().len())
        };
        assert_eq!(nested(MAX_DEPTH).unwrap(), 0);
        assert_eq!(
            nested(MAX_DEPTH + 1).unwrap_err().kind(),
            Some(&Kind::malformed("storages nest deeper than 32"))
        );
    }
}
