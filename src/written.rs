//! Values written by a lab into instrument files, located by byte offset or surrounding bytes.
mod archive;
mod clean;
mod words;
pub use clean::*;
pub use words::{Pattern, Words};
mod lcd;
pub mod mnova_document;
mod patterns;
mod registry;

use crate::{ole, openlab, thermo};
pub use archive::*;
use patterns::*;
use regex::bytes::Regex;
pub use registry::*;

/// The regex `$pat` compiles to, compiled once. Every pattern is a constant, so one that does not compile is a bug
/// any test that reaches it finds.
macro_rules! pattern {
    ($ty:ty, $pat:expr) => {{
        static RE: std::sync::LazyLock<$ty> = std::sync::LazyLock::new(|| {
            #[allow(clippy::expect_used, reason = "constant pattern")]
            let re = <$ty>::new($pat).expect("constant pattern");
            re
        });
        &*RE
    }};
}
pub(crate) use pattern;

pub const UNCLASSIFIED: &str = "an OpenLab file holds a field openlab.FIELDS does not name";
pub const UNGIVEN: &str = "an OpenLab result set names a login or sample name no field gives";
pub const NO_SLOT: &str = "a masked member no longer fits its slot in an OpenLab zip";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no word matcher for {0}")]
    MissingEncoding(&'static str),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Refused(&'static str),
    #[error("{0}")]
    Instrument(#[from] crate::InstrumentError),
    #[error("missing archive member: {0}")]
    MissingMember(String),
}

#[derive(Default, Debug)]
pub struct Value<'a> {
    pub before: &'a [u8],
    pub value: &'a [u8],
    pub after: &'a [u8],
    pub at: Option<usize>,
    pub personal: bool,
}

impl<'a> Value<'a> {
    pub(super) fn placed(data: &'a [u8], start: usize, end: usize, personal: bool) -> Self {
        Self {
            value: &data[start..end],
            at: Some(start),
            personal,
            ..Self::default()
        }
    }
}

fn matches<'a>(re: &Regex, data: &'a [u8], groups: &[usize]) -> Vec<Value<'a>> {
    let mut out = Vec::new();
    for m in re.captures_iter(data) {
        for &g in groups {
            if let Some(v) = m.get(g + 1) {
                out.push(Value {
                    before: m.get(g).map_or(&[][..], |x| x.as_bytes()),
                    value: v.as_bytes(),
                    after: m.get(g + 2).map_or(&[][..], |x| x.as_bytes()),
                    ..Value::default()
                });
            }
        }
    }
    out
}

fn binary_paths(data: &[u8]) -> Vec<Value<'_>> {
    [
        pattern!(Regex, BINARY_PATH_0),
        pattern!(Regex, BINARY_PATH_1),
    ]
    .into_iter()
    .flat_map(|p| {
        p.find_iter(data)
            .map(|m| Value::placed(data, m.start(), m.end(), false))
    })
    .collect()
}

fn andi(data: &[u8]) -> Vec<Value<'_>> {
    let mut out = Vec::new();
    for &name in ANDI {
        let mut head = (name.len() as u32).to_be_bytes().to_vec();
        head.extend(name);
        head.resize(head.len().next_multiple_of(4), 0);
        head.extend(2u32.to_be_bytes());
        if let Some(at) = memchr::memmem::find(data, &head) {
            let pos = at + head.len();
            let start = (pos + 4).min(data.len());
            let len = data[pos..start]
                .iter()
                .fold(0usize, |n, &b| (n << 8) + usize::from(b));
            let raw = &data[start..start.saturating_add(len).min(data.len())];
            let end = raw.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
            out.push(Value {
                before: &data[at..start],
                value: &raw[..end],
                after: &raw[end..],
                ..Value::default()
            });
        }
    }
    out
}

fn bruker<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if binary(data) {
        if matches!(format_named("bruker")?.kind(path), Some(SIGNAL | REPORT)) {
            return Ok(vec![]);
        }
        return Err(Error::Invalid(format!(
            "{path} is binary, which only a Bruker signal or report may be"
        )));
    }
    if path.rsplit('/').next() == Some("title") {
        let mut lines = Vec::new();
        let mut rest = data;
        while !rest.is_empty() {
            let end = rest
                .iter()
                .position(|b| matches!(b, b'\r' | b'\n'))
                .unwrap_or(rest.len());
            lines.push(Value {
                value: &rest[..end],
                ..Value::default()
            });
            rest = rest[end..]
                .strip_prefix(b"\r\n")
                .or_else(|| rest.get(end + 1..))
                .unwrap_or_default();
        }
        return Ok(lines);
    }
    let mut out = matches(pattern!(Regex, BRUKER), data, &[1, 3]);
    if path.ends_with(".xml") {
        out.extend(matches(pattern!(Regex, BRUKER_XML), data, &[1]));
    }
    for mut value in matches(pattern!(Regex, AUDIT_ENTRY), data, &[1, 3]) {
        value.personal = value.after == b">,<";
        out.push(value);
    }
    for mut value in matches(pattern!(Regex, STAMP), data, &[1]) {
        value.personal = true;
        out.push(value);
    }
    for re in [
        pattern!(Regex, ICON_NMR_USER),
        pattern!(Regex, BY_USER),
        pattern!(Regex, ON_HOST),
    ] {
        out.extend(matches(re, data, &[1]));
    }
    if path.ends_with(".txt") {
        for mut value in matches(pattern!(Regex, TOPSPIN_FIELD), data, &[1, 4]) {
            let start = value
                .before
                .iter()
                .position(|b| !b" \t,=".contains(b))
                .unwrap_or(value.before.len());
            value.personal = value.before[start..].starts_with(b"USER");
            out.push(value);
        }
    }
    Ok(out)
}

fn thermo<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let spans = thermo::text_spans(data, path.ends_with(".sld"))?;
    let mut out = Vec::new();
    for (a, b, end) in spans.logins {
        out.push(Value {
            value: &data[a..b],
            after: &data[b..end],
            personal: true,
            ..Value::default()
        });
    }
    for (a, b) in spans.strings {
        let before = a
            .checked_sub(4)
            .and_then(|start| data.get(start..a))
            .ok_or_else(|| Error::Invalid(format!("no string length before byte {a}")))?;
        out.push(Value {
            before,
            value: &data[a..b],
            ..Value::default()
        });
    }
    Ok(out)
}

fn uv<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if path.ends_with(".txt") {
        return Ok(matches(pattern!(Regex, UV_TXT), data, &[1]));
    }
    if path.ends_with(".xls") {
        return Ok(matches(pattern!(Regex, UV_XLS), data, &[1]));
    }
    let mut out = Vec::new();
    if format_named("uv")?.ends.iter().any(|s| path.ends_with(s)) {
        for at in (1071..data.len().saturating_sub(21)).step_by(525) {
            let field = &data[at..at + 21];
            let len = usize::from(field[0]);
            if !(1..21).contains(&len)
                || field[1..=len].contains(&0)
                || field[len + 1..].iter().any(|&b| b != 0)
            {
                return Err(Error::Invalid(format!("no sample name field at byte {at}")));
            }
            out.push(Value {
                before: &field[..1],
                value: &field[1..=len],
                after: &field[len + 1..],
                ..Value::default()
            });
        }
    }
    Ok(out)
}

fn openlab<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if name.ends_with(".chk") || pattern!(regex::Regex, ZIPS).is_match(name) {
        return Ok(vec![]);
    }
    if name.ends_with(".ch") {
        if !data.starts_with(b"\x03179") {
            return Err(Error::Invalid(format!(
                "{name} is not a ChemStation signal"
            )));
        }
        let mut out = Vec::new();
        for at in [0x35a, 0x559, 0x758, 0xa0e, 0xc11] {
            let n = usize::from(
                *data
                    .get(at)
                    .ok_or_else(|| Error::Invalid("truncated ChemStation header".into()))?,
            );
            let start = at + 1;
            let end = (start + n * 2).min(data.len());
            let personal = at == 0x758
                && openlab::login(
                    &crate::binary::utf16(&data[start..end], u16::from_le_bytes)
                        .ok_or_else(|| Error::Invalid("not UTF-16".into()))?,
                );
            out.push(Value::placed(data, start, end, personal));
        }
        return Ok(out);
    }
    if name.ends_with("/audittrail") {
        return Ok(vec![Value::placed(data, 0, data.len(), false)]);
    }
    if data.iter().find(|b| !b"\xef\xbb\xbf\xff\xfe".contains(b)) == Some(&b'<') {
        return openlab::written_values(name, data);
    }
    Ok(binary_paths(data))
}

pub fn read<'a>(format: &str, path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let name = path.to_lowercase();
    let mut out = Vec::new();
    match format {
        "andi" if name.ends_with(".cdf") => out = andi(data),
        "shimadzu" if name.ends_with(".lcd") => out = lcd::read(data)?,
        "bruker" => out = bruker(&name, data)?,
        "waters" => {
            if name.ends_with("_history.inf") {
                out = binary_paths(data);
            }
            if name.ends_with("_header.txt") {
                out.extend(matches(pattern!(Regex, WATERS), data, &[1]));
            }
            if !binary(data) {
                out.extend(matches(pattern!(Regex, WINDOWS_PATH), data, &[1]));
            }
        }
        "masshunter" => {
            if name.ends_with(".xml") {
                out = matches(pattern!(Regex, XML_PATH), data, &[1]);
            }
            if name.ends_with("qualresult.bin") {
                out = binary_paths(data);
            }
            if name.ends_with("sample_info.xml") {
                let personal = personal_re();
                let mut previous = 0;
                let mut field = None;
                for m in pattern!(Regex, MASSHUNTER).captures_iter(data) {
                    let at = m.get(0).map_or(0, |s| s.start());
                    if let Some(i) = memchr::memmem::rfind(&data[previous..at], b"<Name>") {
                        field = Some(previous + i);
                    }
                    let personal = field.is_some_and(|i| personal.is_match(&data[i..at]));
                    out.push(Value {
                        before: b"<Value>",
                        value: m.get(2).map_or(&[], |s| s.as_bytes()),
                        after: b"</Value>",
                        personal,
                        at: None,
                    });
                    previous = at;
                }
            }
        }
        "chromeleon" if name.ends_with(".cmd") || name.ends_with("header.xml") => {
            out = matches(pattern!(Regex, CHROMELEON), data, &[1])
        }
        "chromeleon" | "thermo" if data.starts_with(thermo::MAGIC) => out = thermo(&name, data)?,
        "chromeleon"
            if name.ends_with(".raw") && !data.starts_with(crate::chromeleon::SIGNAL_TAG) =>
        {
            out = binary_paths(data)
        }
        "omnic" if name.ends_with(".spa") => {
            if !data.starts_with(b"Spectral Data File") {
                return Err(Error::Invalid(format!("{path} is not an OMNIC spectrum")));
            }
            let start = data.len().min(30);
            let field = &data[start..data.len().min(285)];
            let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
            out.push(Value {
                before: &data[..start],
                value: &field[..end],
                after: &field[end..],
                ..Value::default()
            });
        }
        "uv" => out = uv(&name, data)?,
        "openlab" => out = openlab(&name, data)?,
        "mnova" if place(path).0 != path => out = bruker(&name, data)?,
        "mnova" if name.ends_with(".mnova") => out = mnova_document::read(data)?,
        _ => {}
    }
    let personal = personal_re();
    out.retain_mut(|v| {
        v.personal |= personal.is_match(v.before);
        v.value.iter().any(|b| !b" \0".contains(b))
    });
    Ok(out)
}

fn personal_re() -> &'static Regex {
    pattern!(Regex, PERSONAL)
}
