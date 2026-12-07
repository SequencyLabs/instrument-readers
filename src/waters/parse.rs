//! Byte-complete parsers for Waters MassLynx non-signal files:
//! `_HEADER.TXT`, `_extern.inf`, `_inlet.inf`, and `_HISTORY.INF`.
//!
//! Every parser assigns every byte from `0` to `data.len()` to a typed [`ByteSpan`] and runs
//! [`ParsedWatersFile::verify_full_coverage`] before returning. Unknown keys, unknown versions,
//! unrecognized lines, malformed numbers, invalid encodings, or trailing bytes fail closed with
//! the exact byte offset.

use crate::binary::{file_name, read_f32_le, read_u16_le, read_u32_le};
use crate::error::{InstrumentError, Result};

use super::types::{ByteSpan, FieldKind, ParsedWatersFile, StringField, StringRole};

/// Fixed binary header size of `_HISTORY.INF`: `u16` capacity (`512`), `u16` record count,
/// and two `[u16; 512]` function-to-record index tables.
const HISTORY_HEADER_LEN: usize = 2052;
/// Fixed size in bytes of each `_HISTORY.INF` slot (slot 0 heap slack and each processing record).
const HISTORY_RECORD_LEN: usize = 123;
/// Expected capacity value at bytes `0..2` of `_HISTORY.INF`.
const HISTORY_MAX_FUNCTIONS: u16 = 512;
/// Maximum accepted record count at bytes `2..4` of `_HISTORY.INF` (observed 1 to 6 across 629 files).
const HISTORY_MAX_RECORDS: u16 = 64;
/// Byte offset where slot 0 (uninitialized process heap slack) starts in `_HISTORY.INF`.
const HISTORY_SLACK_START: usize = HISTORY_HEADER_LEN;
/// Byte offset one past slot 0 (where processing record 1 starts) in `_HISTORY.INF`.
const HISTORY_SLACK_END: usize = HISTORY_HEADER_LEN + HISTORY_RECORD_LEN;

/// Closed allowlist of Waters MassLynx instrument model names in `_HEADER.TXT`.
const HEADER_INSTRUMENTS: &[&str] = &["SQ Detector 2", "ZQ", "QDa", "ACQUITY QDa", "SQD2"];

/// Closed allowlist of calibration reference compound names in `_HEADER.TXT` `Cal MS* Params`.
const CAL_REF_COMPOUNDS: &[&str] = &["", "Naics2", "NaFormatePosES"];

/// Closed allowlist of calibration modes in `_HEADER.TXT` `Cal MS* Params`.
const CAL_MODES: &[&str] = &["", "STAT", "SCN", "FAST"];

/// Closed allowlist of English three-letter month abbreviations in `_HEADER.TXT` dates.
const MONTHS: &[&str] = &[
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Closed allowlist of MassLynx ionization polarities in `_extern.inf`.
const EXTERN_POLARITIES: &[&str] = &[
    "ES+", "ES-", "AP+", "AP-", "APCI+", "APCI-", "EI+", "EI-", "CI+", "CI-", "ESCI+", "ESCI-",
];

/// Closed allowlist of Waters ACE Experimental Record fixed banner/heading lines in `_inlet.inf`.
const INLET_FIXED_LINES: &[&[u8]] = &[
    b"ACE Experimental Record",
    b"---------------------   Run method parameters   ----------------",
    b"-- PUMP --",
    b"Waters Alliance 2695 HPLC Pump Initial Conditions",
    b"Solvents",
    b"Waters Alliance 2695 HPLC Pump Gradient Timetable",
    b"No Entries in the gradient Timetable.",
    b"\t\tTime\t   A%\t   B%\t   C%\t   D%\tFlow\tCurve",
    b"Waters Alliance 2695 HPLC Pump External Event Timetable",
    b"No Entries in the Pump External Event Timetable.-- END PUMP --",
    b"-- END PUMP --",
    b"-- DETECTOR --",
    b"Waters 2487 UV",
    b"-- END DETECTOR --",
    b"-- AUTOSAMPLER --",
    b"Waters Alliance 2695 Autosampler Initial Conditions",
    b"Sample Run Injection Parameter",
    b"-- END AUTOSAMPLER --",
    b"----------------------------  oOo  -----------------------------",
    b"End of experimental record.",
    b"------------------- Generic Instrument Postrun Report  ---------------",
    b"End of experimental record.------------------- Generic Instrument Postrun Report  ---------------",
];

/// Value bounds for one numeric field inside a non-empty 123-byte `_HISTORY.INF` processing record.
#[derive(Clone, Copy)]
enum HistoryFieldBounds {
    U16 { min: u16, max: u16 },
    U32 { min: u32, max: u32 },
    F32 { min: f32, max: f32 },
}

/// Known numeric field spans `(start, end, bounds)` within a non-empty 123-byte `_HISTORY.INF`
/// record, bounded from all 629 unique files in the corpus. All remaining bytes in a record must
/// be zero.
const HISTORY_RECORD_FIELDS: &[(usize, usize, HistoryFieldBounds)] = &[
    (0, 2, HistoryFieldBounds::U16 { min: 1, max: 16 }),
    (10, 12, HistoryFieldBounds::U16 { min: 0, max: 31 }),
    (12, 14, HistoryFieldBounds::U16 { min: 0, max: 31 }),
    (20, 22, HistoryFieldBounds::U16 { min: 0, max: 31 }),
    (
        55,
        59,
        HistoryFieldBounds::U32 {
            min: 1_577_836_800,
            max: 2_051_222_400,
        },
    ),
    (59, 61, HistoryFieldBounds::U16 { min: 0, max: 4096 }),
    (63, 65, HistoryFieldBounds::U16 { min: 0, max: 4096 }),
    (87, 89, HistoryFieldBounds::U16 { min: 0, max: 255 }),
    (99, 101, HistoryFieldBounds::U16 { min: 0, max: 16 }),
    (101, 103, HistoryFieldBounds::U16 { min: 0, max: 16 }),
    (109, 111, HistoryFieldBounds::U16 { min: 0, max: 16 }),
    (117, 121, HistoryFieldBounds::F32 { min: 0.0, max: 1.0 }),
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

    fn numeric_array(&mut self, start: usize, end: usize) {
        if start < end {
            self.spans.push(ByteSpan {
                start,
                end,
                kind: FieldKind::NumericArray,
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

/// Splits the next line starting at `pos`, rejecting bare `\r` without `\n`.
/// Returns `(line_start, content_end, next_pos)`.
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
        && s.parse::<u32>().is_ok_and(|n| (1..=999).contains(&n))
}

fn is_ascii_uint(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_ascii_int(s: &str) -> bool {
    let rest = s.strip_prefix(['+', '-']).unwrap_or(s);
    is_ascii_uint(rest)
}

/// Returns whether `s` is a decimal ASCII floating-point literal (rejecting `inf`/`nan` words).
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

/// Recognizes Microsoft CRT `printf` NaN/Inf tokens emitted by MassLynx calibration routines
/// (for example `-1.#IND00000000000e0` or `1.#INF00000000000e0`).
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

/// Returns whether `s` is an unsigned vial number or Waters plate coordinate (`<plate>:<row>,<well>`).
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

/// Parses a Waters MassLynx non-signal file selected by its filename (`_HEADER.TXT`, `_extern.inf`,
/// `_inlet.inf`, or `_HISTORY.INF`).
pub(crate) fn parse_file(path: &str, data: &[u8]) -> Result<ParsedWatersFile> {
    match file_name(path).to_ascii_lowercase().as_str() {
        "_header.txt" => parse_header_file(data),
        "_extern.inf" => parse_extern_file(data),
        "_inlet.inf" => parse_inlet_file(data),
        "_history.inf" => parse_history_file(data),
        other => Err(err(
            0,
            format!("unsupported Waters non-signal file {other:?}"),
        )),
    }
}

/// Parses a Waters MassLynx `_HEADER.TXT` file byte-for-byte against its closed key schema.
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

/// What a `_HEADER.TXT` key's value is, by the key alone, so an unknown key fails closed whatever
/// its value, an empty one included.
#[derive(Clone, Copy)]
enum HeaderValue {
    /// A vendor token checked by its predicate and kept with its role.
    Token(fn(&str) -> bool, StringRole),
    /// A number checked by its predicate.
    Number(fn(&str) -> bool),
    Ints,
    CalPoly,
    CalParams,
    CalFloats,
    /// Lab-typed text, masked by its role.
    Masked(StringRole),
}

fn header_value(key: &str) -> Option<HeaderValue> {
    use HeaderValue::{CalFloats, CalParams, CalPoly, Ints, Masked, Number, Token};
    Some(match key {
        "Version" => Token(|v| v == "01.00", StringRole::FormatVersion),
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

/// Parses a UTF-8 Waters MassLynx `_extern.inf` file byte-for-byte against its closed key and
/// section schema. The cleaner decodes raw GBK files to UTF-8 via `written::text::as_utf8` first.
fn parse_extern_file(data: &[u8]) -> Result<ParsedWatersFile> {
    if data.is_empty() {
        return Err(err(0, "empty _extern.inf"));
    }
    if let Some(nul) = data.iter().position(|&b| b == 0) {
        return Err(err(nul, "unexpected NUL byte in _extern.inf"));
    }
    if let Err(e) = std::str::from_utf8(data) {
        return Err(err(e.valid_up_to(), "invalid UTF-8 in _extern.inf"));
    }

    let mut b = SpanBuilder::new(data.len());
    let mut pos = 0usize;
    let mut non_empty_lines = 0usize;

    while pos < data.len() {
        let (line_start, content_end, next_pos) = next_line(data, pos)?;
        let line = &data[line_start..content_end];
        let (ts, te) = trim_horiz_bounds(line);
        if ts == te {
            b.fixed(line_start, next_pos);
            pos = next_pos;
            continue;
        }
        non_empty_lines += 1;
        let trimmed = &line[ts..te];

        if let Some(rest_off) = strip_prefix_len(trimmed, b"Parameters for ") {
            let prefix_end = line_start + ts + rest_off;
            let (ps, pe) = trim_horiz_bounds(&trimmed[rest_off..]);
            b.fixed(line_start, prefix_end + ps);
            b.string(prefix_end + ps, prefix_end + pe, StringRole::MethodPath);
            b.fixed(prefix_end + pe, next_pos);
        } else if let Some(rest_off) = strip_prefix_len(trimmed, b"Parameter File - ") {
            let prefix_end = line_start + ts + rest_off;
            let (ps, pe) = trim_horiz_bounds(&trimmed[rest_off..]);
            b.fixed(line_start, prefix_end + ps);
            b.string(prefix_end + ps, prefix_end + pe, StringRole::MethodPath);
            b.fixed(prefix_end + pe, next_pos);
        } else if trimmed == b"Prescan Statistics:" {
            b.fixed(line_start, next_pos);
        } else if let Some(rest_off) =
            strip_prefix_len(trimmed, b"Instrument Parameters - Function ")
        {
            let rest = &trimmed[rest_off..];
            let Some(num_bytes) = rest.strip_suffix(b":") else {
                return Err(err(
                    line_start + ts,
                    "missing ':' in Instrument Parameters heading",
                ));
            };
            let num_str = std::str::from_utf8(num_bytes)
                .map_err(|_| err(line_start + ts + rest_off, "invalid function number"))?;
            if !is_positive_u32_token(num_str) {
                return Err(err(
                    line_start + ts + rest_off,
                    "invalid function number in _extern.inf heading",
                ));
            }
            let num_start = line_start + ts + rest_off;
            let num_end = num_start + num_bytes.len();
            b.fixed(line_start, num_start);
            b.number(num_start, num_end);
            b.fixed(num_end, next_pos);
        } else if let Some(tab_rel) = line.iter().position(|&c| c == b'\t') {
            parse_extern_kv(&mut b, line_start, next_pos, line, tab_rel)?;
        } else {
            return Err(err(line_start, "unrecognized line in _extern.inf"));
        }
        pos = next_pos;
    }

    if non_empty_lines == 0 {
        return Err(err(0, "no content lines in _extern.inf"));
    }
    b.finish()
}

fn strip_prefix_len(slice: &[u8], prefix: &[u8]) -> Option<usize> {
    slice.starts_with(prefix).then_some(prefix.len())
}

#[derive(Clone, Copy)]
enum ExternKeyKind {
    Polarity,
    Calibration,
    FloatOne,
    FloatOneOrTwo,
    FloatOneOrTwoOrOff,
}

fn classify_extern_key(key: &[u8]) -> Option<(&'static str, ExternKeyKind)> {
    match key {
        b"Polarity" => Some(("Polarity", ExternKeyKind::Polarity)),
        b"Calibration" => Some(("Calibration", ExternKeyKind::Calibration)),
        b"Capillary (kV)" => Some(("Capillary (kV)", ExternKeyKind::FloatOneOrTwo)),
        b"Cone (V)" => Some(("Cone (V)", ExternKeyKind::FloatOneOrTwo)),
        b"Extractor (V)" => Some(("Extractor (V)", ExternKeyKind::FloatOneOrTwo)),
        b"RF Lens (V)" => Some(("RF Lens (V)", ExternKeyKind::FloatOneOrTwo)),
        b"Cone Gas Flow (L/Hr)" => {
            Some(("Cone Gas Flow (L/Hr)", ExternKeyKind::FloatOneOrTwoOrOff))
        }
        b"Desolvation Gas Flow (L/Hr)" => Some((
            "Desolvation Gas Flow (L/Hr)",
            ExternKeyKind::FloatOneOrTwoOrOff,
        )),
        b"LM 1 Resolution" => Some(("LM 1 Resolution", ExternKeyKind::FloatOne)),
        b"HM 1 Resolution" => Some(("HM 1 Resolution", ExternKeyKind::FloatOne)),
        b"Ion Energy 1" => Some(("Ion Energy 1", ExternKeyKind::FloatOne)),
        b"Multiplier (V)" => Some(("Multiplier (V)", ExternKeyKind::FloatOneOrTwo)),
        b"Initial Average Intensity" => {
            Some(("Initial Average Intensity", ExternKeyKind::FloatOne))
        }
        b"Initial Average Std Dev" => Some(("Initial Average Std Dev", ExternKeyKind::FloatOne)),
        b"Bunch Zero Level" => Some(("Bunch Zero Level", ExternKeyKind::FloatOne)),
        b"Bunch Std Dev" => Some(("Bunch Std Dev", ExternKeyKind::FloatOne)),
        b"Bunch Threshold" => Some(("Bunch Threshold", ExternKeyKind::FloatOne)),
        b"Spike Removal Std Dev" => Some(("Spike Removal Std Dev", ExternKeyKind::FloatOne)),
        k if k == "Source Temperature (°C)".as_bytes() => {
            Some(("Source Temperature (°C)", ExternKeyKind::FloatOneOrTwo))
        }
        k if k == "Desolvation Temperature (°C)".as_bytes() => {
            Some(("Desolvation Temperature (°C)", ExternKeyKind::FloatOneOrTwo))
        }
        _ => None,
    }
}

fn parse_extern_kv(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
    tab_rel: usize,
) -> Result<()> {
    let (ks, ke) = trim_horiz_bounds(&line[..tab_rel]);
    let key_bytes = &line[ks..ke];
    let Some((key_name, kind)) = classify_extern_key(key_bytes) else {
        return Err(err(line_start + ks, "unknown key in _extern.inf"));
    };

    let mut vals: Vec<(usize, usize)> = Vec::new();
    let mut seg_start = tab_rel;
    while seg_start < line.len() {
        while seg_start < line.len() && line[seg_start] == b'\t' {
            seg_start += 1;
        }
        if seg_start >= line.len() {
            break;
        }
        let seg_end = line[seg_start..]
            .iter()
            .position(|&c| c == b'\t')
            .map_or(line.len(), |r| seg_start + r);
        let (vs, ve) = trim_horiz_bounds(&line[seg_start..seg_end]);
        if vs < ve {
            vals.push((seg_start + vs, seg_start + ve));
        }
        seg_start = seg_end;
    }

    let mut cursor = line_start;
    match kind {
        ExternKeyKind::Polarity => {
            let [(vs, ve)] = vals.as_slice() else {
                return Err(err(line_start + tab_rel, "expected single Polarity value"));
            };
            let val = std::str::from_utf8(&line[*vs..*ve])
                .map_err(|_| err(line_start + *vs, "invalid Polarity"))?;
            if !EXTERN_POLARITIES.contains(&val) {
                return Err(err(line_start + *vs, format!("unknown Polarity {val:?}")));
            }
            b.fixed(cursor, line_start + *vs);
            b.string(
                line_start + *vs,
                line_start + *ve,
                StringRole::InstrumentEnum,
            );
            cursor = line_start + *ve;
        }
        ExternKeyKind::Calibration => {
            let [(vs, ve)] = vals.as_slice() else {
                return Err(err(
                    line_start + tab_rel,
                    "expected single Calibration value",
                ));
            };
            let val = std::str::from_utf8(&line[*vs..*ve])
                .map_err(|_| err(line_start + *vs, "invalid Calibration"))?;
            if !is_extern_calibration(val) {
                return Err(err(
                    line_start + *vs,
                    format!("unknown Calibration {val:?}"),
                ));
            }
            b.fixed(cursor, line_start + *vs);
            b.string(
                line_start + *vs,
                line_start + *ve,
                StringRole::InstrumentEnum,
            );
            cursor = line_start + *ve;
        }
        ExternKeyKind::FloatOne => {
            let [(vs, ve)] = vals.as_slice() else {
                return Err(err(
                    line_start + tab_rel,
                    format!("expected single number for {key_name}"),
                ));
            };
            let val = std::str::from_utf8(&line[*vs..*ve])
                .map_err(|_| err(line_start + *vs, "invalid number"))?;
            if !is_ascii_float(val) {
                return Err(err(
                    line_start + *vs,
                    format!("expected float for {key_name}"),
                ));
            }
            b.fixed(cursor, line_start + *vs);
            b.number(line_start + *vs, line_start + *ve);
            cursor = line_start + *ve;
        }
        ExternKeyKind::FloatOneOrTwo => {
            if !(1..=2).contains(&vals.len()) {
                return Err(err(
                    line_start + tab_rel,
                    format!("expected 1 or 2 numbers for {key_name}"),
                ));
            }
            for &(vs, ve) in &vals {
                let val = std::str::from_utf8(&line[vs..ve])
                    .map_err(|_| err(line_start + vs, "invalid number"))?;
                if !is_ascii_float(val) {
                    return Err(err(
                        line_start + vs,
                        format!("expected float for {key_name}"),
                    ));
                }
                b.fixed(cursor, line_start + vs);
                b.number(line_start + vs, line_start + ve);
                cursor = line_start + ve;
            }
        }
        ExternKeyKind::FloatOneOrTwoOrOff => {
            if vals.len() == 1 && &line[vals[0].0..vals[0].1] == b"OFF" {
                let (vs, ve) = vals[0];
                b.fixed(cursor, line_start + vs);
                b.string(line_start + vs, line_start + ve, StringRole::InstrumentEnum);
                cursor = line_start + ve;
            } else if (1..=2).contains(&vals.len()) {
                for &(vs, ve) in &vals {
                    let val = std::str::from_utf8(&line[vs..ve])
                        .map_err(|_| err(line_start + vs, "invalid number"))?;
                    if !is_ascii_float(val) {
                        return Err(err(
                            line_start + vs,
                            format!("expected float or OFF for {key_name}"),
                        ));
                    }
                    b.fixed(cursor, line_start + vs);
                    b.number(line_start + vs, line_start + ve);
                    cursor = line_start + ve;
                }
            } else {
                return Err(err(
                    line_start + tab_rel,
                    format!("expected 1 or 2 numbers or OFF for {key_name}"),
                ));
            }
        }
    }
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

/// Parses a UTF-8 Waters MassLynx `_inlet.inf` (ACE Experimental Record) byte-for-byte against its
/// closed vendor template schema. The cleaner decodes raw Windows-1252 files to UTF-8 via
/// `written::text::as_utf8` first.
fn parse_inlet_file(data: &[u8]) -> Result<ParsedWatersFile> {
    if data.is_empty() {
        return Err(err(0, "empty _inlet.inf"));
    }
    if let Some(nul) = data.iter().position(|&b| b == 0) {
        return Err(err(nul, "unexpected NUL byte in _inlet.inf"));
    }
    if let Err(e) = std::str::from_utf8(data) {
        return Err(err(e.valid_up_to(), "invalid UTF-8 in _inlet.inf"));
    }

    let mut b = SpanBuilder::new(data.len());
    let mut pos = 0usize;
    let mut non_empty_lines = 0usize;

    while pos < data.len() {
        let (line_start, content_end, next_pos) = next_line(data, pos)?;
        let line = &data[line_start..content_end];
        let (ts, te) = trim_horiz_bounds(line);
        if ts == te {
            b.fixed(line_start, next_pos);
            pos = next_pos;
            continue;
        }
        non_empty_lines += 1;
        let trimmed = &line[ts..te];

        if INLET_FIXED_LINES.contains(&trimmed) || INLET_FIXED_LINES.contains(&line) {
            b.fixed(line_start, next_pos);
        } else if let Some(rest_off) = strip_prefix_len(trimmed, b"Inlet Method File:") {
            let prefix_end = line_start + ts + rest_off;
            let (ps, pe) = trim_horiz_bounds(&trimmed[rest_off..]);
            b.fixed(line_start, prefix_end + ps);
            b.string(prefix_end + ps, prefix_end + pe, StringRole::MethodPath);
            b.fixed(prefix_end + pe, next_pos);
        } else if !(try_parse_inlet_degasser_line(&mut b, line_start, next_pos, line)?
            || try_parse_inlet_solvent_line(&mut b, line_start, next_pos, line)?
            || try_parse_inlet_column_position_line(&mut b, line_start, next_pos, line)?
            || try_parse_inlet_numeric_kv(&mut b, line_start, next_pos, line)?
            || try_parse_inlet_gradient_count(&mut b, line_start, next_pos, line)?
            || try_parse_inlet_gradient_row(&mut b, line_start, next_pos, line)?
            || try_parse_inlet_detector_channel(&mut b, line_start, next_pos, line)?
            || try_parse_inlet_injection_volume(&mut b, line_start, next_pos, line)?)
        {
            return Err(err(line_start, "unrecognized line in _inlet.inf"));
        }
        pos = next_pos;
    }

    if non_empty_lines == 0 {
        return Err(err(0, "no content lines in _inlet.inf"));
    }
    b.finish()
}

fn try_parse_inlet_degasser_line(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
) -> Result<bool> {
    let Some(after_deg) = line.strip_prefix(b"Degasser\t") else {
        return Ok(false);
    };
    let state_start = line_start + b"Degasser\t".len();
    let (state_len, after_state) = if let Some(r) = after_deg.strip_prefix(b"Normal") {
        (b"Normal".len(), r)
    } else if let Some(r) = after_deg.strip_prefix(b"Off") {
        (b"Off".len(), r)
    } else if let Some(r) = after_deg.strip_prefix(b"On") {
        (b"On".len(), r)
    } else {
        return Err(err(state_start, "unknown Degasser state in _inlet.inf"));
    };
    let Some(after_sv) = after_state.strip_prefix(b"Stroke Volume\t") else {
        return Err(err(
            state_start + state_len,
            "expected 'Stroke Volume\\t' after Degasser state",
        ));
    };
    let sv_num_start = state_start + state_len + b"Stroke Volume\t".len();
    let mid = " µlFinal Flow Settings not being held at End of Run\t A%".as_bytes();
    let Some(mid_rel) = memchr::memmem::find(after_sv, mid) else {
        return Err(err(sv_num_start, "malformed Stroke Volume / A% line"));
    };
    let sv_str = std::str::from_utf8(&after_sv[..mid_rel])
        .map_err(|_| err(sv_num_start, "invalid Stroke Volume number"))?;
    if !is_ascii_float(sv_str) {
        return Err(err(sv_num_start, "expected float for Stroke Volume"));
    }
    let after_mid = &after_sv[mid_rel + mid.len()..];
    let tabs = after_mid.iter().take_while(|&&c| c == b'\t').count();
    if tabs == 0 {
        return Err(err(
            sv_num_start + mid_rel + mid.len(),
            "expected tab after A%",
        ));
    }
    let after_tabs = &after_mid[tabs..];
    let Some(a_num_bytes) = after_tabs.strip_suffix(b" Solvent A") else {
        return Err(err(
            sv_num_start + mid_rel + mid.len() + tabs,
            "expected ' Solvent A' suffix",
        ));
    };
    let a_num_start = sv_num_start + mid_rel + mid.len() + tabs;
    let a_str = std::str::from_utf8(a_num_bytes)
        .map_err(|_| err(a_num_start, "invalid Solvent A% number"))?;
    if !is_ascii_float(a_str) {
        return Err(err(a_num_start, "expected float for Solvent A%"));
    }

    b.fixed(line_start, state_start);
    b.string(state_start, state_start + state_len, StringRole::InletEnum);
    b.fixed(state_start + state_len, sv_num_start);
    b.number(sv_num_start, sv_num_start + mid_rel);
    b.fixed(sv_num_start + mid_rel, a_num_start);
    b.number(a_num_start, a_num_start + a_num_bytes.len());
    b.fixed(a_num_start + a_num_bytes.len(), next_pos);
    Ok(true)
}

fn try_parse_inlet_solvent_line(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
) -> Result<bool> {
    for &(prefix, suffix) in &[
        (b"B%".as_slice(), b" Solvent B".as_slice()),
        (b"C%".as_slice(), b" Solvent C".as_slice()),
        (b"D%".as_slice(), b" Solvent D".as_slice()),
    ] {
        if let Some(rest) = line.strip_prefix(prefix) {
            let tabs = rest.iter().take_while(|&&c| c == b'\t').count();
            if tabs == 0 {
                return Err(err(
                    line_start + prefix.len(),
                    "expected tab after solvent %",
                ));
            }
            let after_tabs = &rest[tabs..];
            let Some(num_bytes) = after_tabs.strip_suffix(suffix) else {
                return Err(err(
                    line_start + prefix.len() + tabs,
                    "expected solvent label",
                ));
            };
            let num_start = line_start + prefix.len() + tabs;
            let num_str = std::str::from_utf8(num_bytes)
                .map_err(|_| err(num_start, "invalid solvent % number"))?;
            if !is_ascii_float(num_str) {
                return Err(err(num_start, "expected float for solvent %"));
            }
            b.fixed(line_start, num_start);
            b.number(num_start, num_start + num_bytes.len());
            b.fixed(num_start + num_bytes.len(), next_pos);
            return Ok(true);
        }
    }
    Ok(false)
}

fn try_parse_inlet_column_position_line(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
) -> Result<bool> {
    let Some(rest) = line.strip_prefix(b"Column Position") else {
        return Ok(false);
    };
    let tabs1 = rest.iter().take_while(|&&c| c == b'\t').count();
    let after_t1 = &rest[tabs1..];
    let Some(after_col) = after_t1.strip_prefix(b"Column ") else {
        return Err(err(
            line_start,
            "expected 'Column ' in Column Position line",
        ));
    };
    let col_num_start = line_start + b"Column Position".len() + tabs1 + b"Column ".len();
    let digits = after_col.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return Err(err(col_num_start, "expected column number"));
    }
    let after_digits = &after_col[digits..];
    let pre = "Pre-column Volume (µl)".as_bytes();
    let Some(after_pre) = after_digits.strip_prefix(pre) else {
        return Err(err(
            col_num_start + digits,
            "expected Pre-column Volume after Column Position",
        ));
    };
    let tabs2 = after_pre.iter().take_while(|&&c| c == b'\t').count();
    if tabs2 == 0 {
        return Err(err(
            col_num_start + digits + pre.len(),
            "expected tab before Pre-column Volume value",
        ));
    }
    let val_bytes = &after_pre[tabs2..];
    let (vs, ve) = trim_horiz_bounds(val_bytes);
    let val_start = col_num_start + digits + pre.len() + tabs2 + vs;
    let val_end = col_num_start + digits + pre.len() + tabs2 + ve;
    let val_str = std::str::from_utf8(&val_bytes[vs..ve])
        .map_err(|_| err(val_start, "invalid Pre-column Volume"))?;
    if !is_ascii_float(val_str) {
        return Err(err(val_start, "expected float for Pre-column Volume"));
    }
    b.fixed(line_start, col_num_start);
    b.number(col_num_start, col_num_start + digits);
    b.fixed(col_num_start + digits, val_start);
    b.number(val_start, val_end);
    b.fixed(val_end, next_pos);
    Ok(true)
}

fn try_parse_inlet_numeric_kv(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
) -> Result<bool> {
    let Some(tab_rel) = line.iter().position(|&c| c == b'\t') else {
        return Ok(false);
    };
    let key = &line[..tab_rel];
    let known = matches!(
        key,
        b"Flow (ml/min)"
            | b"Flow Ramp"
            | b"Stop Time (mins)"
            | b"Min Pressure (Bar)"
            | b"Max Pressure (Bar)"
            | b"Needle Depth (mm)"
            | b"Purge Loop Volumes"
    ) || key == "Column Temperature (°C)".as_bytes()
        || key == "Column Temperature Limit (°C)".as_bytes()
        || key == "Sample Temperature (°C)".as_bytes()
        || key == "Sample Temperature Limit (°C)".as_bytes()
        || key == "Pre-column Volume (µl)".as_bytes();
    if !known {
        return Ok(false);
    }
    let after_tabs_rel = tab_rel + line[tab_rel..].iter().take_while(|&&c| c == b'\t').count();
    let (vs, ve) = trim_horiz_bounds(&line[after_tabs_rel..]);
    let val_start = line_start + after_tabs_rel + vs;
    let val_end = line_start + after_tabs_rel + ve;
    let val_str = std::str::from_utf8(&line[after_tabs_rel + vs..after_tabs_rel + ve])
        .map_err(|_| err(val_start, "invalid numeric value in _inlet.inf"))?;
    if !is_ascii_float(val_str) {
        return Err(err(val_start, "expected float in _inlet.inf parameter"));
    }
    b.fixed(line_start, val_start);
    b.number(val_start, val_end);
    b.fixed(val_end, next_pos);
    Ok(true)
}

fn try_parse_inlet_gradient_count(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
) -> Result<bool> {
    let prefix = b"The gradient Timetable contains ";
    let suffix = b" entries which are :";
    let Some(rest) = line.strip_prefix(prefix) else {
        return Ok(false);
    };
    let Some(num_bytes) = rest.strip_suffix(suffix) else {
        return Err(err(line_start, "malformed gradient Timetable count line"));
    };
    let num_start = line_start + prefix.len();
    let num_str =
        std::str::from_utf8(num_bytes).map_err(|_| err(num_start, "invalid entry count"))?;
    if !is_ascii_uint(num_str) {
        return Err(err(num_start, "expected unsigned integer entry count"));
    }
    b.fixed(line_start, num_start);
    b.number(num_start, num_start + num_bytes.len());
    b.fixed(num_start + num_bytes.len(), next_pos);
    Ok(true)
}

/// Parses a seven-column tab-separated gradient row (`Time`, `A%`, `B%`, `C%`, `D%`, `Flow`, `Curve`).
fn try_parse_inlet_gradient_row(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
) -> Result<bool> {
    let mut parts = Vec::new();
    let mut off = 0usize;
    for part in line.split(|&c| c == b'\t') {
        parts.push((off, part));
        off += part.len() + 1;
    }
    if parts.len() != 7 {
        return Ok(false);
    }
    let mut num_spans = Vec::with_capacity(7);
    for (idx, &(part_off, part)) in parts.iter().enumerate() {
        let (ts, te) = trim_horiz_bounds(part);
        let Ok(tok) = std::str::from_utf8(&part[ts..te]) else {
            return Ok(false);
        };
        let valid = if idx < 6 {
            is_ascii_float(tok)
        } else {
            is_ascii_int(tok)
        };
        if !valid {
            return Ok(false);
        }
        num_spans.push((line_start + part_off + ts, line_start + part_off + te));
    }
    let mut cursor = line_start;
    for (ns, ne) in num_spans {
        b.fixed(cursor, ns);
        b.number(ns, ne);
        cursor = ne;
    }
    b.fixed(cursor, next_pos);
    Ok(true)
}

fn try_parse_inlet_detector_channel(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
) -> Result<bool> {
    let p1 = b"Channel ";
    let p2 = b",  Wavelength=";
    let p3 = b" nm,  SampleRate=";
    let p4 = b" points per second";
    let Some(r1) = line.strip_prefix(p1) else {
        return Ok(false);
    };
    let Some(m2) = memchr::memmem::find(r1, p2) else {
        return Err(err(line_start, "malformed UV detector channel line"));
    };
    let ch_start = line_start + p1.len();
    let ch_str = std::str::from_utf8(&r1[..m2]).map_err(|_| err(ch_start, "invalid channel"))?;
    if !is_ascii_uint(ch_str) {
        return Err(err(ch_start, "expected integer channel number"));
    }
    let r2 = &r1[m2 + p2.len()..];
    let Some(m3) = memchr::memmem::find(r2, p3) else {
        return Err(err(ch_start + m2, "missing SampleRate in UV channel line"));
    };
    let wl_start = ch_start + m2 + p2.len();
    let wl_str = std::str::from_utf8(&r2[..m3]).map_err(|_| err(wl_start, "invalid wavelength"))?;
    if !is_ascii_float(wl_str) {
        return Err(err(wl_start, "expected numeric wavelength"));
    }
    let r3 = &r2[m3 + p3.len()..];
    let Some(sr_bytes) = r3.strip_suffix(p4) else {
        return Err(err(wl_start + m3, "missing ' points per second' suffix"));
    };
    let sr_start = wl_start + m3 + p3.len();
    let sr_str = std::str::from_utf8(sr_bytes).map_err(|_| err(sr_start, "invalid sample rate"))?;
    if !is_ascii_float(sr_str) {
        return Err(err(sr_start, "expected numeric sample rate"));
    }
    b.fixed(line_start, ch_start);
    b.number(ch_start, ch_start + m2);
    b.fixed(ch_start + m2, wl_start);
    b.number(wl_start, wl_start + m3);
    b.fixed(wl_start + m3, sr_start);
    b.number(sr_start, sr_start + sr_bytes.len());
    b.fixed(sr_start + sr_bytes.len(), next_pos);
    Ok(true)
}

fn try_parse_inlet_injection_volume(
    b: &mut SpanBuilder,
    line_start: usize,
    next_pos: usize,
    line: &[u8],
) -> Result<bool> {
    let prefix = b"Injection Volume (ul)   -   ";
    let Some(rest) = line.strip_prefix(prefix) else {
        return Ok(false);
    };
    let (vs, ve) = trim_horiz_bounds(rest);
    let val_start = line_start + prefix.len() + vs;
    let val_end = line_start + prefix.len() + ve;
    let val_str =
        std::str::from_utf8(&rest[vs..ve]).map_err(|_| err(val_start, "invalid injection vol"))?;
    if !is_ascii_float(val_str) {
        return Err(err(val_start, "expected float for Injection Volume"));
    }
    b.fixed(line_start, val_start);
    b.number(val_start, val_end);
    b.fixed(val_end, next_pos);
    Ok(true)
}

/// Parses a Waters MassLynx binary `_HISTORY.INF` file byte-for-byte.
///
/// Layout:
/// - `0..2`: `u16` LE capacity (`512`)
/// - `2..4`: `u16` LE record count (`1..=64`)
/// - `4..1028`: `[u16; 512]` LE per-function first-record index (`0..=N`)
/// - `1028..2052`: `[u16; 512]` LE per-function last-record index (`0..=N`)
/// - `2052..2175`: 123-byte slot 0 uninitialized process heap slack (masked)
/// - `2175..2175 + 123 * N`: `N` 123-byte numeric processing-history records (zero or bounded
///   numeric fields with zero padding everywhere else)
fn parse_history_file(data: &[u8]) -> Result<ParsedWatersFile> {
    if data.len() < HISTORY_SLACK_END {
        return Err(err(
            data.len(),
            format!(
                "truncated _HISTORY.INF (need at least {HISTORY_SLACK_END} bytes, got {})",
                data.len()
            ),
        ));
    }
    let Some(max_funcs) = read_u16_le(data, 0) else {
        return Err(err(0, "missing max_functions header"));
    };
    if max_funcs != HISTORY_MAX_FUNCTIONS {
        return Err(err(
            0,
            format!("expected _HISTORY.INF capacity {HISTORY_MAX_FUNCTIONS}, got {max_funcs}"),
        ));
    }
    let Some(record_count) = read_u16_le(data, 2) else {
        return Err(err(2, "missing record_count header"));
    };
    if !(1..=HISTORY_MAX_RECORDS).contains(&record_count) {
        return Err(err(
            2,
            format!(
                "_HISTORY.INF record_count {record_count} out of range 1..={HISTORY_MAX_RECORDS}"
            ),
        ));
    }
    let expected_len = HISTORY_HEADER_LEN
        .checked_add((usize::from(record_count) + 1) * HISTORY_RECORD_LEN)
        .ok_or_else(|| err(2, "_HISTORY.INF size overflow"))?;
    if data.len() != expected_len {
        return Err(err(
            data.len().min(expected_len),
            format!(
                "_HISTORY.INF length {} does not match header record_count {record_count} (expected {expected_len})",
                data.len()
            ),
        ));
    }

    for idx in 0..usize::from(HISTORY_MAX_FUNCTIONS) {
        let off1 = 4 + idx * 2;
        let off2 = 1028 + idx * 2;
        let first = read_u16_le(data, off1).ok_or_else(|| err(off1, "truncated table 1"))?;
        let last = read_u16_le(data, off2).ok_or_else(|| err(off2, "truncated table 2"))?;
        if first > record_count {
            return Err(err(
                off1,
                format!("table 1 index {first} exceeds record_count {record_count}"),
            ));
        }
        if last > record_count {
            return Err(err(
                off2,
                format!("table 2 index {last} exceeds record_count {record_count}"),
            ));
        }
        if (first == 0) != (last == 0) || first > last {
            return Err(err(
                off2,
                format!("inconsistent function history bounds ({first}..={last})"),
            ));
        }
    }

    let mut b = SpanBuilder::new(data.len());
    b.fixed(0, 2);
    b.number(2, 4);
    b.numeric_array(4, 1028);
    b.numeric_array(1028, HISTORY_HEADER_LEN);

    b.string(
        HISTORY_SLACK_START,
        HISTORY_SLACK_END,
        StringRole::HeapSlack,
    );

    for rec_idx in 0..usize::from(record_count) {
        let base = HISTORY_SLACK_END + rec_idx * HISTORY_RECORD_LEN;
        let rec = &data[base..base + HISTORY_RECORD_LEN];
        if rec.iter().all(|&byte| byte == 0) {
            b.fixed(base, base + HISTORY_RECORD_LEN);
            continue;
        }
        let mut cursor = 0usize;
        for &(fs, fe, bounds) in HISTORY_RECORD_FIELDS {
            if let Some(nz) = rec[cursor..fs].iter().position(|&byte| byte != 0) {
                return Err(err(
                    base + cursor + nz,
                    "unexpected non-zero byte in _HISTORY.INF record reserved region",
                ));
            }
            b.fixed(base + cursor, base + fs);
            validate_history_field(rec, base, fs, bounds)?;
            b.number(base + fs, base + fe);
            cursor = fe;
        }
        if let Some(nz) = rec[cursor..].iter().position(|&byte| byte != 0) {
            return Err(err(
                base + cursor + nz,
                "unexpected non-zero trailing byte in _HISTORY.INF record",
            ));
        }
        b.fixed(base + cursor, base + HISTORY_RECORD_LEN);
    }

    b.finish()
}

fn validate_history_field(
    rec: &[u8],
    base: usize,
    offset: usize,
    bounds: HistoryFieldBounds,
) -> Result<()> {
    match bounds {
        HistoryFieldBounds::U16 { min, max } => {
            let val =
                read_u16_le(rec, offset).ok_or_else(|| err(base + offset, "truncated u16"))?;
            if !(min..=max).contains(&val) {
                return Err(err(
                    base + offset,
                    format!(
                        "_HISTORY.INF u16 field at +{offset} value {val} out of range {min}..={max}"
                    ),
                ));
            }
        }
        HistoryFieldBounds::U32 { min, max } => {
            let val =
                read_u32_le(rec, offset).ok_or_else(|| err(base + offset, "truncated u32"))?;
            if !(min..=max).contains(&val) {
                return Err(err(
                    base + offset,
                    format!(
                        "_HISTORY.INF u32 field at +{offset} value {val} out of range {min}..={max}"
                    ),
                ));
            }
        }
        HistoryFieldBounds::F32 { min, max } => {
            let val =
                read_f32_le(rec, offset).ok_or_else(|| err(base + offset, "truncated f32"))?;
            if !val.is_finite() || !(min..=max).contains(&val) {
                return Err(err(
                    base + offset,
                    format!(
                        "_HISTORY.INF f32 field at +{offset} value {val} out of range {min}..={max}"
                    ),
                ));
            }
        }
    }
    Ok(())
}
