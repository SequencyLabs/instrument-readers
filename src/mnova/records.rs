//! The records of a MestReNova document that hold what a person typed, beyond its file table and parameter rows,
//! and the strings no record the reader knows explains.

use super::rich::{gbk, rich};
use super::{
    MnovaEmbedded, MnovaRow, NULL_STR, invalid, parse_embedded, parse_measurements, parse_rows,
};
use memchr::memmem;

use crate::binary::{latin_1, read_f64_be, read_u32_be, utf16, utf16_units};
use crate::error::Result;
use crate::written::pattern;

const HISTORY: &[u8] = b"\0\0\0\x0aMestReNova";
const SETTING: &[u8] = b"\0\0\0\x1c\0\0\0\x0c\0\0\0\0\0\0\0\0\xff\xff\xff\xff\0\0\0\x06";
const SHIFT: &[u8] = b"\x01\x08\0\0\0\x01\x02\x08\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x04";
const SETTING_BYTES: &[u8] = b"\0\0\0\x0c\0\0\0\0\0\0\0\0\xff\xff\xff\xff\0\0\0\x0c";
const FILENAME: &[u8] = b"\0\0\0\x10\0F\0i\0l\0e\0n\0a\0m\0e\0\0\0\x0a";
const RICH_WIDE: &[u8] = b"\0<\0!\0D\0O\0C\0T\0Y\0P\0E";
const RICH_NARROW: &[u8] = b"<!DOCTYPE";
const FIRST_DAY: u32 = 2_415_021;
const LAST_DAY: u32 = 2_488_070;
const TIME_SPECS: [u8; 5] = [0, 1, 2, 3, 0xFF];
const LEAST: f64 = 1e-12;
const MOST: f64 = 1e15;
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

/// What the reader knows of a document: its embedded files, its parameter rows, the strings its other records hold,
/// and where every record it reads sits, its measurements among them.
#[derive(Debug, Clone, PartialEq)]
pub struct MnovaDocument {
    pub embedded: Vec<MnovaEmbedded>,
    pub rows: Vec<MnovaRow>,
    pub fields: Vec<MnovaField>,
    pub placed: Vec<(usize, usize)>,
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
    let mut placed = parse_measurements(content);
    placed.extend(
        embedded
            .iter()
            .map(|e| (e.entry.0.saturating_sub(4), e.entry.1)),
    );
    placed.extend(rows.iter().map(|r| r.span));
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
        placed.push((at, host.1));
    }
    for (start, login, end) in history(content)? {
        fields.push(field(
            login,
            "login",
            utf_16(&content[login.0..login.1]),
            true,
        ));
        placed.push((start, end));
    }
    let doubles: Vec<usize> = doubles(content)
        .into_iter()
        .chain(memmem::find_iter(content, SETTING).map(|at| at + SETTING.len()))
        .collect();
    for at in memmem::find_iter(content, SHIFT) {
        let value = at + SHIFT.len();
        if read_f64_be(content, value).is_some_and(number) {
            placed.push((at, value + 8));
        }
    }
    for at in doubles {
        let value =
            read_f64_be(content, at).ok_or_else(|| invalid(format!("no double at byte {at}")))?;
        if number(value) {
            placed.push((at - 4, at + 8));
        }
    }
    placed.extend(numbers(content));
    for at in memmem::find_iter(content, FILENAME) {
        let value = qt_string(content, at + FILENAME.len(), true)?;
        fields.push(field(
            value,
            "file name",
            utf_16(&content[value.0..value.1]),
            true,
        ));
        placed.push((at, value.1));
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
            placed.push((at, span.1));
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
        placed.push((at, end));
    }
    Ok(MnovaDocument {
        embedded,
        rows,
        fields,
        placed,
    })
}

/// Where a string seems to sit outside every record `placed` covers, and its text: words in 8 bits, or UTF-16 text,
/// that holds a word. The reader cannot say what such a string is. Of two that overlap, the one that ends later: a
/// string's length can read as the start of one that ends inside it.
#[must_use]
pub fn unplaced(content: &[u8], placed: &[(usize, usize)]) -> Vec<(usize, usize, String)> {
    let mut found: Vec<(usize, usize, String)> = Vec::new();
    for (start, stop) in gaps(content.len(), placed) {
        let seen = &content[..stop.min(content.len())];
        for at in start..seen.len() {
            if !may_start_string(seen, at) {
                continue;
            }
            let Some(size) = read_u32_be(content, at) else {
                continue;
            };
            let end = at + 4 + size as usize;
            if size < 2 || end > stop || found.last().is_some_and(|f| end <= f.1) {
                continue;
            }
            let text = &content[at + 4..end.min(content.len())];
            let Some(decoded) = words(text).or_else(|| utf_16_text(text)) else {
                continue;
            };
            if found.last().is_some_and(|f| at + 4 < f.1) {
                found.pop();
            }
            found.push((at + 4, end, decoded));
        }
    }
    found.retain(|(_, _, text)| has_word(text));
    found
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

/// Whether `value` is a double MestReNova writes: zero, or of a size from `LEAST` to `MOST`. Read as such a double,
/// UTF-16 Han is far larger, so a string after a header that ends like a length, as `SHIFT`'s does, is not placed.
fn number(value: f64) -> bool {
    value == 0.0 || (LEAST < value.abs() && value.abs() < MOST)
}

/// Where each property's QVariant double starts: its key, a length and as many bytes of 8-bit letters or digits
/// each after a zero, such as `Maximum`, `f1` or `1`, then the QVariant type 6. Like a regular expression's matches, one does not start inside another.
fn doubles(content: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut consumed = 0;
    for end in memmem::find_iter(content, &[0, 0, 0, 6]) {
        let mut key = end;
        while key >= consumed + 6 && end - key < 128 {
            let [zero, letter] = [content[key - 2], content[key - 1]];
            if zero != 0 || !(letter.is_ascii_alphanumeric() || letter == b' ') {
                break;
            }
            key -= 2;
            let length = content[key - 1];
            if content[key - 4..key - 1] == [0, 0, 0] && (2..=128).contains(&length) {
                if usize::from(length) == end - key {
                    found.push(end + 4);
                }
                consumed = end + 4;
                break;
            }
        }
    }
    found
}

/// Where each record that holds a number as 8-bit text sits: a processing setting whose QVariant is a byte array
/// (type 12) rather than a double, and a property of a key of 8-bit letters and digits, both after their lengths,
/// whose length is the record's own after its first four bytes. Read as UTF-16, two digits are a character of Han
/// Extension A, so such a record is placed rather than left to read as Chinese.
fn numbers(content: &[u8]) -> Vec<(usize, usize)> {
    let value = |at: usize| {
        let size = read_u32_be(content, at)? as usize;
        let text = content.get(at + 4..(at + 4).checked_add(size)?)?;
        (text.iter().any(u8::is_ascii_digit)
            && text.iter().all(|b| b"0123456789+-.,eE[] ".contains(b)))
        .then_some(at + 4 + size)
    };
    let mut found: Vec<(usize, usize)> = memmem::find_iter(content, SETTING_BYTES)
        .filter_map(|at| value(at + SETTING_BYTES.len()).map(|end| (at, end)))
        .collect();
    for at in memchr::memchr_iter(0, content) {
        let (Some(total), Some(key)) = (read_u32_be(content, at), read_u32_be(content, at + 4))
        else {
            continue;
        };
        let key = key as usize;
        if !(1..=64).contains(&key)
            || !content
                .get(at + 8..at + 8 + key)
                .is_some_and(|k| k.iter().all(u8::is_ascii_alphanumeric))
        {
            continue;
        }
        if let Some(end) = value(at + 8 + key)
            && end == at + 4 + total as usize
        {
            found.push((at, end));
        }
    }
    found
}

/// The stretches of `size` bytes that none of `spans` covers.
fn gaps(size: usize, spans: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut sorted = spans.to_vec();
    sorted.sort_unstable();
    let mut found = Vec::new();
    let mut at = 0;
    for (start, end) in sorted {
        if start > at {
            found.push((at, start));
        }
        at = at.max(end);
    }
    if at < size {
        found.push((at, size));
    }
    found
}

/// Whether a string's length may start at `at`: a zero high byte, a length under 2^28, then 8-bit or UTF-16 text,
/// or a CJK character's high byte.
fn may_start_string(seen: &[u8], at: usize) -> bool {
    let Some(&[0, high, _, _, first]) = seen.get(at..at + 5) else {
        return false;
    };
    let printable = |b: u8| matches!(b, b'\t' | b'\n' | b'\r' | 0x20..=0x7E);
    high <= 0x0F
        && (first == 0 && seen.get(at + 5).is_some_and(|&b| printable(b))
            || printable(first)
            || (0x81..=0xFE).contains(&first)
            || matches!(first, 0x30 | 0x4E..=0x9F | 0xFF))
}

/// `text` when it is ASCII words: a word of a letter and letters or digits, then more of them after separators, and
/// perhaps a closing bracket; or a Windows path.
fn words(text: &[u8]) -> Option<String> {
    let path = matches!(text, [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic());
    if path {
        return text
            .is_ascii()
            .then(|| String::from_utf8_lossy(text).into_owned());
    }
    let [first, second, ..] = text else {
        return None;
    };
    if !first.is_ascii_alphabetic() || !second.is_ascii_alphanumeric() {
        return None;
    }
    let mut runs = text
        .chunk_by(|a, b| a.is_ascii_alphanumeric() == b.is_ascii_alphanumeric())
        .skip(1);
    while let Some(separator) = runs.next() {
        if !separator.iter().all(|b| b" _.,:;()|/\\-".contains(b)) {
            return None;
        }
        if runs.next().is_none() && separator != b")" {
            return None;
        }
    }
    Some(String::from_utf8_lossy(text).into_owned())
}

/// `text` when it is UTF-16 of the characters a person types (`is_text`).
fn utf_16_text(text: &[u8]) -> Option<String> {
    let (units, tail) = text.as_chunks::<2>();
    if !tail.is_empty()
        || units.is_empty()
        || !units
            .iter()
            .all(|&u| text_unit(u16::from_be_bytes(u).into()))
    {
        return None;
    }
    utf16(text, u16::from_be_bytes)
}

/// Whether `text` holds a word: three Latin letters, or two Han characters.
fn has_word(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars
        .windows(3)
        .any(|w| w.iter().all(char::is_ascii_alphabetic))
        || chars.windows(2).any(|w| w.iter().all(|&c| is_han(c)))
}

/// Whether `text` is the characters a person types: printable ASCII and Latin-1, Greek, punctuation, and CJK.
fn is_text(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| text_unit(c.into()))
}

fn text_unit(c: u32) -> bool {
    matches!(c, 9 | 10 | 13 | 0x20..=0x7e | 0xa0..=0xff | 0x370..=0x3ff | 0x2000..=0x206f
        | 0x3000..=0x303f | 0xff00..=0xffef)
        || char::from_u32(c).is_some_and(is_han)
}

/// Whether `c` is of the Unicode Han script. This crate is mirrored on its own, so it reads the script from Unicode
/// rather than from sequency-chinese.
fn is_han(c: char) -> bool {
    pattern!(regex::Regex, r"^\p{Han}$").is_match(c.encode_utf8(&mut [0; 4]))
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

    /// Every Han character is text, Extension A's among them, since text is the only Chinese check a document's
    /// strings get: a number read as UTF-16 that looks like Han holds its document rather than let Han through.
    #[test]
    fn every_han_character_is_text() {
        for typed in ["\u{6837}\u{54c1}\u{3683}", "\u{738b}\u{4dae}"] {
            let units: Vec<u8> = typed.encode_utf16().flat_map(u16::to_be_bytes).collect();
            assert_eq!(utf_16_text(&units).as_deref(), Some(typed));
        }
    }

    /// Numbers MestReNova writes as 8-bit text, after a key or as a byte-array setting, and doubles after a key of
    /// letters and digits or after the 25-byte header of a shift, sit inside records, so none reads as UTF-16 Han,
    /// while a property of the same shape whose value is words is still unplaced. A key that is a word, such as
    /// `Maximum`, is left to the vocabulary of keys (`mnova_document`).
    #[test]
    fn numbers_in_8_bit_text_and_doubles_are_placed_rather_than_read_as_han() {
        let property = |key: &[u8], value: &[u8]| {
            [
                &((8 + key.len() + value.len()) as u32).to_be_bytes()[..],
                &qt_bytes(key),
                &qt_bytes(value),
            ]
            .concat()
        };
        let double = |key: &str, value: f64| {
            [qt(key), vec![0, 0, 0, 6], value.to_be_bytes().to_vec()].concat()
        };
        let records = [
            property(b"x", b"5241"),
            property(b"Scale", b"[-40599, 446739]"),
            [SETTING_BYTES, &qt_bytes(b"[-509.997, 5557.4]")].concat(),
            double("f1", 76.9),
            double("Maximum", 5.8e12),
            [SHIFT, &76.9f64.to_be_bytes()].concat(),
        ];
        for record in records {
            let doc = [&[0xAA; 8][..], &record, &[0xAA; 8]].concat();
            let d = document(&doc).unwrap();
            let found = unplaced(&doc, &d.placed);
            assert!(
                found.iter().all(|(_, _, text)| text == "Maximum"),
                "{found:?}"
            );
        }
        let name: Vec<u8> = "\u{738b}\u{4f1f}"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let after_shift = [&[0xAA; 8][..], SHIFT, &name, &[0; 4], &[0xAA; 8]].concat();
        let d = document(&after_shift).unwrap();
        assert_eq!(unplaced(&after_shift, &d.placed).len(), 1);
        let words = [&[0xAA; 8][..], &property(b"Note", b"zhangsan typed this")].concat();
        let d = document(&words).unwrap();
        assert!(
            unplaced(&words, &d.placed)
                .iter()
                .any(|(_, _, text)| text == "zhangsan typed this")
        );
    }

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
                ("text", "李四\u{fffd}", None),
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
        assert!(unplaced(&doc, &d.placed).is_empty());
    }

    #[test]
    fn a_double_starts_after_its_whole_key_and_matched_records_do_not_overlap() {
        let mut data = qt("Key");
        data.extend(6u32.to_be_bytes());
        let first = data.len();
        data.extend([0, b'K', 0, b'e', 0, b'y', 0, 0, 0, 6]);
        data.extend(qt("Longer key"));
        data.extend(6u32.to_be_bytes());
        assert_eq!(doubles(&data), [first, data.len()]);
        data[3] = 4;
        assert_eq!(doubles(&data), [data.len()]);
    }

    #[test]
    fn a_string_outside_every_record_is_unplaced() {
        let mut doc = vec![0xAA; 8];
        doc.extend(qt("zhangsan typed this"));
        doc.extend(qt_bytes(b"ab"));
        let found = unplaced(&doc, &[(0, 8)]);
        assert_eq!(found, [(12, 12 + 38, "zhangsan typed this".to_owned())]);
    }
}
