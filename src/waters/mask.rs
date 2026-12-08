//! The person fields of a Waters MassLynx run, which only `_HEADER.TXT` holds (`User Name`,
//! `Submitter`).

use super::types::{ParsedWatersFile, StringRole};

/// One byte span selected for by-field masking in a parsed Waters MassLynx file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MaskedField {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) personal: bool,
}

/// Selects every person field of a [`ParsedWatersFile`] (`StringRole::Person`), by byte span.
#[must_use]
pub(crate) fn select_fields_to_mask(doc: &ParsedWatersFile) -> Vec<MaskedField> {
    let mut out: Vec<MaskedField> = doc
        .strings
        .iter()
        .filter(|s| s.role == StringRole::Person)
        .map(|s| MaskedField {
            start: s.start,
            end: s.end,
            personal: true,
        })
        .collect();
    out.sort_unstable_by_key(|f| (f.start, f.end));
    out
}
