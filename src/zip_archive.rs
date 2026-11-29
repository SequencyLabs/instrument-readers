//! Read OpenLab ZIP members and locate their payloads and checksum fields.

use std::borrow::Cow;
use std::io::Read;

use flate2::read::DeflateDecoder;

use crate::binary::{read_u16_le, read_u32_le};
use crate::error::{InstrumentError, Result};
use serde::{Deserialize, Serialize};

/// Four-byte local file header magic (`PK\x03\x04`) or empty archive magic (`PK\x05\x06`).
pub const ZIP_LOCAL_MAGIC: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
pub const ZIP_EOCD_MAGIC: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const ZIP_LFH_MAGIC: u32 = 0x0403_4B50;

/// The reader and cleaner read only stored and deflated members. As of November 29, 2026, the 13,341 OpenLab zips in
/// production held no others.
const METHOD_STORED: u16 = 0;
const METHOD_DEFLATED: u16 = 8;
const MAX_UNCOMPRESSED_BYTES: usize = 256 * 1024 * 1024;

/// Metadata for a single member inside a ZIP container (`.dx` or `.rx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZipEntryInfo {
    /// Archive-relative member path, such as `"Base/InjectionACAML"` or `"12af0742.CH"`.
    pub name: String,
    /// Compressed payload size in bytes.
    pub compressed_size: usize,
    /// Uncompressed payload size in bytes.
    pub uncompressed_size: usize,
    /// `true` when deflated (`method == 8`), `false` when stored (`method == 0`).
    pub is_compressed: bool,
}

#[derive(Debug, Clone)]
struct RawZipEntry {
    info: ZipEntryInfo,
    method: u16,
    crc32: u32,
    local_header_offset: usize,
    central_header_offset: usize,
    descriptor: bool,
    raw_name: std::ops::Range<usize>,
    next_header: usize,
}

pub(crate) struct Member<'name, 'data> {
    pub name: &'name str,
    pub data: Cow<'data, [u8]>,
    pub slot: std::ops::Range<usize>,
    pub method: u16,
    pub descriptor: bool,
    pub local_crc: usize,
    pub central_crc: usize,
}

/// Borrowed reader over an in-memory ZIP archive.
#[derive(Debug)]
pub struct ZipArchive<'a> {
    data: &'a [u8],
    entries: Vec<RawZipEntry>,
}

impl<'a> ZipArchive<'a> {
    /// Parses the End of Central Directory and Central Directory records of `data`.
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        let archive = rawzip::ZipArchive::from_slice(data)
            .map_err(|_| InstrumentError::InvalidZip("invalid End of Central Directory"))?;
        let offset = |n: u64| {
            usize::try_from(n)
                .map_err(|_| InstrumentError::InvalidZip("ZIP offset exceeds address space"))
        };
        let cd = offset(archive.directory_offset())?;
        let mut entries = Vec::new();
        for entry in archive.entries() {
            let header = entry
                .map_err(|_| InstrumentError::InvalidZip("invalid central directory record"))?;
            let flags = header.flags();
            if flags.is_encrypted()
                || flags.has_strong_encryption()
                || flags.is_masked()
                || flags.bits() & 32 != 0
            {
                return Err(InstrumentError::InvalidZip("encrypted ZIP member"));
            }
            let central_header_offset = offset(header.central_directory_offset())?;
            let bytes = header.file_path().as_bytes();
            let name = member_name(bytes, flags.is_utf8())?;
            let start = central_header_offset + 46;
            let method = header.compression_method().as_u16();
            entries.push(RawZipEntry {
                info: ZipEntryInfo {
                    name,
                    compressed_size: offset(header.compressed_size_hint())?,
                    uncompressed_size: offset(header.uncompressed_size_hint())?,
                    is_compressed: method != METHOD_STORED,
                },
                method,
                crc32: header.crc32(),
                local_header_offset: offset(header.local_header_offset())?,
                central_header_offset,
                descriptor: flags.has_data_descriptor(),
                raw_name: start..start + bytes.len(),
                next_header: cd,
            });
        }
        let mut ordered: Vec<_> = entries.iter_mut().collect();
        ordered.sort_unstable_by_key(|m| std::cmp::Reverse(m.local_header_offset));
        let mut next = cd;
        for m in ordered {
            m.next_header = next;
            next = m.local_header_offset;
        }
        Ok(Self { data, entries })
    }

    /// Iterates over public metadata for every entry in central-directory order.
    pub fn entries(&self) -> impl Iterator<Item = &ZipEntryInfo> {
        self.entries.iter().map(|e| &e.info)
    }

    /// Collects owned [`ZipEntryInfo`] records for every entry in the archive.
    #[must_use]
    pub fn entry_infos(&self) -> Vec<ZipEntryInfo> {
        self.entries.iter().map(|e| e.info.clone()).collect()
    }

    /// Reads an entry by exact name, returning `Ok(None)` when no entry has that name.
    pub fn read_by_name(&self, target: &str) -> Result<Option<Cow<'a, [u8]>>> {
        let Some(entry) = self.entries.iter().find(|e| e.info.name == target) else {
            return Ok(None);
        };
        self.extract_entry(entry).map(Some)
    }

    /// Reads an entry by case-insensitive name match.
    pub fn read_by_name_ignore_ascii_case(&self, target: &str) -> Result<Option<Cow<'a, [u8]>>> {
        let Some(entry) = self
            .entries
            .iter()
            .find(|e| e.info.name.eq_ignore_ascii_case(target))
        else {
            return Ok(None);
        };
        self.extract_entry(entry).map(Some)
    }

    fn payload_range(&self, entry: &RawZipEntry) -> Result<std::ops::Range<usize>> {
        let lfh = entry.local_header_offset;
        if lfh.checked_add(30).is_none_or(|end| end > self.data.len()) {
            return Err(InstrumentError::InvalidZip("truncated local file header"));
        }
        if read_u32_le(self.data, lfh) != Some(ZIP_LFH_MAGIC) {
            return Err(InstrumentError::InvalidZip(
                "invalid local file header signature",
            ));
        }

        let lfh_name_len = read_u16_le(self.data, lfh + 26).unwrap_or(0) as usize;
        let lfh_extra_len = read_u16_le(self.data, lfh + 28).unwrap_or(0) as usize;
        let payload_start = lfh
            .checked_add(30)
            .and_then(|n| n.checked_add(lfh_name_len))
            .and_then(|n| n.checked_add(lfh_extra_len))
            .ok_or(InstrumentError::InvalidZip("local header offset overflow"))?;
        let payload_end = payload_start
            .checked_add(entry.info.compressed_size)
            .filter(|&end| end <= entry.next_header && end <= self.data.len())
            .ok_or(InstrumentError::InvalidZip(
                "compressed payload exceeds archive bounds",
            ))?;
        if self.data.get(lfh + 30..lfh + 30 + lfh_name_len) != self.data.get(entry.raw_name.clone())
        {
            return Err(InstrumentError::InvalidZip(
                "local and central filenames disagree",
            ));
        }
        Ok(payload_start..payload_end)
    }

    pub(crate) fn members(&self) -> impl Iterator<Item = Result<Member<'_, 'a>>> {
        self.entries.iter().map(|entry| {
            let slot = self.payload_range(entry)?;
            Ok(Member {
                name: &entry.info.name,
                data: self.decode(entry, &self.data[slot.clone()])?,
                slot,
                method: entry.method,
                descriptor: entry.descriptor,
                local_crc: entry.local_header_offset + 14,
                central_crc: entry.central_header_offset + 16,
            })
        })
    }

    fn extract_entry(&self, entry: &RawZipEntry) -> Result<Cow<'a, [u8]>> {
        self.decode(entry, &self.data[self.payload_range(entry)?])
    }

    fn decode(&self, entry: &RawZipEntry, payload: &'a [u8]) -> Result<Cow<'a, [u8]>> {
        let size = entry.info.uncompressed_size;
        if size > MAX_UNCOMPRESSED_BYTES {
            return Err(InstrumentError::InvalidZip(
                "entry uncompressed size exceeds safety cap",
            ));
        }
        let out = if entry.method == METHOD_STORED {
            Cow::Borrowed(payload)
        } else {
            if entry.method != METHOD_DEFLATED {
                return Err(InstrumentError::InvalidZip(
                    "unsupported ZIP compression method",
                ));
            }
            let mut decoded = Vec::with_capacity(size.min(1024 * 1024));
            DeflateDecoder::new(payload)
                .take((size as u64).saturating_add(1))
                .read_to_end(&mut decoded)
                .map_err(|_| InstrumentError::InvalidZip("member decompression failed"))?;
            Cow::Owned(decoded)
        };
        if out.len() != size {
            return Err(InstrumentError::InvalidZip(
                "member length does not match header",
            ));
        }

        if crc32fast::hash(&out) != entry.crc32 {
            return Err(InstrumentError::InvalidZip("entry CRC-32 mismatch"));
        }
        Ok(out)
    }
}

/// ZIP names default to IBM code page 437 unless the UTF-8 flag is set.
fn member_name(bytes: &[u8], utf8: bool) -> Result<String> {
    let bytes = bytes.split(|&b| b == 0).next().unwrap_or_default();
    if utf8 || bytes.is_ascii() {
        return std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| InstrumentError::InvalidZip("invalid UTF-8 filename"));
    }
    const HIGH: [char; 128] = [
        'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ',
        'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú',
        'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡',
        '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟',
        '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘',
        '┌', '█', '▄', '▌', '▐', '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ',
        '∞', 'φ', 'ε', '∩', '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²',
        '■', '\u{a0}',
    ];
    Ok(bytes
        .iter()
        .map(|&b| {
            if b < 128 {
                char::from(b)
            } else {
                HIGH[usize::from(b) - 128]
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// A one-member archive whose deflated `text` declares `declared` bytes uncompressed.
    fn archive(text: &[u8], declared: u32) -> Vec<u8> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(text).unwrap();
        let payload = encoder.finish().unwrap();
        let name = b"a.xml";
        let fields = |out: &mut Vec<u8>| {
            out.extend(8u16.to_le_bytes());
            out.extend([0; 4]);
            out.extend(crc32fast::hash(text).to_le_bytes());
            out.extend((payload.len() as u32).to_le_bytes());
            out.extend(declared.to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
            out.extend(0u16.to_le_bytes());
        };
        let mut out = ZIP_LOCAL_MAGIC.to_vec();
        out.extend([20, 0, 0, 0]);
        fields(&mut out);
        out.extend(name);
        out.extend(&payload);
        let directory = out.len();
        out.extend([0x50, 0x4B, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
        fields(&mut out);
        out.extend([0; 14]);
        out.extend(name);
        let size = out.len() - directory;
        out.extend(ZIP_EOCD_MAGIC);
        out.extend([0, 0, 0, 0, 1, 0, 1, 0]);
        out.extend((size as u32).to_le_bytes());
        out.extend((directory as u32).to_le_bytes());
        out.extend([0, 0]);
        out
    }

    #[test]
    fn a_member_that_declares_more_than_the_cap_is_refused_before_it_inflates() {
        let fine = archive(b"<x/>", 4);
        let fine = ZipArchive::parse(&fine).unwrap();
        let member = fine.members().next().unwrap().unwrap();
        assert_eq!(member.data.as_ref(), b"<x/>");
        let huge = archive(b"<x/>", 300 << 20);
        let archive = ZipArchive::parse(&huge).unwrap();
        let refused = archive.members().next().unwrap().err().unwrap();
        assert_eq!(
            refused.to_string(),
            "invalid ZIP container: entry uncompressed size exceeds safety cap"
        );
    }
}
