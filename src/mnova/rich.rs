//! The rich text of a MestReNova note or table, and the GBK its 8-bit text is in.

use encoding_rs::GBK;
use regex::Regex;

use crate::binary::py_strip;
use crate::written::pattern;

const RICH_LAYOUT: [&str; 17] = [
    "style",
    "type",
    "name",
    "content",
    "align",
    "valign",
    "width",
    "height",
    "border",
    "cellspacing",
    "cellpadding",
    "colspan",
    "rowspan",
    "bgcolor",
    "dir",
    "class",
    "http-equiv",
];

/// Pairs that WHATWG's GBK decodes but Python's `gbk` codec does not: characters GB 18030 added.
const GB18030_ONLY: [u16; 101] = [
    0xA2E3, 0xA3A0, 0xA6D9, 0xA6DA, 0xA6DB, 0xA6DC, 0xA6DD, 0xA6DE, 0xA6DF, 0xA6EC, 0xA6ED, 0xA6F3,
    0xA8BC, 0xA8BF, 0xA989, 0xA98A, 0xA98B, 0xA98C, 0xA98D, 0xA98E, 0xA98F, 0xA990, 0xA991, 0xA992,
    0xA993, 0xA994, 0xA995, 0xFE50, 0xFE54, 0xFE55, 0xFE56, 0xFE57, 0xFE58, 0xFE59, 0xFE5A, 0xFE5B,
    0xFE5C, 0xFE5D, 0xFE5E, 0xFE5F, 0xFE60, 0xFE61, 0xFE62, 0xFE63, 0xFE64, 0xFE65, 0xFE66, 0xFE67,
    0xFE68, 0xFE69, 0xFE6A, 0xFE6B, 0xFE6D, 0xFE6E, 0xFE6F, 0xFE70, 0xFE71, 0xFE72, 0xFE73, 0xFE74,
    0xFE75, 0xFE77, 0xFE78, 0xFE79, 0xFE7A, 0xFE7B, 0xFE7C, 0xFE7D, 0xFE7E, 0xFE80, 0xFE81, 0xFE82,
    0xFE83, 0xFE84, 0xFE85, 0xFE86, 0xFE87, 0xFE88, 0xFE89, 0xFE8A, 0xFE8B, 0xFE8C, 0xFE8D, 0xFE8E,
    0xFE8F, 0xFE90, 0xFE92, 0xFE93, 0xFE94, 0xFE95, 0xFE96, 0xFE97, 0xFE98, 0xFE99, 0xFE9A, 0xFE9B,
    0xFE9C, 0xFE9D, 0xFE9E, 0xFE9F, 0xFEA0,
];

/// `bytes` as Python's `gbk` codec decodes them with `replace`: ASCII as itself, a pair GBK maps as its character,
/// and any other byte as U+FFFD.
pub(super) fn gbk(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let lead = bytes[at];
        if lead.is_ascii() {
            out.push(char::from(lead));
            at += 1;
            continue;
        }
        let pair = bytes
            .get(at..at + 2)
            .filter(|_| (0x81..=0xFE).contains(&lead));
        let decoded = pair.and_then(|p| {
            let text = GBK.decode_without_bom_handling_and_without_replacement(p)?;
            let mut chars = text.chars();
            let c = chars.next().filter(|_| chars.next().is_none())?;
            let gb18030_only = GB18030_ONLY
                .binary_search(&u16::from_be_bytes([p[0], p[1]]))
                .is_ok();
            (!('\u{e000}'..='\u{f8ff}').contains(&c) && !gb18030_only).then_some(c)
        });
        match decoded {
            Some(c) => {
                out.push(c);
                at += 2;
            }
            None => {
                out.push(char::REPLACEMENT_CHARACTER);
                at += 1;
            }
        }
    }
    out
}

/// One string of rich text: where it sits in the text's characters, its kind, and for a cell the text of the cell
/// before it in its row.
pub(super) struct RichPart {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) kind: &'static str,
    pub(super) label: Option<String>,
}

/// The text of rich text between its tags, but a style sheet's, each with its kind and, in a table's row, the text
/// of the cell before it, and each attribute's value but a style's or a layout's.
pub(super) fn rich(text: &[char]) -> Vec<RichPart> {
    let mut found = Vec::new();
    let (mut in_style, mut in_table) = (false, false);
    let mut row: Vec<String> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        if text[at] == '<' {
            let Some((close, name, end)) = rich_tag(text, at) else {
                at += 1;
                continue;
            };
            let name = name.to_lowercase();
            in_style = name == "style" && !close || in_style && !(name == "style" && close);
            in_table = name == "table" && !close || in_table && !(name == "table" && close);
            if name == "tr" {
                row.clear();
            }
            for (name, start, value_end) in attributes(text, at, end) {
                if !RICH_LAYOUT.contains(&name.to_lowercase().as_str()) && value_end > start {
                    found.push(RichPart {
                        start,
                        end: value_end,
                        kind: "attribute",
                        label: None,
                    });
                }
            }
            at = end;
            continue;
        }
        let end = text[at..]
            .iter()
            .position(|&c| c == '<')
            .map_or(text.len(), |i| at + i);
        let part: String = text[at..end].iter().collect();
        let stripped = py_strip(&part);
        if !in_style && !stripped.is_empty() {
            if in_table {
                found.push(RichPart {
                    start: at,
                    end,
                    kind: "cell",
                    label: row.last().cloned(),
                });
                row.push(stripped.to_owned());
            } else {
                found.push(RichPart {
                    start: at,
                    end,
                    kind: "text",
                    label: None,
                });
            }
        }
        at = end;
    }
    found
}

/// The tag at `at`, as `<(/?)([A-Za-z!][\w-]*)[^>]*>` matches it: whether it closes, its name, and where it ends.
fn rich_tag(text: &[char], at: usize) -> Option<(bool, String, usize)> {
    let close = text.get(at + 1) == Some(&'/');
    let name_start = at + 1 + usize::from(close);
    let first = *text.get(name_start)?;
    if !(first.is_ascii_alphabetic() || first == '!') {
        return None;
    }
    let name_end = name_start
        + 1
        + text[name_start + 1..]
            .iter()
            .take_while(|&&c| is_word(c) || c == '-')
            .count();
    let end = name_end + text[name_end..].iter().position(|&c| c == '>')? + 1;
    Some((close, text[name_start..name_end].iter().collect(), end))
}

/// Each attribute in `text[from..to]`, as `([\w-]+)=(["'])(.*?)\2` finds them: its name, and where its value starts
/// and ends.
fn attributes(text: &[char], from: usize, to: usize) -> Vec<(String, usize, usize)> {
    let mut found = Vec::new();
    let mut at = from;
    while at < to {
        if !(is_word(text[at]) || text[at] == '-') {
            at += 1;
            continue;
        }
        let name_end = at
            + text[at..to]
                .iter()
                .take_while(|&&c| is_word(c) || c == '-')
                .count();
        let quote = text.get(name_end + 1).copied().filter(|&q| {
            text.get(name_end) == Some(&'=') && (q == '"' || q == '\'') && name_end + 1 < to
        });
        let close = quote.and_then(|q| {
            let start = name_end + 2;
            let i = text
                .get(start..to)?
                .iter()
                .position(|&c| c == q || c == '\n')?;
            (text[start + i] == q).then_some(start + i)
        });
        match close {
            Some(close) => {
                found.push((text[at..name_end].iter().collect(), name_end + 2, close));
                at = close + 1;
            }
            None => at = name_end,
        }
    }
    found
}

/// The letters and numbers Unicode 17, as Python 3.15 has it, adds to the regex crate's Unicode 16.
const UNICODE_17_WORDS: &str = r"\u{88f}\u{c5c}\u{cdc}\u{a7ce}-\u{a7cf}\u{a7d2}\u{a7d4}\u{a7f1}\u{10940}-\u{10959}\u{10ec5}-\u{10ec7}\u{11db0}-\u{11ddb}\u{11de0}-\u{11de9}\u{16ea0}-\u{16eb8}\u{16ebb}-\u{16ed3}\u{16ff2}-\u{16ff6}\u{187f8}-\u{187ff}\u{18d09}-\u{18d1e}\u{18d80}-\u{18df2}\u{1e6c0}-\u{1e6de}\u{1e6e0}-\u{1e6e2}\u{1e6e4}-\u{1e6e5}\u{1e6e7}-\u{1e6ed}\u{1e6f0}-\u{1e6f4}\u{1e6fe}-\u{1e6ff}\u{2b73a}-\u{2b73f}\u{2cea2}-\u{2cead}\u{323b0}-\u{33479}";

/// Python's `\w`: `_`, or a character `str.isalnum` accepts, which is a letter or number of any script but no mark.
fn is_word(c: char) -> bool {
    c == '_'
        || pattern!(Regex, &format!(r"\A[\p{{L}}\p{{N}}{UNICODE_17_WORDS}]\z"))
            .is_match(c.encode_utf8(&mut [0; 4]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_what_python_s_w_matches() {
        assert!(
            ['a', 'é', '漢', '٣', '²', 'Ⅻ', '_']
                .into_iter()
                .all(is_word)
        );
        assert!(
            !['\u{301}', '\u{93e}', '-', ' ', '·']
                .into_iter()
                .any(is_word)
        );
    }

    #[test]
    fn gbk_decodes_as_python_s_codec() {
        assert_eq!(
            gbk(b"a\xc0\xee\x80\xa2\xe3\xaa\xa1\xc0\xb0"),
            "a李\u{fffd}\u{fffd}悛±\u{fffd}"
        );
    }

    /// The SHA-256 of every pair from a lead byte up, decoded by Python 3.15 and joined by newlines:
    /// `"\n".join(bytes([a, b]).decode("gbk", "replace") for a in range(0x81, 0xFF) for b in range(256))`.
    #[test]
    fn every_pair_decodes_as_python_s_codec() {
        let pairs: Vec<String> = (0x81..=0xFE_u8)
            .flat_map(|a| (0..=0xFF_u8).map(move |b| gbk(&[a, b])))
            .collect();
        let digest = <sha2::Sha256 as sha2::Digest>::digest(pairs.join("\n").as_bytes());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "5ae4133a9d2d7410909c4e63b560c1a1e3c765fb8e4f7501dd76055db8eeb0e2"
        );
    }
}
