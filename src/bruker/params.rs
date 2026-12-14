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
            if !comment && !seen.insert(record.key.clone()) {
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
        let strings: Vec<(usize, usize)> = entries
            .iter()
            .flat_map(|e| &e.items)
            .filter(|it| matches!(it.raw, Raw::String(..)))
            .filter(|it| {
                it.start > 0 && data[it.start - 1] == b'<' || data.get(it.start) == Some(&b'<')
            })
            .map(|it| (it.start, it.end))
            .collect();
        let line_ending = line_ending(data, &strings).map_err(|what| fault(name, what))?;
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
        let numbers: Vec<DocValue> = self.numbers().collect();
        (self.count.is_some() && !numbers.is_empty() && self.strings().next().is_none())
            .then_some(numbers)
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

#[cfg(test)]
mod tests {
    use super::*;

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
            assert_eq!(spelled_number(refused), Err(UNRECORDED_DIGIT), "{refused}");
        }
        assert_eq!(spelled_number("1e999"), Err(NOT_FINITE));
        assert_eq!(grammar_value("16"), Some(DocValue::Int(16)));
        assert_eq!(grammar_value("-3"), Some(DocValue::Int(-3)));
        assert_eq!(grammar_value("1.5"), Some(DocValue::Decimal(1.5)));
        assert_eq!(grammar_value("1e-05"), Some(DocValue::Decimal(1e-5)));
        let data = b"##TITLE= Parameter file\n##$SW_h= 0.1000000000000000055\n##END=\n";
        assert!(Params::read("acqus", data).is_err());
    }

    fn read_number_field(field: &[u8]) -> Option<DocValue> {
        let mut tokens = std::str::from_utf8(field).ok()?.split_ascii_whitespace();
        let number = tokens.next()?;
        if tokens.next().is_some() {
            return None;
        }
        spelled_number(number).ok()
    }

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
                    let mut field = format!(" {text}").into_bytes();
                    for at in 0..field.len() {
                        for bit in 0..8 {
                            field[at] ^= 1 << bit;
                            let again = read_number_field(&field);
                            field[at] ^= 1 << bit;
                            if let Some(again) = again {
                                assert!(
                                    !same_value(again, read),
                                    "{text}: flipping bit {bit} of byte {at} of the space-prefixed field reads as the same value"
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
                b"##$TD= 16\t\r\n##$NS= 1\n##END=\r\n",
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
        let mut p = Params::read("acqus", data).unwrap();
        assert_eq!(
            p.get("TD").map(Param::number),
            Some(Some(DocValue::Int(65536)))
        );
        assert_eq!(
            p.get("NUC1").map(Param::string),
            Some(Some(("1H".to_owned(), 47)))
        );
        assert_eq!(
            p.get("D").map(Param::array),
            Some(Some(vec![
                DocValue::Int(0),
                DocValue::Decimal(1.5),
                DocValue::Decimal(0.002),
                DocValue::Int(0)
            ]))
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
                    vec![Raw::String("Parameter file".to_owned(), StringRole::Text)]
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
    }

    #[test]
    fn arrays_hold_their_declared_count() {
        let mut p = Params::read(
            "acqus",
            b"##$CPDPRG= (0..2)\n<> <> <>\n##$P= (0..1)\n1 2\n##$GPNAM= (0..1)\n<x> <>\n##END=\n",
        )
        .unwrap();
        let rest = p.rest();
        assert_eq!(rest[0].1, Some(3));
        assert_eq!(raws(&rest[0].2), [Raw::Empty, Raw::Empty, Raw::Empty]);
        assert_eq!(
            raws(&rest[2].2),
            [Raw::String("x".to_owned(), StringRole::Text), Raw::Empty]
        );
        assert_eq!(p.get("CPDPRG").map(Param::string), Some(None));
        assert!(Params::read("acqus", b"##$P= (0..2)\n1 2\n##END=\n").is_err());
        assert!(Params::read("acqus", b"##$P= (0..18446744073709551615)\n##END=\n").is_err());
    }

    #[test]
    fn text_that_is_not_utf8_reads_in_the_encoding_detected_for_it() {
        let mut p = Params::read("acqus", b"##$SOLVENT= <\xe9>\n##END=\n").unwrap();
        assert_eq!(p.entries()[0].items[0].encoding, Encoding::Windows1252);
        assert_eq!(
            p.get("SOLVENT").map(Param::string),
            Some(Some(("\u{e9}".to_owned(), 13)))
        );
    }

    #[test]
    fn an_equals_sign_in_a_comment_is_not_a_key_separator() {
        let mut p = Params::read(
            "acqus",
            b"##$TD= 16\n$$ 2026-05-29 14:52:03.540 +0800  a=b\n##END=\n",
        )
        .unwrap();
        assert!(
            p.entries()
                .iter()
                .all(|e| e.key != "$$ 2026-05-29 14:52:03.540 +0800  a")
        );
        assert!(p.comment(StringRole::Timestamp, |_| Some(())).is_some());
    }

    #[test]
    fn a_value_jcamp_refuses_is_never_read() {
        assert!(Params::read("acqus", b"##$NUC1 <1H>\n##END=\n").is_err());
        assert!(Params::read("acqus", b"##$SFO1= 1e999\n##END=\n").is_err());
        assert!(Params::read("acqus", b"##$TD= 18014398509481984\n##END=\n").is_err());
    }
}
