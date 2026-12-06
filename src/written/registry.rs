use super::{Error, pattern};
use regex::Regex;
use std::sync::LazyLock;
pub const REPORTS: &str = r#"\.(pdf|png|jpe?g|gif|bmp|tiff?|emf|wmf|docx?)$"#;
pub const ZIPS: &str = r#"\.(rx|dx|amx|pmx|sqx)$"#;
pub struct Format {
    pub name: &'static str,
    pub ends: &'static [&'static str],
    pub version: u32,
    parsed: &'static Regex,
    signal: Option<&'static Regex>,
    binary: Option<&'static Regex>,
    magic: &'static [u8],
}
/// A format whose files are parsed as `parsed` says, with no signal files, no binary files and no magic.
fn format(
    name: &'static str,
    ends: &'static [&'static str],
    version: u32,
    parsed: &'static Regex,
) -> Format {
    Format {
        name,
        ends,
        version,
        parsed,
        signal: None,
        binary: None,
        magic: b"",
    }
}
impl Format {
    fn signal(self, signal: &'static Regex) -> Self {
        Self {
            signal: Some(signal),
            ..self
        }
    }
    /// The files of this format that are binary (`BINARY`). Each other file it ships is text (`TEXT`), which a
    /// release reads in full and refuses when it does not decode, so a binary file left out here is refused, never
    /// left unread.
    fn binary(self, binary: &'static Regex) -> Self {
        Self {
            binary: Some(binary),
            ..self
        }
    }
    fn magic(self, magic: &'static [u8]) -> Self {
        Self { magic, ..self }
    }
}
static FORMATS: LazyLock<[Format; 11]> = LazyLock::new(|| {
    [
        format("chromeleon", &["header.xml", ".cmd"], 2, pattern!(Regex, r"(header\.xml|\.cmd|\.raw)$"))
            .signal(pattern!(Regex, r"\.sfd$"))
            .binary(pattern!(Regex, r"\.(raw|sfd)$")),
        format("andi", &[".cdf"], 2, pattern!(Regex, r"\.cdf$")).binary(pattern!(Regex, r"\.cdf$")),
        format("shimadzu", &[".lcd"], 2, pattern!(Regex, r"\.lcd$")).binary(pattern!(Regex, r"\.lcd$")),
        format("waters", &["_header.txt"], 2, pattern!(Regex, r"(_header\.txt|_extern\.inf|_inlet\.inf|_history\.inf)$"))
            .signal(pattern!(Regex, r"(_func\d+\.(dat|idx|sts)|_chro\d+\.(dat|idx|inf)|_functns\.inf)$"))
            .binary(pattern!(Regex, r"(_func\d+\.(dat|idx|sts)|_chro\d+\.(dat|idx)|_functns\.inf)$")),
        format("masshunter", &["acqdata/sample_info.xml"], 2, pattern!(Regex, r"(\.xml|qualresult\.bin)$"))
            .signal(pattern!(Regex, r"/((msscan|msprofile|msperiodicactuals|mspeak)\.bin|msscan\.xsd|\d+_\d+\.stg|[a-z]+\d*\.(cg|cd))$"))
            .binary(pattern!(Regex, r"\.(bin|stg|cg|cd)$")),
        format("bruker", &["acqus"], 2, pattern!(Regex, r"."))
            .signal(pattern!(Regex, r"/(fid|ser|\d+[ri]+|peaks)$"))
            .binary(pattern!(Regex, r"/(fid|ser|\d+[ri]+|peaks)$")),
        format("thermo", &[".raw", ".sld"], 2, pattern!(Regex, r"\.(raw|sld)$")).magic(crate::thermo::MAGIC)
            .binary(pattern!(Regex, r"\.(raw|sld)$")),
        format("omnic", &[".spa"], 2, pattern!(Regex, r"\.spa$")).binary(pattern!(Regex, r"\.spa$")),
        format("mnova", &[".mnova"], 8, pattern!(Regex, r"\.mnova$")).magic(b"Mestrelab Research S.L.")
            .binary(pattern!(Regex, r"\.mnova$")),
        format("uv", &[".spe", ".sp2", ".sp3", ".sp4"], 2, pattern!(Regex, r"\.(spe|sp[234]|all|sca|xls|txt)$"))
            .binary(pattern!(Regex, r"\.(spe|sp[234]|xls)$")),
        format("openlab", &[".acaml", ".amx", ".pmx", ".mfx", ".rdl", ".sqx"], 7, pattern!(Regex, r"\.(acaml|rx|dx|amx|pmx|mfx|rdl|sqx)$"))
            .binary(pattern!(Regex, ZIPS)),
    ]
});
pub const PARSED: &str = "parsed";
pub const SIGNAL: &str = "signal";
pub const REPORT: &str = "report";
pub const TEXT: &str = "text";
pub const BINARY: &str = "binary";

pub fn formats() -> &'static [Format] {
    &*FORMATS
}
pub fn format_named(name: &str) -> Result<&'static Format, Error> {
    formats()
        .iter()
        .find(|f| f.name == name)
        .ok_or_else(|| Error::Invalid(format!("unknown instrument format {name}")))
}
impl Format {
    #[must_use]
    pub fn kind(&self, path: &str) -> Option<&'static str> {
        if pattern!(Regex, REPORTS).is_match(path) {
            Some(REPORT)
        } else if self.signal.is_some_and(|r| r.is_match(path)) {
            Some(SIGNAL)
        } else if self.parsed.is_match(path) {
            Some(PARSED)
        } else {
            None
        }
    }

    /// Whether a file this format ships (`PARSED` or `SIGNAL`) is `BINARY`, as the format declares, or `TEXT`. None
    /// for any other file.
    #[must_use]
    pub fn content(&self, path: &str) -> Option<&'static str> {
        match self.kind(path) {
            Some(PARSED | SIGNAL) if self.binary.is_some_and(|r| r.is_match(path)) => Some(BINARY),
            Some(PARSED | SIGNAL) => Some(TEXT),
            _ => None,
        }
    }

    /// The pattern of the zip archives whose members this format's reader reads: only OpenLab's.
    pub(super) fn zipped(&self) -> Option<&'static Regex> {
        (self.name == "openlab").then(|| pattern!(Regex, ZIPS))
    }
}

pub fn format_of(files: &[(&str, Option<&[u8]>)]) -> Option<&'static Format> {
    let files: Vec<_> = files
        .iter()
        .map(|(path, data)| (path.to_lowercase(), data))
        .collect();
    formats().iter().find(|f| {
        files.iter().any(|(name, data)| {
            f.ends.iter().any(|s| name.ends_with(s)) && data.is_none_or(|b| b.starts_with(f.magic))
        })
    })
}
pub fn kinds(paths: &[&str]) -> Vec<Option<&'static str>> {
    let marker: Vec<_> = paths.iter().map(|&p| (p, None)).collect();
    let Some(f) = format_of(&marker) else {
        return vec![None; paths.len()];
    };
    paths.iter().map(|p| f.kind(&p.to_lowercase())).collect()
}
/// What each of one artifact's `paths` is (`Format::content`), by the format they share, or None for a file it does
/// not ship and for every file when they share no format.
pub fn contents(paths: &[&str]) -> Vec<Option<&'static str>> {
    let marker: Vec<_> = paths.iter().map(|&p| (p, None)).collect();
    let Some(f) = format_of(&marker) else {
        return vec![None; paths.len()];
    };
    paths.iter().map(|p| f.content(&p.to_lowercase())).collect()
}
pub(super) fn binary(data: &[u8]) -> bool {
    data[..data.len().min(8192)].contains(&0)
}
#[must_use]
pub fn names_pass(path: &str, data: &[u8]) -> bool {
    if !binary(data) {
        return true;
    }
    let name = path.to_lowercase();
    !(name.ends_with(".lcd")
        || name.ends_with(".ch")
        || name.ends_with(".raw") && data.starts_with(crate::chromeleon::SIGNAL_TAG)
        || data.starts_with(b"PK") && pattern!(Regex, ZIPS).is_match(&name))
}
pub fn encodings(path: &str, data: &[u8]) -> &'static [&'static str] {
    if !binary(data) {
        &["utf-8"]
    } else if path.to_lowercase().ends_with(".mnova") {
        &["utf-8", "utf-16-le", "utf-16-be", "gbk"]
    } else {
        &["utf-8", "utf-16-le"]
    }
}
pub fn place(path: &str) -> (&str, &str) {
    if !path.contains('!') {
        return (path, "0");
    }
    let re = pattern!(
        Regex,
        r"(?i)\A(.+?\.(?:mnova|rx|dx|amx|pmx|sqx))!(\d+)/(.*)\z"
    );
    match re.captures(path) {
        Some(m) => {
            let (_, [parent, at, _]) = m.extract();
            (parent, at)
        }
        None => (path, "0"),
    }
}
