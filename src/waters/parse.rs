use crate::binary::file_name;
use crate::error::{InstrumentError, Result};

use super::types::{ByteSpan, FieldKind, ParsedWatersFile, StringField, StringRole};

pub(crate) const HEADER_VERSION: &str = "01.00";
pub(crate) const MAX_CAL_FUNCTION: u32 = 999;

const HEADER_INSTRUMENTS: &[&str] = &["SQ Detector 2", "ZQ", "QDa", "ACQUITY QDa", "SQD2"];

const CAL_REF_COMPOUNDS: &[&str] = &["", "Naics2", "NaFormatePosES"];

const CAL_MODES: &[&str] = &["", "STAT", "SCN", "FAST"];

const MONTHS: &[&str] = &[
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

struct SpanBuilder {
    file_len: usize,
    spans: Vec<ByteSpan>,
    strings: Vec<StringField>,
}

impl SpanBuilder {
    fn new(file_len: usize) -> Self {
        Self {
            file_len,
            spans: Vec::new(),
            strings: Vec::new(),
        }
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
