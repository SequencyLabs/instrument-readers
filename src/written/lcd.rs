use super::{
    Encoding, Error, Kept, Kind, MaskEncoding, Value, ole, pattern, patterns::*, personal_re,
};
use crate::openlab::Text;
use regex::Regex;

/// A field of a stream: where it sits, and whether the cleaner masks it, as a person's or not, or keeps it, by the
/// name LabSolutions gives it.
type Span = (usize, usize, Role);
enum Role {
    Masked(bool),
    Kept(String),
}
fn spans(name: &str, data: &[u8]) -> Result<Vec<Span>, Error> {
    let mut spans = Vec::new();
    if name.ends_with("File Property") || name.ends_with("File Property Original") {
        let properties = pattern!(regex::bytes::Regex, r"(?-u)<(\w+)>([^<]*)</(\w+)>");
        let personal = personal_re();
        for m in properties.captures_iter(data) {
            if let (_, [key, value, close]) = m.extract()
                && key == close
                && !value
                    .iter()
                    .all(|c| c.is_ascii_digit() || b"-.".contains(c))
                && let Some(v) = m.get(2)
            {
                spans.push((v.start(), v.end(), Role::Masked(personal.is_match(key))));
            }
        }
    } else if name.starts_with("GUMM_Information/") {
        let source = Text::utf16(data, 0, u16::from_le_bytes)?;
        let mut ids = pattern!(Regex, GUMM_ID)
            .captures_iter(&source.text)
            .filter_map(|m| Some((m.get(0)?.start(), m.get(1)?.as_str().rsplit('$').next()?)))
            .peekable();
        let mut unit = "";
        for m in pattern!(Regex, GUMM_TEXT).captures_iter(&source.text) {
            let (_, [key, value, close]) = m.extract();
            if key != close {
                continue;
            }
            if let Some(v) = m.get(2) {
                while let Some((_, id)) =
                    ids.next_if(|(at, _)| *at < m.get(0).map_or(0, |s| s.start()))
                {
                    unit = id;
                }
                let vendor = matches!(key, "SN" | "ModelName" | "ProgID" | "U")
                    || key == "Val"
                        && matches!(
                            unit,
                            "DevN"
                                | "OEMName"
                                | "SeriN"
                                | "UnitM"
                                | "ScaleUnit"
                                | "DeviceProductName"
                        );
                let (start, end) = (source.at(v.start()), source.at(v.end()));
                if !vendor && !pattern!(Regex, GUMM_NUMBER).is_match(value) {
                    spans.push((start, end, Role::Masked(false)));
                } else if key == "Val" {
                    spans.push((
                        start,
                        end,
                        Role::Kept(format!("GUMM_Information Val of {unit}")),
                    ));
                } else {
                    spans.push((start, end, Role::Kept(format!("GUMM_Information {key}"))));
                }
            }
        }
    }
    Ok(spans)
}

pub(super) fn read(data: &[u8]) -> Result<Vec<Value<'_>>, Error> {
    Ok(fields(data)?.0)
}

/// Each string of a `GUMM_Information` stream the cleaner keeps, such as a module's model or serial number, in
/// UTF-16, at each extent of its stream it sits in.
pub(super) fn kept(data: &[u8]) -> Result<Vec<Kept>, Error> {
    Ok(fields(data)?.1)
}

fn fields(data: &[u8]) -> Result<(Vec<Value<'_>>, Vec<Kept>), Error> {
    let file = ole::read_layout(&mut &*data)?;
    let mut out = Vec::new();
    let mut kept = Vec::new();
    for info in &file.streams {
        if info.name.ends_with("File Property")
            || info.name.ends_with("File Property Original")
            || info.name.starts_with("GUMM_Information/")
        {
            let stream = match info.extents.as_slice() {
                &[(a, b)] => std::borrow::Cow::Borrowed(&data[a..b]),
                _ => std::borrow::Cow::Owned(ole::read_stream(&mut &*data, info)?),
            };
            let encoding = if info.name.starts_with("GUMM_Information/") {
                MaskEncoding::Utf16Le
            } else {
                MaskEncoding::Bytes
            };
            for (start, end, role) in spans(&info.name, &stream)? {
                let pieces = ole::place(&info.extents, start, end);
                match role {
                    Role::Masked(personal) => out.extend(
                        pieces
                            .into_iter()
                            .map(|(a, b)| Value::placed_encoded(data, a, b, personal, encoding)),
                    ),
                    Role::Kept(field) => kept.push(Kept {
                        field,
                        pieces,
                        encoding: Encoding::Utf16Le,
                        xml: true,
                        kind: Kind::Text,
                    }),
                }
            }
        } else if !pattern!(Regex, LCD_KEPT).is_match(&info.name) {
            out.extend(
                info.extents
                    .iter()
                    .map(|&(a, b)| Value::placed_encoded(data, a, b, false, MaskEncoding::Zero)),
            );
        }
    }
    out.extend(
        file.unallocated
            .iter()
            .map(|&(a, b)| Value::placed_encoded(data, a, b, false, MaskEncoding::Zero)),
    );
    Ok((out, kept))
}
