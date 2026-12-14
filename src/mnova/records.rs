use super::{MnovaRow, bad, parse_rows, qt_string, utf16be};
use crate::binary::read_u32_be;
use crate::error::{Kind, Result};

const FIRST_DAY: u32 = 2_415_021;
const LAST_DAY: u32 = 2_488_070;
const TIME_SPECS: [u8; 5] = [0, 1, 2, 3, 0xFF];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MnovaDocument {
    pub rows: Vec<MnovaRow>,
    pub logins: Vec<(usize, usize)>,
}

pub(crate) fn document(content: &[u8]) -> Result<MnovaDocument> {
    Ok(MnovaDocument {
        rows: parse_rows(content)?,
        logins: history(content)?,
    })
}

fn history(content: &[u8]) -> Result<Vec<(usize, usize)>> {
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
        let spec = *content
            .get(login.1 + 8)
            .ok_or_else(|| bad(Kind::Truncated { need: 1, have: 0 }).at(login.1 + 8))?;
        let text = utf16be(&content[login.0..login.1]);
        if TIME_SPECS.contains(&spec) && (text.is_empty() || is_text(&text)) {
            found.push(login);
        }
    }
    Ok(found)
}

fn is_text(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| text_unit(c.into()))
}

fn is_chinese(c: char) -> bool {
    crate::pattern!(
        regex::Regex,
        r"^[\p{Han}\x{3000}-\x{303f}\x{ff00}-\x{ffef}]$"
    )
    .is_match(c.encode_utf8(&mut [0; 4]))
}

fn text_unit(c: u32) -> bool {
    matches!(c, 9 | 10 | 13 | 0x20..=0x7e | 0xa0..=0xff | 0x370..=0x3ff | 0x2000..=0x206f)
        || char::from_u32(c).is_some_and(is_chinese)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_history_record_gives_its_login_and_nothing_else_is_located() {
        let login: Vec<u8> = "li".encode_utf16().flat_map(u16::to_be_bytes).collect();
        let mut doc = b"Mestrelab Research S.L.".to_vec();
        let at = doc.len();
        doc.extend([0, 0, 0, 0, 0, 0, 0, 6]);
        doc.extend(b"Opened");
        doc.extend([0; 16]);
        doc.extend((login.len() as u32).to_be_bytes());
        let start = doc.len();
        doc.extend(&login);
        doc.extend(2_460_000u32.to_be_bytes());
        doc.extend(1_000u32.to_be_bytes());
        doc.push(1);
        doc.extend(
            "<!DOCTYPE HTML><p>note</p>"
                .encode_utf16()
                .flat_map(u16::to_be_bytes),
        );
        let d = document(&doc).unwrap();
        assert_eq!(d.logins, [(start, start + login.len())]);
        assert!(at < start && d.rows.is_empty());
    }
}
