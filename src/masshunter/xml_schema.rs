//! Byte-complete, fail-closed schema reader and masker for Agilent MassHunter XML files.
//!
//! Parses every MassHunter XML document (all 23 outer schemas and 9 embedded escaped-XML schemas)
//! strictly against the closed element/attribute tables in `xml_tables.rs` and closed vendor
//! vocabularies in `xml_vocab.rs`. Every byte in `[0..data.len())` is assigned to a typed
//! [`ByteSpan`], and any unknown root element, element path, attribute, namespace declaration,
//! prefix, comment, processing instruction, `SampleInfo` field name, `Method` parameter ID,
//! `DSRdlReport` parameter ID, `NewDataSet` section ID, `DeviceConfigInformation` resource ID,
//! non-numeric value in a numeric field, or out-of-vocabulary ASCII text fails closed.

use roxmltree::{Document, Node, ParsingOptions};

use super::types::{
    ByteSpan, FieldKind, MaskSpan, ParsedFile, StringEncoding, StringRole, contains_windows_path,
};
use super::xml_tables::{
    ATTR_RULES, ELEMENT_RULES, KNOWN_COMMENTS, METHOD_PARAM_IDS, SAMPLE_INFO_FIELDS, ValueRule,
    XMLSPY_DEVELOPER_COMMENT, method_param_value_rule,
};
use super::xml_vocab::{
    DEVCFG_PARAM_RULES, DSRDL_PARAM_ENUMS, DSRDL_PARAM_IDS, DSRDL_PARAM_ZH_ENUMS, DevCfgParamKind,
    LOCALIZED_ASCII_VALUES, LOCALIZED_ZH_VALUES, METHOD_PARAM_ENUMS, NEWDATASET_ENUMS,
    NEWDATASET_SECTION_IDS, VENDOR_EXACT_VALUES,
};
use crate::error::{InstrumentError, Result};

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";
const UTF16_XML_DECL_LOWER: &str = "<?xml version=\"1.0\" encoding=\"utf-16\"?>";
const UTF16_XML_DECL_UPPER: &str = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>";
const XSI_NS: &str = "http://www.w3.org/2001/XMLSchema-instance";
const XSD_NS: &str = "http://www.w3.org/2001/XMLSchema";
const DSRDL_NS: &str = "http://tempuri.org/DSRdlReport.xsd";
const DATAFILE_REPORT_NS: &str = "http://tempuri.org/DataFileReport.xsd";

fn invalid(msg: impl Into<String>) -> InstrumentError {
    InstrumentError::InvalidMassHunter(msg.into())
}

/// Parses a MassHunter XML file byte-for-byte against the closed MassHunter schemas.
///
/// Every byte of `data` is assigned to a typed [`ByteSpan`]. [`ParsedFile::mask_spans`] lists
/// every byte range whose semantic role requires in-place masking, and [`ParsedFile::text_spans`]
/// lists every kept localized text span with its XML escape depth (1 for outer XML, 2 for
/// embedded escaped XML) for `written::texts`.
pub fn parse_xml_file(data: &[u8]) -> Result<ParsedFile> {
    let (bom_len, body) = match data.strip_prefix(UTF8_BOM) {
        Some(rest) => (UTF8_BOM.len(), rest),
        None => (0, data),
    };
    let text = std::str::from_utf8(body)
        .map_err(|e| invalid(format!("MassHunter XML is not valid UTF-8: {e}")))?;

    let mut value_spans = Vec::new();
    let mut mask_spans = Vec::new();
    let mut text_spans = Vec::new();
    parse_document(
        data,
        text,
        bom_len,
        1,
        None,
        &mut value_spans,
        &mut mask_spans,
        &mut text_spans,
    )?;

    let spans = build_verified_spans(data, value_spans)?;
    let parsed = ParsedFile {
        len: data.len(),
        spans,
        mask_spans,
        text_spans,
    };
    parsed.verify_full_coverage()?;
    Ok(parsed)
}

#[allow(clippy::too_many_arguments)]
fn parse_document(
    outer_data: &[u8],
    text: &str,
    base_offset: usize,
    xml_depth: u8,
    expected_embedded: Option<&[&str]>,
    value_spans: &mut Vec<ByteSpan>,
    mask_spans: &mut Vec<MaskSpan>,
    text_spans: &mut Vec<(usize, usize, u8)>,
) -> Result<()> {
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            ..ParsingOptions::default()
        },
    )
    .map_err(|e| invalid(format!("malformed MassHunter XML: {e}")))?;
    if text.contains("<![CDATA[") {
        return Err(invalid(format!(
            "unexpected CDATA section at byte {}",
            base_offset + text.find("<![CDATA[").unwrap_or(0)
        )));
    }

    for node in doc.root().descendants() {
        if node.is_pi() {
            return Err(invalid(format!(
                "unexpected XML processing instruction at byte {}",
                base_offset + node.range().start
            )));
        }
        if node.is_comment() {
            let body = node.text().unwrap_or("").trim();
            if KNOWN_COMMENTS.binary_search(&body).is_ok() {
                continue;
            }
            if is_xmlspy_developer_comment(body) {
                let raw = &text[node.range()];
                if let Some(inner) = raw.strip_prefix("<!--").and_then(|s| s.strip_suffix("-->")) {
                    let lead = inner.len() - inner.trim_start_matches(is_xml_ws).len();
                    let trimmed = inner[lead..].trim_end_matches(is_xml_ws);
                    let start = base_offset + node.range().start + 4 + lead;
                    let end = start + trimmed.len();
                    if start < end {
                        value_spans.push(ByteSpan {
                            start,
                            end,
                            kind: FieldKind::String(StringEncoding::Utf8, StringRole::LabTyped),
                        });
                        mask_spans.push(MaskSpan {
                            start,
                            end,
                            personal: false,
                        });
                    }
                    continue;
                }
            }
            return Err(invalid(format!(
                "unknown XML comment at byte {}",
                base_offset + node.range().start
            )));
        }
    }

    let root = doc.root_element();
    verify_prolog_and_epilog(text, root.range())?;

    let root_tag = root.tag_name().name();
    if let Some(allowed) = expected_embedded
        && !allowed.contains(&root_tag)
    {
        return Err(invalid(format!(
            "unexpected embedded MassHunter XML root <{root_tag}>"
        )));
    }
    if lookup_element(root_tag, root_tag).is_none() {
        return Err(invalid(format!(
            "unknown MassHunter XML root element <{root_tag}>"
        )));
    }

    let mut path_stack: Vec<&str> = Vec::with_capacity(16);
    walk_element(
        outer_data,
        text,
        base_offset,
        xml_depth,
        root,
        root_tag,
        expected_embedded.is_none(),
        &mut path_stack,
        value_spans,
        mask_spans,
        text_spans,
    )
}

fn is_xmlspy_developer_comment(body: &str) -> bool {
    body == XMLSPY_DEVELOPER_COMMENT
        || (body.len() == XMLSPY_DEVELOPER_COMMENT.len() && body.bytes().all(|b| b == b'X'))
}

/// Validates that bytes outside the root element consist strictly of XML whitespace, an optional
/// leading UTF-8 XML declaration, and already-validated XML comments.
fn verify_prolog_and_epilog(text: &str, root_range: std::ops::Range<usize>) -> Result<()> {
    let mut prolog = text[..root_range.start].trim_start_matches(is_xml_ws);
    if prolog.starts_with("<?xml") {
        let end = prolog
            .find("?>")
            .ok_or_else(|| invalid("unterminated XML declaration"))?
            + 2;
        if !is_vendor_xml_declaration(&prolog[..end]) {
            return Err(invalid("unexpected XML declaration"));
        }
        prolog = &prolog[end..];
    }
    verify_only_ws_and_comments(prolog)?;
    verify_only_ws_and_comments(&text[root_range.end..])
}

/// Whether `decl` is one of the XML declarations Agilent software writes, byte for byte: version 1.0, with or
/// without a UTF-8 or UTF-16 encoding and a standalone flag. Any other declaration holds text no field accounts for.
fn is_vendor_xml_declaration(decl: &str) -> bool {
    let Some(rest) = decl.strip_prefix("<?xml version=\"1.0\"") else {
        return false;
    };
    let rest = ["utf-8", "UTF-8", "utf-16", "UTF-16"]
        .iter()
        .find_map(|e| rest.strip_prefix(&format!(" encoding=\"{e}\"")))
        .unwrap_or(rest);
    let rest = ["yes", "no"]
        .iter()
        .find_map(|v| rest.strip_prefix(&format!(" standalone=\"{v}\"")))
        .unwrap_or(rest);
    rest == "?>"
}

fn verify_only_ws_and_comments(mut slice: &str) -> Result<()> {
    loop {
        slice = slice.trim_start_matches(is_xml_ws);
        if slice.is_empty() {
            return Ok(());
        }
        if let Some(rest) = slice.strip_prefix("<!--") {
            let Some(end) = rest.find("-->") else {
                return Err(invalid("unterminated XML comment"));
            };
            slice = &rest[end + 3..];
        } else {
            return Err(invalid("unexpected tokens outside root XML element"));
        }
    }
}

/// Validates element namespace declarations and confirms the opening tag uses no namespace prefix.
fn verify_element_namespaces_and_prefix(
    doc_text: &str,
    node: Node<'_, '_>,
    root_tag: &str,
) -> Result<()> {
    let tag = node.tag_name().name();
    let raw = &doc_text[node.range()];
    let after_lt = raw
        .strip_prefix('<')
        .ok_or_else(|| invalid("malformed XML opening tag"))?;
    let name_end = after_lt
        .find(|c: char| is_xml_ws(c) || matches!(c, '>' | '/'))
        .ok_or_else(|| invalid("unterminated XML opening tag"))?;
    if &after_lt[..name_end] != tag {
        return Err(invalid(format!(
            "unexpected prefixed XML element tag <{}>",
            &after_lt[..name_end]
        )));
    }

    for ns in node.namespaces() {
        let allowed = match (ns.name(), ns.uri()) {
            (None, DSRDL_NS) => root_tag == "DSRdlReport",
            (None, DATAFILE_REPORT_NS) => root_tag == "DataFileMethodReport",
            (Some("xsd"), XSD_NS) | (Some("xsi"), XSI_NS) => true,
            _ => false,
        };
        if !allowed {
            return Err(invalid(format!(
                "unknown XML namespace declaration {:?}={:?} on {root_tag}",
                ns.name(),
                ns.uri()
            )));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn walk_element<'a>(
    outer_data: &[u8],
    doc_text: &str,
    base_offset: usize,
    xml_depth: u8,
    node: Node<'a, 'a>,
    root_tag: &str,
    allow_embedded: bool,
    path_stack: &mut Vec<&'a str>,
    value_spans: &mut Vec<ByteSpan>,
    mask_spans: &mut Vec<MaskSpan>,
    text_spans: &mut Vec<(usize, usize, u8)>,
) -> Result<()> {
    verify_element_namespaces_and_prefix(doc_text, node, root_tag)?;

    let tag = node.tag_name().name();
    if root_tag == "Method" && tag == "ParameterSet" {
        let valid_parent = matches!(
            path_stack.as_slice(),
            ["Method", "Method"]
                | ["Method", "QualDAmethodPSetGroup"]
                | [.., "Parameters"]
                | [.., "Parameter", "Value"]
        );
        if !valid_parent {
            return Err(invalid(format!(
                "unexpected <ParameterSet> placement under {}",
                path_stack.join("/")
            )));
        }
    }

    path_stack.push(tag);
    let schema_path = normalized_path(root_tag, path_stack);
    let Some(elem_rule) = lookup_element(root_tag, &schema_path) else {
        let full = path_stack.join("/");
        path_stack.pop();
        return Err(invalid(format!(
            "unknown MassHunter XML element {root_tag}::{full}"
        )));
    };

    if root_tag == "SampleInfo" && schema_path == "SampleInfo/Field" {
        let name_count = node
            .children()
            .filter(|c| c.is_element() && c.tag_name().name() == "Name")
            .count();
        let value_count = node
            .children()
            .filter(|c| c.is_element() && c.tag_name().name() == "Value")
            .count();
        if name_count != 1 || value_count > 1 {
            path_stack.pop();
            return Err(invalid(
                "SampleInfo Field must have exactly one Name and at most one Value",
            ));
        }
        let Some(name) = child_text(node, "Name") else {
            path_stack.pop();
            return Err(invalid("SampleInfo Field missing Name"));
        };
        let key = name.trim();
        if SAMPLE_INFO_FIELDS
            .binary_search_by(|&(k, _)| k.cmp(key))
            .is_err()
        {
            path_stack.pop();
            return Err(invalid(format!("unknown SampleInfo Field Name {key:?}")));
        }
    }

    if root_tag == "DSRdlReport"
        && schema_path == "DSRdlReport/Section"
        && let Some(pid) = child_text(node, "ParameterID")
    {
        let trimmed = pid.trim();
        if !trimmed.is_empty() && DSRDL_PARAM_IDS.binary_search(&trimmed).is_err() {
            path_stack.pop();
            return Err(invalid(format!(
                "unknown DSRdlReport ParameterID {trimmed:?}"
            )));
        }
    }

    if root_tag == "NewDataSet"
        && schema_path == "NewDataSet/SectionInfo"
        && let Some(sid) = child_text(node, "ID")
    {
        let trimmed = sid.trim();
        if !trimmed.is_empty() && NEWDATASET_SECTION_IDS.binary_search(&trimmed).is_err() {
            path_stack.pop();
            return Err(invalid(format!(
                "unknown NewDataSet SectionInfo ID {trimmed:?}"
            )));
        }
    }

    if root_tag == "DeviceConfigInformation" && schema_path == "DeviceConfigInformation/Parameter" {
        let rid = child_text(node, "ResourceID").unwrap_or_default();
        let trimmed = rid.trim();
        if DEVCFG_PARAM_RULES
            .binary_search_by_key(&trimmed, |&(k, _)| k)
            .is_err()
        {
            path_stack.pop();
            return Err(invalid(format!(
                "unknown DeviceConfigInformation Parameter ResourceID {trimmed:?}"
            )));
        }
    }

    if root_tag == "Method"
        && matches!(
            schema_path.as_str(),
            "Method/Parameter" | "ParameterSet/Parameters/Parameter"
        )
        && node.attribute("id").is_none()
        && child_text(node, "DisplayName").as_deref().map(str::trim)
            != Some("False discovery rate threshold")
    {
        path_stack.pop();
        return Err(invalid("Method Parameter missing id attribute"));
    }

    for attr in node.attributes() {
        let attr_name = attr.name();
        let ns_ok = match attr.namespace() {
            None => true,
            Some(XSI_NS) => matches!(attr_name, "noNamespaceSchemaLocation" | "type"),
            Some(_) => false,
        };
        if !ns_ok {
            path_stack.pop();
            return Err(invalid(format!(
                "unknown XML attribute namespace {:?} on {root_tag}::{schema_path}/@{attr_name}",
                attr.namespace()
            )));
        }
        let attr_key = format!("{schema_path}/@{attr_name}");
        let Some(attr_rule) = lookup_attr(root_tag, &attr_key) else {
            path_stack.pop();
            return Err(invalid(format!(
                "unknown MassHunter XML attribute {root_tag}::{attr_key}"
            )));
        };
        if root_tag == "Method"
            && attr_name == "id"
            && matches!(
                schema_path.as_str(),
                "Method/Parameter" | "ParameterSet/Parameters/Parameter"
            )
            && METHOD_PARAM_IDS.binary_search(&attr.value()).is_err()
        {
            path_stack.pop();
            return Err(invalid(format!(
                "unknown MassHunter Method Parameter id {:?}",
                attr.value()
            )));
        }
        let range = attr.range_value();
        let raw_start = base_offset + range.start;
        let raw_end = base_offset + range.end;
        apply_value_rule(
            attr_rule,
            raw_start,
            raw_end,
            &doc_text[range],
            attr.value(),
            root_tag,
            &attr_key,
            None,
            xml_depth,
            value_spans,
            mask_spans,
            text_spans,
        )?;
    }

    let has_child_elements = node.children().any(|c| c.is_element());
    let mut text_nodes = Vec::new();
    for child in node.children() {
        if child.is_text() {
            let range = child.range();
            let raw = &doc_text[range.clone()];
            if !raw.trim().is_empty() {
                text_nodes.push((range, raw, child.text().unwrap_or("")));
            }
        }
    }

    if !text_nodes.is_empty() {
        if elem_rule == ValueRule::EmbeddedXml {
            if !allow_embedded || has_child_elements {
                path_stack.pop();
                return Err(invalid(format!(
                    "unexpected nested embedded XML at {root_tag}::{schema_path}"
                )));
            }
            let expected = expected_embedded_roots(root_tag, &schema_path).ok_or_else(|| {
                invalid(format!(
                    "no embedded schema table for {root_tag}::{schema_path}"
                ))
            })?;
            let raw_start = base_offset + text_nodes[0].0.start;
            let raw_end = base_offset + text_nodes[text_nodes.len() - 1].0.end;
            parse_embedded_xml(
                outer_data,
                raw_start,
                raw_end,
                expected,
                value_spans,
                mask_spans,
                text_spans,
            )?;
        } else {
            let (resolved_rule, context_key) = if elem_rule == ValueRule::Keyed {
                if has_child_elements {
                    (ValueRule::Container, None)
                } else {
                    resolve_keyed_rule(root_tag, &schema_path, node)?
                }
            } else {
                (elem_rule, None)
            };
            if resolved_rule == ValueRule::Container {
                path_stack.pop();
                return Err(invalid(format!(
                    "unexpected text inside container element {root_tag}::{schema_path}"
                )));
            }
            let first = text_nodes[0].0.start;
            let last = text_nodes[text_nodes.len() - 1].0.end;
            let raw_slice = &doc_text[first..last];
            let lead = raw_slice.len() - raw_slice.trim_start_matches(is_xml_ws).len();
            let trimmed_raw = raw_slice[lead..].trim_end_matches(is_xml_ws);
            let raw_start = base_offset + first + lead;
            let raw_end = raw_start + trimmed_raw.len();
            let decoded: String = text_nodes.iter().map(|(_, _, t)| *t).collect();
            let decoded_trimmed = decoded.trim();
            apply_value_rule(
                resolved_rule,
                raw_start,
                raw_end,
                trimmed_raw,
                decoded_trimmed,
                root_tag,
                &schema_path,
                context_key.as_deref(),
                xml_depth,
                value_spans,
                mask_spans,
                text_spans,
            )?;
        }
    }

    for child in node.children().filter(|c| c.is_element()) {
        walk_element(
            outer_data,
            doc_text,
            base_offset,
            xml_depth,
            child,
            root_tag,
            allow_embedded,
            path_stack,
            value_spans,
            mask_spans,
            text_spans,
        )?;
    }

    path_stack.pop();
    Ok(())
}

fn is_xml_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn normalized_path(root_tag: &str, stack: &[&str]) -> String {
    if root_tag == "Method"
        && let Some(pos) = stack.iter().rposition(|&t| t == "ParameterSet")
    {
        return stack[pos..].join("/");
    }
    stack.join("/")
}

fn lookup_element(root: &str, path: &str) -> Option<ValueRule> {
    ELEMENT_RULES
        .binary_search_by(|&(r, p, _)| (r, p).cmp(&(root, path)))
        .ok()
        .map(|i| ELEMENT_RULES[i].2)
}

fn lookup_attr(root: &str, path: &str) -> Option<ValueRule> {
    ATTR_RULES
        .binary_search_by(|&(r, p, _)| (r, p).cmp(&(root, path)))
        .ok()
        .map(|i| ATTR_RULES[i].2)
}

fn expected_embedded_roots(root: &str, path: &str) -> Option<&'static [&'static str]> {
    match (root, path) {
        ("DataFileMethodReport", "DataFileMethodReport/MethodReport/RCDevicesXml") => {
            Some(&["DSRdlReport"])
        }
        ("DataFileMethodReport", "DataFileMethodReport/MethodReport/SCICDevicesXml") => {
            Some(&["NewDataSet"])
        }
        ("ColumnCompMethod", "ColumnCompMethod/ConfigurationXml") => Some(&["ColumnCompConfig"]),
        ("PumpMethod", "PumpMethod/ConfigurationXml") => Some(&["PumpConfig"]),
        ("SamplerMethod", "SamplerMethod/ConfigurationXml")
        | ("SamplerPretreatment", "SamplerPretreatment/ConfigurationXml") => {
            Some(&["SamplerConfig"])
        }
        ("VialSamplerMethod", "VialSamplerMethod/ConfigurationXml")
        | ("VialSamplerPretreatment", "VialSamplerPretreatment/ConfigurationXml") => {
            Some(&["VialSamplerConfig"])
        }
        ("ValveMethod", "ValveMethod/ConfigurationXml") => Some(&["ValveConfig"]),
        ("VwdMethod", "VwdMethod/ConfigurationXml") => Some(&["VwdConfig"]),
        ("InstrConfig", "InstrConfig/instrDevice/VoyModuleList/VoyModule/ConfigXML") => Some(&[
            "ColumnCompConfig",
            "PumpConfig",
            "QTOFConfig",
            "SamplerConfig",
            "ValveConfig",
            "VialSamplerConfig",
            "VwdConfig",
        ]),
        _ => None,
    }
}

fn resolve_keyed_rule(
    root_tag: &str,
    schema_path: &str,
    node: Node<'_, '_>,
) -> Result<(ValueRule, Option<String>)> {
    match (root_tag, schema_path) {
        ("SampleInfo", "SampleInfo/Field/Value") => {
            let field = node
                .parent()
                .ok_or_else(|| invalid("SampleInfo Value has no parent Field"))?;
            let name = child_text(field, "Name")
                .ok_or_else(|| invalid("SampleInfo Field missing Name"))?;
            let key = name.trim();
            let rule = SAMPLE_INFO_FIELDS
                .binary_search_by(|&(k, _)| k.cmp(key))
                .map(|i| SAMPLE_INFO_FIELDS[i].1)
                .map_err(|_| invalid(format!("unknown SampleInfo Field Name {key:?}")))?;
            Ok((rule, Some(key.to_owned())))
        }
        ("DSRdlReport", "DSRdlReport/Section/ParameterValue") => {
            let section = node
                .parent()
                .ok_or_else(|| invalid("DSRdlReport ParameterValue has no parent Section"))?;
            let pid = child_text(section, "ParameterID")
                .ok_or_else(|| invalid("DSRdlReport ParameterValue missing ParameterID"))?;
            let key = pid.trim();
            if DSRDL_PARAM_IDS.binary_search(&key).is_err() {
                return Err(invalid(format!("unknown DSRdlReport ParameterID {key:?}")));
            }
            let rule = match key {
                "PositionDescription_Description"
                | "SolventComposition_Channel1SolventType_SolventName"
                | "SolventComposition_Channel1UserName"
                | "SolventComposition_Channel2UserName" => ValueRule::LabTyped,
                _ => ValueRule::Localized,
            };
            Ok((rule, Some(key.to_owned())))
        }
        ("NewDataSet", "NewDataSet/SectionInfo/Value") => {
            let section = node
                .parent()
                .ok_or_else(|| invalid("NewDataSet Value has no parent SectionInfo"))?;
            let sid = child_text(section, "ID")
                .ok_or_else(|| invalid("NewDataSet SectionInfo missing ID"))?;
            let key = sid.trim();
            if NEWDATASET_SECTION_IDS.binary_search(&key).is_err() {
                return Err(invalid(format!(
                    "unknown NewDataSet SectionInfo ID {key:?}"
                )));
            }
            let rule = if NEWDATASET_ENUMS
                .binary_search_by_key(&key, |&(k, _)| k)
                .is_ok()
            {
                ValueRule::Vendor
            } else {
                ValueRule::Number
            };
            Ok((rule, Some(key.to_owned())))
        }
        ("DeviceConfigInformation", "DeviceConfigInformation/Parameter/Value") => {
            let param = node
                .parent()
                .ok_or_else(|| invalid("DeviceConfigInformation Value has no parent Parameter"))?;
            let rid = child_text(param, "ResourceID")
                .ok_or_else(|| invalid("DeviceConfigInformation Parameter missing ResourceID"))?;
            let key = rid.trim();
            let kind = DEVCFG_PARAM_RULES
                .binary_search_by_key(&key, |&(k, _)| k)
                .map(|i| DEVCFG_PARAM_RULES[i].1)
                .map_err(|_| {
                    invalid(format!(
                        "unknown DeviceConfigInformation Parameter ResourceID {key:?}"
                    ))
                })?;
            let rule = match kind {
                DevCfgParamKind::Number => ValueRule::Number,
                DevCfgParamKind::TagState => ValueRule::Vendor,
                DevCfgParamKind::LabTyped => ValueRule::LabTyped,
                DevCfgParamKind::Path => ValueRule::Path,
            };
            Ok((rule, Some(key.to_owned())))
        }
        (
            "Method",
            "Method/Parameter/Value"
            | "ParameterSet/Parameters/Parameter/Value"
            | "ParameterSet/Parameters/Parameter/Value/String",
        ) => {
            let param = if schema_path.ends_with("/String") {
                node.parent().and_then(|p| p.parent())
            } else {
                node.parent()
            }
            .ok_or_else(|| invalid("Method Value has no enclosing Parameter"))?;
            if let Some(id) = param.attribute("id") {
                if METHOD_PARAM_IDS.binary_search(&id).is_err() {
                    return Err(invalid(format!(
                        "unknown MassHunter Method Parameter id {id:?}"
                    )));
                }
                Ok((method_param_value_rule(id), Some(id.to_owned())))
            } else if child_text(param, "DisplayName").as_deref().map(str::trim)
                == Some("False discovery rate threshold")
            {
                Ok((ValueRule::Number, None))
            } else {
                Err(invalid("Method Parameter missing id attribute"))
            }
        }
        _ => Err(invalid(format!(
            "unhandled keyed MassHunter XML element {root_tag}::{schema_path}"
        ))),
    }
}

fn child_text(parent: Node<'_, '_>, name: &str) -> Option<String> {
    let child = parent
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == name)?;
    let mut out = String::new();
    for t in child.children().filter(|c| c.is_text()) {
        if let Some(s) = t.text() {
            out.push_str(s);
        }
    }
    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn apply_value_rule(
    rule: ValueRule,
    raw_start: usize,
    raw_end: usize,
    raw: &str,
    decoded: &str,
    root_tag: &str,
    where_at: &str,
    context_key: Option<&str>,
    xml_depth: u8,
    value_spans: &mut Vec<ByteSpan>,
    mask_spans: &mut Vec<MaskSpan>,
    text_spans: &mut Vec<(usize, usize, u8)>,
) -> Result<()> {
    if raw_start >= raw_end || decoded.is_empty() {
        return Ok(());
    }
    let kind = match rule {
        ValueRule::Container | ValueRule::EmbeddedXml | ValueRule::Keyed => {
            return Err(invalid(format!(
                "invalid value rule for text at {where_at}"
            )));
        }
        ValueRule::Number if is_uuid(decoded) => {
            mask_spans.push(MaskSpan {
                start: raw_start,
                end: raw_end,
                personal: false,
            });
            FieldKind::String(StringEncoding::Utf8, StringRole::LabTyped)
        }
        ValueRule::Number => {
            if !is_valid_number_value(decoded, where_at, context_key) {
                return Err(invalid(format!(
                    "unexpected non-numeric value {decoded:?} in numeric field {where_at}"
                )));
            }
            FieldKind::Number
        }
        ValueRule::Vendor => {
            if crate::document::contains_han(decoded)
                || contains_windows_path(decoded)
                || !is_valid_vendor_value(decoded, root_tag, where_at, context_key)
            {
                return Err(invalid(format!(
                    "unexpected value in vendor field {root_tag}::{where_at}"
                )));
            }
            FieldKind::String(StringEncoding::Utf8, StringRole::VendorCode)
        }
        ValueRule::Localized => {
            if raw.contains("&#") {
                return Err(invalid(format!(
                    "unexpected character reference in localized vendor field {where_at}"
                )));
            }
            if contains_windows_path(decoded) {
                return Err(invalid(format!(
                    "unexpected Windows path in localized vendor field {where_at}"
                )));
            }
            let trimmed = decoded.trim();
            let valid = if crate::document::contains_han(trimmed) {
                is_valid_localized_zh(trimmed, root_tag, where_at, context_key)
            } else {
                is_valid_localized_ascii(trimmed, root_tag, where_at, context_key)
            };
            if !valid {
                return Err(invalid(format!(
                    "unexpected value {decoded:?} in localized vendor field {root_tag}::{where_at}"
                )));
            }
            text_spans.push((raw_start, raw_end, xml_depth));
            FieldKind::String(StringEncoding::Utf8, StringRole::LocalizedVendor)
        }
        ValueRule::LabTyped => {
            mask_spans.push(MaskSpan {
                start: raw_start,
                end: raw_end,
                personal: false,
            });
            FieldKind::String(StringEncoding::Utf8, StringRole::LabTyped)
        }
        ValueRule::Path => {
            mask_spans.push(MaskSpan {
                start: raw_start,
                end: raw_end,
                personal: false,
            });
            FieldKind::String(StringEncoding::Utf8, StringRole::Path)
        }
        ValueRule::Person => {
            mask_spans.push(MaskSpan {
                start: raw_start,
                end: raw_end,
                personal: true,
            });
            FieldKind::String(StringEncoding::Utf8, StringRole::Person)
        }
    };
    value_spans.push(ByteSpan {
        start: raw_start,
        end: raw_end,
        kind,
    });
    Ok(())
}

/// Validates that a `ValueRule::Number` field holds an ASCII number, boolean, timestamp, or
/// one of the two observed Agilent sentinel tokens.
fn is_valid_number_value(s: &str, where_at: &str, context_key: Option<&str>) -> bool {
    if where_at == "ParameterSet/Parameters/Parameter/Value/IntegrationEventValue/Parameter/Value"
        && s == "OFF"
    {
        return true;
    }
    if context_key == Some("Inj Vol (µl)") && s == "Unknown / Injection Program" {
        return true;
    }
    if matches!(
        s,
        "true" | "false" | "True" | "False" | "NaN" | "INF" | "-INF" | "Infinity" | "-Infinity"
    ) {
        return true;
    }
    is_ascii_number(s) || is_iso_timestamp(s) || is_us_timestamp(s)
}

/// Whether `s` is a GUID, an identifier a numeric field may hold, which is masked rather than kept, or one already
/// masked (all `X`).
fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && (b.iter().all(|&c| c == b'X')
            || b.iter().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    *c == b'-'
                } else {
                    c.is_ascii_hexdigit()
                }
            }))
}

fn is_ascii_number(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = usize::from(matches!(bytes[0], b'+' | b'-'));
    let mut has_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        has_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            has_digit = true;
            i += 1;
        }
    }
    if !has_digit {
        return false;
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        i += 1;
        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }
    i == bytes.len()
}

fn is_iso_timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 19 {
        return false;
    }
    b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && matches!(b[10], b'T' | b' ')
        && b[11..13].iter().all(u8::is_ascii_digit)
        && b[13] == b':'
        && b[14..16].iter().all(u8::is_ascii_digit)
        && b[16] == b':'
        && b[17..19].iter().all(u8::is_ascii_digit)
        && b[19..]
            .iter()
            .all(|&c| c.is_ascii_digit() || matches!(c, b'.' | b'Z' | b'+' | b'-' | b':'))
}

fn is_us_timestamp(s: &str) -> bool {
    let mut parts = s.split_whitespace();
    let Some(date) = parts.next() else {
        return false;
    };
    let mut d = date.split('/');
    let (Some(m), Some(day), Some(y), None) = (d.next(), d.next(), d.next(), d.next()) else {
        return false;
    };
    if !(1..=2).contains(&m.len())
        || !(1..=2).contains(&day.len())
        || y.len() != 4
        || !m.bytes().all(|b| b.is_ascii_digit())
        || !day.bytes().all(|b| b.is_ascii_digit())
        || !y.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    match parts.next() {
        None => true,
        Some(time) => {
            let mut t = time.split(':');
            let (Some(h), Some(min), Some(sec), None) = (t.next(), t.next(), t.next(), t.next())
            else {
                return false;
            };
            if !(1..=2).contains(&h.len())
                || min.len() != 2
                || sec.len() != 2
                || !h.bytes().all(|b| b.is_ascii_digit())
                || !min.bytes().all(|b| b.is_ascii_digit())
                || !sec.bytes().all(|b| b.is_ascii_digit())
            {
                return false;
            }
            match parts.next() {
                None => true,
                Some(ampm) => matches!(ampm, "AM" | "PM") && parts.next().is_none(),
            }
        }
    }
}

fn is_sample_position(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix("Vial ") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return !s.is_empty();
    }
    if let Some((plate, well)) = s.split_once('-') {
        let plate_ok = plate.len() >= 2
            && plate.as_bytes()[0].is_ascii_uppercase()
            && plate.as_bytes()[1..].iter().all(u8::is_ascii_digit);
        let well_ok = well.len() >= 2
            && well.as_bytes()[0].is_ascii_uppercase()
            && well.as_bytes()[1..].iter().all(u8::is_ascii_digit);
        return plate_ok && well_ok;
    }
    false
}

fn is_stream_name(s: &str) -> bool {
    s.strip_prefix("LC ")
        .or_else(|| s.strip_prefix("GC "))
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// Validates every `ValueRule::Vendor` value against its exact closed vocabulary or strict syntax.
/// Unknown fields or out-of-vocabulary values fail closed.
fn is_valid_vendor_value(
    s: &str,
    root_tag: &str,
    where_at: &str,
    context_key: Option<&str>,
) -> bool {
    match (root_tag, where_at, context_key) {
        ("SampleInfo", "SampleInfo/Field/Name", _) => SAMPLE_INFO_FIELDS
            .binary_search_by(|&(k, _)| k.cmp(s))
            .is_ok(),
        ("SampleInfo", "SampleInfo/Field/Value", Some("Sample Type")) => matches!(
            s,
            "Sample"
                | "Blank"
                | "Calibration"
                | "QC"
                | "DoubleBlank"
                | "MatrixBlank"
                | "ResponseCheck"
                | "TuneCheck"
                | "Unknown"
                | "MatrixSpike"
                | "MatrixSpikeDup"
                | "LabBlank"
                | "LCS"
                | "LCSD"
        ),
        ("SampleInfo", "SampleInfo/Field/Value", Some("Balance Override")) => {
            matches!(s, "No Override" | "Override")
        }
        ("SampleInfo", "SampleInfo/Field/Value", Some("Method Type")) => {
            matches!(
                s,
                "Acquisition Only" | "Both Acquisition and DA" | "DA Only"
            )
        }
        ("SampleInfo", "SampleInfo/Field/Value", Some("Plate Code")) => s == "PlateOrVial",
        (
            "SampleInfo",
            "SampleInfo/Field/Value",
            Some("Sample Position" | "Plate Position" | "Rack Position"),
        ) => is_sample_position(s),
        ("SampleInfo", "SampleInfo/Field/Value", Some("StreamInfo"))
        | ("InstrConfig", "InstrConfig/instrumentInfo/DevConfigs/VoyInstrDevice/StreamName", _) => {
            is_stream_name(s)
        }
        ("DSRdlReport", "DSRdlReport/Section/ParameterID", _) => {
            DSRDL_PARAM_IDS.binary_search(&s).is_ok()
        }
        ("Method", "Method/Parameter/@id" | "ParameterSet/Parameters/Parameter/@id", _) => {
            METHOD_PARAM_IDS.binary_search(&s).is_ok()
        }
        (
            "Method",
            "Method/Parameter/Value"
            | "ParameterSet/Parameters/Parameter/Value"
            | "ParameterSet/Parameters/Parameter/Value/String",
            Some(pid),
        ) => METHOD_PARAM_ENUMS
            .binary_search_by_key(&pid, |&(k, _)| k)
            .ok()
            .is_some_and(|i| METHOD_PARAM_ENUMS[i].1.binary_search(&s).is_ok()),
        ("NewDataSet", "NewDataSet/SectionInfo/Value", Some(sid)) => {
            (matches!(sid, "MaxTimeBetweenMS1" | "RefMass") && is_ascii_number(s))
                || NEWDATASET_ENUMS
                    .binary_search_by_key(&sid, |&(k, _)| k)
                    .ok()
                    .is_some_and(|i| NEWDATASET_ENUMS[i].1.binary_search(&s).is_ok())
        }
        ("DeviceConfigInformation", "DeviceConfigInformation/Parameter/Value", Some(_)) => {
            matches!(s, "NotPresent" | "Present")
        }
        _ => VENDOR_EXACT_VALUES
            .binary_search_by(|&(r, p, _)| (r, p).cmp(&(root_tag, where_at)))
            .ok()
            .is_some_and(|i| VENDOR_EXACT_VALUES[i].2.binary_search(&s).is_ok()),
    }
}

/// Validates ASCII text inside `ValueRule::Localized` fields against closed vendor defaults.
fn is_valid_localized_ascii(
    s: &str,
    root_tag: &str,
    where_at: &str,
    context_key: Option<&str>,
) -> bool {
    if root_tag == "DSRdlReport" && where_at == "DSRdlReport/Section/ParameterValue" {
        if is_ascii_number(s) {
            return true;
        }
        return context_key
            .and_then(|pid| {
                DSRDL_PARAM_ENUMS
                    .binary_search_by_key(&pid, |&(k, _)| k)
                    .ok()
            })
            .is_some_and(|i| DSRDL_PARAM_ENUMS[i].1.binary_search(&s).is_ok());
    }
    if root_tag == "Method" && context_key == Some("ChargeState") {
        return s == ">3" || is_ascii_number(s);
    }
    LOCALIZED_ASCII_VALUES
        .binary_search_by(|&(r, p, _)| (r, p).cmp(&(root_tag, where_at)))
        .ok()
        .is_some_and(|i| LOCALIZED_ASCII_VALUES[i].2.binary_search(&s).is_ok())
}

/// Validates Chinese text inside Agilent-localized `ValueRule::Localized` fields against the
/// closed per-field zh-CN vendor vocabularies in `xml_vocab.rs`. Anything outside fails closed.
fn is_valid_localized_zh(
    s: &str,
    root_tag: &str,
    where_at: &str,
    context_key: Option<&str>,
) -> bool {
    if root_tag == "DSRdlReport" && where_at == "DSRdlReport/Section/ParameterValue" {
        return context_key
            .and_then(|pid| {
                DSRDL_PARAM_ZH_ENUMS
                    .binary_search_by_key(&pid, |&(k, _)| k)
                    .ok()
            })
            .is_some_and(|i| DSRDL_PARAM_ZH_ENUMS[i].1.binary_search(&s).is_ok());
    }
    if root_tag == "Method" && context_key == Some("ChargeState") {
        return s == "未知";
    }
    LOCALIZED_ZH_VALUES
        .binary_search_by(|&(r, p, _)| (r, p).cmp(&(root_tag, where_at)))
        .ok()
        .is_some_and(|i| LOCALIZED_ZH_VALUES[i].2.binary_search(&s).is_ok())
}

/// Unescapes an XML text slice while recording the exact raw `[start, end)` byte range of the
/// source token that produced every byte of the unescaped UTF-8 string.
struct UnescapedXml {
    text: String,
    raw_starts: Vec<usize>,
    raw_ends: Vec<usize>,
}

fn unescape_xml_with_map(raw: &str) -> Result<UnescapedXml> {
    let bytes = raw.as_bytes();
    let mut text = String::with_capacity(raw.len());
    let mut raw_starts = Vec::with_capacity(raw.len());
    let mut raw_ends = Vec::with_capacity(raw.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'&' {
            let semi = memchr::memchr(b';', &bytes[i..])
                .ok_or_else(|| invalid("unterminated XML entity in embedded XML"))?;
            let ent = &raw[i + 1..i + semi];
            let token_start = i;
            let token_end = i + semi + 1;
            let ch = match ent {
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                "apos" => '\'',
                s if s.starts_with("#x") || s.starts_with("#X") => {
                    let code = u32::from_str_radix(&s[2..], 16)
                        .map_err(|_| invalid("invalid hex XML entity in embedded XML"))?;
                    char::from_u32(code)
                        .ok_or_else(|| invalid("invalid Unicode scalar in embedded XML entity"))?
                }
                s if s.starts_with('#') => {
                    let code = s[1..]
                        .parse::<u32>()
                        .map_err(|_| invalid("invalid decimal XML entity in embedded XML"))?;
                    char::from_u32(code)
                        .ok_or_else(|| invalid("invalid Unicode scalar in embedded XML entity"))?
                }
                _ => {
                    return Err(invalid(format!(
                        "unknown XML entity &{ent}; in embedded XML"
                    )));
                }
            };
            let mut buf = [0u8; 4];
            let encoded = ch.encode_utf8(&mut buf);
            text.push_str(encoded);
            for _ in 0..encoded.len() {
                raw_starts.push(token_start);
                raw_ends.push(token_end);
            }
            i = token_end;
        } else {
            let ch = raw[i..]
                .chars()
                .next()
                .ok_or_else(|| invalid("unexpected EOF in embedded XML"))?;
            let clen = ch.len_utf8();
            text.push(ch);
            for k in 0..clen {
                raw_starts.push(i + k);
                raw_ends.push(i + k + 1);
            }
            i += clen;
        }
    }

    Ok(UnescapedXml {
        text,
        raw_starts,
        raw_ends,
    })
}

fn parse_embedded_xml(
    outer_data: &[u8],
    raw_start: usize,
    raw_end: usize,
    expected_roots: &[&str],
    outer_spans: &mut Vec<ByteSpan>,
    outer_masks: &mut Vec<MaskSpan>,
    outer_texts: &mut Vec<(usize, usize, u8)>,
) -> Result<()> {
    let raw_str = std::str::from_utf8(&outer_data[raw_start..raw_end])
        .map_err(|e| invalid(format!("embedded XML is not UTF-8: {e}")))?;
    let unescaped = unescape_xml_with_map(raw_str)?;
    let trimmed_lead = unescaped.text.len() - unescaped.text.trim_start_matches(is_xml_ws).len();
    let trimmed = unescaped.text[trimmed_lead..].trim_end_matches(is_xml_ws);
    if trimmed.is_empty() {
        return Ok(());
    }
    let trim_end = trimmed_lead + trimmed.len();
    let decl_skip = if trimmed.starts_with(UTF16_XML_DECL_LOWER) {
        UTF16_XML_DECL_LOWER.len()
    } else if trimmed.starts_with(UTF16_XML_DECL_UPPER) {
        UTF16_XML_DECL_UPPER.len()
    } else {
        0
    };
    let parse_start = trimmed_lead + decl_skip;
    let inner_text = &unescaped.text[parse_start..trim_end];

    let mut inner_spans = Vec::new();
    let mut inner_masks = Vec::new();
    let mut inner_texts = Vec::new();
    parse_document(
        unescaped.text.as_bytes(),
        inner_text,
        parse_start,
        2,
        Some(expected_roots),
        &mut inner_spans,
        &mut inner_masks,
        &mut inner_texts,
    )?;

    for s in inner_spans {
        if s.start < s.end {
            outer_spans.push(ByteSpan {
                start: raw_start + unescaped.raw_starts[s.start],
                end: raw_start + unescaped.raw_ends[s.end - 1],
                kind: s.kind,
            });
        }
    }
    for m in inner_masks {
        if m.start < m.end {
            outer_masks.push(MaskSpan {
                start: raw_start + unescaped.raw_starts[m.start],
                end: raw_start + unescaped.raw_ends[m.end - 1],
                personal: m.personal,
            });
        }
    }
    for (s, e, depth) in inner_texts {
        if s < e {
            let start = raw_start + unescaped.raw_starts[s];
            let end = raw_start + unescaped.raw_ends[e - 1];
            if memchr::memmem::find(&outer_data[start..end], b"&#").is_some() {
                return Err(invalid(
                    "unexpected character reference in embedded localized vendor field",
                ));
            }
            outer_texts.push((start, end, depth));
        }
    }
    Ok(())
}

/// Builds the full partition of `data` from disjoint typed value spans, verifying that every
/// intervening markup gap holds only validated ASCII XML syntax (no Chinese or raw drive paths).
fn build_verified_spans(data: &[u8], mut value_spans: Vec<ByteSpan>) -> Result<Vec<ByteSpan>> {
    value_spans.sort_unstable_by_key(|s| (s.start, s.end));
    let mut out = Vec::with_capacity(value_spans.len() * 2 + 1);
    let mut cursor = 0usize;
    let check_gap = |start: usize, end: usize| -> Result<()> {
        let gap = &data[start..end];
        let body = if start == 0 {
            gap.strip_prefix(UTF8_BOM).unwrap_or(gap)
        } else {
            gap
        };
        let text = std::str::from_utf8(body)
            .map_err(|_| invalid(format!("non-UTF-8 markup gap at byte {start}")))?;
        if crate::document::contains_han(text) || contains_windows_path(text) {
            return Err(invalid(format!(
                "unexpected text inside XML markup gap at byte {start}"
            )));
        }
        Ok(())
    };
    for span in value_spans {
        if span.start == span.end {
            continue;
        }
        if span.start < cursor {
            return Err(invalid(format!(
                "overlapping XML value spans at byte {} (cursor {cursor})",
                span.start
            )));
        }
        if span.start > cursor {
            check_gap(cursor, span.start)?;
            out.push(ByteSpan {
                start: cursor,
                end: span.start,
                kind: FieldKind::Fixed,
            });
        }
        out.push(span);
        cursor = span.end;
    }
    if cursor < data.len() {
        check_gap(cursor, data.len())?;
        out.push(ByteSpan {
            start: cursor,
            end: data.len(),
            kind: FieldKind::Fixed,
        });
    }
    Ok(out)
}
