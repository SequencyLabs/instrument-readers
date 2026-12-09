use super::{Error, MaskEncoding, Value};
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

pub fn read(data: &[u8]) -> Result<Vec<Value<'_>>, Error> {
    let doc = mnova::document(data)?;
    let rows = doc
        .rows
        .iter()
        .filter(|r| {
            r.label.as_deref().is_some_and(personal) || r.key.as_deref().is_some_and(personal)
        })
        .map(|r| Value::placed_encoded(data, r.value.0, r.value.1, true, MaskEncoding::Utf16Be));
    let fields = doc.fields.iter().filter(|f| personal(f.kind)).map(|f| {
        let encoding = if f.wide {
            MaskEncoding::Utf16Be
        } else {
            MaskEncoding::Bytes
        };
        Value::placed_encoded(data, f.start, f.end, true, encoding)
    });
    Ok(rows.chain(fields).collect())
}
