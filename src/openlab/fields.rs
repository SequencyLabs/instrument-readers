use crate::written::{Encoding, Error, Kept, MaskEncoding, UNCLASSIFIED, UNGIVEN, Value, pattern};
use regex::Regex;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use unicode_casefold::UnicodeCaseFold;
const PERSON: &str = "person";
const TYPED: &str = "typed";
const KEPT: &str = "kept";
const FIELDS: &[(&str, &str)] = &[
    ("Username", PERSON),
    ("UserName", PERSON),
    ("CreatedByUser", PERSON),
    ("ModifiedByUser", PERSON),
    ("RunOperator", PERSON),
    ("Analyst", PERSON),
    ("Reviewer", PERSON),
    ("Approver", PERSON),
    ("SignedBy", PERSON),
    ("creator", PERSON),
    ("lastModifiedBy", PERSON),
    ("@LastModifiedBy", PERSON),
    ("@CreatedBy", PERSON),
    ("@Operator", PERSON),
    ("@Username", PERSON),
    ("@UserName", PERSON),
    ("Parameter[ID_Method_CreatedBy]/Value", PERSON),
    ("Parameter[ID_Method_ModifiedBy]/Value", PERSON),
    ("CustomField[CreatedByUserDisplayName]/Value", PERSON),
    ("SampleName", TYPED),
    ("@SampleName", TYPED),
    ("SampleDescription", TYPED),
    ("@SampleDescription", TYPED),
    ("SampleLabel", TYPED),
    ("@SampleLabel", TYPED),
    ("ExpectedBarcode", TYPED),
    ("@ExpectedBarcode", TYPED),
    ("SequenceName", TYPED),
    ("@SequenceName", TYPED),
    ("DataFileName", TYPED),
    ("anyType/Description", TYPED),
    ("anyType/Label", TYPED),
    ("IdentParam/Name", TYPED),
    ("IdentParam/Description", TYPED),
    ("DocInfo/Description", TYPED),
    ("CustomField/Value", TYPED),
    ("ProjectID", TYPED),
    ("LimsID", TYPED),
    ("ClientName", TYPED),
    ("Comment", TYPED),
    ("Comments", TYPED),
    ("@Comment", TYPED),
    ("Note", TYPED),
    ("Notes", TYPED),
    ("Reason", TYPED),
    ("subject", TYPED),
    ("description", TYPED),
    ("keywords", TYPED),
    ("Name", KEPT),
    ("Description", KEPT),
    ("Value", KEPT),
    ("Version", KEPT),
    ("Algorithm", KEPT),
    ("Dil", KEPT),
    ("Mult", KEPT),
    ("OriginalFilePath", KEPT),
    ("Path", KEPT),
    ("ExternalResultPath", KEPT),
    ("ContentIntegrity", KEPT),
    ("ContentType", KEPT),
    ("SourceType", KEPT),
    ("AcquisitionSoftware", KEPT),
    ("FirmwareRevision", KEPT),
    ("Manufacturer", KEPT),
    ("PartNo", KEPT),
    ("SerialNo", KEPT),
    ("ProdNo", KEPT),
    ("InjectionSourceInfo", KEPT),
    ("InjectorPosition", KEPT),
    ("Message", KEPT),
    ("Status", KEPT),
    ("Position", KEPT),
    ("ChannelName", KEPT),
    ("DetectorName", KEPT),
    ("DeviceName", KEPT),
    ("Type", KEPT),
    ("Application", KEPT),
    ("FromNamespace", KEPT),
    ("ToNamespace", KEPT),
    ("DeletionOrigin", KEPT),
    ("DeletionType", KEPT),
    ("Technique", KEPT),
    ("PackagingMode", KEPT),
    ("BracketingMode", KEPT),
    ("SampleBracketingType", KEPT),
    ("DocID", KEPT),
    ("CompoundName", KEPT),
    ("DataAnalysisSoftware", KEPT),
    ("Integrator", KEPT),
    ("ManualModification", KEPT),
    ("NoiseType", KEPT),
    ("Category", KEPT),
    ("TransformationState", KEPT),
    ("TransformationChainState", KEPT),
    ("ExpectedSignal", KEPT),
    ("QuantitationType", KEPT),
    ("SpectraConfirmResult", KEPT),
    ("BaselineCode", KEPT),
    ("BaselineModel", KEPT),
    ("AcquisitionMethod", KEPT),
    ("AnalysisMethod", KEPT),
    ("BracketType", KEPT),
    ("DescriptionId", KEPT),
    ("DescriptionName", KEPT),
    ("HashKey", KEPT),
    ("LocationId", KEPT),
    ("LocationName", KEPT),
    ("RunType", KEPT),
    ("SampleType", KEPT),
    ("TriggerType", KEPT),
    ("Vial", KEPT),
    ("_x003C_SequenceActionType_x003E_k__BackingField", KEPT),
    ("InjectionSource", KEPT),
    ("InjectionVolumeUnits", KEPT),
    ("Encoding", KEPT),
    ("Units", KEPT),
    ("@unit", KEPT),
    ("@val", KEPT),
    ("@id", KEPT),
    ("@ver", KEPT),
    ("@Name", KEPT),
    ("@Description", KEPT),
    ("@Algorithm", KEPT),
    ("@calibPeakRole", KEPT),
    ("@InjectorPosition", KEPT),
    ("@BracketingType", KEPT),
    ("@InstrumentName", KEPT),
    ("@SampleType", KEPT),
    ("@AcqMethodName", KEPT),
    ("@DaMethodName", KEPT),
    ("@RawDataFileName", KEPT),
    ("@InjectionId", KEPT),
    ("@SampleSetupId", KEPT),
    ("@key", KEPT),
    ("@schemaversion", KEPT),
    ("@type", KEPT),
    ("@nil", KEPT),
    ("title", KEPT),
    ("CustomField[Column2]/Value", KEPT),
    ("CustomField[InternalModuleId]/Value", KEPT),
    ("CustomField[OriginalApplicationName]/Value", KEPT),
    ("CustomField[IsCombined]/Value", KEPT),
    ("CustomField[CalibrationGroupsAreCorrect]/Value", KEPT),
];
static RULES: std::sync::LazyLock<BTreeMap<&str, &str>> =
    std::sync::LazyLock::new(|| FIELDS.iter().copied().collect());
const XML_TAG: &str = r#"(?s)<!--.*?-->|<!\[CDATA\[.*?\]\]>|<[?!][^>]*>|<(/?)([^\s/>]+)((?:\s+[^\s=/>]+\s*=\s*(?:\"[^\"]*\"|'[^']*'))*)\s*(/?)>"#;
const XML_ATTRIBUTE: &str = r#"([^\s=]+)\s*=\s*(?:\"([^\"]*)\"|'([^']*)')"#;
const NUMBER: &str = r#"[-+\d.eE:TZ ,/;]*|[0-9a-fA-F-]{32,36}|true|false|True|False"#;
const DRIVE_PATH: &str =
    r#"[A-Za-z]:[\\/](?:[^<>"'&\r\n]|&(?:amp|apos|#0*3[89]|#[xX]0*2[67]);|'[^<>"'&/\s])*"#;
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
fn scan_paths(source: &Text<'_>) -> Vec<(usize, usize)> {
    let text = source.text.as_ref();
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(m) = pattern!(Regex, DRIVE_PATH).find_at(text, at) {
        if m.start() > 0 && text.as_bytes()[m.start() - 1].is_ascii_alphabetic() {
            at = m.start() + 1;
            continue;
        }
        let end = path_end(text, m.start()).max(m.end());
        spans.push((source.at(m.start()), source.at(end)));
        at = end;
    }
    spans
}

/// Where a path that starts at `start` of an XML `text` ends, by where it sits: in a comment or a CDATA section, at
/// its end; in an element's text, at the next tag; in an attribute, at its quote (`DRIVE_PATH`, which this returns
/// `start` for). A line break ends it anywhere. A path in a comment or in text may hold any character but those, such
/// as a raw & or an apostrophe and a space, so no part of it is left.
fn path_end(text: &str, start: usize) -> usize {
    let before = &text[..start];
    let opened = |open: &str, close: &str| {
        before
            .rfind(open)
            .is_some_and(|o| before.rfind(close).is_none_or(|c| c < o))
    };
    let close = if opened("<!--", "-->") {
        "-->"
    } else if opened("<![CDATA[", "]]>") {
        "]]>"
    } else if before
        .rfind('<')
        .is_none_or(|lt| before.rfind('>').is_some_and(|gt| gt > lt))
    {
        "<"
    } else {
        return start;
    };
    let rest = &text[start..];
    let stop = [rest.find(close), rest.find(['\r', '\n'])]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(rest.len());
    start + rest[..stop].trim_end().len()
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

/// The rule `FIELDS` gives a field of the OpenLab file `name`, lowercase: by its whole path, then with the names in
/// its brackets left out, then by its last part.
fn rule_of(name: &str, field: &str) -> Option<&'static str> {
    let injection = name.ends_with("/injectionacaml");
    let sequence = name.contains(".sqx!");
    let rule = |field: &str| match field {
        "DocInfo/Description" if injection => Some(KEPT),
        "coreProperties/title" if sequence => Some(TYPED),
        _ => RULES.get(field).copied(),
    };
    rule(field)
        .or_else(|| {
            field
                .contains('[')
                .then(|| pattern!(Regex, r"\[.*\]").replace(field, ""))
                .and_then(|s| rule(&s))
        })
        .or_else(|| rule(field.rsplit('/').next().unwrap_or("")))
}

/// Whether the cleaner masks a field of rule `rule` that holds `text`: what names a person or what one typed, unless
/// it is markup escaped as text.
fn masked(rule: Option<&str>, text: &str) -> bool {
    matches!(rule, Some(PERSON | TYPED)) && !text.starts_with("&lt;")
}

/// Each string of an XML file as its software wrote it: each element's text and attribute value, by its path of element
/// names, with the name of a field its parent names written as `[]`, since a lab may name one, and each comment's and
/// CDATA section's text.
pub(crate) fn kept_strings(data: &[u8]) -> Result<Vec<Kept>, Error> {
    let source = Text::from_xml(data)?;
    let encoding = if data.starts_with(b"\xff\xfe") {
        Encoding::Utf16Le
    } else if data.starts_with(b"\xfe\xff") || data.first() == Some(&0) {
        Encoding::Utf16Be
    } else if data.get(1) == Some(&0) {
        Encoding::Utf16Le
    } else {
        Encoding::Utf8
    };
    let kept = |field: String, start: usize, end: usize| Kept {
        xml: true,
        ..Kept::new(field, start, end, encoding)
    };
    let mut out: Vec<Kept> = scan_fields(&source)?
        .into_iter()
        .map(|(start, end, field, _)| {
            kept(
                pattern!(Regex, r"\[[^\]]*\]")
                    .replace_all(&field, "[]")
                    .into_owned(),
                start,
                end,
            )
        })
        .collect();
    for m in pattern!(Regex, r"(?s)<!--(.*?)-->|<!\[CDATA\[(.*?)\]\]>").captures_iter(&source.text)
    {
        for (group, field) in [(1, "comment"), (2, "CDATA")] {
            if let Some(g) = m.get(group) {
                out.push(kept(field.into(), source.at(g.start()), source.at(g.end())));
            }
        }
    }
    Ok(out)
}

pub fn written_values<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let whole = [
        ".acaml",
        "/injectionacaml",
        "/injection.acmd",
        "/samplelistpart",
    ]
    .iter()
    .any(|s| name.ends_with(s));
    let source = Text::from_xml(data)?;
    let mut out = Vec::new();
    for (start, end, field, text) in scan_fields(&source)? {
        let rule = rule_of(name, &field);
        if rule.is_none() && whole && !pattern!(Regex, &format!(r"\A(?:{NUMBER})\z")).is_match(text)
        {
            return Err(Error::Refused(UNCLASSIFIED));
        }
        if masked(rule, text) {
            out.push(Value::placed_encoded(
                data,
                start,
                end,
                rule == Some(PERSON) && login(&crate::html::unescape(text)),
                source.encoding,
            ));
        }
    }
    out.extend(
        scan_paths(&source)
            .into_iter()
            .map(|(a, b)| Value::placed_encoded(data, a, b, false, source.encoding)),
    );
    if name.ends_with(".acaml") {
        let parsed = super::parse_acaml(data)?;
        let mut given = BTreeSet::new();
        for v in &out {
            let value = std::str::from_utf8(v.value).map_err(|e| Error::Invalid(e.to_string()))?;
            given.insert(crate::html::unescape(value).trim().to_owned());
        }
        if parsed
            .logins
            .iter()
            .chain(parsed.injections.iter().map(|i| &i.sample_name))
            .any(|s| !s.is_empty() && !given.contains(s))
        {
            return Err(Error::Refused(UNGIVEN));
        }
    }
    Ok(out)
}

/// Where each field of the OpenLab XML file `name`, lowercase, sits that the cleaner keeps as it was written, such as
/// a module's or a method's name or a message the software wrote: every element's text and attribute value it does
/// not mask (`written_values`), as byte offsets in `data`. Text outside every field, such as a comment, is in none.
pub fn kept_fields(name: &str, data: &[u8]) -> Result<Vec<(usize, usize)>, Error> {
    let source = Text::from_xml(data)?;
    Ok(scan_fields(&source)?
        .into_iter()
        .filter(|(_, _, field, text)| !masked(rule_of(name, field), text))
        .map(|(start, end, _, _)| (start, end))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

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
                encode(r"C:\数据")
            );
            assert_eq!(spans["@Name"], encode("值"));
            let paths: Vec<&[u8]> = scan_paths(&source)
                .into_iter()
                .map(|(a, b)| &data[a..b])
                .collect();
            assert_eq!(paths, [encode(r"C:\数据")]);
        }
    }
}
