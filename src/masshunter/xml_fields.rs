use roxmltree::{Document, Node};

use super::{ParsedFile, malformed};
use crate::document::Encoding;
use crate::error::Result;
use crate::span::MaskedField;

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

pub(crate) fn parse_xml_file(data: &[u8]) -> Result<ParsedFile> {
    let (bom_len, body) = match data.strip_prefix(UTF8_BOM) {
        Some(rest) => (UTF8_BOM.len(), rest),
        None => (0, data),
    };
    let text = std::str::from_utf8(body)
        .map_err(|e| malformed(format!("not UTF-8: {e}")).at(bom_len + e.valid_up_to()))?;
    let doc = Document::parse(text).map_err(|e| malformed(format!("XML: {e}")))?;
    let mask_spans = person_values(doc.root_element())
        .filter_map(|node| text_span(text, node))
        .map(|(start, end)| MaskedField {
            start: bom_len + start,
            end: bom_len + end,
            encoding: Encoding::Utf8,
        })
        .collect();
    Ok(ParsedFile {
        len: data.len(),
        spans: Vec::new(),
        mask_spans,
    })
}

fn person_values<'a, 'i>(root: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    let operator = is(root, "SampleInfo")
        .then(|| children(root, "Field"))
        .into_iter()
        .flatten()
        .filter(|field| {
            children(*field, "Name")
                .next()
                .is_some_and(|name| own_text(name).trim() == "OperatorName")
        })
        .flat_map(|field| children(field, "Value"));
    let configured_by = is(root, "InstrConfig")
        .then(|| children(root, "instrumentInfo"))
        .into_iter()
        .flatten()
        .flat_map(|info| children(info, "ConfiguredBy"));
    operator.chain(configured_by)
}

fn children<'a, 'i>(
    parent: Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    parent.children().filter(move |c| is(*c, name))
}

fn is(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

fn own_text(node: Node<'_, '_>) -> String {
    node.children()
        .filter(Node::is_text)
        .filter_map(|t| t.text())
        .collect()
}

fn text_span(text: &str, node: Node<'_, '_>) -> Option<(usize, usize)> {
    let parts: Vec<_> = node
        .children()
        .filter(|c| c.is_text() && !text[c.range()].trim().is_empty())
        .collect();
    let (first, last) = (parts.first()?.range().start, parts.last()?.range().end);
    let decoded: String = parts.iter().filter_map(|t| t.text()).collect();
    let raw = &text[first..last];
    let start = first + raw.len() - raw.trim_start_matches(is_xml_ws).len();
    let end = first + raw.trim_end_matches(is_xml_ws).len();
    (start < end && !decoded.trim().is_empty()).then_some((start, end))
}

fn is_xml_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}
