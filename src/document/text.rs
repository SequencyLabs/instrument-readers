use std::borrow::Cow;

/// Text encoding of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Encoding {
    /// ASCII.
    Ascii,
    /// UTF-8.
    Utf8,
    /// UTF-16, little-endian.
    Utf16Le,
    /// UTF-16, big-endian.
    Utf16Be,
    /// GBK.
    Gbk,
    /// Windows-1252.
    Windows1252,
    /// ISO 8859-1.
    Latin1,
    /// Bytes with no known text encoding.
    Bytes,
}

impl Encoding {
    #[must_use]
    pub(crate) fn decode(self, raw: &[u8]) -> Cow<'_, str> {
        let decoder = match self {
            Self::Ascii | Self::Utf8 => return String::from_utf8_lossy(raw),
            Self::Bytes => return Cow::Owned(hex(raw)),
            Self::Latin1 => return Cow::Owned(crate::binary::latin_1(raw)),
            Self::Utf16Le => encoding_rs::UTF_16LE,
            Self::Utf16Be => encoding_rs::UTF_16BE,
            Self::Gbk => encoding_rs::GBK,
            Self::Windows1252 => encoding_rs::WINDOWS_1252,
        };
        decoder.decode_without_bom_handling(raw).0
    }

    #[must_use]
    pub(crate) fn detect(raw: &[u8]) -> Self {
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
fn contains_han(text: &str) -> bool {
    crate::pattern!(regex::Regex, r"\p{Han}").is_match(text)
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

fn hex(raw: &[u8]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_encoding_decodes() {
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
            assert_eq!(encoding.decode(raw), want);
        }
    }
}

#[cfg(test)]
mod detect_tests {
    use super::*;

    #[test]
    fn detection_tries_utf8_then_paired_gbk_then_windows_1252_or_latin_1() {
        let gbk = |text: &str| encoding_rs::GBK.encode(text).0.into_owned();
        let w1252 = |text: &str| encoding_rs::WINDOWS_1252.encode(text).0.into_owned();
        let cases = [
            (b"mAU".to_vec(), Encoding::Ascii),
            ("°C".as_bytes().to_vec(), Encoding::Utf8),
            ("李昇".as_bytes()[..5].to_vec(), Encoding::Utf8),
            (b"caf\xe9".to_vec(), Encoding::Windows1252),
            (b"M\xfcller".to_vec(), Encoding::Windows1252),
            (b"\xb0C".to_vec(), Encoding::Windows1252),
            (b"x\x9d".to_vec(), Encoding::Latin1),
            (b"\x81\xe9".to_vec(), Encoding::Gbk),
            (b"\xc0\xee\x95\x4e".to_vec(), Encoding::Gbk),
            (w1252("Größe"), Encoding::Gbk),
            (gbk("一"), Encoding::Utf8),
            (gbk("李昇")[..3].to_vec(), Encoding::Windows1252),
        ];
        let gbk_symbols =
            ["张伟", "25℃", "μL", "１２３", "カタカナ", "°"].map(|text| (gbk(text), Encoding::Gbk));
        for (raw, want) in cases.into_iter().chain(gbk_symbols) {
            assert_eq!(Encoding::detect(&raw), want, "{raw:02x?}");
        }
        assert_ne!(Encoding::detect(&"李".as_bytes()[..2]), Encoding::Utf8);
        assert!(contains_han("样品A"));
        assert!(!contains_han("カタカナ ℃"));
    }
}
