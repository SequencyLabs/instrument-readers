//! By-field mask selection for Waters MassLynx non-signal files
//! (`_HEADER.TXT`, `_extern.inf`, `_inlet.inf`, and `_HISTORY.INF`).

use super::types::{ParsedWatersFile, StringRole};
use crate::written::{Encoding, Kept, Kind};

/// One byte span selected for by-field masking in a parsed Waters MassLynx file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MaskedField {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) personal: bool,
}

/// What a string of `role` is (`written::Kind`): lab-written text or heap slack it masks, a date or a time as a
/// number, or a vendor token the parser found in its closed table, such as an instrument model or a polarity.
#[must_use]
const fn role_kind(role: StringRole) -> Kind {
    match role {
        StringRole::Person
        | StringRole::MethodPath
        | StringRole::SampleText
        | StringRole::HeapSlack => Kind::Masked,
        StringRole::Timestamp => Kind::Number,
        StringRole::FormatVersion
        | StringRole::InstrumentModel
        | StringRole::CalibrationToken
        | StringRole::InstrumentEnum
        | StringRole::InletEnum => Kind::Constant,
    }
}

/// Returns whether a string field role holds lab-written text or heap slack that must be masked.
#[must_use]
pub(crate) const fn role_is_masked(role: StringRole) -> bool {
    matches!(role_kind(role), Kind::Masked)
}

/// Selects every byte span to mask from a byte-complete [`ParsedWatersFile`], purely by field role.
#[must_use]
pub(crate) fn select_fields_to_mask(doc: &ParsedWatersFile) -> Vec<MaskedField> {
    let mut out: Vec<MaskedField> = doc
        .strings
        .iter()
        .filter(|s| role_is_masked(s.role))
        .map(|s| MaskedField {
            start: s.start,
            end: s.end,
            personal: s.role == StringRole::Person,
        })
        .collect();
    out.sort_unstable_by_key(|f| (f.start, f.end));
    out
}
/// What each string of a parsed file is, for the cleaner (`role_kind`).
#[must_use]
pub(crate) fn classify_strings(doc: &ParsedWatersFile) -> Vec<Kept> {
    doc.strings
        .iter()
        .map(|s| {
            Kept::new(format!("{:?}", s.role), s.start, s.end, Encoding::Utf8).of(role_kind(s.role))
        })
        .collect()
}
