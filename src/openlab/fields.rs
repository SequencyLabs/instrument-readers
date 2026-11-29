use crate::written::{Error, UNCLASSIFIED, UNGIVEN, Value, pattern};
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
const INJECTION_FIELDS: &[(&str, &str)] = &[("DocInfo/Description", KEPT)];
const SEQUENCE_FIELDS: &[(&str, &str)] = &[("coreProperties/title", TYPED)];
const XML_TAG: &str = r#"(?s)<!--.*?-->|<!\[CDATA\[.*?\]\]>|<[?!][^>]*>|<(/?)([^\s/>]+)((?:\s+[^\s=/>]+\s*=\s*(?:\"[^\"]*\"|'[^']*'))*)\s*(/?)>"#;
const XML_ATTRIBUTE: &str = r#"([^\s=]+)\s*=\s*(?:\"([^\"]*)\"|'([^']*)')"#;
const NUMBER: &str = r#"[-+\d.eE:TZ ,/;]*|[0-9a-fA-F-]{32,36}|true|false|True|False"#;
const DRIVE_PATH: &str = r#"[A-Za-z]:[\\/][^<>\"'&\r\n]*"#;
const PLACEHOLDER: &str = "TODO: need user name here";

/// Offset of each decoded UTF-8 boundary in the original Latin-1 or UTF-16LE view.
pub(crate) struct Text<'a> {
    pub text: Cow<'a, str>,
    offsets: Vec<usize>,
}
impl<'a> Text<'a> {
    pub(crate) fn utf16(data: &[u8], start: usize) -> Result<Self, Error> {
        let text = crate::binary::utf16(data, u16::from_le_bytes)
            .ok_or_else(|| Error::Invalid("not UTF-16".into()))?;
        if text.chars().count() * 2 != data.len() {
            return Err(Error::Invalid("not UTF-16 of the basic plane".into()));
        }
        Ok(Self::mapped(text, start, 2))
    }
    fn mapped(text: String, start: usize, width: usize) -> Self {
        let mut offsets = vec![0; text.len() + 1];
        for (i, (p, _)) in text.char_indices().enumerate() {
            offsets[p] = start + width * i;
        }
        offsets[text.len()] = start + width * text.chars().count();
        Self {
            text: text.into(),
            offsets,
        }
    }
    fn from_xml(data: &'a [u8]) -> Result<Self, Error> {
        if let Some(rest) = data.strip_prefix(b"\xff\xfe") {
            return Self::utf16(rest, 2);
        }
        if data.get(1) == Some(&0) {
            return Self::utf16(data, 0);
        }
        if data.is_ascii() {
            return Ok(Self {
                text: std::str::from_utf8(data)
                    .map_err(|e| Error::Invalid(e.to_string()))?
                    .into(),
                offsets: vec![],
            });
        }
        Ok(Self::mapped(crate::binary::latin_1(data), 0, 1))
    }
    pub(crate) fn at(&self, i: usize) -> usize {
        self.offsets.get(i).copied().unwrap_or(i)
    }
}

type Field = (usize, usize, String, String);
const BLANK: [char; 4] = [' ', '\t', '\r', '\n'];
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn scan_fields(source: &Text<'_>) -> Result<Vec<Field>, Error> {
    let mut frames: Vec<(&str, &str)> = Vec::new();
    let mut fields = Vec::new();
    let mut end = 0;
    let attr = pattern!(Regex, XML_ATTRIBUTE);
    for tag in pattern!(Regex, XML_TAG).captures_iter(&source.text) {
        let Some(full) = tag.get(0) else { continue };
        let body = &source.text[end..full.start()];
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
                value.into(),
            ));
        }
        end = full.end();
        let Some(name) = tag.get(2) else {
            continue;
        };
        if tag.get(1).is_some_and(|m| !m.is_empty()) {
            frames
                .pop()
                .ok_or_else(|| Error::Invalid("unmatched closing XML tag".into()))?;
            continue;
        }
        let mut named = "";
        if let Some(attrs) = tag.get(3) {
            for a in attr.captures_iter(attrs.as_str()) {
                if let (Some(key), Some(val)) = (a.get(1), a.get(2).or_else(|| a.get(3))) {
                    if key.as_str() == "Name" {
                        named = val.as_str();
                    }
                    if !key.as_str().starts_with("xmlns")
                        && !val.as_str().trim_matches(BLANK).is_empty()
                    {
                        fields.push((
                            source.at(attrs.start() + val.start()),
                            source.at(attrs.start() + val.end()),
                            format!("@{}", local(key.as_str())),
                            val.as_str().into(),
                        ));
                    }
                }
            }
        }
        if tag.get(4).is_none_or(|m| m.is_empty()) {
            frames.push((local(name.as_str()), named));
        }
    }
    Ok(fields)
}
fn scan_paths(source: &Text<'_>) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(m) = pattern!(Regex, DRIVE_PATH).find_at(&source.text, at) {
        if m.start() > 0 && source.text.as_bytes()[m.start() - 1].is_ascii_alphabetic() {
            at = m.start() + 1;
            continue;
        }
        spans.push((source.at(m.start()), source.at(m.end())));
        at = m.end();
    }
    spans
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

pub fn written_values<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let whole = [
        ".acaml",
        "/injectionacaml",
        "/injection.acmd",
        "/samplelistpart",
    ]
    .iter()
    .any(|s| name.ends_with(s));
    let mut rules: BTreeMap<_, _> = FIELDS.iter().copied().collect();
    if name.ends_with("/injectionacaml") {
        rules.extend(INJECTION_FIELDS.iter().copied());
    }
    if name.contains(".sqx!") {
        rules.extend(SEQUENCE_FIELDS.iter().copied());
    }
    let source = Text::from_xml(data)?;
    let mut out = Vec::new();
    for (start, end, field, text) in scan_fields(&source)? {
        let unnamed = pattern!(Regex, r"\[.*\]").replace(&field, "");
        let last = field.rsplit('/').next().unwrap_or("");
        let rule = [field.as_str(), unnamed.as_ref(), last]
            .into_iter()
            .find_map(|key| rules.get(key).copied());
        if rule.is_none()
            && whole
            && !pattern!(Regex, &format!(r"\A(?:{NUMBER})\z")).is_match(&text)
        {
            return Err(Error::Refused(UNCLASSIFIED));
        }
        if matches!(rule, Some(PERSON | TYPED)) && !text.starts_with("&lt;") {
            out.push(Value::placed(
                data,
                start,
                end,
                rule == Some(PERSON) && login(&crate::html::unescape(&text)),
            ));
        }
    }
    out.extend(
        scan_paths(&source)
            .into_iter()
            .map(|(a, b)| Value::placed(data, a, b, false)),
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

#[cfg(test)]
mod tests {
    use super::*;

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
