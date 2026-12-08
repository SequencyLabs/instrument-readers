//! The records of a MestReNova document that hold what a person typed, beyond its file table and parameter rows.

use super::rich::{gbk, rich};
use super::{MnovaEmbedded, MnovaRow, NULL_STR, invalid, parse_embedded, parse_rows};
use memchr::memmem;

use crate::binary::{latin_1, read_u32_be, utf16, utf16_units};
use crate::error::Result;

const HISTORY: &[u8] = b"\0\0\0\x0aMestReNova";
const FILENAME: &[u8] = b"\0\0\0\x10\0F\0i\0l\0e\0n\0a\0m\0e\0\0\0\x0a";
const RICH_WIDE: &[u8] = b"\0<\0!\0D\0O\0C\0T\0Y\0P\0E";
const RICH_NARROW: &[u8] = b"<!DOCTYPE";
const FIRST_DAY: u32 = 2_415_021;
const LAST_DAY: u32 = 2_488_070;
const TIME_SPECS: [u8; 5] = [0, 1, 2, 3, 0xFF];
const LONGEST_PATH: usize = 2048;

/// Where a string sits that a record holds, what the record calls it, its text, and for a table's cell the text of
/// the cell before it in its row. A kind is `path`, `login`, `host` or `file name`, or of rich text `text` between
/// tags outside a table, `cell` in a table, or `attribute` for an attribute's value no style or layout gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MnovaField {
    pub start: usize,
    pub end: usize,
    pub kind: &'static str,
    pub text: String,
    pub label: Option<String>,
    pub wide: bool,
}

/// What the reader knows of a document: its embedded files, its parameter rows, and the strings its other records
/// hold.
#[derive(Debug, Clone, PartialEq)]
pub struct MnovaDocument {
    pub embedded: Vec<MnovaEmbedded>,
    pub rows: Vec<MnovaRow>,
    pub fields: Vec<MnovaField>,
}

/// The document's records:
///
/// - each history record's header: MestReNova's name, its build and version, the computer's system and name
///   (`host`), then per record its length and name, a UUID, the login that made it, and the time as a Julian day,
///   milliseconds and a time spec. MestReNova 6 writes the header once, at the document's start
/// - a double after a header of 25 bytes the reader knows no more of (`SHIFT`), a chemical shift in ppm on every
///   document seen, such as 76.9
/// - a property's key and a QVariant double, and a processing setting's double, whose bytes can read as 8-bit text
/// - a `Filename` property, as a string key and a QVariant string
/// - a path string, and the rich text of a note or a table, whose text between tags MestReNova shows: UTF-16, or
///   8-bit text in GBK
///
/// Fails on a record that does not parse, or a file table stream that does not inflate ([`InstrumentError::CorruptStream`](crate::InstrumentError::CorruptStream)).
pub fn document(content: &[u8]) -> Result<MnovaDocument> {
    let embedded = parse_embedded(content)?;
    let rows = parse_rows(content)?;
    let mut fields = Vec::new();
    for at in memmem::find_iter(content, HISTORY) {
        let system = qt_string(content, at + HISTORY.len() + 8, false)?;
        let host = qt_string(content, system.1, false)?;
        fields.push(field(
            host,
            "host",
            latin_1(&content[host.0..host.1]),
            false,
        ));
    }
    for (_, login, _) in history(content)? {
        fields.push(field(
            login,
            "login",
            utf_16(&content[login.0..login.1]),
            true,
        ));
    }
    for at in memmem::find_iter(content, FILENAME) {
        let value = qt_string(content, at + FILENAME.len(), true)?;
        fields.push(field(
            value,
            "file name",
            utf_16(&content[value.0..value.1]),
            true,
        ));
    }
    for at in memchr::memchr_iter(b':', content).filter_map(|i| i.checked_sub(7)) {
        let Some(&[0, letter, 0, b':', 0, slash]) = content.get(at + 4..at + 10) else {
            continue;
        };
        if !letter.is_ascii_alphabetic() || !matches!(slash, b'/' | b'\\') {
            continue;
        }
        let Ok(span) = qt_string(content, at, true) else {
            continue;
        };
        if span.1 - span.0 > LONGEST_PATH {
            continue;
        }
        let text = utf_16(&content[span.0..span.1]);
        if is_text(&text) {
            fields.push(field(span, "path", text, true));
        }
    }
    for mark in memchr::memchr_iter(b'!', content) {
        let wide = mark
            .checked_sub(3)
            .is_some_and(|i| content[i..].starts_with(RICH_WIDE));
        let Some(at) = mark.checked_sub(if wide { 7 } else { 5 }) else {
            continue;
        };
        if !wide && !content[at + 4..].starts_with(RICH_NARROW) {
            continue;
        }
        let (start, end) = qt_string(content, at, wide)?;
        let bytes = &content[start..end];
        let text: Vec<char> = if wide {
            utf16(bytes, u16::from_be_bytes)
                .ok_or_else(|| invalid(format!("the rich text at byte {at} is not UTF-16")))?
                .chars()
                .collect()
        } else {
            bytes.iter().map(|&b| char::from(b)).collect()
        };
        let width = if wide { 2 } else { 1 };
        let text_of = |chars: &mut dyn Iterator<Item = char>| -> String {
            if wide {
                chars.collect()
            } else {
                gbk(&chars.map(|c| c as u8).collect::<Vec<u8>>())
            }
        };
        for part in rich(&text) {
            fields.push(MnovaField {
                start: start + width * part.start,
                end: start + width * part.end,
                kind: part.kind,
                text: text_of(&mut text[part.start..part.end].iter().copied()),
                label: part.label.map(|l| text_of(&mut l.chars())),
                wide,
            });
        }
    }
    Ok(MnovaDocument {
        embedded,
        rows,
        fields,
    })
}

fn field(span: (usize, usize), kind: &'static str, text: String, wide: bool) -> MnovaField {
    MnovaField {
        start: span.0,
        end: span.1,
        kind,
        text,
        label: None,
        wide,
    }
}

/// Where the text of the Qt string at `at` sits: empty after its length when there is none. A wide string is
/// UTF-16, so its byte length is even.
fn qt_string(content: &[u8], at: usize, wide: bool) -> Result<(usize, usize)> {
    let size = read_u32_be(content, at)
        .ok_or_else(|| invalid(format!("the document ends before byte {}", at + 4)))?;
    if size == NULL_STR {
        return Ok((at + 4, at + 4));
    }
    let end = at + 4 + size as usize;
    if wide && size % 2 == 1 || end > content.len() {
        return Err(invalid(format!("no string at byte {at}")));
    }
    Ok((at + 4, end))
}

/// A history record's start, where its login sits, and where its time ends.
type HistoryRecord = (usize, (usize, usize), usize);

/// Each history record's start, where its login sits, and where its time ends: its length, its name in 8 bits, a
/// UUID, the login, and the time as a Julian day, milliseconds and a time spec.
fn history(content: &[u8]) -> Result<Vec<HistoryRecord>> {
    let mut found = Vec::new();
    for at in 0..content.len() {
        let Some(&[0, 0, 0, length, first]) = content.get(at + 4..at + 9) else {
            continue;
        };
        if !(3..=0x40).contains(&length) || !first.is_ascii_uppercase() {
            continue;
        }
        let name_end = at + 8 + usize::from(length);
        let name = &content[at + 8..name_end.min(content.len())];
        if !name[1..]
            .iter()
            .all(|&b| b.is_ascii_alphabetic() || matches!(b, b' ' | b'(' | b')'))
        {
            continue;
        }
        let Ok(login) = qt_string(content, name_end + 16, true) else {
            continue;
        };
        let (Some(day), Some(ms)) = (
            read_u32_be(content, login.1),
            read_u32_be(content, login.1 + 4),
        ) else {
            continue;
        };
        if login.1 - login.0 > 512 || !(FIRST_DAY..=LAST_DAY).contains(&day) || ms >= 86_400_000 {
            continue;
        }
        let spec = *content.get(login.1 + 8).ok_or_else(|| {
            invalid(format!(
                "the document ends inside the history record at byte {at}"
            ))
        })?;
        let text = utf16(&content[login.0..login.1], u16::from_be_bytes);
        if TIME_SPECS.contains(&spec) && text.is_some_and(|t| t.is_empty() || is_text(&t)) {
            found.push((at, login, login.1 + 9));
        }
    }
    Ok(found)
}

/// Whether `text` is the characters a person types: printable ASCII and Latin-1, Greek, punctuation, and CJK.
fn is_text(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| text_unit(c.into()))
}

/// Whether `c` is Chinese as sequency_chinese defines it: Han, or `FORMS`, the CJK symbols and punctuation block and
/// the halfwidth and fullwidth forms block. Rust's regex reads scripts but not blocks, so the two blocks are given by
/// their bounds, which are sequency_chinese's `FORMS` (db/test_english.py checks they match).
fn is_chinese(c: char) -> bool {
    crate::written::pattern!(
        regex::Regex,
        r"^[\p{Han}\x{3000}-\x{303f}\x{ff00}-\x{ffef}]$"
    )
    .is_match(c.encode_utf8(&mut [0; 4]))
}

fn text_unit(c: u32) -> bool {
    matches!(c, 9 | 10 | 13 | 0x20..=0x7e | 0xa0..=0xff | 0x370..=0x3ff | 0x2000..=0x206f)
        || char::from_u32(c).is_some_and(is_chinese)
}

/// UTF-16 big-endian, each unpaired surrogate as U+FFFD.
fn utf_16(bytes: &[u8]) -> String {
    char::decode_utf16(utf16_units(bytes, u16::from_be_bytes))
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qt(text: &str) -> Vec<u8> {
        let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        [&(units.len() as u32).to_be_bytes()[..], &units].concat()
    }

    fn qt_bytes(bytes: &[u8]) -> Vec<u8> {
        [&(bytes.len() as u32).to_be_bytes()[..], bytes].concat()
    }

    #[test]
    fn a_document_s_records_give_what_a_person_typed() {
        let mut doc = b"Mestrelab Research S.L.".to_vec();
        doc.extend(qt_bytes(b"MestReNova"));
        doc.extend([0, 0, 0x5a, 0xc7, 0, 0, 0, 14]);
        doc.extend(qt_bytes(b"Windows 10"));
        doc.extend(qt_bytes(b"DESKTOP-LI"));
        doc.extend(qt("Filename"));
        doc.extend(10u32.to_be_bytes());
        doc.extend(qt("C:/Users/li/T.mnova"));
        doc.extend(qt("<!DOCTYPE HTML><table><tr><td>Owner</td><td>li</td></tr></table><p style=\"x\" title=\"t\">note</p>"));
        let mut gbk_note = b"<!DOCTYPE HTML><p>".to_vec();
        gbk_note.extend([0xC0, 0xEE, 0xCB, 0xC4, 0x80]);
        gbk_note.extend(b"</p>");
        doc.extend(qt_bytes(&gbk_note));
        let d = document(&doc).unwrap();
        let got: Vec<(&str, &str, Option<&str>)> = d
            .fields
            .iter()
            .map(|f| (f.kind, f.text.as_str(), f.label.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("host", "DESKTOP-LI", None),
                ("file name", "C:/Users/li/T.mnova", None),
                ("path", "C:/Users/li/T.mnova", None),
                ("cell", "Owner", None),
                ("cell", "li", Some("Owner")),
                ("attribute", "t", None),
                ("text", "note", None),
                ("text", "\u{674e}\u{56db}\u{fffd}", None),
            ]
        );
        let path = &d.fields[2];
        assert_eq!(
            &doc[path.start..path.end],
            "C:/Users/li/T.mnova"
                .encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<_>>()
        );
    }
}
