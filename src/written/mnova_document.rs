use super::{Encoding, Error, Located};
use crate::mnova;

fn personal(key: &str) -> bool {
    let param = key.strip_prefix('$').unwrap_or(key);
    matches!(key, "Owner" | "Author" | "OWNER" | "login")
        || ["USERA", "USERP", "USER"].iter().any(|prefix| {
            param
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit()))
        })
}

pub(crate) fn read(data: &[u8]) -> Result<Vec<Located<'_>>, Error> {
    let doc = mnova::document(data)?;
    let rows = doc
        .rows
        .iter()
        .filter(|r| {
            r.label.as_deref().is_some_and(personal) || r.key.as_deref().is_some_and(personal)
        })
        .map(|r| Located::placed(data, r.value.0, r.value.1, Encoding::Utf16Be));
    let logins = doc
        .logins
        .iter()
        .map(|&(start, end)| Located::placed(data, start, end, Encoding::Utf16Be));
    Ok(rows.chain(logins).collect())
}
