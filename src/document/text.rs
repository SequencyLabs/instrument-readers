use std::borrow::Cow;

use super::Region;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Ascii,
    Utf8,
    Utf16Le,
    Utf16Be,
    Gbk,
    Windows1252,
    Latin1,
    Bytes,
}

impl Encoding {
    #[must_use]
    pub fn decode(self, raw: &[u8]) -> Cow<'_, str> {
        let decoder = match self {
            Self::Ascii | Self::Utf8 => return String::from_utf8_lossy(raw),
            Self::Bytes => return Cow::Owned(hex(raw)),
            Self::Latin1 => return raw.iter().map(|&b| char::from(b)).collect(),
            Self::Utf16Le => encoding_rs::UTF_16LE,
            Self::Utf16Be => encoding_rs::UTF_16BE,
            Self::Gbk => encoding_rs::GBK,
            Self::Windows1252 => encoding_rs::WINDOWS_1252,
        };
        decoder.decode_without_bom_handling(raw).0
    }

    #[must_use]
    pub fn detect(raw: &[u8]) -> Self {
        if raw.is_ascii() {
            Self::Ascii
        } else if utf8_or_cut(raw) {
            Self::Utf8
        } else if gbk_pairs(raw)
            && encoding_rs::GBK
                .decode_without_bom_handling_and_without_replacement(raw)
                .is_some_and(|text| contains_han(&text) || gbk_symbol_row(raw))
        {
            Self::Gbk
        } else if raw
            .iter()
            .any(|b| matches!(b, 0x81 | 0x8D | 0x8F | 0x90 | 0x9D))
        {
            Self::Latin1
        } else {
            Self::Windows1252
        }
    }
}

#[must_use]
pub fn contains_han(text: &str) -> bool {
    crate::written::pattern!(regex::Regex, r"\p{Han}").is_match(text)
}

fn utf8_or_cut(raw: &[u8]) -> bool {
    match std::str::from_utf8(raw) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && !raw[..e.valid_up_to()].is_ascii(),
    }
}

fn pairs(raw: &[u8]) -> Option<Vec<[u8; 2]>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if raw[i].is_ascii() {
            i += 1;
            continue;
        }
        let trail = *raw.get(i + 1)?;
        if !(0x81..=0xFE).contains(&raw[i])
            || !((0x40..=0x7E).contains(&trail) || (0x80..=0xFE).contains(&trail))
        {
            return None;
        }
        out.push([raw[i], trail]);
        i += 2;
    }
    Some(out)
}

fn gbk_pairs(raw: &[u8]) -> bool {
    pairs(raw).is_some_and(|p| p.iter().any(|&[_, trail]| trail >= 0x80))
}

fn gbk_symbol_row(raw: &[u8]) -> bool {
    pairs(raw).is_some_and(|p| p.iter().any(|&[lead, _]| (0xA1..=0xA9).contains(&lead)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Text {
    region: Region,
    encoding: Encoding,
}

impl Text {
    #[must_use]
    pub const fn region(&self) -> Region {
        self.region
    }

    #[must_use]
    pub const fn encoding(&self) -> Encoding {
        self.encoding
    }
}

#[derive(Clone, Default)]
pub struct ReviewTexts {
    slots: Vec<(Text, Box<[u8]>)>,
}

impl ReviewTexts {
    #[must_use]
    pub const fn new() -> Self {
        Self { slots: Vec::new() }
    }

    pub fn slot(&mut self, region: Region, raw: &[u8], encoding: Encoding) -> Text {
        let text = Text { region, encoding };
        self.slots.push((text, raw.into()));
        text
    }

    pub fn slots(&self) -> impl Iterator<Item = Text> + '_ {
        self.slots.iter().map(|(t, _)| *t)
    }

    #[must_use]
    pub fn value(&self, region: Region) -> Option<Cow<'_, str>> {
        let (text, raw) = self.slots.iter().find(|(t, _)| t.region == region)?;
        Some(text.encoding.decode(raw))
    }
}

fn hex(raw: &[u8]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

impl std::fmt::Debug for ReviewTexts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReviewTexts")
            .field("slots", &self.slots.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct Decoded<D> {
    pub document: D,
    pub review: ReviewTexts,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_slot_holds_no_value_and_the_store_debug_shows_none() {
        let mut review = ReviewTexts::new();
        let at = Region::single(30, 9);
        let a = review.slot(at, b"Zhang Wei", Encoding::Ascii);
        let shown = format!("{a:?} {a:#?} {review:?} {review:#?}");
        assert!(
            !shown.contains("Zhang") && !shown.contains("90, 104"),
            "{shown}"
        );
        assert_eq!(review.value(at).as_deref(), Some("Zhang Wei"));
        assert_eq!(review.value(Region::single(0, 9)), None);
        assert_eq!(review.slots().collect::<Vec<_>>(), [a]);
    }

    #[test]
    fn the_store_decodes_each_encoding() {
        let gbk = encoding_rs::GBK.encode("张伟").0;
        let le: Vec<u8> = "张伟".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = "张伟".encode_utf16().flat_map(u16::to_be_bytes).collect();
        for (raw, encoding, want) in [
            (&b"Zhang Wei"[..], Encoding::Ascii, "Zhang Wei"),
            ("张伟".as_bytes(), Encoding::Utf8, "张伟"),
            (&le, Encoding::Utf16Le, "张伟"),
            (&be, Encoding::Utf16Be, "张伟"),
            (&gbk, Encoding::Gbk, "张伟"),
            (&b"caf\xe9"[..], Encoding::Windows1252, "café"),
            (&b"\xff"[..], Encoding::Utf8, "\u{fffd}"),
            (&b"\xb0C\x01"[..], Encoding::Bytes, "b04301"),
            (&b"\x81\xe9"[..], Encoding::Latin1, "\u{81}é"),
        ] {
            let mut review = ReviewTexts::new();
            let at = Region::single(0, raw.len());
            review.slot(at, raw, encoding);
            assert_eq!(review.value(at).as_deref(), Some(want));
        }
    }
}

crate::document::file_free::struct_file_free!(Text { region, encoding });

#[cfg(test)]
mod detect_tests {
    use super::*;

    fn gbk(text: &str) -> Vec<u8> {
        encoding_rs::GBK.encode(text).0.into_owned()
    }

    #[test]
    fn detection_tries_utf8_then_paired_gbk_then_windows_1252_or_latin_1() {
        let detect = Encoding::detect;
        assert_eq!(detect(b"mAU"), Encoding::Ascii);
        assert_eq!(detect("°C".as_bytes()), Encoding::Utf8);
        assert_eq!(detect(&gbk("张伟")), Encoding::Gbk);
        assert_eq!(detect(b"caf\xe9"), Encoding::Windows1252);
        assert_eq!(detect(b"x\x9d"), Encoding::Latin1);
        assert_eq!(detect(b"\x81\xe9"), Encoding::Gbk);
        assert_eq!(detect(b"\xc0\xee\x95\x4e"), Encoding::Gbk);
        assert_eq!(detect(b"M\xfcller"), Encoding::Windows1252);
        assert_eq!(detect(b"\xb0C"), Encoding::Windows1252);
    }

    #[test]
    fn utf8_cut_inside_its_last_character_reads_as_utf8() {
        let cut = &"李昇".as_bytes()[..5];
        assert_eq!(Encoding::detect(cut), Encoding::Utf8);
        assert_ne!(Encoding::detect(&"李".as_bytes()[..2]), Encoding::Utf8);
    }

    #[test]
    fn gbk_symbols_of_rows_a1_to_a9_read_as_gbk() {
        for text in ["25℃", "μL", "１２３", "カタカナ", "°"] {
            assert_eq!(Encoding::detect(&gbk(text)), Encoding::Gbk, "{text}");
        }
    }

    #[test]
    fn the_ambiguities_the_doc_names_hold() {
        let w1252 = |text: &str| encoding_rs::WINDOWS_1252.encode(text).0.into_owned();
        assert_eq!(Encoding::detect(&w1252("Größe")), Encoding::Gbk);
        assert_eq!(Encoding::detect(&gbk("一")), Encoding::Utf8);
        assert_eq!(Encoding::detect(&gbk("李昇")[..3]), Encoding::Windows1252);
    }

    #[test]
    fn contains_han_finds_the_han_script_only() {
        assert!(contains_han("样品A"));
        assert!(!contains_han("カタカナ ℃"));
    }
}
