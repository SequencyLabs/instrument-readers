use std::borrow::Cow;
use std::collections::BTreeSet;

use super::document::LineEnding;
use super::jcamp::{parse_jcamp_file, tokens};
use super::types::{BrukerFileKind, FieldKind, StringRole};
use crate::Error;
use crate::bruker::bad;
use crate::document::{Encoding, Value as DocValue};
use crate::error::{Kind, Result};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Raw {
    Number(DocValue),
    Flag(bool),
    Empty,
    String(String, StringRole),
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) raw: Raw,
    pub(crate) encoding: Encoding,
}

#[derive(Debug)]
pub(crate) struct Param {
    pub(crate) key: String,
    pub(crate) count: Option<usize>,
    pub(crate) items: Vec<Item>,
}

#[derive(Debug)]
pub(crate) struct Params {
    pub(crate) name: String,
    pub(crate) line_ending: LineEnding,
    entries: Vec<Param>,
    read: BTreeSet<String>,
    taken: BTreeSet<usize>,
}

fn grammar_value(text: &str) -> Option<DocValue> {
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

fn line_ending(
    data: &[u8],
    outside: impl Fn(usize) -> bool,
) -> std::result::Result<LineEnding, &'static str> {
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

fn whole_spelling(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn number(text: &str) -> Option<(f64, DocValue)> {
    let value = grammar_value(text)?;
    match value {
        DocValue::Int(v) if v.unsigned_abs() <= 1 << 53 => Some((v as f64, value)),
        DocValue::Int(_) => None,
        DocValue::Decimal(_) if whole_spelling(text) => None,
        DocValue::Decimal(v) => Some((v, value)),
    }
}

const NOT_FINITE: &str = "has a number that is not a finite f64";
const UNRECORDED_DIGIT: &str = "has a number spelled with a byte its value does not record";

pub(crate) fn spelled_number(text: &str) -> std::result::Result<DocValue, &'static str> {
    let (number, value) = number(text).ok_or(NOT_FINITE)?;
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
    let significant = || {
        mantissa
            .bytes()
            .filter(u8::is_ascii_digit)
            .skip_while(|&b| b == b'0')
    };
    let digits = significant().count();
    let rounded = number == 0.0
        || (digits <= 17
            && format!("{:.*e}", digits - 1, number.abs())
                .split('e')
                .next()
                .is_some_and(|m| m.bytes().filter(u8::is_ascii_digit).eq(significant())));
    if laid_out && rounded {
        Ok(value)
    } else {
        Err(UNRECORDED_DIGIT)
    }
}

pub(crate) fn fault(file: &str, what: impl Into<Cow<'static, str>>) -> Error {
    bad(Kind::malformed(what)).in_file(file.to_owned())
}

pub(crate) fn key_fault(file: &str, key: &str, what: &str) -> Error {
    fault(file, format!("{key} {what}"))
}

fn refusal(name: &str, e: &Error) -> Error {
    match e {
        Error::Invalid { at: Some(at), .. } => {
            fault(name, "a record the JCAMP-DX parser refuses").at(*at)
        }
        _ => fault(name, "a file the JCAMP-DX parser refuses"),
    }
}

fn fixed_items(bytes: &[u8], start: usize, out: &mut Vec<Item>) {
    let mut i = 0;
    while i < bytes.len() {
        let len = if bytes[i..].starts_with(b"<>") {
            2
        } else {
            bytes[i..]
                .iter()
                .take_while(|b| !b.is_ascii_whitespace())
                .count()
        };
        let raw = match &bytes[i..i + len] {
            b"<>" => Some(Raw::Empty),
            b"yes" => Some(Raw::Flag(true)),
            b"no" => Some(Raw::Flag(false)),
            _ => None,
        };
        if let Some(raw) = raw {
            out.push(Item {
                start: start + i,
                end: start + i + len,
                raw,
                encoding: Encoding::Ascii,
            });
        }
        i += len.max(1);
    }
}

impl Params {
    pub(crate) fn read(name: &str, data: &[u8]) -> Result<Self> {
        let parsed = parse_jcamp_file(data).map_err(|e| refusal(name, &e))?;
        if parsed.kind != BrukerFileKind::Jcamp {
            return Err(fault(
                name,
                "a parameter file that is not JCAMP-DX parameters",
            ));
        }
        let mut entries = Vec::new();
        let mut seen = BTreeSet::new();
        let mut first = 0;
        for (i, record) in parsed.records.iter().enumerate() {
            let end = parsed.records.get(i + 1).map_or(data.len(), |r| r.start);
            let comment = record.key == "$$";
            let private = record.key.strip_prefix('$').filter(|_| !comment);
            let values = record.values;
            let shown = &record.key;
            if private.is_some()
                && record.count.is_none()
                && data[values..end].trim_ascii_start().starts_with(b"(0..")
            {
                return Err(key_fault(name, shown, "has no (0..N) count"));
            }
            let mut items = Vec::new();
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
                        let from = span.start.max(values);
                        let to = span.end.min(end);
                        if private.is_some() && from < to {
                            fixed_items(&data[from..to], from, &mut items);
                        }
                    }
                    FieldKind::Number | FieldKind::NumericArray
                        if comment || span.start < values => {}
                    FieldKind::Number | FieldKind::NumericArray => {
                        let field = String::from_utf8_lossy(&data[span.start..span.end]);
                        for (at, token) in tokens(&field) {
                            let value = spelled_number(token)
                                .map_err(|what| key_fault(name, shown, what))?;
                            items.push(Item {
                                start: span.start + at,
                                end: span.start + at + token.len(),
                                raw: Raw::Number(value),
                                encoding: Encoding::Ascii,
                            });
                        }
                    }
                    FieldKind::String(..) if span.end <= values => {}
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
            if let Some(count) = record.count
                && !items.is_empty()
                && items.len() != count
            {
                return Err(key_fault(
                    name,
                    private.unwrap_or_default(),
                    "has other than its (0..N) count of values",
                ));
            }
            if !comment && !seen.insert(record.key.as_str()) {
                return Err(key_fault(name, shown, "is written twice"));
            }
            let entry = Param {
                key: record.key.clone(),
                count: record.count,
                items,
            };
            if let Some(key) = private {
                entry.check_shape(name, key)?;
            }
            entries.push(entry);
        }
        let line_ending = line_ending(data, |i| {
            !entries.iter().flat_map(|e| &e.items).any(|it| {
                matches!(it.raw, Raw::String(..))
                    && (it.start > 0 && data[it.start - 1] == b'<'
                        || data.get(it.start) == Some(&b'<'))
                    && (it.start..it.end).contains(&i)
            })
        })
        .map_err(|what| fault(name, what))?;
        Ok(Self {
            name: name.to_owned(),
            line_ending,
            entries,
            read: BTreeSet::new(),
            taken: BTreeSet::new(),
        })
    }

    pub(crate) fn get(&mut self, key: &str) -> Option<&Param> {
        let param = self
            .entries
            .iter()
            .find(|e| e.key.strip_prefix('$') == Some(key) && e.key != "$$")?;
        self.read.insert(key.to_owned());
        (!param.is_empty()).then_some(param)
    }

    pub(crate) fn release(&mut self, key: &str) {
        self.read.remove(key);
    }

    pub(crate) fn entries(&self) -> &[Param] {
        &self.entries
    }

    pub(crate) fn comment<T>(
        &mut self,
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
                self.taken.insert(it.start);
                Some((value, it.start))
            })
    }

    pub(crate) fn rest(&self) -> Vec<(&str, Option<usize>, Vec<&Item>)> {
        let (read, taken) = (&self.read, &self.taken);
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
            .collect()
    }
}

impl Param {
    pub(crate) fn numbers(&self) -> impl Iterator<Item = DocValue> + '_ {
        self.items.iter().filter_map(|it| match it.raw {
            Raw::Number(v) => Some(v),
            _ => None,
        })
    }

    pub(crate) fn strings(&self) -> impl Iterator<Item = (&str, usize)> {
        self.items.iter().filter_map(|it| match &it.raw {
            Raw::String(s, _) => Some((s.as_str(), it.start)),
            _ => None,
        })
    }

    pub(crate) fn number(&self) -> Option<DocValue> {
        let mut numbers = self.numbers();
        match (
            self.count,
            numbers.next(),
            numbers.next(),
            self.strings().next(),
        ) {
            (None, Some(v), None, None) => Some(v),
            _ => None,
        }
    }

    pub(crate) fn string(&self) -> Option<(String, usize)> {
        let mut strings = self.strings();
        match (strings.next(), strings.next(), self.numbers().next()) {
            (Some((text, start)), None, None) => Some((text.to_owned(), start)),
            _ => None,
        }
    }

    pub(crate) fn array(&self) -> Option<Vec<DocValue>> {
        if self.count.is_none() || self.strings().next().is_some() {
            return None;
        }
        let numbers: Vec<DocValue> = self.numbers().collect();
        (!numbers.is_empty()).then_some(numbers)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.count.is_none() && self.numbers().next().is_none() && self.strings().next().is_none()
    }

    fn check_shape(&self, name: &str, key: &str) -> Result<()> {
        let numbers = self.numbers().count();
        if numbers > 0 && self.strings().next().is_some() {
            return Err(key_fault(name, key, "has both numbers and strings"));
        }
        if numbers > 1 && self.count.is_none() {
            return Err(key_fault(name, key, "has more than one value"));
        }
        Ok(())
    }
}
