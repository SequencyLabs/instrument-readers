use super::{Encoding, Located, ole, personal_re};
use crate::written::Error;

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

pub(super) fn read(data: &[u8]) -> Result<Vec<Located<'_>>, Error> {
    let file = ole::CompoundFile::parse(data)?;
    let mut out = Vec::new();
    for info in file.streams() {
        if !(info.name.ends_with("File Property") || info.name.ends_with("File Property Original"))
        {
            continue;
        }
        let stream = file.bytes(info);
        for (start, end) in spans(&stream) {
            out.extend(
                ole::place(&info.extents, start, end)
                    .into_iter()
                    .map(|(a, b)| Located::placed(data, a, b, Encoding::Bytes)),
            );
        }
    }
    Ok(out)
}
