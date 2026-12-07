//! Values written by a lab into instrument files, located by byte offset or surrounding bytes.
mod archive;
mod clean;
mod words;
pub use clean::*;
pub use words::{ALONE, Pattern, RUN_MIN, RUN_MIN_UTF16, Words, runs};
mod lcd;
pub mod measure;
pub mod mnova_document;
pub mod nrbf;
pub mod own_names;
mod patterns;
mod registry;
pub mod signal;
pub mod spe;
mod text;

use crate::{ole, openlab, thermo, waters};
pub use archive::*;
use patterns::*;
use regex::bytes::Regex;
pub use registry::*;
pub use text::*;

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

fn binary_paths(data: &[u8]) -> Vec<Value<'_>> {
    [
        (pattern!(Regex, BINARY_PATH_0), MaskEncoding::Bytes),
        (pattern!(Regex, BINARY_PATH_1), MaskEncoding::Utf16Le),
    ]
    .into_iter()
    .flat_map(|(p, enc)| {
        p.find_iter(data)
            .map(move |m| Value::placed_encoded(data, m.start(), m.end(), false, enc))
    })
    .collect()
}

/// A MassHunter qualitative result whose bytes run on past its last stream, which an earlier, longer save left and
/// MassHunter never reads. No reader locates a field in them, so no field can be masked there, and the artifact is held.
pub const UNREAD_TAIL: &str = "a file holds bytes after its last stream that no reader reads";

/// What a person typed into a MassHunter qualitative result, by the member of the .NET object each string is the
/// value of (`nrbf::walk`): the whole of a member that names a person, a processing history's `m_userName` in the lab's
/// files, and each dataset path any other string holds. A file with bytes after its streams (`Nrbf::tail`) is refused
/// (`UNREAD_TAIL`).
fn qual_result(data: &[u8]) -> Result<Vec<Value<'_>>, Error> {
    let personal = pattern!(Regex, r"(?i-u)^m_(user|operator|analyst|login)");
    let walked = nrbf::walk(data)?;
    if walked.tail.is_some() {
        return Err(Error::Refused(UNREAD_TAIL));
    }
    let mut out = Vec::new();
    for s in walked.strings {
        if personal.is_match(s.member.as_bytes()) {
            out.push(Value::placed(data, s.text.start, s.text.end, true));
        } else {
            out.extend(binary_paths(&data[s.text.clone()]).into_iter().map(|v| {
                let at = s.text.start + v.at.unwrap_or(0);
                Value::placed_encoded(data, at, at + v.value.len(), false, v.encoding)
            }));
        }
    }
    Ok(out)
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

/// The pattern of the dataset paths a Bruker text file gives, by the file TopSpin writes: an audit trail, a portfolio,
/// a projection or a table. No other file's path is a field, so a name in one holds the file.
fn bruker_paths(path: &str, data: &[u8]) -> Option<&'static Regex> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if matches!(name, "audita.txt" | "auditp.txt") {
        Some(pattern!(Regex, BRUKER_AUDIT_PATH))
    } else if name.starts_with("portf") || name.ends_with(".por") {
        Some(pattern!(Regex, BRUKER_PORTFOLIO_PATH))
    } else if pattern!(regex::Regex, r"\Af\dproj[np]\z").is_match(name) {
        Some(pattern!(Regex, BRUKER_PROJECTION_PATH))
    } else if name.ends_with(".txt")
        && pattern!(regex::bytes::Regex, r"(?-u)\A(?:#[^\r\n]*\r?\n)?# TOPSPIN").is_match(data)
    {
        Some(pattern!(Regex, BRUKER_TABLE_PATH))
    } else {
        None
    }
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
    out.extend(matches(
        pattern!(Regex, BRUKER_USER_PARAMETER),
        data,
        &[1, 4],
    ));
    if path.ends_with(".xml") {
        out.extend(matches(pattern!(Regex, BRUKER_XML), data, &[1]));
    }
    if let Some(paths) = bruker_paths(path, data) {
        out.extend(matches(paths, data, &[1, 4]));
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
            encoding: MaskEncoding::Utf16Le,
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
            encoding: MaskEncoding::Utf16Le,
            ..Value::default()
        });
    }
    Ok(out)
}

/// What a person typed into a UV file: a text export's fields, or a quantitation file's operators and sample names,
/// as its reader lays them out (`spe::read`).
fn uv<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if path.ends_with(".txt") {
        return Ok(matches(pattern!(Regex, UV_TXT), data, &[1]));
    }
    if path.ends_with(".xls") {
        return Ok(matches(pattern!(Regex, UV_XLS), data, &[1]));
    }
    if !format_named("uv")?.ends.iter().any(|s| path.ends_with(s)) {
        return Ok(Vec::new());
    }
    let found = spe::read(data)?;
    Ok(found
        .operators
        .into_iter()
        .map(|r| Value::placed(data, r.start, r.end, true))
        .chain(
            found
                .samples
                .into_iter()
                .map(|r| Value::placed(data, r.start, r.end, false)),
        )
        .collect())
}

fn openlab_xml(data: &[u8]) -> bool {
    pattern!(Regex, r"(?-u)\A(?:(?:\xef\xbb\xbf)?[ \t\r\n]*<|(?:\xff\xfe)?(?:[ \t\r\n]\x00)*<\x00|(?:\xfe\xff)?(?:\x00[ \t\r\n])*\x00<)")
        .is_match(data)
}

fn openlab<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if name.ends_with(".chk")
        || format_named("openlab")?
            .zipped()
            .is_some_and(|z| z.is_match(name))
    {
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
    if name.ends_with("/audittrail") {
        return Ok(vec![Value::placed_encoded(
            data,
            0,
            data.len(),
            false,
            MaskEncoding::Zero,
        )]);
    }
    if openlab_xml(data) {
        return openlab::written_values(name, data);
    }
    Ok(binary_paths(data))
}

fn waters_written<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Value<'a>>, Error> {
    if !(name.ends_with("_header.txt")
        || name.ends_with("_extern.inf")
        || name.ends_with("_inlet.inf")
        || name.ends_with("_history.inf"))
    {
        return Ok(Vec::new());
    }
    let parsed = waters::parse_file(name, data)?;
    Ok(waters::select_fields_to_mask(&parsed)
        .into_iter()
        .map(|f| Value::placed(data, f.start, f.end, f.personal))
        .collect())
}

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
                out = matches(pattern!(Regex, XML_PATH), data, &[1]);
                out.extend(matches(pattern!(Regex, XML_PERSON), data, &[1]));
            }
            if name.ends_with("qualresult.bin") {
                out = qual_result(data)?;
            }
            if name.ends_with(".stg") {
                let doc = crate::masshunter::parse_stg(data)?;
                out = crate::masshunter::stg::select_fields_to_mask(data, &doc)
                    .into_iter()
                    .map(|(start, end)| {
                        Value::placed_encoded(data, start, end, false, MaskEncoding::Utf16Le)
                    })
                    .collect();
            }
            if name.ends_with(".cd") {
                let doc = crate::masshunter::parse_cd(data)?;
                out = crate::masshunter::cd::select_fields_to_mask(&doc)
                    .into_iter()
                    .map(|(start, end)| Value::placed(data, start, end, false))
                    .collect();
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
                        encoding: MaskEncoding::Bytes,
                    });
                    previous = at;
                }
            }
        }
        "chromeleon" if name.ends_with("header.xml") => {
            out = matches(pattern!(Regex, CHROMELEON_HEADER), data, &[1])
        }
        "chromeleon" if name.ends_with(".cmd") => {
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

/// Where each text field of a file sits that the cleaner keeps as the lab's software wrote it, such as a column's
/// header or a module's name, as byte offsets in `data`, the file as the cleaner writes it: in UTF-8, decoded from the
/// encoding its format declares (`as_utf8`). Chinese in one is translated (sequency_engine.masking), and Chinese
/// anywhere else holds the artifact. A format whose reader locates no such field gives none.
pub fn texts(format: &str, path: &str, data: &[u8]) -> Result<Vec<(usize, usize)>, Error> {
    let name = path.to_lowercase();
    match format {
        "uv" if name.ends_with(".sca") => Ok(sca_headers(data)),
        "openlab"
            if !name.ends_with(".chk")
                && !name.ends_with(".ch")
                && !name.ends_with("/audittrail")
                && !format_named("openlab")?
                    .zipped()
                    .is_some_and(|z| z.is_match(&name))
                && openlab_xml(data) =>
        {
            let fields = openlab::kept_fields(&name, data)?;
            Ok(if name.ends_with(".rdl") {
                openlab::report::texts(data, fields)
            } else {
                fields
            })
        }
        _ => Ok(Vec::new()),
    }
}

/// The column headers of a UV peak table (`.sca`): each cell of its first line, between tabs, without the spaces
/// around it. Every other line is a peak's numbers and its type.
fn sca_headers(data: &[u8]) -> Vec<(usize, usize)> {
    let line = data
        .iter()
        .position(|&b| b == b'\n')
        .map_or(data, |end| &data[..end]);
    let mut out = Vec::new();
    let mut start = 0;
    for cell in line.split(|&b| b == b'\t') {
        let lead = cell.iter().take_while(|b| b" \r".contains(b)).count();
        let trail = cell[lead..]
            .iter()
            .rev()
            .take_while(|b| b" \r".contains(b))
            .count();
        if lead + trail < cell.len() {
            out.push((start + lead, start + cell.len() - trail));
        }
        start += cell.len() + 1;
    }
    out
}

fn personal_re() -> &'static Regex {
    pattern!(Regex, PERSONAL)
}
