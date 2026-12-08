//! The values of a Bruker JCAMP-DX parameter file by key, read from the spans the byte-complete parser in `jcamp.rs`
//! types. A value is never reparsed from the text: a number is a span `jcamp.rs` typed `Number` or `NumericArray`, a
//! string is a span it typed `String` with a role, and a flag (`yes`, `no`) or an empty string (`<>`) is a token of a
//! value's `Fixed` syntax. A file `jcamp.rs` refuses has no values at all.
//!
//! Every value of every record is an [`Item`], so the document can type each one. The view notes which records and
//! which `$$` comment spans a dedicated field took ([`Params::rest`] gives the others). What is not an item is structure
//! a writer recomputes: `##` framing, keys, `=`, `<` and `>`, whitespace, line breaks, the `(0..N)` count of an array,
//! `##END=`, and the `$$ hash MD5` checksum lines.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::constants::is_known_jcamp_key;
use super::document::LineEnding;
use super::jcamp::parse_jcamp_file;
use super::types::{BrukerFileKind, FieldKind, StringRole};
use crate::document::{Encoding, Value as DocValue};
use crate::error::{InstrumentError, Result};

/// One record's value, as the spans of its record give it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// One number span: `##$TD= 65536`.
    Number(String),
    /// Every number of a `(0..N)` numeric array, which holds `N + 1` of them.
    Numbers(Vec<String>),
    /// The string spans of the record, each with its role and its first byte: `##$NUC1= <1H>` holds one, and a
    /// `(0..N)` array of strings each non-empty item. A `(0..N)` array of only `<>` items holds none.
    Strings(Vec<(String, StringRole, usize)>),
    /// A record with no number or string, such as `##$NAME= <>` or `##$LOCKED= no`.
    Empty,
}

/// What one value of a record holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Raw {
    /// A number, as `jcamp.rs` matched its grammar. [`Params::read`] has checked it is a finite `f64`.
    Number(String),
    /// A TopSpin flag, `yes` or `no`.
    Flag(bool),
    /// An empty string, `<>`.
    Empty,
    /// A string, with the role `jcamp.rs` gave it.
    String(String, StringRole),
}

/// One value of a record, with its byte range and, for a string, its encoding.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) raw: Raw,
    pub(crate) encoding: Encoding,
}

/// One record: its key as written after `##` (`$TD`, `TITLE`) or `$$`, its declared array count and its values in byte
/// order.
#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) key: String,
    /// The bytes of the key's name and their encoding, when `jcamp.rs` does not know the key: the name is lab text.
    pub(crate) unknown_key: Option<(usize, usize, Encoding)>,
    /// `N + 1` for a `(0..N)` array.
    pub(crate) count: Option<usize>,
    pub(crate) items: Vec<Item>,
}

/// A parameter file's records, with a note of which ones, and which `$$` spans, a dedicated field took.
#[derive(Debug)]
pub(crate) struct Params {
    pub(crate) name: String,
    pub(crate) line_ending: LineEnding,
    values: BTreeMap<String, Value>,
    entries: Vec<Entry>,
    read: RefCell<BTreeSet<String>>,
    taken: RefCell<BTreeSet<usize>>,
}

/// `text`, a number `jcamp.rs` matched, typed by its grammar: an integer when it is digits with an optional sign and
/// fits an `i64`, else a finite decimal.
pub(crate) fn grammar_value(text: &str) -> Option<DocValue> {
    if whole_spelling(text)
        && let Ok(v) = text.parse::<i64>()
    {
        return Some(DocValue::Int(v));
    }
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(DocValue::Decimal)
}

/// How every line of `data` ends, or why the reader refuses it. Outside `strings`, the byte ranges of its `<...>` strings,
/// `jcamp.rs` reads a space, tab, CR, LF and form feed alike as whitespace, so one bit could turn a CR into a tab or a
/// form feed, or a tab into a CR, and read as the same file. So every line must end the same way, `\n` or `\r\n`; a
/// CR must end a line; and a vertical tab or form feed, which no lab file holds, is refused. A tab and a space are
/// more than one bit apart, as is either from a line ending, so which separates two values needs no field.
fn line_ending(
    data: &[u8],
    strings: &[(usize, usize)],
) -> std::result::Result<LineEnding, &'static str> {
    let outside = |i: usize| !strings.iter().any(|&(a, b)| a <= i && i < b);
    let mut ending = None;
    for (i, &b) in data.iter().enumerate() {
        match b {
            b'\n' => {
                let this = if i > 0 && data[i - 1] == b'\r' {
                    LineEnding::CrLf
                } else {
                    LineEnding::Lf
                };
                if *ending.get_or_insert(this) != this {
                    return Err("lines that end more than one way");
                }
            }
            b'\r' if data.get(i + 1) != Some(&b'\n') && outside(i) => {
                return Err("a CR that does not end a line");
            }
            0x0b | 0x0c if outside(i) => {
                return Err("a vertical tab or form feed outside a string");
            }
            _ => {}
        }
    }
    Ok(ending.unwrap_or(LineEnding::Lf))
}

/// Whether `text` is digits with an optional sign.
fn whole_spelling(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// `text`, a number `jcamp.rs` matched, as a finite `f64` and as [`grammar_value`] types it. Fails for a value an
/// `f64` does not hold: infinite, or a whole number past `2^53`.
fn number(text: &str) -> Option<(f64, DocValue)> {
    let value = grammar_value(text)?;
    match value {
        DocValue::Int(v) if v.unsigned_abs() <= 1 << 53 => Some((v as f64, value)),
        DocValue::Int(_) => None,
        DocValue::Decimal(_) if whole_spelling(text) => None,
        DocValue::Decimal(v) => Some((v, value)),
    }
}

/// The standard JCAMP-DX keys `jcamp.rs` frames, written after `##` without `$`. The name of any other is lab text.
const STANDARD_KEYS: &[&str] = &[
    "BLOCKS",
    "DATA TYPE",
    "DATATYPE",
    "DATE",
    "END",
    "FIRSTX",
    "JCAMP-DX",
    "JCAMPDX",
    "LASTX",
    "MAXX",
    "MAXY",
    "MINX",
    "MINY",
    "NPOINTS",
    "ORIGIN",
    "OWNER",
    "SHAPE_BWFAC",
    "SHAPE_EXMODE",
    "SHAPE_INTEGFAC",
    "SHAPE_PARAMETERS",
    "SHAPE_REFPW",
    "SHAPE_TOTROT",
    "SHAPE_TYPE",
    "TIME",
    "TITLE",
    "XFACTOR",
    "XUNITS",
    "YFACTOR",
    "YUNITS",
];

/// The bytes of the name of `key`, a standard record from `start` whose value starts at `value_start`, with their
/// encoding, when [`STANDARD_KEYS`] does not list it: the name is lab text. `None` for a listed key, a private key or a
/// `$$` line.
fn standard_key_name(
    data: &[u8],
    start: usize,
    value_start: usize,
    key: &str,
) -> Option<(usize, usize, Encoding)> {
    if key == "$$" || key.starts_with('$') || STANDARD_KEYS.contains(&key) {
        return None;
    }
    let head = data.get(start..value_start.checked_sub(1)?)?;
    let from = start
        + head
            .iter()
            .position(|&b| b != b'#' && !b.is_ascii_whitespace())?;
    let to = start + head.iter().rposition(|b| !b.is_ascii_whitespace())? + 1;
    (from < to).then(|| (from, to, Encoding::detect(&data[from..to])))
}

/// Why [`spelled_number`] refuses a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumberRefusal {
    /// Not a finite `f64`: infinite, NaN, or a whole number past `2^53`.
    NotFinite,
    /// A spelling with a byte its value does not record, so a flip could change it without changing the value.
    UnrecordedDigit,
}

/// Reads `text`, a number `jcamp.rs` matched, or refuses it. This one function is the reader's rule for a number
/// spelling, and the reason every byte of an accepted one is a number: no single-bit flip of any of its bytes, or of
/// the space before it, reads as the same value.
///
/// Digits. The significant digits written, from the first that is not zero to the last, trailing zeros included, are
/// `S` digits; `S` must be at most 17 and the digits must be the value correctly rounded to `S` significant digits, as
/// C's `%.{S}g` gives them (`0.10000000000000001` is 0.1 at 17, `0.1` at 1). So each value has one digit string for
/// each `S`, and a flip of one digit, which keeps `S`, either reads as another value or gives digits that are not the
/// rounding of the value they read as, and is refused.
///
/// Layout. A flip can also turn a digit into a space, or the space before a number into a zero, which changes `S`
/// without changing the digits the value reads from (`1.50` to `1.5 `, ` 5` to `05`). So the reader also refuses a
/// leading zero (`05`, `00.5`), a fraction that ends in zero (`1.50`, `0.0`), a point with no digit on one side
/// (`.5`, `5.`), a capital exponent mark (`1E5`), an exponent of zero (`1.5e+00`, which a flip makes `1.5e-00`
/// or `1.5e+0 `), a zero mantissa with an exponent (`0e5`) and a whole `-0`. None of
/// these removes a value's only spelling: a fraction's trailing zero can be dropped and the rest still reads as the
/// value. Every lab parameter file of the snapshot spells its numbers this way.
pub(crate) fn spelled_number(text: &str) -> std::result::Result<DocValue, NumberRefusal> {
    let (number, value) = number(text).ok_or(NumberRefusal::NotFinite)?;
    let mantissa = text.split('e').next().unwrap_or(text);
    let body = mantissa.trim_start_matches(['+', '-']);
    let fraction = body.split_once('.').map(|(_, f)| f);
    let laid_out = !text.contains('E')
        && !(body.len() > 1 && body.starts_with('0') && !body.starts_with("0."))
        && !body.starts_with('.')
        && !body.ends_with('.')
        && !fraction.is_some_and(|f| f.ends_with('0'))
        && !text
            .split_once('e')
            .is_some_and(|(_, e)| e.trim_start_matches(['+', '-']).bytes().all(|b| b == b'0'))
        && !(number == 0.0
            && (mantissa.len() != text.len() || text.starts_with('-') && fraction.is_none()));
    let written: String = mantissa
        .chars()
        .filter(char::is_ascii_digit)
        .skip_while(|&c| c == '0')
        .collect();
    let rounded = number == 0.0
        || (written.len() <= 17
            && format!("{:.*e}", written.len() - 1, number.abs())
                .split('e')
                .next()
                .is_some_and(|m| m.chars().filter(char::is_ascii_digit).eq(written.chars())));
    if laid_out && rounded {
        Ok(value)
    } else {
        Err(NumberRefusal::UnrecordedDigit)
    }
}

/// `jcamp.rs`'s refusal of the parameter file `name`, keeping only where it stopped: its message can quote the file's
/// text, a key's name or a value, which may be the lab's.
fn refusal(name: &str, e: &InstrumentError) -> InstrumentError {
    let text = e.to_string();
    let at = text
        .rsplit_once(" at byte ")
        .and_then(|(_, n)| n.parse::<usize>().ok());
    InstrumentError::InvalidBruker(match at {
        Some(at) => format!("a record jcamp.rs refuses in {name} at byte {at}"),
        None => format!("a file jcamp.rs refuses as {name}"),
    })
}

/// The flags and empty strings among the tokens of a value's `Fixed` syntax from `start`, in byte order.
fn fixed_items(text: &str, start: usize, out: &mut Vec<Item>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"<>") {
            out.push(Item {
                start: start + i,
                end: start + i + 2,
                raw: Raw::Empty,
                encoding: Encoding::Ascii,
            });
            i += 2;
            continue;
        }
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let len = bytes[i..]
            .iter()
            .take_while(|b| !b.is_ascii_whitespace())
            .count();
        let flag = match &text[i..i + len] {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        };
        if let Some(flag) = flag {
            out.push(Item {
                start: start + i,
                end: start + i + len,
                raw: Raw::Flag(flag),
                encoding: Encoding::Ascii,
            });
        }
        i += len;
    }
}

impl Params {
    /// Reads `data`, the parameter file `name`, through `jcamp.rs`. Fails when `jcamp.rs` refuses it, when it is a
    /// JCAMP audit trail rather than a parameter file, when a number is not a finite `f64`, or when an array holds
    /// other than its `(0..N)` count of values.
    pub(crate) fn read(name: &str, data: &[u8]) -> Result<Self> {
        let parsed = parse_jcamp_file(data).map_err(|e| refusal(name, &e))?;
        if parsed.kind != BrukerFileKind::Jcamp {
            return Err(InstrumentError::InvalidBruker(format!(
                "a parameter file that is not JCAMP-DX parameters in {name}"
            )));
        }
        let fault = |reason: &str, key: &str, unknown: bool| {
            let key = if unknown {
                "a key jcamp.rs does not know"
            } else {
                key
            };
            InstrumentError::InvalidBruker(format!("{reason} in {name}: {key}"))
        };
        let text = |a: usize, b: usize| String::from_utf8_lossy(&data[a..b]).into_owned();
        let mut values = BTreeMap::new();
        let mut entries = Vec::new();
        let mut seen = BTreeSet::new();
        let mut first = 0;
        for (i, record) in parsed.records.iter().enumerate() {
            let end = parsed.records.get(i + 1).map_or(data.len(), |r| r.start);
            let comment = record.key == "$$";
            let private = record.key.strip_prefix('$').filter(|_| !comment);
            let body = &data[record.start..end];
            let value_start =
                record.start + body.iter().position(|&b| b == b'=').map_or(0, |e| e + 1);
            let unknown = match private {
                Some(key) => !is_known_jcamp_key(key),
                None => !comment && !STANDARD_KEYS.contains(&record.key.as_str()),
            };
            let array = private.is_some()
                && data[value_start..end]
                    .trim_ascii_start()
                    .starts_with(b"(0..");
            let mut items = Vec::new();
            let mut spec = Vec::new();
            let mut unknown_key = standard_key_name(data, record.start, value_start, &record.key);
            while parsed
                .spans
                .get(first)
                .is_some_and(|s| s.end <= record.start)
            {
                first += 1;
            }
            for span in parsed.spans[first..].iter().take_while(|s| s.start < end) {
                match span.kind {
                    FieldKind::Fixed => {
                        let from = span.start.max(value_start);
                        let to = span.end.min(end);
                        if private.is_some() && from < to {
                            fixed_items(&text(from, to), from, &mut items);
                        }
                    }
                    FieldKind::Number | FieldKind::NumericArray if comment => {}
                    FieldKind::Number if array && spec.len() < 2 => {
                        spec.push(text(span.start, span.end));
                    }
                    FieldKind::Number | FieldKind::NumericArray => {
                        let s = text(span.start, span.end);
                        let mut at = 0;
                        for token in s.split_ascii_whitespace() {
                            let offset = at + s[at..].find(token).unwrap_or(0);
                            at = offset + token.len();
                            match spelled_number(token) {
                                Ok(_) => {}
                                Err(NumberRefusal::NotFinite) => {
                                    return Err(fault(
                                        "a number that is not a finite f64",
                                        &record.key,
                                        unknown,
                                    ));
                                }
                                Err(NumberRefusal::UnrecordedDigit) => {
                                    return Err(fault(
                                        "a number spelled with a byte its value does not record",
                                        &record.key,
                                        unknown,
                                    ));
                                }
                            }
                            items.push(Item {
                                start: span.start + offset,
                                end: span.start + at,
                                raw: Raw::Number(token.to_owned()),
                                encoding: Encoding::Ascii,
                            });
                        }
                    }
                    FieldKind::String(enc, _) if span.end <= value_start => {
                        unknown_key = Some((span.start, span.end, enc));
                    }
                    FieldKind::String(enc, role) => {
                        items.push(Item {
                            start: span.start,
                            end: span.end,
                            raw: Raw::String(
                                enc.decode(&data[span.start..span.end]).into_owned(),
                                role,
                            ),
                            encoding: enc,
                        });
                    }
                }
            }
            items.sort_by_key(|it| it.start);
            let count = if array {
                if spec.len() != 2 || spec[0] != "0" {
                    return Err(fault("an array with no (0..N) count", &record.key, unknown));
                }
                let last: usize = spec[1].parse().map_err(|_| {
                    fault(
                        "an array count that is not a whole number",
                        &record.key,
                        unknown,
                    )
                })?;
                let values = items.len();
                if values != 0 && values != last + 1 {
                    return Err(fault(
                        "an array of other than its (0..N) count of values",
                        private.unwrap_or_default(),
                        unknown,
                    ));
                }
                Some(last + 1)
            } else {
                None
            };
            if record.key != "$$" && !seen.insert(record.key.clone()) {
                return Err(fault("a key written twice", &record.key, unknown));
            }
            if let Some(key) = private {
                let shown = if unknown {
                    "a key jcamp.rs does not know"
                } else {
                    key
                };
                values.insert(key.to_owned(), value_of(&items, array, name, shown)?);
            }
            entries.push(Entry {
                key: record.key.clone(),
                unknown_key,
                count,
                items,
            });
        }
        let strings: Vec<(usize, usize)> = entries
            .iter()
            .flat_map(|e| &e.items)
            .filter(|it| matches!(it.raw, Raw::String(..)))
            .filter(|it| {
                it.start > 0 && data[it.start - 1] == b'<' || data.get(it.start) == Some(&b'<')
            })
            .map(|it| (it.start, it.end))
            .collect();
        let line_ending = line_ending(data, &strings)
            .map_err(|reason| InstrumentError::InvalidBruker(format!("{reason} in {name}")))?;
        Ok(Self {
            name: name.to_owned(),
            line_ending,
            values,
            entries,
            read: RefCell::new(BTreeSet::new()),
            taken: RefCell::new(BTreeSet::new()),
        })
    }

    /// The value of private key `key`, noting that a dedicated field took its whole record.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        let value = self.values.get(key)?;
        self.read.borrow_mut().insert(key.to_owned());
        Some(value)
    }

    /// Notes that no dedicated field took private key `key` after all, so its record stays a parameter.
    pub(crate) fn release(&self, key: &str) {
        self.read.borrow_mut().remove(key);
    }

    /// Every record, in file order, with every value.
    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The first string of a `$$` comment line in role `role` that `accept` takes, with its first byte, noting that a
    /// dedicated field took that span.
    pub(crate) fn comment<T>(
        &self,
        role: StringRole,
        accept: impl Fn(&str) -> Option<T>,
    ) -> Option<(T, usize)> {
        self.entries
            .iter()
            .filter(|e| e.key == "$$")
            .flat_map(|e| &e.items)
            .find_map(|it| {
                let Raw::String(text, r) = &it.raw else {
                    return None;
                };
                let value = (*r == role).then(|| accept(text)).flatten()?;
                self.taken.borrow_mut().insert(it.start);
                Some((value, it.start))
            })
    }

    /// Every record no dedicated field took, with its values, in file order: each private key no field read, each
    /// standard record but `##END=`, and each `$$` line with only the values no field took. A record or line left with
    /// no values is not listed.
    pub(crate) fn rest(&self) -> Vec<(&str, Option<usize>, Vec<&Item>)> {
        let read = self.read.borrow();
        let taken = self.taken.borrow();
        self.entries
            .iter()
            .filter(|e| e.key != "END")
            .filter(|e| e.key == "$$" || !e.key.strip_prefix('$').is_some_and(|k| read.contains(k)))
            .map(|e| {
                let items: Vec<&Item> = e
                    .items
                    .iter()
                    .filter(|it| !taken.contains(&it.start))
                    .collect();
                (e.key.as_str(), e.count, items)
            })
            .filter(|(_, count, items)| !items.is_empty() || count.is_some())
            .collect()
    }

    /// The bytes of every value, numbers, flags and strings, in the file. Every other byte is structure.
    pub(crate) fn value_bytes(&self) -> usize {
        self.entries
            .iter()
            .flat_map(|e| &e.items)
            .filter(|it| it.raw != Raw::Empty)
            .map(|it| it.end - it.start)
            .sum()
    }
}

/// The value a dedicated field reads from a record's items.
fn value_of(items: &[Item], array: bool, name: &str, key: &str) -> Result<Value> {
    let numbers: Vec<String> = items
        .iter()
        .filter_map(|it| match &it.raw {
            Raw::Number(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    let strings: Vec<(String, StringRole, usize)> = items
        .iter()
        .filter_map(|it| match &it.raw {
            Raw::String(s, r) => Some((s.clone(), *r, it.start)),
            _ => None,
        })
        .collect();
    Ok(match (array, numbers.is_empty(), strings.is_empty()) {
        (_, true, true) => {
            if array {
                Value::Strings(Vec::new())
            } else {
                Value::Empty
            }
        }
        (true, false, true) => Value::Numbers(numbers),
        (_, true, false) => Value::Strings(strings),
        (false, false, true) if numbers.len() == 1 => Value::Number(numbers[0].clone()),
        (false, false, true) => {
            return Err(InstrumentError::InvalidBruker(format!(
                "a scalar with more than one value in {name}: {key}"
            )));
        }
        (_, false, false) => {
            return Err(InstrumentError::InvalidBruker(format!(
                "a record with both numbers and strings in {name}: {key}"
            )));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `a` and `b` are the same value, a decimal by its bits.
    fn same_value(a: DocValue, b: DocValue) -> bool {
        match (a, b) {
            (DocValue::Int(a), DocValue::Int(b)) => a == b,
            (DocValue::Decimal(a), DocValue::Decimal(b)) => a.to_bits() == b.to_bits(),
            _ => false,
        }
    }

    fn raws(items: &[&Item]) -> Vec<Raw> {
        items.iter().map(|it| it.raw.clone()).collect()
    }

    #[test]
    fn only_digits_the_value_does_not_record_are_refused() {
        for kept in [
            "0",
            "7201.5599999999995",
            "1.5",
            "100",
            "-2e-05",
            "6.02e23",
            "1e+10",
            "0.1",
            "0.002",
            "-0.5",
            "1e-300",
            "1.5e-05",
            "-2.25e+06",
            "0.10000000000000001",
            "0.10000000000000002",
        ] {
            assert!(spelled_number(kept).is_ok(), "{kept}");
        }
        for refused in [
            "0e5",
            "0.0e-05",
            "0E0",
            "0.0",
            "-0",
            "-0.0",
            "05",
            "00.5",
            ".5",
            "5.",
            "1.50",
            "1.5E+00",
            "1.5e+00",
            "1.5e0",
            "-6e-00",
            "0.1000000000000000",
            "0.1000000000000000055",
            "0.10000000000000000",
            "1.0000000000000000e-1",
            "1.5000000000000000",
            "12345678901234567.25",
            "7201.55999999999951",
            "7201.5599999999994",
            "7201.5599999999997",
            "0.1000000000000000055511151231257827",
        ] {
            assert_eq!(
                spelled_number(refused),
                Err(NumberRefusal::UnrecordedDigit),
                "{refused}"
            );
        }
        assert_eq!(spelled_number("1e999"), Err(NumberRefusal::NotFinite));
        let data = b"##TITLE= Parameter file\n##$SW_h= 0.1000000000000000055\n##END=\n";
        assert!(Params::read("acqus", data).is_err());
    }

    /// How a single-bit flip of `field`, a number after the space `jcamp.rs` writes, reads: refused, or as the value
    /// of the one token left after splitting on whitespace as the reader does, or as some other count of tokens.
    fn flipped_reads(field: &str, at: usize, bit: u32) -> Option<Option<DocValue>> {
        let mut bytes = field.as_bytes().to_vec();
        bytes[at] ^= 1 << bit;
        let text = String::from_utf8(bytes).ok()?;
        let tokens: Vec<&str> = text.split_ascii_whitespace().collect();
        match tokens.as_slice() {
            [one] => Some(spelled_number(one).ok()),
            _ => Some(None),
        }
    }

    /// The spellings of `v` correctly rounded to `significant` digits, with a fraction's trailing zeros dropped as
    /// C's `%g` drops them: plain below 10^15, where a whole number stays under 2^53, and with an exponent both as
    /// Rust writes it (`1.5e-5`) and as C does (`1.5e-05`, `1.5e+06`), and each of a positive value also with a leading `+`.
    fn rounded_spellings(v: f64, significant: usize) -> Vec<String> {
        let rounded = format!("{:.*e}", significant - 1, v.abs());
        let (mantissa, exponent) = rounded.split_once('e').unwrap();
        let exponent: i32 = exponent.parse().unwrap();
        let digits = mantissa.replace('.', "");
        let digits = digits.trim_end_matches('0');
        let digits = if digits.is_empty() { "0" } else { digits };
        let sign = if v < 0.0 { "-" } else { "" };
        let (lead, rest) = digits.split_at(1);
        let point = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let mut out = vec![
            format!("{sign}{lead}{point}e{exponent}"),
            format!(
                "{sign}{lead}{point}e{}{:02}",
                if exponent < 0 { '-' } else { '+' },
                exponent.abs()
            ),
        ];
        if exponent == 0 {
            out.clear();
        }
        if (-17..15).contains(&exponent) {
            let plain = if exponent < 0 {
                format!("0.{}{digits}", "0".repeat((-exponent - 1) as usize))
            } else {
                let whole = exponent as usize + 1;
                if digits.len() > whole {
                    format!("{}.{}", &digits[..whole], &digits[whole..])
                } else {
                    format!("{digits}{}", "0".repeat(whole - digits.len()))
                }
            };
            out.push(format!("{sign}{plain}"));
        }
        if v > 0.0 {
            let signed: Vec<String> = out.iter().map(|t| format!("+{t}")).collect();
            out.extend(signed);
        }
        out
    }

    /// For random `f64` values and each count of significant digits from 1 to 17, each spelling of the value rounded
    /// to that many digits, plain and with an exponent, is read as the value it spells, and no single-bit flip of any
    /// of its bytes, or of the space before it, reads as the same value. Only a spelling of 16 or 17 digits may be
    /// refused: there two decimals of that many digits can read as one `f64`, and only its rounding is accepted.
    #[test]
    fn no_flip_of_a_number_byte_keeps_the_value() {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let (mut checked, mut read_back) = (0u64, 0u64);
        for i in 0..1500 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let v = if i % 2 == 0 {
                f64::from_bits(x)
            } else {
                let unit = (x >> 11) as f64 / (1u64 << 53) as f64;
                let scale = 10f64.powi((x % 24) as i32 - 8);
                if x & 1 == 0 {
                    unit * scale
                } else {
                    -unit * scale
                }
            };
            if !v.is_finite() || v == 0.0 {
                continue;
            }
            for significant in 1..=17 {
                for text in rounded_spellings(v, significant) {
                    let Ok(read) = spelled_number(&text) else {
                        assert!(
                            significant >= 16,
                            "{v:e} at {significant}: {text} is refused"
                        );
                        continue;
                    };
                    read_back += 1;
                    assert!(same_value(read, grammar_value(&text).unwrap()));
                    let field = format!(" {text}");
                    for at in 0..field.len() {
                        for bit in 0..8 {
                            if let Some(Some(again)) = flipped_reads(&field, at, bit) {
                                assert!(
                                    !same_value(again, read),
                                    "{text}: flipping bit {bit} of byte {at} of {field:?} reads as the same value"
                                );
                            }
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(read_back > 50_000, "{read_back}");
        assert!(checked > 5_000_000, "{checked}");
    }

    #[test]
    fn every_line_ends_one_way_and_a_cr_ends_a_line() {
        let read = |data: &[u8]| Params::read("acqus", data).map(|p| p.line_ending);
        assert_eq!(read(b"##$TD= 16\n##END=\n").unwrap(), LineEnding::Lf);
        assert_eq!(read(b"##$TD= 16\r\n##END=\r\n").unwrap(), LineEnding::CrLf);
        assert_eq!(
            read(b"##OWNER= 12\t$$ a comment\r\n##$TD= 16\r\n##END=\r\n").unwrap(),
            LineEnding::CrLf
        );
        assert_eq!(read(b"##$TD=\t16\n##END=\n").unwrap(), LineEnding::Lf);
        assert_eq!(
            read(b"##$NAME= <a\x0cb>\n##END=\n").unwrap(),
            LineEnding::Lf
        );
        for (data, reason) in [
            (
                &b"##$TD= 16\r\n##END=\n"[..],
                "lines that end more than one way",
            ),
            (
                b"##$TD= 16\t\r\n##END=\r\n##$NS= 1\n",
                "lines that end more than one way",
            ),
            (
                b"##$D= (0..1)\n0\r2\n##END=\n",
                "a CR that does not end a line",
            ),
            (
                b"##$TD= 16\x0c\n##END=\n",
                "a vertical tab or form feed outside a string",
            ),
        ] {
            let err = read(data).map_err(|e| e.to_string()).expect_err(reason);
            assert!(err.contains(reason), "{err}");
        }
    }

    #[test]
    fn values_come_from_typed_spans() {
        let data =
            b"##TITLE= Parameter file\n##$TD= 65536\n##$NUC1= <1H>\n##$D= (0..3)\n0 1.5 0.002 0\n\
##$NAME= <>\n##$LOCKED= no\n$$ 2026-05-29 14:52:03.540 +0800  someone@host\n##END=\n";
        let p = Params::read("acqus", data).unwrap();
        assert_eq!(p.get("TD"), Some(&Value::Number("65536".to_owned())));
        assert_eq!(
            p.get("NUC1"),
            Some(&Value::Strings(vec![(
                "1H".to_owned(),
                StringRole::VendorParam,
                47
            )]))
        );
        assert_eq!(
            p.get("D"),
            Some(&Value::Numbers(
                ["0", "1.5", "0.002", "0"].map(ToOwned::to_owned).to_vec()
            ))
        );
        assert_eq!(
            p.comment(StringRole::Timestamp, |s| Some(s.to_owned()))
                .map(|(t, _)| t),
            Some("2026-05-29 14:52:03.540 +0800".to_owned())
        );
        let rest: Vec<(&str, Vec<Raw>)> = p
            .rest()
            .iter()
            .map(|(k, _, items)| (*k, raws(items)))
            .collect();
        assert_eq!(
            rest,
            [
                (
                    "TITLE",
                    vec![Raw::String(
                        "Parameter file".to_owned(),
                        StringRole::VendorHeader
                    )]
                ),
                ("$NAME", vec![Raw::Empty]),
                ("$LOCKED", vec![Raw::Flag(false)]),
                (
                    "$$",
                    vec![Raw::String(
                        "someone@host".to_owned(),
                        StringRole::LoginStamp
                    )]
                ),
            ]
        );
        let values = [
            "Parameter file",
            "65536",
            "1H",
            "0",
            "1.5",
            "0.002",
            "0",
            "no",
        ]
        .iter()
        .map(|s| s.len())
        .sum::<usize>()
            + "2026-05-29 14:52:03.540 +0800".len()
            + "someone@host".len();
        assert_eq!(p.value_bytes(), values);
    }

    #[test]
    fn arrays_hold_their_declared_count() {
        let p = Params::read(
            "acqus",
            b"##$CPDPRG= (0..2)\n<> <> <>\n##$P= (0..1)\n1 2\n##$GPNAM= (0..1)\n<x> <>\n##END=\n",
        )
        .unwrap();
        let rest = p.rest();
        assert_eq!(rest[0].1, Some(3));
        assert_eq!(raws(&rest[0].2), [Raw::Empty, Raw::Empty, Raw::Empty]);
        assert_eq!(
            raws(&rest[2].2),
            [
                Raw::String("x".to_owned(), StringRole::DatasetName),
                Raw::Empty
            ]
        );
        assert_eq!(p.get("CPDPRG"), Some(&Value::Strings(Vec::new())));
        assert!(Params::read("acqus", b"##$P= (0..2)\n1 2\n##END=\n").is_err());
    }

    #[test]
    fn text_that_is_not_utf8_reads_in_the_encoding_detected_for_it() {
        let p = Params::read("acqus", b"##$SOLVENT= <\xe9>\n##END=\n").unwrap();
        assert_eq!(p.entries()[0].items[0].encoding, Encoding::Windows1252);
        assert_eq!(
            p.get("SOLVENT"),
            Some(&Value::Strings(vec![(
                "\u{e9}".to_owned(),
                StringRole::LabIdentifier,
                13
            )]))
        );
    }

    #[test]
    fn a_value_jcamp_refuses_is_never_read() {
        assert!(Params::read("acqus", b"##$NUC1 <1H>\n##END=\n").is_err());
        assert!(Params::read("acqus", b"##$SFO1= 1e999\n##END=\n").is_err());
        assert!(Params::read("acqus", b"##$TD= 18014398509481984\n##END=\n").is_err());
    }
}
