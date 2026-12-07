//! Cleaning rules for the records placed by the MestReNova document reader.
use super::{Error, MaskEncoding, Value, pattern};
use crate::mnova;
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

pub const UNKNOWN_FILE: &str = "a MestReNova document embeds a file no reader reads";
pub const UNPLACED: &str =
    "a MestReNova document holds a string outside every record its reader knows";
static VOCABULARY: LazyLock<HashSet<&str>> =
    LazyLock::new(|| include_str!("mnova_vocabulary.txt").lines().collect());

/// Python's `str.isdigit`: decimal digits, and the superscript, circled and other digits Unicode gives a digit value.
/// The last range is digits Unicode 17, as Python 3.15 has it, adds to the regex crate's Unicode 16.
fn is_digits(s: &str) -> bool {
    pattern!(
        Regex,
        r"\A[\p{Nd}\u{b2}-\u{b3}\u{b9}\u{1369}-\u{1371}\u{19da}\u{2070}\u{2074}-\u{2079}\u{2080}-\u{2089}\u{2460}-\u{2468}\u{2474}-\u{247c}\u{2488}-\u{2490}\u{24ea}\u{24f5}-\u{24fd}\u{24ff}\u{2776}-\u{277e}\u{2780}-\u{2788}\u{278a}-\u{2792}\u{10a40}-\u{10a43}\u{10e60}-\u{10e68}\u{11052}-\u{1105a}\u{1f100}-\u{1f10a}\u{11de0}-\u{11de9}]+\z"
    )
    .is_match(s)
}

fn personal(key: &str) -> bool {
    matches!(key, "Owner" | "Author" | "OWNER" | "login")
}

pub fn read<'a>(data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let doc = mnova::document(data)?;
    let known = pattern!(
        Regex,
        r"\A(?:acqu\d?s|proc\d?s|title|audit[ap]\.txt|uxnmr\.par|format\.temp|intrng|pulseprogram|scon\d?|cpdprg\d*|clevels|(peak|parm|integrals)\.txt|datafile)\z"
    );
    if doc
        .embedded
        .iter()
        .any(|f| !known.is_match(&f.name) || f.name == "datafile" && !f.text.is_empty())
    {
        return Err(Error::Refused(UNKNOWN_FILE));
    }
    let shape = pattern!(
        Regex,
        r"\A(?:[-+\d.,:;eE\[\]() %]*|\d{4}-\d\d-\d\dT[\d:.]+Z?|\{[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}\}|\d{1,3}[A-Z][a-z]?)\z"
    );
    for (a, b, text) in mnova::unplaced(data, &doc.placed) {
        if !VOCABULARY.contains(text.as_str())
            && !shape.is_match(&text)
            && data
                .get(a..b)
                .ok_or_else(|| Error::Invalid("unplaced string is outside document".into()))?
                .iter()
                .any(|b| !b"X\0 ".contains(b))
        {
            return Err(Error::Refused(UNPLACED));
        }
    }
    let mut out = Vec::new();
    let mut shown = HashSet::from(["", "#", "Parameter", "Value", "值"]);
    let key = pattern!(Regex, r"\A(?:OWNER|NAME|TITLE|USERA\d)\z");
    let formula = pattern!(Regex, r"title\(|datafile|_FILEPATH_|NAME");
    for r in &doc.rows {
        let label = r.label.as_deref();
        let row_key = r.key.as_deref();
        if matches!(
            label,
            Some("Title" | "Comment" | "Owner" | "Site" | "Author" | "Data File Name")
        ) || row_key.is_some_and(|s| key.is_match(s))
            || r.formula.as_deref().is_some_and(|s| formula.is_match(s))
        {
            out.push(Value::placed_encoded(
                data,
                r.value.0,
                r.value.1,
                label.is_some_and(personal) || row_key.is_some_and(personal),
                MaskEncoding::Utf16Be,
            ));
        } else {
            shown.insert(label.unwrap_or(""));
        }
    }
    for f in &doc.fields {
        if f.kind != "cell"
            || !f
                .label
                .as_deref()
                .is_none_or(|s| is_digits(s) || shown.contains(s.trim_matches([' ', ':'])))
        {
            let encoding = if f.wide {
                MaskEncoding::Utf16Be
            } else {
                MaskEncoding::Bytes
            };
            out.push(Value::placed_encoded(
                data,
                f.start,
                f.end,
                personal(f.kind),
                encoding,
            ));
        }
    }
    for f in &doc.embedded {
        out.extend(
            [f.path, f.after]
                .map(|(a, b)| Value::placed_encoded(data, a, b, false, MaskEncoding::Utf16Be)),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_is_digits_as_python_s_isdigit_says() {
        assert!(["12", "٣", "²", "①", "१२"].into_iter().all(is_digits));
        assert!(!["", "1.5", "½", "Ⅻ", "1 "].into_iter().any(is_digits));
    }
}
