use std::collections::HashSet;

use crate::thermo::types::{ParsedThermo, StringEncoding, StringField, StringRole};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedField {
    pub start: usize,
    pub end: usize,
    pub encoding: StringEncoding,
    pub personal: bool,
    pub reason: &'static str,
}

fn person(sf: &StringField) -> Option<&'static str> {
    match sf.role {
        StringRole::AuditLogin => Some("FileHeader audit login"),
        StringRole::StatusLogUser => Some("InstLog user login"),
        StringRole::OleMethodXmlPersonal => Some("OLE2 SiiXcalibur personal property"),
        _ => None,
    }
}

#[must_use]
pub fn select_fields_to_mask(data: &[u8], doc: &ParsedThermo) -> Vec<MaskedField> {
    let mut out = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for sf in &doc.strings {
        if sf.text.is_empty() {
            continue;
        }
        let Some(reason) = person(sf) else {
            continue;
        };
        for &(start, end) in &sf.extents {
            if start < end && end <= data.len() && seen.insert((start, end)) {
                out.push(MaskedField {
                    start,
                    end,
                    encoding: sf.encoding,
                    personal: true,
                    reason,
                });
            }
        }
    }
    out.sort_unstable_by_key(|f| (f.start, f.end));
    out
}
