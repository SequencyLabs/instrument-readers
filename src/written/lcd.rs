//! The person fields of a LabSolutions `.lcd`: each `File Property` stream's property whose key names a person
//! (`PERSONAL`), such as its operator or its creator.
use super::{MaskEncoding, Value, ole, pattern, personal_re};
use crate::written::Error;

/// Each property of a `File Property` stream whose key names a person, as (start, end) in the stream.
fn spans(data: &[u8]) -> Vec<(usize, usize)> {
    let properties = pattern!(regex::bytes::Regex, r"(?-u)<(\w+)>([^<]*)</(\w+)>");
    let personal = personal_re();
    properties
        .captures_iter(data)
        .filter_map(|m| {
            let (_, [key, _, close]) = m.extract();
            let v = m.get(2)?;
            (key == close && personal.is_match(key)).then(|| (v.start(), v.end()))
        })
        .collect()
}

pub(super) fn read(data: &[u8]) -> Result<Vec<Value<'_>>, Error> {
    let file = ole::read_layout(&mut &*data)?;
    let mut out = Vec::new();
    for info in &file.streams {
        if !(info.name.ends_with("File Property") || info.name.ends_with("File Property Original"))
        {
            continue;
        }
        let stream = match info.extents.as_slice() {
            &[(a, b)] => std::borrow::Cow::Borrowed(&data[a..b]),
            _ => std::borrow::Cow::Owned(ole::read_stream(&mut &*data, info)?),
        };
        for (start, end) in spans(&stream) {
            out.extend(
                ole::place(&info.extents, start, end)
                    .into_iter()
                    .map(|(a, b)| Value::placed_encoded(data, a, b, true, MaskEncoding::Bytes)),
            );
        }
    }
    Ok(out)
}
