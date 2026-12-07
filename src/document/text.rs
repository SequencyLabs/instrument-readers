//! A text slot, where the lab or the instrument wrote something, and the review store that holds what it wrote.
//!
//! The two are separate types so a writer cannot reach lab text. A document holds only [`Text`]: where each slot is
//! and how it is encoded. The slots' bytes live in [`ReviewTexts`], which a reader returns beside the document, in a
//! [`Decoded`]. The pipeline takes both. A vendor writer takes the document alone, and an open writer takes a
//! [`crate::document::Measurement`], so neither can name a slot's value.

use std::borrow::Cow;

use super::Region;

/// How a text slot's bytes are encoded in the lab's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Ascii,
    Utf8,
    /// UTF-16, little-endian.
    Utf16Le,
    /// UTF-16, big-endian.
    Utf16Be,
    /// GBK, as Windows writes it on Chinese workstations (code page 936).
    Gbk,
    /// Windows-1252.
    Windows1252,
    /// Latin-1 (ISO 8859-1): each byte is the code point of the same value.
    Latin1,
    /// A binary identifier, such as a UUID, which a reader sets explicitly; [`Encoding::detect`] never returns it.
    /// The review store shows it as hexadecimal.
    Bytes,
}

impl Encoding {
    /// `raw` read as this encoding: a byte that does not decode shows as the replacement character, and `Bytes` shows
    /// as hexadecimal.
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

    /// The encoding of one value whose encoding the format does not record. This is the one detection every reader
    /// uses. It returns the first that holds:
    ///
    /// 1. ASCII, when every byte is ASCII.
    /// 2. UTF-8, when the value is valid UTF-8, or valid UTF-8 cut inside its last character after at least one
    ///    whole character past ASCII, as a fixed-width field cuts it.
    /// 3. GBK, when every byte past ASCII is a lead byte (0x81 to 0xFE) followed by a trail byte (0x40 to 0x7E or
    ///    0x80 to 0xFE), at least one trail byte is 0x80 or higher, GBK decodes the value without a replacement, and
    ///    it holds a Han character or a symbol of GBK rows 0xA1 to 0xA9 (such as ℃, °, μ, full-width digits and
    ///    kana).
    /// 4. Latin-1, when the value has a byte Windows-1252 leaves undefined (0x81, 0x8D, 0x8F, 0x90 or 0x9D).
    /// 5. Windows-1252.
    ///
    /// The bytes alone cannot settle every value. The choice changes only how the review store shows the slot; the
    /// store always keeps the raw bytes, and shows the encoding it chose. What still reads wrong:
    ///
    /// - Windows-1252 text with two accented letters side by side often pairs into Han, as `Größe` (`F6 DF`) does,
    ///   and reads as GBK: about 86% of such adjacent pairs do. So does a Windows-1252 symbol from `¡` to `©`
    ///   (0xA1 to 0xA9) followed by a byte of 0x80 or higher.
    /// - GBK text that is also valid UTF-8, such as `一` (`D2 BB`), reads as UTF-8.
    /// - GBK text whose every pair has a trail byte below 0x80, such as `Müller` would be (`FC 6C`), reads as
    ///   Windows-1252, as does GBK text with neither a Han character nor a symbol of rows 0xA1 to 0xA9.
    /// - GBK text cut inside its last character reads as Windows-1252 or Latin-1.
    /// - UTF-8 text cut inside its only character past ASCII falls through to GBK or Windows-1252, since a single
    ///   Windows-1252 accent at the end of a value, as in `café`, looks the same.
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

/// Whether `text` holds a character of the Unicode Han script. This crate is mirrored on its own, so it reads the
/// script from Unicode rather than from sequency-chinese.
#[must_use]
pub fn contains_han(text: &str) -> bool {
    crate::written::pattern!(regex::Regex, r"\p{Han}").is_match(text)
}

/// Whether `raw` is UTF-8, or UTF-8 cut inside its last character after at least one whole character past ASCII.
fn utf8_or_cut(raw: &[u8]) -> bool {
    match std::str::from_utf8(raw) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && !raw[..e.valid_up_to()].is_ascii(),
    }
}

/// Each GBK pair of `raw` past ASCII, as lead and trail; `None` when a byte past ASCII is not a lead byte, 0x81 to
/// 0xFE, followed by a trail byte, 0x40 to 0x7E or 0x80 to 0xFE.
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

/// Whether every byte of `raw` past ASCII pairs as GBK and at least one trail byte is 0x80 or higher.
fn gbk_pairs(raw: &[u8]) -> bool {
    pairs(raw).is_some_and(|p| p.iter().any(|&[_, trail]| trail >= 0x80))
}

/// Whether a GBK pair of `raw` lies in the symbol rows 0xA1 to 0xA9.
fn gbk_symbol_row(raw: &[u8]) -> bool {
    pairs(raw).is_some_and(|p| p.iter().any(|&[lead, _]| (0xA1..=0xA9).contains(&lead)))
}

/// A slot where the lab or the instrument wrote text, such as a sample name, an operator, a comment, a path or a
/// serial number: where it is and how it is encoded. It holds no byte of the value, which is in [`ReviewTexts`].
///
/// The region is public: the coverage check needs it, and the vendor writer writes a slot blank at its format's fixed
/// length, never at this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Text {
    region: Region,
    encoding: Encoding,
}

impl Text {
    /// Where the slot is.
    #[must_use]
    pub const fn region(&self) -> Region {
        self.region
    }

    /// How the slot's bytes are encoded.
    #[must_use]
    pub const fn encoding(&self) -> Encoding {
        self.encoding
    }
}

/// The lab's text, for review only: the bytes of every text slot a reader read, each with its slot.
///
/// The pipeline uses it for the review app and to link a reading by its run name. No writer takes it. It implements
/// nothing that exposes a value by accident: no `Display`, `Deref`, `AsRef` or `Serialize`, and its `Debug` shows only
/// how many slots it holds.
#[derive(Clone, Default)]
pub struct ReviewTexts {
    slots: Vec<(Text, Box<[u8]>)>,
}

impl ReviewTexts {
    /// An empty store.
    #[must_use]
    pub const fn new() -> Self {
        Self { slots: Vec::new() }
    }

    /// Records the slot at `region`, holding `raw` in `encoding`, and returns the [`Text`] the document keeps. A reader
    /// makes every slot through this, so the store holds each slot the document names.
    pub fn slot(&mut self, region: Region, raw: &[u8], encoding: Encoding) -> Text {
        let text = Text { region, encoding };
        self.slots.push((text, raw.into()));
        text
    }

    /// Every slot recorded, in the order the reader recorded them.
    pub fn slots(&self) -> impl Iterator<Item = Text> + '_ {
        self.slots.iter().map(|(t, _)| *t)
    }

    /// The value of the slot at `region`, decoded from its encoding, or `None` when no slot is there. A byte its
    /// encoding cannot decode becomes U+FFFD.
    #[must_use]
    pub fn value(&self, region: Region) -> Option<Cow<'_, str>> {
        let (text, raw) = self.slots.iter().find(|(t, _)| t.region == region)?;
        Some(text.encoding.decode(raw))
    }
}

/// `raw` as lowercase hexadecimal, two digits a byte.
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

/// What a reader returns: the document, which the writers take, and the lab's text, which only the pipeline takes.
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
