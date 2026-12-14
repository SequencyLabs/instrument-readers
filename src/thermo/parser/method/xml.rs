use roxmltree::{Document, Node, ParsingOptions};

use crate::document::Encoding;
use crate::error::Result;
use crate::thermo::cursor::ParseState;
use crate::thermo::err;
use crate::thermo::mask::PERSON_PROPERTIES;

use super::map_ole_extents;

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

pub(super) fn parse_ole_sii_xml(
    stream: &[u8],
    ole_base: usize,
    extents: &[(usize, usize)],
    state: &mut ParseState,
) -> Result<()> {
    let bom = if stream.starts_with(BOM) {
        BOM.len()
    } else {
        0
    };
    let invalid = |problem: String| err(ole_base, format!("{problem} in OLE2 SiiXcalibur/Data"));
    let xml =
        std::str::from_utf8(&stream[bom..]).map_err(|e| invalid(format!("invalid UTF-8 ({e})")))?;
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(xml, options)
        .map_err(|e| invalid(format!("invalid XML ({e})")))?;
    for node in doc.descendants().filter(Node::is_element) {
        if node.tag_name().name() != "Property"
            || !node
                .attribute("Name")
                .is_some_and(|name| PERSON_PROPERTIES.contains(&name))
        {
            continue;
        }
        if let Some(value) = node.attributes().find(|a| a.name() == "Value") {
            let at = value.range_value();
            for (a, b) in map_ole_extents(extents, ole_base, bom + at.start, bom + at.end) {
                state.person(a, b, Encoding::Utf8);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_person_property_values_are_masked_at_their_raw_bytes() {
        let xml = "\u{feff}<CmData><Server value=\"WS01\"/>\
            <Property Name=\"UserName\" Value=\"Al&amp;ce\"/>\
            <Property Name=\"Comment\" Value=\"note\"/>\
            <Property Name=\"LastOperator\" Value=\"\"/></CmData>";
        let mut state = ParseState::default();
        parse_ole_sii_xml(xml.as_bytes(), 100, &[(0, xml.len())], &mut state).unwrap();
        let at = xml.find("Al&amp;ce").unwrap();
        let persons: Vec<_> = state.persons.iter().map(|p| (p.start, p.end)).collect();
        assert_eq!(persons, [(100 + at, 100 + at + "Al&amp;ce".len())]);
    }
}
