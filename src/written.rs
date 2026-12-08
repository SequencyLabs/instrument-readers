//! Values written by a lab into instrument files, located by byte offset or surrounding bytes.
mod archive;
mod clean;
pub use clean::*;
mod lcd;
pub mod measure;
pub mod mnova_document;
mod patterns;
mod registry;
pub mod spe;

use crate::{ole, openlab, thermo, waters};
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

/// Wire encoding used to write mask placeholder bytes (`'X'`) into a field without producing
/// invalid or Han UTF-16 code units such as `0x5858` (U+5858).
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaskEncoding {
    /// 8-bit text or raw byte field: overwrite each non-zero byte with `0x58` (`'X'`).
    #[default]
    Bytes,
    /// Little-endian UTF-16: overwrite each non-NUL 2-byte code unit with `[0x58, 0x00]`.
    Utf16Le,
    /// Big-endian UTF-16: overwrite each non-NUL 2-byte code unit with `[0x00, 0x58]`.
    Utf16Be,
    /// Opaque whole stream or unallocated slack: overwrite every byte with `0x00`, avoiding `58 58`
    /// (`U+5858`) regardless of alignment or length.
    Zero,
}

impl MaskEncoding {
    /// The code unit an X is in this encoding, or None in 8-bit text or zeroed areas.
    pub(crate) fn x(self) -> Option<[u8; 2]> {
        match self {
            Self::Bytes | Self::Zero => None,
            Self::Utf16Le => Some([b'X', 0]),
            Self::Utf16Be => Some([0, b'X']),
        }
    }
}

impl From<thermo::StringEncoding> for MaskEncoding {
    fn from(encoding: thermo::StringEncoding) -> Self {
        match encoding {
            thermo::StringEncoding::Utf16Le => Self::Utf16Le,
            thermo::StringEncoding::Utf8 | thermo::StringEncoding::Ascii => Self::Bytes,
            thermo::StringEncoding::Zero => Self::Zero,
        }
    }
}

#[derive(Default, Debug)]
pub struct Value<'a> {
    pub before: &'a [u8],
    pub value: &'a [u8],
    pub after: &'a [u8],
    pub at: Option<usize>,
    pub personal: bool,
    pub encoding: MaskEncoding,
}

impl<'a> Value<'a> {
    pub(crate) fn placed(data: &'a [u8], start: usize, end: usize, personal: bool) -> Self {
        Self::placed_encoded(data, start, end, personal, MaskEncoding::Bytes)
    }

    pub(crate) fn placed_encoded(
        data: &'a [u8],
        start: usize,
        end: usize,
        personal: bool,
        encoding: MaskEncoding,
    ) -> Self {
        Self {
            value: &data[start..end],
            at: Some(start),
            personal,
            encoding,
            ..Self::default()
        }
    }

    /// Where the value starts in `data`, the file it was read from: at its offset, or at each place its bytes and
    /// those around it occur, as the cleaner masks it and as a clean copy is checked (`measure::outside`).
    pub(super) fn starts(&self, data: &[u8]) -> Vec<usize> {
        if let Some(at) = self.at {
            return vec![at];
        }
        let needle = [self.before, self.value, self.after].concat();
        let finder = memchr::memmem::Finder::new(&needle);
        let mut out = Vec::new();
        let mut pos = 0;
        while let Some(at) = finder.find(&data[pos..]) {
            out.push(pos + at + self.before.len());
            pos += at + 1;
        }
        out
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

/// What a person or the lab wrote into a MassHunter qualitative result (`QualResult.bin`), resolved
/// byte-for-byte through the MS-NRBF object graph (`masshunter::parse_qual_result`). Any trailing
/// stale bytes left after the last stream's `MessageEnd` are masked whole rather than held.
fn qual_result(data: &[u8]) -> Result<Vec<Value<'_>>, Error> {
    let parsed = crate::masshunter::parse_qual_result(data)?;
    Ok(parsed
        .mask_spans
        .into_iter()
        .map(|m| Value::placed(data, m.start, m.end, m.personal))
        .collect())
}

/// What a person or the lab wrote into a MassHunter XML file, typed byte-for-byte against the
/// closed MassHunter XML schemas (`masshunter::parse_xml_file`).
fn masshunter_xml(data: &[u8]) -> Result<Vec<Value<'_>>, Error> {
    let parsed = crate::masshunter::parse_xml_file(data)?;
    Ok(parsed
        .mask_spans
        .into_iter()
        .map(|m| Value::placed(data, m.start, m.end, m.personal))
        .collect())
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

/// The fields the Bruker reader masks in `data`, the file at `path`.
fn bruker<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let check_path = if place(path).0 == path {
        path
    } else {
        path.split_once('!')
            .and_then(|(_, rest)| rest.split_once('/'))
            .map_or(path, |(_, inner)| inner)
    };
    let bruker = format_named("bruker")?;
    let lower = check_path.to_lowercase();
    if matches!(bruker.kind(&lower), Some(SIGNAL | REPORT)) {
        return Ok(vec![]);
    }
    let parsed = crate::bruker::parse_file(path, data)?;
    let fields = crate::bruker::select_fields_to_mask(&parsed);
    let mut out = Vec::with_capacity(fields.len());
    for (idx, f) in fields.iter().enumerate() {
        let prev_end = if idx > 0 { fields[idx - 1].end } else { 0 };
        let next_start = if idx + 1 < fields.len() {
            fields[idx + 1].start
        } else {
            data.len()
        };
        let mut before_start = f.start;
        while before_start > prev_end && !matches!(data[before_start - 1], b'\n' | b'\r') {
            before_start -= 1;
        }
        let mut after_end = f.end;
        while after_end < next_start && !matches!(data[after_end], b'\n' | b'\r') {
            after_end += 1;
        }
        if after_end < next_start && data[after_end] == b'\r' {
            after_end += 1;
        }
        if after_end < next_start && data[after_end] == b'\n' {
            after_end += 1;
        }
        out.push(Value {
            before: &data[before_start..f.start],
            value: &data[f.start..f.end],
            after: &data[f.end..after_end],
            at: Some(f.start),
            personal: f.personal,
            encoding: MaskEncoding::Bytes,
        });
    }
    Ok(out)
}

fn thermo<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let doc = if path.ends_with(".sld") {
        thermo::parse_sld_document(data)?
    } else if path.ends_with(".raw") {
        thermo::parse_raw_document(data)?
    } else {
        thermo::parse_document(data)?
    };
    let fields = thermo::select_fields_to_mask(data, &doc);
    Ok(fields
        .into_iter()
        .map(|f| Value::placed_encoded(data, f.start, f.end, f.personal, f.encoding.into()))
        .collect())
}

/// The operators of a UV quantitation file (`spe::operators`). A UV text export (`.all`, `.sca`,
/// `.xls`, `.txt`) holds no person field, so the cleaner reads nothing in one.
fn uv<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if ![".spe", ".sp2", ".sp3", ".sp4"]
        .iter()
        .any(|s| path.ends_with(s))
    {
        return Ok(Vec::new());
    }
    Ok(spe::operators(data)?
        .into_iter()
        .map(|r| Value::placed(data, r.start, r.end, true))
        .collect())
}

fn openlab_xml(data: &[u8]) -> bool {
    pattern!(Regex, r"(?-u)\A(?:(?:\xef\xbb\xbf)?[ \t\r\n]*<|(?:\xff\xfe)?(?:[ \t\r\n]\x00)*<\x00|(?:\xfe\xff)?(?:\x00[ \t\r\n])*\x00<)")
        .is_match(data)
}

fn openlab<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if openlab_unread(name)? {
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
            out.push(Value::placed_encoded(
                data,
                start,
                end,
                personal,
                MaskEncoding::Utf16Le,
            ));
        }
        return Ok(out);
    }
    if openlab_xml(data) {
        return openlab::written_values(data);
    }
    Ok(Vec::new())
}

fn waters_written<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if !name.ends_with("_header.txt") {
        return Ok(Vec::new());
    }
    let parsed = waters::parse_file(name, data)?;
    Ok(waters::select_fields_to_mask(&parsed)
        .into_iter()
        .map(|f| Value::placed(data, f.start, f.end, f.personal))
        .collect())
}

/// Whether an OpenLab file at `name`, lowercase, is one its reader reads nothing in: a checksum, or a zip archive,
/// whose members it reads instead.
fn openlab_unread(name: &str) -> Result<bool, Error> {
    Ok(name.ends_with(".chk")
        || format_named("openlab")?
            .zipped()
            .is_some_and(|z| z.is_match(name)))
}

/// The person fields the reader of `format` locates in `data`, the file at `path`: each field that names a person,
/// such as an operator, a user, a login, an analyst, an author or a signer, which the cleaner masks in place. A field
/// is a person's when its reader says so (`Value::personal`) or the bytes before it name one (`PERSONAL`). Nothing
/// else in a file is masked, and a format whose reader knows no person field gives none.
pub fn read<'a>(format: &str, path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    let name = path.to_lowercase();
    let mut out = Vec::new();
    match format {
        "andi" if name.ends_with(".cdf") => out = andi(data),
        "shimadzu" if name.ends_with(".lcd") => out = lcd::read(data)?,
        "bruker" => out = bruker(&name, data)?,
        "waters" => out = waters_written(&name, data)?,
        "masshunter" => {
            if name.ends_with(".xml") {
                out = masshunter_xml(data)?;
            } else if name.ends_with("qualresult.bin") {
                out = qual_result(data)?;
            }
        }
        "chromeleon" if name.ends_with("header.xml") || name.ends_with(".cmd") => {
            out = matches(pattern!(Regex, CHROMELEON), data, &[1])
        }
        "thermo" if name.ends_with(".raw") || name.ends_with(".sld") => out = thermo(&name, data)?,
        "chromeleon" if data.starts_with(thermo::MAGIC) => out = thermo(&name, data)?,
        "uv" => out = uv(&name, data)?,
        "openlab" => out = openlab(&name, data)?,
        "mnova" if place(path).0 != path => out = bruker(&name, data)?,
        "mnova" if name.ends_with(".mnova") => out = mnova_document::read(data)?,
        _ => {}
    }
    let personal = personal_re();
    out.retain_mut(|v| {
        v.personal |= personal.is_match(v.before);
        v.personal && v.value.iter().any(|b| !b" \0".contains(b))
    });
    Ok(out)
}

fn personal_re() -> &'static Regex {
    pattern!(Regex, PERSONAL)
}
