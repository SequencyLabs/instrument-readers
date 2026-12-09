use super::types::{ParsedWatersFile, StringRole};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MaskedField {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) personal: bool,
}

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
