//! The strings a reader reads and the cleaner ships as written, and the check that none of them names a person the
//! cleaner knows or holds Chinese.
//!
//! A reader masks the fields a person types by their role and keeps the rest, such as a vendor's string, a module's
//! name or a log line. A kept string ships unmasked, so a name or Chinese typed into one would ship with it, wherever
//! the cleaner's scan of unlocated bytes (`UNLOCATED`) does not run. Each reader gives the strings it keeps
//! (`written::kept`), and the cleaner refuses a file one of whose kept strings, as it ships, holds a name it knows
//! (`KEPT_NAME`) or Chinese no translation replaces (`KEPT_CHINESE`). It refuses rather than masks: a kept field is
//! one its reader decided to keep, so the reader is wrong about it and has to say what the field is.
//!
//! A reader that reads every byte of a file says what each string is (`Kind`): one it masks, a number, or a vendor's
//! constant it found in a closed table. The cleaner scans no other byte of such a file for a name (`UNLOCATED`), so it
//! refuses one whose string is none of those (`UNTYPED`), or one it says it masks that ships unmasked.
use super::{Error, UNMASKED, Words, pattern};
use std::collections::HashMap;

/// A name the cleaner knows sits in a string its reader keeps as written.
pub const KEPT_NAME: &str = "a name it knows sits in a string its reader keeps as written";
/// Chinese sits in a string its reader keeps as written, outside every text field the cleaner translates.
pub const KEPT_CHINESE: &str =
    "Chinese sits in a string its reader keeps as written, which the cleaner does not translate";
/// A reader that reads every byte of a file keeps a string it does not say is a number or a vendor's constant.
pub const UNTYPED: &str = "a string its reader reads every byte of is no number or vendor constant it knows, and is not masked";

/// What a reader says a string it reads is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text it keeps without saying what it is, which only a reader that does not read every byte may give.
    Text,
    /// A number it parsed, such as a date or a count.
    Number,
    /// A vendor's constant it found in a closed table, such as a model or a unit.
    Constant,
    /// A field it masks.
    Masked,
}

/// How a kept string's bytes encode its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    /// GBK, as a Chinese Windows writes 8-bit text, with GB18030's four-byte forms.
    Gbk,
}

impl Encoding {
    /// The name of the word matcher for text in this encoding (`Cleaner`'s codecs).
    const fn codec(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16Le => "utf-16-le",
            Self::Utf16Be => "utf-16-be",
            Self::Gbk => "gbk",
        }
    }
}

/// A string a reader reads and keeps as written: what field it is, by the names the format's software gives its
/// fields and never by text of the lab's, the byte ranges of the file it sits in, in order (more than one where a
/// container splits it), and its encoding. `xml` says its text is XML's, so a character reference is read as the
/// character it writes. `kind` says what the reader found it to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub field: String,
    pub pieces: Vec<(usize, usize)>,
    pub encoding: Encoding,
    pub xml: bool,
    pub kind: Kind,
}

impl Kept {
    pub(crate) fn new(
        field: impl Into<String>,
        start: usize,
        end: usize,
        encoding: Encoding,
    ) -> Self {
        Self {
            field: field.into(),
            pieces: vec![(start, end)],
            encoding,
            xml: false,
            kind: Kind::Text,
        }
    }

    /// The string as a reader that found it to be `kind`.
    #[must_use]
    pub(crate) fn of(self, kind: Kind) -> Self {
        Self { kind, ..self }
    }
}

/// A kept string that may not ship: its field, and why (`KEPT_NAME` or `KEPT_CHINESE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unkept {
    pub field: String,
    pub cause: &'static str,
}

/// Why a string a reader keeps holds its file by its kind alone: `UNMASKED` when the reader typed it masked but the
/// cleaner ships a byte of it other than `X` or zero, and `UNTYPED` when `complete`, the reader reads every byte of
/// the file, yet left it untyped text, since then unknown text would ship unread.
pub fn untyped(kept: &Kept, out: &[u8], complete: bool) -> Option<&'static str> {
    let mut shipped = kept
        .pieces
        .iter()
        .flat_map(|&(a, b)| out.get(a..b).unwrap_or(b"?"));
    match kept.kind {
        Kind::Masked if !shipped.all(|c| matches!(c, b'X' | 0)) => Some(UNMASKED),
        Kind::Text if complete => Some(UNTYPED),
        _ => None,
    }
}

/// Each of `kept`, the strings a reader keeps in `data`, that holds, as `out`, the bytes the cleaner ships, gives it,
/// a name of `codecs` (`KEPT_NAME`) or a Chinese character (`KEPT_CHINESE`, `is_chinese`). A number or a constant
/// from a vendor's closed table is not looked in for a name, since a name that spells one, such as the carrier gas
/// He, is the vendor's there, but Chinese in one still refuses. A part of a string the cleaner masked is not
/// read, nor is Han inside one of `translated`, the byte ranges of `data` whose text the cleaner writes in English. A
/// name of digits alone is not looked for, as the scan of unlocated bytes does not (`UNLOCATED`).
pub fn unkept(
    codecs: &HashMap<&'static str, Words>,
    kept: &[Kept],
    data: &[u8],
    out: &[u8],
    translated: &[(usize, usize)],
) -> Result<Vec<Unkept>, Error> {
    let mut found = Vec::new();
    for k in kept {
        let mut shipped = Vec::new();
        let mut original = Vec::new();
        let mut at = Vec::new();
        for &(a, b) in &k.pieces {
            let (Some(s), Some(o)) = (out.get(a..b), data.get(a..b)) else {
                return Err(Error::Invalid(format!(
                    "a kept {} runs past its file",
                    k.field
                )));
            };
            shipped.extend_from_slice(s);
            original.extend_from_slice(o);
            at.extend(a..b);
        }
        let codec = k.encoding.codec();
        let words = codecs.get(codec).ok_or(Error::MissingEncoding(codec))?;
        let named = k.kind == Kind::Text
            && words
                .ranges(&shipped, &original, codec, false)
                .into_iter()
                .any(|(a, b)| {
                    a < b && !shipped[a..b].iter().all(|c| c.is_ascii_digit() || *c == 0)
                });
        let cause = if named {
            Some(KEPT_NAME)
        } else {
            let unmasked = |a: usize, b: usize| {
                shipped[a..b] == original[a..b]
                    && !translated.iter().any(|&(s, t)| s <= at[a] && at[b - 1] < t)
            };
            let chars = decode(&original, k.encoding);
            let han = chars
                .iter()
                .any(|&(c, a, b)| is_chinese(c) && unmasked(a, b))
                || k.xml && references(&chars).any(|(c, a, b)| is_chinese(c) && unmasked(a, b));
            han.then_some(KEPT_CHINESE)
        };
        if let Some(cause) = cause {
            found.push(Unkept {
                field: k.field.clone(),
                cause,
            });
        }
    }
    Ok(found)
}

/// Whether `c` is of the Unicode Han script. This crate is mirrored on its own, so it reads the script from Unicode
/// rather than from sequency-chinese.
pub(crate) fn is_han(c: char) -> bool {
    pattern!(regex::Regex, r"^\p{Han}$").is_match(c.encode_utf8(&mut [0; 4]))
}

/// Whether `c` is Chinese as sequency_chinese defines it: Han, or `FORMS`, the CJK symbols and punctuation block and
/// the halfwidth and fullwidth forms block. Rust's regex reads scripts but not blocks, so the two blocks are given by
/// their bounds, which are sequency_chinese's `FORMS`.
pub(crate) fn is_chinese(c: char) -> bool {
    pattern!(
        regex::Regex,
        r"^[\p{Han}\x{3000}-\x{303f}\x{ff00}-\x{ffef}]$"
    )
    .is_match(c.encode_utf8(&mut [0; 4]))
}

/// Each character `bytes` encode, with the byte range it sits at. A byte sequence that encodes no character is read
/// as U+FFFD, which is not Han.
fn decode(bytes: &[u8], encoding: Encoding) -> Vec<(char, usize, usize)> {
    let mut out = Vec::new();
    match encoding {
        Encoding::Utf8 => {
            let mut at = 0;
            for chunk in bytes.utf8_chunks() {
                for (i, c) in chunk.valid().char_indices() {
                    out.push((c, at + i, at + i + c.len_utf8()));
                }
                at += chunk.valid().len();
                if !chunk.invalid().is_empty() {
                    out.push((char::REPLACEMENT_CHARACTER, at, at + chunk.invalid().len()));
                    at += chunk.invalid().len();
                }
            }
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let unit = |i: usize| {
                let pair = [bytes[i], bytes[i + 1]];
                if encoding == Encoding::Utf16Le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            };
            let mut i = 0;
            while i + 1 < bytes.len() {
                let width = if (0xd800..0xdc00).contains(&unit(i)) && i + 3 < bytes.len() {
                    4
                } else {
                    2
                };
                let units = (i..i + width).step_by(2).map(unit);
                let c = char::decode_utf16(units)
                    .next()
                    .and_then(Result::ok)
                    .unwrap_or(char::REPLACEMENT_CHARACTER);
                out.push((c, i, i + width));
                i += width;
            }
        }
        Encoding::Gbk => {
            let mut i = 0;
            while i < bytes.len() {
                let width = match (bytes[i], bytes.get(i + 1)) {
                    (0x81..=0xfe, Some(0x30..=0x39)) if i + 3 < bytes.len() => 4,
                    (0x81..=0xfe, Some(_)) => 2,
                    _ => 1,
                };
                let c = encoding_rs::GB18030
                    .decode_without_bom_handling_and_without_replacement(&bytes[i..i + width])
                    .and_then(|s| s.chars().next())
                    .unwrap_or(char::REPLACEMENT_CHARACTER);
                out.push((c, i, i + width));
                i += width;
            }
        }
    }
    out
}

/// Each numeric character reference of `chars`, XML's text, such as `&#26679;` or `&#x6837;`, as the character it
/// writes and the byte range of the whole reference.
fn references(chars: &[(char, usize, usize)]) -> impl Iterator<Item = (char, usize, usize)> + '_ {
    chars
        .iter()
        .enumerate()
        .filter(|(i, (c, _, _))| *c == '&' && chars.get(i + 1).is_some_and(|n| n.0 == '#'))
        .filter_map(|(i, &(_, start, _))| {
            let end = chars[i..].iter().position(|n| n.0 == ';').map(|j| i + j)?;
            let digits: String = chars[i + 2..end].iter().map(|n| n.0).collect();
            let code = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => digits.parse().ok()?,
            };
            Some((char::from_u32(code)?, start, chars[end].2))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    type Encode = fn(&str) -> Vec<u8>;

    fn codecs(words: &[&str]) -> HashMap<&'static str, Words> {
        let encode: [(&'static str, Encode); 4] = [
            ("utf-8", |w| w.as_bytes().to_vec()),
            ("utf-16-le", |w| {
                w.encode_utf16().flat_map(u16::to_le_bytes).collect()
            }),
            ("utf-16-be", |w| {
                w.encode_utf16().flat_map(u16::to_be_bytes).collect()
            }),
            ("gbk", |w| encoding_rs::GBK.encode(w).0.into_owned()),
        ];
        encode
            .into_iter()
            .map(|(e, f)| {
                let patterns = words.iter().map(|w| (f(w), w.is_ascii())).collect();
                (e, Words::new(patterns))
            })
            .collect()
    }

    fn causes(words: &[&str], kept: &Kept, data: &[u8], out: &[u8]) -> Vec<&'static str> {
        unkept(&codecs(words), std::slice::from_ref(kept), data, out, &[])
            .unwrap()
            .into_iter()
            .map(|u| u.cause)
            .collect()
    }

    #[test]
    fn a_kept_string_with_a_name_or_han_in_any_encoding_is_found() {
        let utf16: Vec<u8> = "by Gao Peizhen"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let kept = Kept::new("log", 0, utf16.len(), Encoding::Utf16Le);
        assert_eq!(causes(&["Gao Peizhen"], &kept, &utf16, &utf16), [KEPT_NAME]);
        assert_eq!(causes(&["Li Si"], &kept, &utf16, &utf16), [] as [&str; 0]);
        let han: Vec<u8> = "样品".encode_utf16().flat_map(u16::to_be_bytes).collect();
        let kept = Kept::new("vendor", 0, han.len(), Encoding::Utf16Be);
        assert_eq!(causes(&["Li Si"], &kept, &han, &han), [KEPT_CHINESE]);
        let gbk = encoding_rs::GBK.encode("单位").0.into_owned();
        let kept = Kept::new("unit", 0, gbk.len(), Encoding::Gbk);
        assert_eq!(causes(&["Li Si"], &kept, &gbk, &gbk), [KEPT_CHINESE]);
    }

    #[test]
    fn a_masked_part_or_a_translated_span_is_not_read_and_a_reference_is() {
        let data = "operator 李四 ok".as_bytes();
        let mut out = data.to_vec();
        let at = data.len() - "李四 ok".len();
        out[at..at + 6].fill(b'X');
        let kept = Kept::new("line", 0, data.len(), Encoding::Utf8);
        assert_eq!(causes(&["李四"], &kept, data, &out), [] as [&str; 0]);
        assert_eq!(causes(&["Li Si"], &kept, data, data), [KEPT_CHINESE]);
        let found = unkept(&codecs(&["Li Si"]), &[kept], data, data, &[(at, at + 6)]).unwrap();
        assert!(found.is_empty());
        let xml = b"Sample &#26679;";
        let kept = Kept {
            xml: true,
            ..Kept::new("Name", 0, xml.len(), Encoding::Utf8)
        };
        assert_eq!(causes(&["Li Si"], &kept, xml, xml), [KEPT_CHINESE]);
        assert_eq!(
            causes(&["Li Si"], &Kept { xml: false, ..kept }, xml, xml),
            [] as [&str; 0]
        );
    }

    #[test]
    fn a_complete_reader_must_type_every_string_and_mask_each_it_types_masked() {
        let text = Kept::new("note", 0, 4, Encoding::Utf8);
        assert_eq!(untyped(&text, b"note", true), Some(UNTYPED));
        assert_eq!(untyped(&text, b"note", false), None);
        for kind in [Kind::Number, Kind::Constant] {
            assert_eq!(untyped(&text.clone().of(kind), b"note", true), None);
        }
        let masked = text.of(Kind::Masked);
        assert_eq!(untyped(&masked, b"XX\0X", true), None);
        assert_eq!(untyped(&masked, b"XXoX", true), Some(UNMASKED));
        assert_eq!(untyped(&masked, b"XX", false), Some(UNMASKED));
    }

    #[test]
    fn a_constant_is_not_read_for_a_name_but_is_for_chinese_and_full_width_forms() {
        let data = "He".as_bytes();
        let gas = Kept::new("@Gas", 0, data.len(), Encoding::Utf8).of(Kind::Constant);
        assert_eq!(causes(&["He"], &gas, data, data), [] as [&str; 0]);
        let mut text = gas.clone();
        text.kind = Kind::Text;
        assert_eq!(causes(&["He"], &text, data, data), [KEPT_NAME]);
        for chinese in ["氦", "Ｈｅ", "He。"] {
            let data = chinese.as_bytes();
            let gas = Kept::new("@Gas", 0, data.len(), Encoding::Utf8).of(Kind::Constant);
            assert_eq!(causes(&["Li Si"], &gas, data, data), [KEPT_CHINESE]);
        }
        assert!(!is_chinese('é') && !is_chinese('—'));
    }

    #[test]
    fn a_name_of_digits_alone_is_not_looked_for() {
        let data = b"Run 4821 of 9";
        let kept = Kept::new("count", 0, data.len(), Encoding::Utf8);
        assert_eq!(causes(&["4821"], &kept, data, data), [] as [&str; 0]);
    }
}
