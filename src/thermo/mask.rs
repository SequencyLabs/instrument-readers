//! The person fields of a Thermo Finnigan v66 `.raw` or `.sld` file: each login in a `FileHeader`, the `InstLog`
//! user login, and a personal `SiiXcalibur` property. The shared cleaner (`written::clean`) masks them in place in
//! their wire encoding (`MaskEncoding::Utf16Le` for UTF-16LE strings, `MaskEncoding::Bytes` for 8-bit text),
//! preserving exact byte lengths so all container offsets, Pascal string lengths, and OLE2 sector chains stay
//! valid. Every other string ships as the lab wrote it.

use std::collections::HashSet;

use crate::thermo::types::{ParsedThermo, StringEncoding, StringField, StringRole};

/// One byte span in the outer Thermo file selected for in-place by-field masking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedField {
    pub start: usize,
    pub end: usize,
    pub encoding: StringEncoding,
    pub personal: bool,
    pub reason: &'static str,
}

/// Why the cleaner masks `sf`, when it names a person.
fn person(sf: &StringField) -> Option<&'static str> {
    match sf.role {
        StringRole::AuditLogin => Some("FileHeader audit login"),
        StringRole::StatusLogUser => Some("InstLog user login"),
        StringRole::OleMethodXmlPersonal => Some("OLE2 SiiXcalibur personal property"),
        _ => None,
    }
}

/// Selects every person field of a parsed Thermo `.raw` or `.sld`, by outer-file byte span.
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
