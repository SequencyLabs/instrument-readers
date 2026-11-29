use super::{Error, Value, ole, pattern, patterns::*, personal_re};
use crate::openlab::Text;
use regex::Regex;

type Span = (usize, usize, bool);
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
                spans.push((v.start(), v.end(), personal.is_match(key)));
            }
        }
    } else if name.starts_with("GUMM_Information/") {
        let source = Text::utf16(data, 0)?;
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
                if !vendor && !pattern!(Regex, GUMM_NUMBER).is_match(value) {
                    spans.push((source.at(v.start()), source.at(v.end()), false));
                }
            }
        }
    } else if !pattern!(Regex, LCD_KEPT).is_match(name) {
        spans.push((0, data.len(), false));
    }
    Ok(spans)
}

pub(super) fn read(data: &[u8]) -> Result<Vec<Value<'_>>, Error> {
    let file = ole::OleFile::parse(data)?;
    let mut out = Vec::new();
    for info in file.streams() {
        let stream = file.require_stream(&info.name)?;
        for (start, end, personal) in spans(&info.name, &stream)? {
            out.extend(
                ole::place(&info.extents, start, end)
                    .into_iter()
                    .map(|(a, b)| Value::placed(data, a, b, personal)),
            );
        }
    }
    out.extend(
        file.unallocated()
            .iter()
            .map(|&(a, b)| Value::placed(data, a, b, false)),
    );
    Ok(out)
}
