use crate::span::MaskedField;
use crate::thermo::types::ParsedThermo;

pub(crate) const PERSON_PROPERTIES: &[&str] = &[
    "UserName",
    "UserFullName",
    "UserId",
    "UserRoleId",
    "UserRoleName",
    "LastOperator",
];

#[must_use]
pub(crate) fn select_fields_to_mask(data: &[u8], doc: &ParsedThermo) -> Vec<MaskedField> {
    let mut out: Vec<MaskedField> = doc
        .persons()
        .iter()
        .filter(|f| f.end <= data.len())
        .copied()
        .collect();
    out.sort_by_key(|f| (f.start, f.end));
    out.dedup_by_key(|f| (f.start, f.end));
    out
}
