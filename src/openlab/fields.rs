use crate::written::{Error, MaskEncoding, Value, pattern};
use regex::Regex;
use std::borrow::Cow;
use std::collections::BTreeSet;
use unicode_casefold::UnicodeCaseFold;
/// The fields of an OpenLab file that name a person, by path, by path with the names in its brackets left out, or
/// by last part.
const PERSON_FIELDS: &[&str] = &[
    "Username",
    "UserName",
    "CreatedByUser",
    "ModifiedByUser",
    "RunOperator",
    "Analyst",
    "Reviewer",
    "Approver",
    "SignedBy",
    "creator",
    "lastModifiedBy",
    "@LastModifiedBy",
    "@CreatedBy",
    "@Operator",
    "@Username",
    "@UserName",
    "Parameter[ID_Method_CreatedBy]/Value",
    "Parameter[ID_Method_ModifiedBy]/Value",
    "CustomField[CreatedByUserDisplayName]/Value",
];
static PERSONS: std::sync::LazyLock<BTreeSet<&str>> =
    std::sync::LazyLock::new(|| PERSON_FIELDS.iter().copied().collect());
const XML_TAG: &str = r#"(?s)<!--.*?-->|<!\[CDATA\[.*?\]\]>|<[?!][^>]*>|<(/?)([^\s/>]+)((?:\s+[^\s=/>]+\s*=\s*(?:\"[^\"]*\"|'[^']*'))*)\s*(/?)>"#;
const XML_ATTRIBUTE: &str = r#"([^\s=]+)\s*=\s*(?:\"([^\"]*)\"|'([^']*)')"#;
const PLACEHOLDER: &str = "TODO: need user name here";

/// Offset of each decoded UTF-8 boundary in the original Latin-1 or UTF-16LE view.
pub(crate) struct Text<'a> {
    pub text: Cow<'a, str>,
    offsets: Offsets,
    /// How the cleaner writes an X over the text: a UTF-16 code unit, or a byte.
    pub encoding: MaskEncoding,
}
enum Offsets {
    Linear { start: usize, width: usize },
    Mapped(Vec<usize>),
}
impl<'a> Text<'a> {
    pub(crate) fn utf16(
        data: &[u8],
        start: usize,
        unit: fn([u8; 2]) -> u16,
    ) -> Result<Self, Error> {
        let text =
            crate::binary::utf16(data, unit).ok_or_else(|| Error::Invalid("not UTF-16".into()))?;
        let encoding = if unit([0, 1]) == 1 {
            MaskEncoding::Utf16Be
        } else {
            MaskEncoding::Utf16Le
        };
        if text.is_ascii() {
            return Ok(Self {
                text: text.into(),
                offsets: Offsets::Linear { start, width: 2 },
                encoding,
            });
        }
        if text.chars().count() * 2 != data.len() {
            return Err(Error::Invalid("not UTF-16 of the basic plane".into()));
        }
        Ok(Self::mapped(text, start, 2, encoding))
    }
    fn mapped(text: String, start: usize, width: usize, encoding: MaskEncoding) -> Self {
        let mut offsets = vec![0; text.len() + 1];
        for (i, (p, _)) in text.char_indices().enumerate() {
            offsets[p] = start + width * i;
        }
        offsets[text.len()] = start + width * text.chars().count();
        Self {
            text: text.into(),
            offsets: Offsets::Mapped(offsets),
            encoding,
        }
    }
    fn from_xml(data: &'a [u8]) -> Result<Self, Error> {
        if let Some(rest) = data.strip_prefix(b"\xff\xfe") {
            return Self::utf16(rest, 2, u16::from_le_bytes);
        }
        if let Some(rest) = data.strip_prefix(b"\xfe\xff") {
            return Self::utf16(rest, 2, u16::from_be_bytes);
        }
        if data.get(1) == Some(&0) {
            return Self::utf16(data, 0, u16::from_le_bytes);
        }
        if data.first() == Some(&0) {
            return Self::utf16(data, 0, u16::from_be_bytes);
        }
        if data.is_ascii() {
            return Ok(Self {
                text: std::str::from_utf8(data)
                    .map_err(|e| Error::Invalid(e.to_string()))?
                    .into(),
                offsets: Offsets::Linear { start: 0, width: 1 },
                encoding: MaskEncoding::Bytes,
            });
        }
        Ok(Self::mapped(
            crate::binary::latin_1(data),
            0,
            1,
            MaskEncoding::Bytes,
        ))
    }
    pub(crate) fn at(&self, i: usize) -> usize {
        match &self.offsets {
            Offsets::Linear { start, width } => start + width * i,
            Offsets::Mapped(offsets) => offsets[i],
        }
    }
}

type Field<'a> = (usize, usize, String, &'a str);
const BLANK: [char; 4] = [' ', '\t', '\r', '\n'];
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

struct Tag<'a> {
    start: usize,
    end: usize,
    name: Option<&'a str>,
    closing: bool,
    single: bool,
}

type Attribute<'a> = (&'a str, usize, &'a str);

fn name_len(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || b"_-:.".contains(b))
        .count()
}

fn spaces(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|b| b.is_ascii_whitespace()).count()
}

/// Read ordinary ASCII element and attribute names in one pass. The original
/// grammar handles declarations, comments, unusual names and malformed tags.
fn simple_tag<'a>(text: &'a str, start: usize, attrs: &mut Vec<Attribute<'a>>) -> Option<Tag<'a>> {
    let bytes = text.as_bytes();
    let closing = bytes.get(start + 1) == Some(&b'/');
    let name_start = start + 1 + usize::from(closing);
    let mut end = name_start + name_len(&bytes[name_start..]);
    if end == name_start {
        return None;
    }
    let name = &text[name_start..end];
    loop {
        let space = spaces(&bytes[end..]);
        end += space;
        let single = bytes.get(end) == Some(&b'/');
        if bytes.get(end + usize::from(single)) == Some(&b'>') {
            return Some(Tag {
                start,
                end: end + usize::from(single) + 1,
                name: Some(name),
                closing,
                single,
            });
        }
        if space == 0 {
            return None;
        }
        let key_end = end + name_len(&bytes[end..]);
        let key = &text[end..key_end];
        let equals = key_end + spaces(&bytes[key_end..]);
        if key.is_empty() || bytes.get(equals) != Some(&b'=') {
            return None;
        }
        let quote = equals + 1 + spaces(&bytes[equals + 1..]);
        let delimiter = *bytes.get(quote)?;
        if !matches!(delimiter, b'\'' | b'"') {
            return None;
        }
        let value = quote + 1;
        end = value + memchr::memchr(delimiter, &bytes[value..])?;
        attrs.push((key, value, &text[value..end]));
        end += 1;
    }
}

fn next_tag<'a>(
    text: &'a str,
    from: usize,
    tags: &Regex,
    locs: &mut regex::CaptureLocations,
    attrs: &mut Vec<Attribute<'a>>,
) -> Option<Tag<'a>> {
    let start = from + memchr::memchr(b'<', &text.as_bytes()[from..])?;
    attrs.clear();
    if let Some(tag) = simple_tag(text, start, attrs) {
        return Some(tag);
    }
    attrs.clear();
    let full = tags.captures_read_at(locs, text, start)?;
    if let Some((a, b)) = locs.get(3) {
        for attr in pattern!(Regex, XML_ATTRIBUTE).captures_iter(&text[a..b]) {
            if let (Some(key), Some(val)) = (attr.get(1), attr.get(2).or_else(|| attr.get(3))) {
                attrs.push((key.as_str(), a + val.start(), val.as_str()));
            }
        }
    }
    Some(Tag {
        start: full.start(),
        end: full.end(),
        name: locs.get(2).map(|(a, b)| &text[a..b]),
        closing: locs.get(1).is_some_and(|(a, b)| a != b),
        single: locs.get(4).is_some_and(|(a, b)| a != b),
    })
}

fn scan_fields<'a>(source: &'a Text<'_>) -> Result<Vec<Field<'a>>, Error> {
    let mut frames: Vec<(&str, &str)> = Vec::new();
    let mut fields = Vec::new();
    let mut end = 0;
    let mut attrs = Vec::new();
    let tags = pattern!(Regex, XML_TAG);
    let mut locs = tags.capture_locations();
    while let Some(tag) = next_tag(&source.text, end, tags, &mut locs, &mut attrs) {
        let body = &source.text[end..tag.start];
        let value = body.trim_matches(BLANK);
        if let Some(&(name, _)) = frames.last()
            && !value.is_empty()
        {
            let start = end + body.len() - body.trim_start_matches(BLANK).len();
            let (parent, named) = frames.iter().rev().nth(1).copied().unwrap_or(("", ""));
            let field = if named.is_empty() {
                format!("{parent}/{name}")
            } else {
                format!("{parent}[{named}]/{name}")
            };
            if name == "ID" {
                let (_, label) = frames
                    .iter_mut()
                    .rev()
                    .nth(1)
                    .ok_or_else(|| Error::Invalid("ID has no parent".into()))?;
                *label = value;
            }
            fields.push((
                source.at(start),
                source.at(start + value.len()),
                field,
                value,
            ));
        }
        end = tag.end;
        let Some(name) = tag.name else {
            continue;
        };
        if tag.closing {
            frames
                .pop()
                .ok_or_else(|| Error::Invalid("unmatched closing XML tag".into()))?;
            continue;
        }
        let mut named = "";
        for &(key, start, value) in &attrs {
            if key == "Name" {
                named = value;
            }
            if !key.starts_with("xmlns") && !value.trim_matches(BLANK).is_empty() {
                fields.push((
                    source.at(start),
                    source.at(start + value.len()),
                    format!("@{}", local(key)),
                    value,
                ));
            }
        }
        if !tag.single {
            frames.push((local(name), named));
        }
    }
    Ok(fields)
}

pub const SYSTEM_LOGINS: &[&str] = &[
    "",
    "administrator",
    "admin",
    "system",
    "xcalibur_system",
    "tsq9610",
];
pub fn names_a_person(text: &str) -> bool {
    let name: String = crate::binary::file_name(text).case_fold().collect();
    !SYSTEM_LOGINS.contains(&name.as_str())
}
pub(crate) fn login(text: &str) -> bool {
    names_a_person(text) && text.trim() != PLACEHOLDER
}

/// Whether a field of an OpenLab file names a person (`PERSON_FIELDS`): by its whole path, then with the names in its
/// brackets left out, then by its last part.
fn names_person(field: &str) -> bool {
    PERSONS.contains(field)
        || field.contains('[')
            && PERSONS.contains(pattern!(Regex, r"\[.*\]").replace(field, "").as_ref())
        || PERSONS.contains(field.rsplit('/').next().unwrap_or(""))
}

/// The person fields of an OpenLab XML file: each field `PERSON_FIELDS` names whose text is a login (`login`) and not
/// markup escaped as text, as placed values the cleaner masks.
pub fn written_values<'a>(data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let source = Text::from_xml(data)?;
    Ok(scan_fields(&source)?
        .into_iter()
        .filter(|&(_, _, ref field, text)| {
            names_person(field) && !text.starts_with("&lt;") && login(&crate::html::unescape(text))
        })
        .map(|(start, end, _, _)| Value::placed_encoded(data, start, end, true, source.encoding))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn bare_tags_and_the_fallback_scan_the_same_markup() {
        let tags = pattern!(Regex, XML_TAG);
        let mut locs = tags.capture_locations();
        let mut attrs = Vec::new();
        let text = "<m a = 'x>y' n:q='W' /><odd 属性='字'></odd><!-- <skip> --><a>A</a><b c='v' /><d/><bad /<x:y><读取>Z</读取></x:y><tail";
        let mut end = 0;
        for capture in tags.captures_iter(text) {
            let tag = next_tag(text, end, tags, &mut locs, &mut attrs).unwrap();
            let full = capture.get(0).unwrap();
            assert_eq!((tag.start, tag.end), (full.start(), full.end()));
            assert_eq!(tag.name, capture.get(2).map(|m| m.as_str()));
            assert_eq!(tag.closing, capture.get(1).is_some_and(|m| !m.is_empty()));
            assert_eq!(tag.single, capture.get(4).is_some_and(|m| !m.is_empty()));
            let expected: Vec<_> = capture
                .get(3)
                .into_iter()
                .flat_map(|part| {
                    pattern!(Regex, XML_ATTRIBUTE)
                        .captures_iter(part.as_str())
                        .map(move |attr| {
                            let val = attr.get(2).or_else(|| attr.get(3)).unwrap();
                            (
                                attr.get(1).unwrap().as_str(),
                                part.start() + val.start(),
                                val.as_str(),
                            )
                        })
                })
                .collect();
            assert_eq!(attrs, expected);
            end = tag.end;
        }
        assert!(next_tag(text, end, tags, &mut locs, &mut attrs).is_none());
    }

    #[test]
    fn fields_point_to_original_bytes_around_non_ascii_text() {
        let xml =
            r#"<Root><Parameter><ID>校</ID><Value Name="值">C:\数据</Value></Parameter></Root>"#;
        let utf16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let cases = [
            (xml.as_bytes().to_vec(), false, "\u{e6}\u{a0}\u{a1}"),
            (utf16(xml), true, "校"),
            ([&b"\xff\xfe"[..], &utf16(xml)].concat(), true, "校"),
        ];
        for (data, wide, label) in cases {
            let encode = |s: &str| {
                if wide {
                    utf16(s)
                } else {
                    s.as_bytes().to_vec()
                }
            };
            let source = Text::from_xml(&data).unwrap();
            let spans: BTreeMap<String, &[u8]> = scan_fields(&source)
                .unwrap()
                .into_iter()
                .map(|(a, b, key, _)| (key, &data[a..b]))
                .collect();
            assert_eq!(
                spans[&format!("Parameter[{label}]/Value")],
                encode("C:\\\u{6570}\u{636e}")
            );
            assert_eq!(spans["@Name"], encode("\u{503c}"));
        }
    }
}
