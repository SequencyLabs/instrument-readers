use super::types::ParsedWatersFile;
use crate::span::MaskedField;

#[must_use]
pub(crate) fn select_fields_to_mask(doc: &ParsedWatersFile) -> Vec<MaskedField> {
    let mut out = doc.persons.clone();
    out.sort_unstable_by_key(|f| (f.start, f.end));
    out
}
