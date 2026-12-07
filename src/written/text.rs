//! A text file as UTF-8, decoded in the encoding its format declares (`Format::text_encoding`), never a guessed one.
use super::{Error, Format, GBK, UTF_8, WINDOWS_1252, binary};

/// A text file that is not valid in the encoding its format declares for it.
pub const UNDECODED: &str = "a text file is not valid in the encoding its format declares";
/// A text file of a format that declares no encoding for it.
pub const UNDECLARED: &str = "its format declares no encoding for a text file of it";

/// A text file decoded from another encoding and written as UTF-8, with where each of its bytes sat in the file.
pub struct Decoded {
    pub utf8: Vec<u8>,
    /// Where the file's bytes and the UTF-8's meet again after each character whose length differs in them, as (the
    /// UTF-8's offset, the file's offset), from (0, 0).
    steps: Vec<(usize, usize)>,
}

impl Decoded {
    /// The offset in the file of the byte at `at` in the UTF-8, or of the character it is part of.
    #[must_use]
    pub fn file_offset(&self, at: usize) -> usize {
        let i = self.steps.partition_point(|&(u, _)| u <= at);
        let (u, f) = self.steps[i.saturating_sub(1)];
        f + (at - u)
    }
}

/// `data`, the file at `path` of a `format` artifact, as UTF-8, or None when it is binary, or already UTF-8. Refused
/// when it is not valid in its declared encoding (`UNDECODED`), or its format declares none for it (`UNDECLARED`).
pub fn as_utf8(format: &Format, path: &str, data: &[u8]) -> Result<Option<Decoded>, Error> {
    if binary(data) || format.content(&path.to_lowercase()) == Some(super::BINARY) {
        return Ok(None);
    }
    let encoding = format
        .text_encoding(path)
        .ok_or(Error::Refused(UNDECLARED))?;
    if encoding == UTF_8 {
        return std::str::from_utf8(data)
            .map(|_| None)
            .map_err(|_| Error::Refused(UNDECODED));
    }
    if data.is_ascii() {
        return Ok(None);
    }
    let (codec, width): (_, fn(&[u8]) -> usize) = match encoding {
        WINDOWS_1252 => (encoding_rs::WINDOWS_1252, |_| 1),
        GBK => (encoding_rs::GBK, gbk_width),
        _ => return Err(Error::Refused(UNDECLARED)),
    };
    let mut utf8 = Vec::with_capacity(data.len() + data.len() / 2);
    let mut steps = vec![(0, 0)];
    let mut at = 0;
    while at < data.len() {
        let ascii = data[at..]
            .iter()
            .position(|b| !b.is_ascii())
            .unwrap_or(data.len() - at);
        utf8.extend_from_slice(&data[at..at + ascii]);
        at += ascii;
        if at == data.len() {
            break;
        }
        let end = at + width(&data[at..]);
        let char = data
            .get(at..end)
            .filter(|c| !(encoding == WINDOWS_1252 && UNDEFINED_1252.contains(&c[0])))
            .and_then(|c| codec.decode_without_bom_handling_and_without_replacement(c))
            .ok_or(Error::Refused(UNDECODED))?;
        utf8.extend_from_slice(char.as_bytes());
        at = end;
        steps.push((utf8.len(), at));
    }
    Ok(Some(Decoded { utf8, steps }))
}

/// The bytes Windows-1252 leaves undefined, as Python's `cp1252` codec does: WHATWG's decoder gives each a control
/// character, which no lab types.
const UNDEFINED_1252: [u8; 5] = [0x81, 0x8d, 0x8f, 0x90, 0x9d];

/// The length of the GBK character `data` starts with, a byte not ASCII: the euro sign alone, a pair, or four bytes
/// as GB 18030 writes those GBK lacks.
fn gbk_width(data: &[u8]) -> usize {
    match data {
        [0x80, ..] => 1,
        [_, b'0'..=b'9', ..] => 4,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::written::format_named;

    fn utf8(format: &str, path: &str, data: &[u8]) -> Result<Option<Decoded>, Error> {
        as_utf8(format_named(format)?, path, data)
    }

    #[test]
    fn a_declared_encoding_decodes_and_maps_each_offset_back() -> Result<(), Error> {
        let Some(d) = utf8(
            "waters",
            "a.raw/_extern.inf",
            b"Source Temp (\xa1\xe3C)\t120\r\n",
        )?
        else {
            panic!("GBK text decodes");
        };
        assert_eq!(d.utf8, "Source Temp (°C)\t120\r\n".as_bytes());
        assert_eq!(
            (d.file_offset(13), d.file_offset(15), d.file_offset(16)),
            (13, 15, 16)
        );
        let Some(d) = utf8("waters", "a.raw/_INLET.INF", b"Flow (\xb5L/min) at 40\xb0C")? else {
            panic!("Windows-1252 text decodes");
        };
        assert_eq!(d.utf8, "Flow (µL/min) at 40°C".as_bytes());
        assert_eq!(
            (d.file_offset(8), d.file_offset(9), d.file_offset(22)),
            (7, 8, 20)
        );
        Ok(())
    }

    #[test]
    fn a_file_invalid_in_its_encoding_or_with_none_is_refused() -> Result<(), Error> {
        for (format, path, data) in [
            ("waters", "a.raw/_inlet.inf", &b"a \x81 b"[..]),
            ("waters", "a.raw/_extern.inf", b"a \xff b"),
            ("waters", "a.raw/_extern.inf", b"ends inside a pair \xa1"),
            ("bruker", "1/acqus", b"##OWNER= \xb0"),
        ] {
            assert!(
                matches!(utf8(format, path, data), Err(Error::Refused(UNDECODED))),
                "{path}"
            );
        }
        assert!(matches!(
            utf8("waters", "a.raw/_other.txt", b"text"),
            Err(Error::Refused(UNDECLARED))
        ));
        assert!(utf8("waters", "a.raw/_extern.inf", b"ascii alone")?.is_none());
        assert!(utf8("bruker", "1/acqus", "##OWNER= 李四".as_bytes())?.is_none());
        Ok(())
    }
}
