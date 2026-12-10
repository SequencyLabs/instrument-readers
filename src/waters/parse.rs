use std::collections::BTreeMap;

use crate::binary::file_name;
use crate::error::{InstrumentError, Result};

use super::types::{ByteSpan, Entry, FieldKind, ParsedWatersFile, StringField, StringRole};
use super::{IonPolarity, WatersExternFunction, WatersHeader};

pub(crate) const HEADER_VERSION: &str = "01.00";
pub(crate) const MAX_CAL_FUNCTION: u32 = 999;

const HEADER_INSTRUMENTS: &[&str] = &["SQ Detector 2", "ZQ", "QDa", "ACQUITY QDa", "SQD2"];

const CAL_REF_COMPOUNDS: &[&str] = &["", "Naics2", "NaFormatePosES"];

const CAL_MODES: &[&str] = &["", "STAT", "SCN", "FAST"];

const EXTERN_POLARITIES: &[&str] = &[
    "ES+", "ES-", "AP+", "AP-", "APCI+", "APCI-", "EI+", "EI-", "CI+", "CI-", "ESCI+", "ESCI-",
];

const METHOD_PATH_PREFIXES: [&[u8]; 2] = [b"Parameters for ", b"Parameter File - "];

const FUNCTION_HEADING: &[u8] = b"Instrument Parameters - Function ";

const MONTHS: &[&str] = &[
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

struct SpanBuilder {
    file_len: usize,
    spans: Vec<ByteSpan>,
    strings: Vec<StringField>,
    sections: Vec<u32>,
    entries: Vec<Entry>,
}

impl SpanBuilder {
    fn new(file_len: usize) -> Self {
        Self {
            file_len,
            spans: Vec::new(),
            strings: Vec::new(),
            sections: Vec::new(),
            entries: Vec::new(),
        }
    }

    fn entry(&mut self, key: &str, start: usize, end: usize) {
        self.entries.push(Entry {
            section: self.sections.last().copied(),
            key: key.to_owned(),
            start,
            end,
        });
    }

    fn fixed(&mut self, start: usize, end: usize) {
        if start < end {
            self.spans.push(ByteSpan {
                start,
                end,
                kind: FieldKind::Fixed,
            });
        }
    }

    fn number(&mut self, start: usize, end: usize) {
        if start < end {
            self.spans.push(ByteSpan {
                start,
                end,
                kind: FieldKind::Number,
            });
        }
    }

    fn string(&mut self, start: usize, end: usize, role: StringRole) {
        if start < end {
            self.spans.push(ByteSpan {
                start,
                end,
                kind: FieldKind::String(role),
            });
            self.strings.push(StringField { start, end, role });
        }
    }

    fn finish(self) -> Result<ParsedWatersFile> {
        let parsed = ParsedWatersFile {
            file_len: self.file_len,
            spans: self.spans,
            strings: self.strings,
            sections: self.sections,
            entries: self.entries,
        };
        parsed.verify_full_coverage()?;
        Ok(parsed)
    }
}

fn err(at: usize, msg: impl Into<String>) -> InstrumentError {
    InstrumentError::InvalidWaters(format!("byte {at}: {}", msg.into()))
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

fn is_positive_u32_token(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('0')
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u32>()
            .is_ok_and(|n| (1..=MAX_CAL_FUNCTION).contains(&n))
}

fn is_ascii_uint(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_ascii_int(s: &str) -> bool {
    let rest = s.strip_prefix(['+', '-']).unwrap_or(s);
    is_ascii_uint(rest)
}

fn is_ascii_float(s: &str) -> bool {
    if s.is_empty() || !s.is_ascii() {
        return false;
    }
    let bytes = s.as_bytes();
    let mut i = usize::from(matches!(bytes[0], b'+' | b'-'));
    let mut saw_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        saw_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            saw_digit = true;
            i += 1;
        }
    }
    if !saw_digit {
        return false;
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        i += 1;
        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }
    i == bytes.len()
}

fn is_msvc_special_float(s: &str) -> bool {
    let rest = s.strip_prefix(['+', '-']).unwrap_or(s);
    let Some(after_hash) = rest.strip_prefix("1.#") else {
        return false;
    };
    let Some(after_tag) = after_hash
        .strip_prefix("IND")
        .or_else(|| after_hash.strip_prefix("INF"))
        .or_else(|| after_hash.strip_prefix("QNAN"))
    else {
        return false;
    };
    let Some((digits, exp)) = after_tag.split_once(['e', 'E']) else {
        return after_tag.bytes().all(|b| b.is_ascii_digit());
    };
    digits.bytes().all(|b| b.is_ascii_digit()) && is_ascii_int(exp)
}

fn is_cal_float(s: &str) -> bool {
    is_ascii_float(s) || is_msvc_special_float(s)
}

fn is_dd_mon_yyyy(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 3
        && (1..=2).contains(&parts[0].len())
        && is_ascii_uint(parts[0])
        && MONTHS.contains(&parts[1])
        && parts[2].len() == 4
        && is_ascii_uint(parts[2])
}

fn is_slash_date(s: &str) -> bool {
    let parts: Vec<&str> = s.split('/').collect();
    parts.len() == 3
        && (1..=2).contains(&parts[0].len())
        && is_ascii_uint(parts[0])
        && (1..=2).contains(&parts[1].len())
        && is_ascii_uint(parts[1])
        && matches!(parts[2].len(), 2 | 4)
        && is_ascii_uint(parts[2])
}

fn is_hms_time(s: &str, allow_hm_only: bool) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    let valid_len = parts.len() == 3 || (allow_hm_only && parts.len() == 2);
    valid_len
        && (1..=2).contains(&parts[0].len())
        && is_ascii_uint(parts[0])
        && parts[1..].iter().all(|p| p.len() == 2 && is_ascii_uint(p))
}

fn is_bottle_number(s: &str) -> bool {
    if is_ascii_uint(s) {
        return true;
    }
    if let Some((plate, rest)) = s.split_once(':')
        && let Some((row, well)) = rest.split_once(',')
    {
        return is_ascii_uint(plate)
            && row.len() == 1
            && row.as_bytes()[0].is_ascii_alphabetic()
            && is_ascii_uint(well);
    }
    false
}

pub(crate) fn parse_file(path: &str, data: &[u8]) -> Result<ParsedWatersFile> {
    match file_name(path).to_ascii_lowercase().as_str() {
        "_header.txt" => parse_header_file(data),
        "_extern.inf" => parse_extern_file(data),
        other => Err(err(
            0,
            format!("unsupported Waters non-signal file {other:?}"),
        )),
    }
}

fn parse_header_file(data: &[u8]) -> Result<ParsedWatersFile> {
    if data.is_empty() {
        return Err(err(0, "empty _HEADER.TXT"));
    }
    if let Some(nul) = data.iter().position(|&b| b == 0) {
        return Err(err(nul, "unexpected NUL byte in _HEADER.TXT"));
    }
    let text = std::str::from_utf8(data)
        .map_err(|e| err(e.valid_up_to(), "invalid UTF-8 in _HEADER.TXT"))?;
    let mut b = SpanBuilder::new(data.len());
    let mut pos = 0usize;
    let mut line_count = 0usize;

    while pos < data.len() {
        let (line_start, content_end, next_pos) = next_line(data, pos)?;
        let line = &text[line_start..content_end];
        if line.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
            b.fixed(line_start, next_pos);
            pos = next_pos;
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
        let val_region_start = colon_pos + 1;
        let val_region = &data[val_region_start..content_end];
        let (trim_s, trim_e) = trim_horiz_bounds(val_region);
        let val_start = val_region_start + trim_s;
        let val_end = val_region_start + trim_e;
        let val = &text[val_start..val_end];

        b.fixed(line_start, val_start);
        parse_header_value(&mut b, key, val_start, val_end, val)?;
        b.entry(key, val_start, val_end);

        b.fixed(val_end, next_pos);
        line_count += 1;
        pos = next_pos;
    }

    if line_count == 0 {
        return Err(err(0, "no $$ header lines in _HEADER.TXT"));
    }
    b.finish()
}

#[derive(Clone, Copy)]
enum HeaderValue {
    Token(fn(&str) -> bool, StringRole),
    Number(fn(&str) -> bool),
    Ints,
    CalPoly,
    CalParams,
    CalFloats,
    Masked(StringRole),
}

fn header_value(key: &str) -> Option<HeaderValue> {
    use HeaderValue::{CalFloats, CalParams, CalPoly, Ints, Masked, Number, Token};
    Some(match key {
        "Version" => Token(|v| v == HEADER_VERSION, StringRole::FormatVersion),
        "Instrument" => Token(
            |v| HEADER_INSTRUMENTS.contains(&v),
            StringRole::InstrumentModel,
        ),
        "Acquired Date" => Token(is_dd_mon_yyyy, StringRole::Timestamp),
        "Acquired Time" => Token(|v| is_hms_time(v, false), StringRole::Timestamp),
        "Cal Date" => Token(
            |v| is_slash_date(v) || is_dd_mon_yyyy(v),
            StringRole::Timestamp,
        ),
        "Cal Time" => Token(|v| is_hms_time(v, true), StringRole::Timestamp),
        "Solvent Delay"
        | "Analog Channel 1 Offset"
        | "Analog Channel 2 Offset"
        | "Analog Channel 3 Offset"
        | "Analog Channel 4 Offset"
        | "Cal Temperature" => Number(is_ascii_float),
        "Mux Stream" | "Reinjections" => Number(is_ascii_int),
        "Bottle Number" => Number(is_bottle_number),
        "PIC MRM Function" | "PIC Scan Function" | "ScanWave Func List" => Ints,
        "Cal MS1 Static" | "Cal MS2 Static" => CalPoly,
        "Cal MS1 Static Params"
        | "Cal MS1 Dynamic Params"
        | "Cal MS1 Fast Params"
        | "Cal MS2 Static Params"
        | "Cal MS2 Dynamic Params"
        | "Cal MS2 Fast Params" => CalParams,
        "User Name" | "Submitter" => Masked(StringRole::Person),
        "Inlet Method"
        | "Inlet Prerun Method"
        | "Inlet Postrun Method"
        | "Inlet Switch Method"
        | "HPLC Method"
        | "MS Method"
        | "Tune Method"
        | "FractionLynx Method"
        | "Calibration File"
        | "Associated Datafile" => Masked(StringRole::MethodPath),
        "Acquired Name" | "Job Code" | "Task Code" | "Laboratory Name" | "Conditions"
        | "Sample Description" | "SampleID" | "Plate Desc" | "Spare1" | "Spare2" | "Spare3"
        | "Spare4" | "Spare5" => Masked(StringRole::SampleText),
        _ => {
            let numbered =
                |prefix: &str| key.strip_prefix(prefix).is_some_and(is_positive_u32_token);
            if numbered("Cal Function ") {
                CalPoly
            } else if numbered("Cal StdDev Function ") {
                Number(is_cal_float)
            } else if numbered("Cal CoVar ") {
                CalFloats
            } else {
                return None;
            }
        }
    })
}

fn parse_header_value(
    b: &mut SpanBuilder,
    key: &str,
    start: usize,
    end: usize,
    val: &str,
) -> Result<()> {
    let Some(kind) = header_value(key) else {
        return Err(err(start, format!("unknown _HEADER.TXT key {key:?}")));
    };
    if val.is_empty() {
        return Ok(());
    }
    match kind {
        HeaderValue::Token(valid, role) => {
            if !valid(val) {
                return Err(err(start, format!("unexpected value for {key}")));
            }
            b.string(start, end, role);
        }
        HeaderValue::Number(valid) => {
            if !valid(val) {
                return Err(err(start, format!("expected number for {key}")));
            }
            b.number(start, end);
        }
        HeaderValue::Ints => parse_csv_ints(b, start, val)?,
        HeaderValue::CalPoly => parse_cal_poly(b, key, start, val)?,
        HeaderValue::CalParams => parse_cal_params(b, key, start, val)?,
        HeaderValue::CalFloats => parse_csv_cal_floats(b, start, val)?,
        HeaderValue::Masked(role) => {
            b.string(start, end, role);
        }
    }
    Ok(())
}

fn parse_csv_ints(b: &mut SpanBuilder, base: usize, val: &str) -> Result<()> {
    let mut off = 0usize;
    for (idx, part) in val.split(',').enumerate() {
        if idx > 0 {
            b.fixed(base + off - 1, base + off);
        }
        let (ts, te) = trim_horiz_bounds(part.as_bytes());
        b.fixed(base + off, base + off + ts);
        let tok = &part[ts..te];
        if !is_ascii_int(tok) {
            return Err(err(base + off + ts, "expected integer in CSV list"));
        }
        b.number(base + off + ts, base + off + te);
        b.fixed(base + off + te, base + off + part.len());
        off += part.len() + 1;
    }
    Ok(())
}

fn parse_csv_cal_floats(b: &mut SpanBuilder, base: usize, val: &str) -> Result<()> {
    let mut off = 0usize;
    for (idx, part) in val.split(',').enumerate() {
        if idx > 0 {
            b.fixed(base + off - 1, base + off);
        }
        let (ts, te) = trim_horiz_bounds(part.as_bytes());
        b.fixed(base + off, base + off + ts);
        let tok = &part[ts..te];
        if !is_cal_float(tok) {
            return Err(err(base + off + ts, "expected float in calibration list"));
        }
        b.number(base + off + ts, base + off + te);
        b.fixed(base + off + te, base + off + part.len());
        off += part.len() + 1;
    }
    Ok(())
}

fn parse_cal_poly(b: &mut SpanBuilder, key: &str, base: usize, val: &str) -> Result<()> {
    let parts: Vec<&str> = val.split(',').collect();
    let mut off = 0usize;
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            b.fixed(base + off - 1, base + off);
        }
        let (ts, te) = trim_horiz_bounds(part.as_bytes());
        b.fixed(base + off, base + off + ts);
        let tok = &part[ts..te];
        let is_last = idx + 1 == parts.len();
        if is_last
            && tok.len() == 2
            && tok.as_bytes()[0] == b'T'
            && tok.as_bytes()[1].is_ascii_digit()
        {
            b.string(
                base + off + ts,
                base + off + te,
                StringRole::CalibrationToken,
            );
        } else if is_cal_float(tok) {
            b.number(base + off + ts, base + off + te);
        } else {
            return Err(err(
                base + off + ts,
                format!("unexpected calibration token in {key}"),
            ));
        }
        b.fixed(base + off + te, base + off + part.len());
        off += part.len() + 1;
    }
    Ok(())
}

fn parse_cal_params(b: &mut SpanBuilder, key: &str, base: usize, val: &str) -> Result<()> {
    let parts: Vec<&str> = val.split(',').collect();
    if parts.len() != 9 {
        return Err(err(
            base,
            format!("expected 9 CSV fields in {key}, got {}", parts.len()),
        ));
    }
    let mut off = 0usize;
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            b.fixed(base + off - 1, base + off);
        }
        let (ts, te) = trim_horiz_bounds(part.as_bytes());
        b.fixed(base + off, base + off + ts);
        let tok = &part[ts..te];
        if idx < 7 {
            if !is_ascii_float(tok) {
                return Err(err(
                    base + off + ts,
                    format!("expected float in field {idx} of {key}"),
                ));
            }
            b.number(base + off + ts, base + off + te);
        } else if idx == 7 {
            if !CAL_REF_COMPOUNDS.contains(&tok) {
                return Err(err(
                    base + off + ts,
                    format!("unknown calibration reference compound {tok:?} in {key}"),
                ));
            }
            b.string(
                base + off + ts,
                base + off + te,
                StringRole::CalibrationToken,
            );
        } else {
            if !CAL_MODES.contains(&tok) {
                return Err(err(
                    base + off + ts,
                    format!("unknown calibration mode {tok:?} in {key}"),
                ));
            }
            b.string(
                base + off + ts,
                base + off + te,
                StringRole::CalibrationToken,
            );
        }
        b.fixed(base + off + te, base + off + part.len());
        off += part.len() + 1;
    }
    Ok(())
}

fn parse_extern_file(data: &[u8]) -> Result<ParsedWatersFile> {
    if data.is_empty() {
        return Err(err(0, "empty _extern.inf"));
    }
    if let Some(nul) = data.iter().position(|&b| b == 0) {
        return Err(err(nul, "unexpected NUL byte in _extern.inf"));
    }

    let mut b = SpanBuilder::new(data.len());
    let mut pos = 0usize;
    let mut saw_content = false;

    while pos < data.len() {
        let (line_start, content_end, next_pos) = next_line(data, pos)?;
        let line = &data[line_start..content_end];
        let (ts, te) = trim_horiz_bounds(line);
        let trimmed = &line[ts..te];
        let at = line_start + ts;
        saw_content |= !trimmed.is_empty();

        if trimmed.is_empty() || trimmed == b"Prescan Statistics:" {
            b.fixed(line_start, next_pos);
        } else if let Some(path) = METHOD_PATH_PREFIXES
            .iter()
            .find_map(|p| trimmed.strip_prefix(*p))
        {
            let path_at = at + trimmed.len() - path.len();
            let (ps, pe) = trim_horiz_bounds(path);
            b.fixed(line_start, path_at + ps);
            b.string(path_at + ps, path_at + pe, StringRole::MethodPath);
            b.fixed(path_at + pe, next_pos);
        } else if let Some(rest) = trimmed.strip_prefix(FUNCTION_HEADING) {
            let num_start = at + FUNCTION_HEADING.len();
            let Some(num) = rest.strip_suffix(b":") else {
                return Err(err(at, "missing ':' in Instrument Parameters heading"));
            };
            let number = std::str::from_utf8(num)
                .ok()
                .filter(|s| is_positive_u32_token(s))
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| err(num_start, "invalid function number in _extern.inf heading"))?;
            b.sections.push(number);
            b.fixed(line_start, num_start);
            b.number(num_start, num_start + num.len());
            b.fixed(num_start + num.len(), next_pos);
        } else if let Some(tab) = line.iter().position(|&c| c == b'\t') {
            parse_extern_kv(&mut b, line_start, next_pos, line, tab)?;
        } else {
            return Err(err(line_start, "unrecognized line in _extern.inf"));
        }
        pos = next_pos;
    }

    if !saw_content {
        return Err(err(0, "no content lines in _extern.inf"));
    }
    b.finish()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExternValue {
    Polarity,
    Calibration,
    Numbers(usize),
    NumbersOrOff,
}

const EXTERN_KEYS: &[(&str, ExternValue)] = &[
    ("Polarity", ExternValue::Polarity),
    ("Calibration", ExternValue::Calibration),
    ("Capillary (kV)", ExternValue::Numbers(2)),
    ("Cone (V)", ExternValue::Numbers(2)),
    ("Extractor (V)", ExternValue::Numbers(2)),
    ("RF Lens (V)", ExternValue::Numbers(2)),
    ("Cone Gas Flow (L/Hr)", ExternValue::NumbersOrOff),
    ("Desolvation Gas Flow (L/Hr)", ExternValue::NumbersOrOff),
    ("LM 1 Resolution", ExternValue::Numbers(1)),
    ("HM 1 Resolution", ExternValue::Numbers(1)),
    ("Ion Energy 1", ExternValue::Numbers(1)),
    ("Multiplier (V)", ExternValue::Numbers(2)),
    ("Initial Average Intensity", ExternValue::Numbers(1)),
    ("Initial Average Std Dev", ExternValue::Numbers(1)),
    ("Bunch Zero Level", ExternValue::Numbers(1)),
    ("Bunch Std Dev", ExternValue::Numbers(1)),
    ("Bunch Threshold", ExternValue::Numbers(1)),
    ("Spike Removal Std Dev", ExternValue::Numbers(1)),
    ("Source Temperature (°C)", ExternValue::Numbers(2)),
    ("Desolvation Temperature (°C)", ExternValue::Numbers(2)),
];

fn extern_key(raw: &[u8]) -> Option<(&'static str, ExternValue)> {
    let name = match raw {
        b"Source Temperature (\xa1\xe3C)" => "Source Temperature (°C)",
        b"Desolvation Temperature (\xa1\xe3C)" => "Desolvation Temperature (°C)",
        raw if raw.is_ascii() => std::str::from_utf8(raw).ok()?,
        _ => return None,
    };
    EXTERN_KEYS.iter().copied().find(|&(key, _)| key == name)
}

fn parse_extern_kv(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
    tab: usize,
) -> Result<()> {
    let (ks, ke) = trim_horiz_bounds(&line[..tab]);
    let Some((name, kind)) = extern_key(&line[ks..ke]) else {
        return Err(err(line_start + ks, "unknown key in _extern.inf"));
    };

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

    let max = match kind {
        ExternValue::Polarity | ExternValue::Calibration => 1,
        ExternValue::Numbers(max) => max,
        ExternValue::NumbersOrOff => 2,
    };
    if vals.is_empty() || vals.len() > max {
        return Err(err(
            line_start + tab,
            format!("wrong number of values for {name}"),
        ));
    }
    let off = kind == ExternValue::NumbersOrOff
        && vals.len() == 1
        && &line[vals[0].0..vals[0].1] == b"OFF";

    let mut cursor = line_start;
    for &(vs, ve) in &vals {
        let valid = std::str::from_utf8(&line[vs..ve]).is_ok_and(|text| match kind {
            ExternValue::Polarity => EXTERN_POLARITIES.contains(&text),
            ExternValue::Calibration => is_extern_calibration(text),
            ExternValue::Numbers(_) | ExternValue::NumbersOrOff => off || is_ascii_float(text),
        });
        if !valid {
            return Err(err(line_start + vs, format!("invalid {name} value")));
        }
        b.fixed(cursor, line_start + vs);
        if off || matches!(kind, ExternValue::Polarity | ExternValue::Calibration) {
            b.string(line_start + vs, line_start + ve, StringRole::InstrumentEnum);
        } else {
            b.number(line_start + vs, line_start + ve);
        }
        cursor = line_start + ve;
    }
    b.entry(name, line_start + vals[0].0, cursor);
    b.fixed(cursor, next_pos);
    Ok(())
}

fn is_extern_calibration(val: &str) -> bool {
    if val == "None" {
        return true;
    }
    let Some((mode, num)) = val.split_once(' ') else {
        return false;
    };
    matches!(mode, "Dynamic" | "Static" | "Fast") && is_positive_u32_token(num)
}

fn entry_text<'a>(data: &'a [u8], e: &Entry) -> Result<&'a str> {
    std::str::from_utf8(&data[e.start..e.end])
        .map_err(|_| err(e.start, "a value that is not ASCII"))
}

fn method_name(value: &str) -> Option<String> {
    Some(file_name(value))
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
}

pub(crate) fn read_header(data: &[u8]) -> Result<WatersHeader> {
    let parsed = parse_header_file(data)?;
    let mut header = WatersHeader::default();
    let (mut date, mut time) = (None, None);
    for e in &parsed.entries {
        let value = entry_text(data, e)?;
        if let Some(n) = e.key.strip_prefix("Cal Function ") {
            let n = n
                .parse()
                .map_err(|_| err(e.start, "invalid calibration function number"))?;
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
    let parsed = parse_extern_file(data)?;
    let mut out: BTreeMap<u32, WatersExternFunction> = parsed
        .sections
        .iter()
        .map(|&n| (n, WatersExternFunction::default()))
        .collect();
    for e in &parsed.entries {
        let Some(function) = e.section.and_then(|n| out.get_mut(&n)) else {
            continue;
        };
        let value = entry_text(data, e)?;
        if e.key == "Polarity" {
            let polarity = if value.ends_with('+') {
                IonPolarity::Positive
            } else {
                IonPolarity::Negative
            };
            function.polarity.get_or_insert(polarity);
        }
        function.params.push((e.key.clone(), value.to_owned()));
    }
    Ok(out)
}
