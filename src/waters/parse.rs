use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::binary::file_name;
use crate::document::Encoding;
use crate::error::{Error, Kind, Result};
use crate::span::MaskedField;

use super::bad;
use super::types::{Entry, ParsedWatersFile};
use super::{WatersExternFunction, WatersHeader};
use crate::Polarity;

const PERSON_KEYS: [&str; 2] = ["User Name", "Submitter"];

const EXTERN_POLARITIES: &[&str] = &[
    "ES+", "ES-", "AP+", "AP-", "APCI+", "APCI-", "EI+", "EI-", "CI+", "CI-", "ESCI+", "ESCI-",
];

const METHOD_PATH_PREFIXES: [&[u8]; 2] = [b"Parameters for ", b"Parameter File - "];

const FUNCTION_HEADING: &[u8] = b"Instrument Parameters - Function ";

fn err(at: usize, text: impl Into<Cow<'static, str>>) -> Error {
    bad(Kind::malformed(text)).at(at)
}

fn next_line(data: &[u8], pos: usize) -> Result<(usize, usize, usize)> {
    let mut i = pos;
    while i < data.len() {
        match data[i] {
            b'\n' => return Ok((pos, i, i + 1)),
            b'\r' => {
                if data.get(i + 1) == Some(&b'\n') {
                    return Ok((pos, i, i + 2));
                }
                return Err(err(i, "bare CR without LF"));
            }
            _ => i += 1,
        }
    }
    Ok((pos, data.len(), data.len()))
}

fn trim_horiz_bounds(bytes: &[u8]) -> (usize, usize) {
    let start = bytes
        .iter()
        .position(|&b| !matches!(b, b' ' | b'\t'))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|&b| !matches!(b, b' ' | b'\t'))
        .map_or(start, |i| i + 1);
    (start, end)
}

pub(crate) fn parse_file(path: &str, data: &[u8]) -> Result<ParsedWatersFile> {
    let name = file_name(path);
    match name.to_ascii_lowercase().as_str() {
        "_header.txt" => parse_header_file(data),
        "_extern.inf" => parse_extern_file(data),
        other => Err(bad(Kind::unsupported(format!(
            "Waters non-signal file {other:?}"
        )))),
    }
    .map_err(|e| e.in_file(name.to_owned()))
}

fn parse_header_file(data: &[u8]) -> Result<ParsedWatersFile> {
    let text = std::str::from_utf8(data)
        .map_err(|e| err(e.valid_up_to(), "invalid UTF-8 in _HEADER.TXT"))?;
    let mut parsed = ParsedWatersFile::default();
    let mut pos = 0usize;

    while pos < data.len() {
        let (line_start, content_end, next_pos) = next_line(data, pos)?;
        pos = next_pos;
        let line = &text[line_start..content_end];
        if line.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
            continue;
        }
        if !line.starts_with("$$ ") {
            return Err(err(line_start, "expected '$$ ' header line in _HEADER.TXT"));
        }
        let key_start = line_start + 3;
        let Some(colon_rel) = line[3..].find(':') else {
            return Err(err(key_start, "missing ':' delimiter in _HEADER.TXT line"));
        };
        let colon_pos = key_start + colon_rel;
        let key = &text[key_start..colon_pos];
        let (trim_s, trim_e) = trim_horiz_bounds(&data[colon_pos + 1..content_end]);
        let (start, end) = (colon_pos + 1 + trim_s, colon_pos + 1 + trim_e);
        if PERSON_KEYS.contains(&key) && start < end {
            parsed.persons.push(MaskedField {
                start,
                end,
                encoding: Encoding::Bytes,
            });
        }
        parsed.entries.push(Entry {
            section: None,
            key: key.to_owned(),
            start,
            end,
        });
    }

    if parsed.entries.is_empty() {
        return Err(err(0, "no $$ header lines in _HEADER.TXT"));
    }
    Ok(parsed)
}

fn parse_extern_file(data: &[u8]) -> Result<ParsedWatersFile> {
    let mut parsed = ParsedWatersFile::default();
    let mut pos = 0usize;

    while pos < data.len() {
        let (line_start, content_end, next_pos) = next_line(data, pos)?;
        pos = next_pos;
        let line = &data[line_start..content_end];
        let (ts, te) = trim_horiz_bounds(line);
        let trimmed = &line[ts..te];
        if METHOD_PATH_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(FUNCTION_HEADING) {
            let num_start = line_start + ts + FUNCTION_HEADING.len();
            let number = rest
                .strip_suffix(b":")
                .and_then(|num| std::str::from_utf8(num).ok())
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| err(num_start, "invalid function number in _extern.inf heading"))?;
            parsed.sections.push(number);
        } else if let Some(tab) = line.iter().position(|&c| c == b'\t') {
            extern_entry(&mut parsed, line_start, line, tab)?;
        }
    }
    Ok(parsed)
}

fn extern_key(raw: &[u8]) -> Cow<'_, str> {
    match raw {
        b"Source Temperature (\xa1\xe3C)" => "Source Temperature (\u{b0}C)".into(),
        b"Desolvation Temperature (\xa1\xe3C)" => "Desolvation Temperature (\u{b0}C)".into(),
        raw => String::from_utf8_lossy(raw),
    }
}

fn extern_entry(
    parsed: &mut ParsedWatersFile,
    line_start: usize,
    line: &[u8],
    tab: usize,
) -> Result<()> {
    let (ks, ke) = trim_horiz_bounds(&line[..tab]);
    let key = extern_key(&line[ks..ke]);
    let mut seg_start = tab;
    let vals: Vec<(usize, usize)> = line[tab..]
        .split(|&c| c == b'\t')
        .filter_map(|seg| {
            let (vs, ve) = trim_horiz_bounds(seg);
            let at = seg_start;
            seg_start += seg.len() + 1;
            (vs < ve).then_some((at + vs, at + ve))
        })
        .collect();
    let (Some(&(start, _)), Some(&(_, end))) = (vals.first(), vals.last()) else {
        return Ok(());
    };
    if key == "Polarity"
        && !(vals.len() == 1
            && std::str::from_utf8(&line[start..end]).is_ok_and(|p| EXTERN_POLARITIES.contains(&p)))
    {
        return Err(err(line_start + start, "invalid Polarity value"));
    }
    parsed.entries.push(Entry {
        section: parsed.sections.last().copied(),
        key: key.into_owned(),
        start: line_start + start,
        end: line_start + end,
    });
    Ok(())
}

fn method_name(value: &str) -> Option<String> {
    Some(file_name(value))
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
}

pub(crate) fn parse_header(data: &[u8]) -> Result<WatersHeader> {
    let parsed = parse_file("_HEADER.TXT", data)?;
    let text = String::from_utf8_lossy(data);
    let mut header = WatersHeader::default();
    let (mut date, mut time) = (None, None);
    for e in &parsed.entries {
        let value = &text[e.start..e.end];
        if let Some(n) = e.key.strip_prefix("Cal Function ") {
            let Ok(n) = n.parse() else {
                continue;
            };
            let coefficients = value
                .split(',')
                .filter_map(|p| p.trim().parse::<f64>().ok())
                .collect();
            header.calibrations.insert(n, coefficients);
            continue;
        }
        if value.is_empty() {
            continue;
        }
        match e.key.as_str() {
            "Acquired Name" => header.sample_name = Some(value.to_owned()),
            "Acquired Date" => date = Some(value),
            "Acquired Time" => time = Some(value),
            "Instrument" => header.instrument = Some(value.to_owned()),
            "Inlet Method" => header.inlet_method = method_name(value),
            "MS Method" => header.ms_method = method_name(value),
            _ => {}
        }
    }
    header.acquired_at = match (date, time) {
        (Some(d), Some(t)) => Some(format!("{d} {t}")),
        (Some(d), None) => Some(d.to_owned()),
        _ => None,
    };
    Ok(header)
}

pub(crate) fn read_extern(data: &[u8]) -> Result<BTreeMap<u32, WatersExternFunction>> {
    let parsed = parse_file("_extern.inf", data)?;
    let mut out: BTreeMap<u32, WatersExternFunction> = parsed
        .sections
        .iter()
        .map(|&n| (n, WatersExternFunction::default()))
        .collect();
    for e in &parsed.entries {
        let Some(function) = e.section.and_then(|n| out.get_mut(&n)) else {
            continue;
        };
        let value = String::from_utf8_lossy(&data[e.start..e.end]);
        if e.key == "Polarity" {
            let polarity = if value.ends_with('+') {
                Polarity::Positive
            } else {
                Polarity::Negative
            };
            function.polarity.get_or_insert(polarity);
        }
        function.params.push((e.key.clone(), value.into_owned()));
    }
    Ok(out)
}
