use std::borrow::Cow;
use std::io::Read;

use flate2::read::DeflateDecoder;

use crate::binary::{read_u16_le, read_u32_le};
use crate::error::{Error, Kind, Result};
use crate::types::VendorFormat;

pub(crate) const ZIP_LOCAL_MAGIC: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
pub(crate) const ZIP_EOCD_MAGIC: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const ZIP_LFH_MAGIC: u32 = 0x0403_4B50;

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATED: u16 = 8;
const MAX_UNCOMPRESSED_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone)]
struct RawZipEntry {
    name: String,
    compressed_size: usize,
    uncompressed_size: usize,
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

#[derive(Debug)]
pub(crate) struct ZipArchive<'a> {
    data: &'a [u8],
    format: VendorFormat,
    entries: Vec<RawZipEntry>,
}

impl<'a> ZipArchive<'a> {
    pub(crate) fn parse(data: &'a [u8], format: VendorFormat) -> Result<Self> {
        let bad = |kind| Error::invalid(format, kind);
        let archive = rawzip::ZipArchive::from_slice(data)
            .map_err(|_| bad(Kind::missing("ZIP end of central directory")))?;
        let offset = |n: u64| {
            usize::try_from(n).map_err(|_| bad(Kind::malformed("ZIP offset exceeds address space")))
        };
        let cd = offset(archive.directory_offset())?;
        let mut entries = Vec::new();
        for entry in archive.entries() {
            let header =
                entry.map_err(|_| bad(Kind::malformed("invalid ZIP central directory record")))?;
            let flags = header.flags();
            if flags.is_encrypted()
                || flags.has_strong_encryption()
                || flags.is_masked()
                || flags.bits() & 32 != 0
            {
                return Err(bad(Kind::unsupported("encrypted ZIP member")));
            }
            let central_header_offset = offset(header.central_directory_offset())?;
            let bytes = header.file_path().as_bytes();
            let name = member_name(bytes, flags.is_utf8())
                .ok_or_else(|| bad(Kind::malformed("ZIP member name is not UTF-8")))?;
            let start = central_header_offset + 46;
            entries.push(RawZipEntry {
                name,
                compressed_size: offset(header.compressed_size_hint())?,
                uncompressed_size: offset(header.uncompressed_size_hint())?,
                method: header.compression_method().as_u16(),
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
        Ok(Self {
            data,
            format,
            entries,
        })
    }

    fn bad(&self, entry: &RawZipEntry, kind: Kind) -> Error {
        Error::invalid(self.format, kind).in_file(entry.name.clone())
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.name.as_str())
    }

    pub(crate) fn read(&self, pick: impl Fn(&str) -> bool) -> Result<Option<Cow<'a, [u8]>>> {
        self.read_each(pick)
            .next()
            .transpose()
            .map(|found| found.map(|(_, data)| data))
    }

    pub(crate) fn read_each(
        &self,
        pick: impl Fn(&str) -> bool,
    ) -> impl Iterator<Item = Result<(&str, Cow<'a, [u8]>)>> {
        self.entries
            .iter()
            .filter(move |e| pick(&e.name))
            .map(|entry| {
                let data = self.decode(entry, &self.data[self.payload_range(entry)?])?;
                Ok((entry.name.as_str(), data))
            })
    }

    fn payload_range(&self, entry: &RawZipEntry) -> Result<std::ops::Range<usize>> {
        let lfh = entry.local_header_offset;
        let bad = |kind: Kind| self.bad(entry, kind).at(lfh);
        if lfh.checked_add(30).is_none_or(|end| end > self.data.len()) {
            let have = self.data.len().saturating_sub(lfh);
            return Err(bad(Kind::Truncated { need: 30, have }));
        }
        if read_u32_le(self.data, lfh) != Some(ZIP_LFH_MAGIC) {
            return Err(bad(Kind::malformed("bad ZIP local header signature")));
        }

        let lfh_name_len = read_u16_le(self.data, lfh + 26).unwrap_or(0) as usize;
        let lfh_extra_len = read_u16_le(self.data, lfh + 28).unwrap_or(0) as usize;
        let payload_start = lfh
            .checked_add(30)
            .and_then(|n| n.checked_add(lfh_name_len))
            .and_then(|n| n.checked_add(lfh_extra_len))
            .ok_or_else(|| bad(Kind::malformed("ZIP local header overflows")))?;
        let payload_end = payload_start
            .checked_add(entry.compressed_size)
            .filter(|&end| end <= entry.next_header && end <= self.data.len())
            .ok_or_else(|| bad(Kind::malformed("ZIP member data runs past its slot")))?;
        if self.data.get(lfh + 30..lfh + 30 + lfh_name_len) != self.data.get(entry.raw_name.clone())
        {
            return Err(bad(Kind::malformed(
                "ZIP local and central directory names disagree",
            )));
        }
        Ok(payload_start..payload_end)
    }

    pub(crate) fn members(&self) -> impl Iterator<Item = Result<Member<'_, 'a>>> {
        self.entries.iter().map(|entry| {
            let slot = self.payload_range(entry)?;
            Ok(Member {
                name: &entry.name,
                data: self.decode(entry, &self.data[slot.clone()])?,
                slot,
                method: entry.method,
                descriptor: entry.descriptor,
                local_crc: entry.local_header_offset + 14,
                central_crc: entry.central_header_offset + 16,
            })
        })
    }

    fn decode(&self, entry: &RawZipEntry, payload: &'a [u8]) -> Result<Cow<'a, [u8]>> {
        let bad = |kind| self.bad(entry, kind);
        let size = entry.uncompressed_size;
        if size > MAX_UNCOMPRESSED_BYTES {
            return Err(bad(Kind::unsupported(format!(
                "ZIP member of {size} bytes, over the {MAX_UNCOMPRESSED_BYTES}-byte cap"
            ))));
        }
        let out = if entry.method == METHOD_STORED {
            Cow::Borrowed(payload)
        } else {
            if entry.method != METHOD_DEFLATED {
                return Err(bad(Kind::unsupported(format!(
                    "ZIP compression method {}",
                    entry.method
                ))));
            }
            let mut decoded = Vec::with_capacity(size.min(1024 * 1024));
            DeflateDecoder::new(payload)
                .take((size as u64).saturating_add(1))
                .read_to_end(&mut decoded)
                .map_err(|_| bad(Kind::malformed("ZIP member does not inflate")))?;
            Cow::Owned(decoded)
        };
        if out.len() != size {
            return Err(bad(Kind::malformed(format!(
                "ZIP member holds {} bytes, its header gives {size}",
                out.len()
            ))));
        }
        let crc = crc32fast::hash(&out);
        if crc != entry.crc32 {
            return Err(bad(Kind::malformed(format!(
                "ZIP member CRC-32 is {crc:08x}, its header gives {:08x}",
                entry.crc32
            ))));
        }
        Ok(out)
    }
}

fn member_name(bytes: &[u8], utf8: bool) -> Option<String> {
    let bytes = bytes.split(|&b| b == 0).next().unwrap_or_default();
    if utf8 || bytes.is_ascii() {
        return std::str::from_utf8(bytes).map(str::to_owned).ok();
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
    Some(
        bytes
            .iter()
            .map(|&b| {
                if b < 128 {
                    char::from(b)
                } else {
                    HIGH[usize::from(b) - 128]
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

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
        let fine = ZipArchive::parse(&fine, VendorFormat::OpenLabDx).unwrap();
        let member = fine.members().next().unwrap().unwrap();
        assert_eq!(member.data.as_ref(), b"<x/>");
        let huge = archive(b"<x/>", 300 << 20);
        let archive = ZipArchive::parse(&huge, VendorFormat::OpenLabDx).unwrap();
        let refused = archive.members().next().unwrap().err().unwrap();
        assert!(matches!(refused.kind(), Some(Kind::Unsupported(_))));
        assert!(
            refused
                .to_string()
                .starts_with("invalid OpenLab .dx data in a.xml: ")
        );
    }
}
