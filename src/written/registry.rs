use super::measure::{self, Measure};
use super::{Error, pattern};
use regex::Regex;
use std::sync::LazyLock;
pub const REPORTS: &str = r#"\.(pdf|png|jpe?g|gif|bmp|tiff?|emf|wmf|docx?)$"#;
pub const ZIPS: &str = r#"\.(rx|dx|amx|pmx|sqx)$"#;
pub struct Format {
    pub name: &'static str,
    pub ends: &'static [&'static str],
    parsed: Vec<Parsed>,
    signal: Option<&'static Regex>,
    binary: Option<&'static Regex>,
    magic: &'static [u8],
    zips: Option<&'static Regex>,
}
struct Parsed {
    path: &'static Regex,
    measure: Measure,
}

fn reads(path: &'static Regex, read: measure::Read) -> Parsed {
    Parsed {
        path,
        measure: Measure::Reads(read),
    }
}

fn unread(path: &'static Regex) -> Parsed {
    Parsed {
        path,
        measure: Measure::Unread,
    }
}

fn format(name: &'static str, ends: &'static [&'static str], parsed: Vec<Parsed>) -> Format {
    Format {
        name,
        ends,
        parsed,
        signal: None,
        binary: None,
        magic: b"",
        zips: None,
    }
}
impl Format {
    fn signal(self, signal: &'static Regex) -> Self {
        Self {
            signal: Some(signal),
            ..self
        }
    }
    fn binary(self, binary: &'static Regex) -> Self {
        Self {
            binary: Some(binary),
            ..self
        }
    }
    fn magic(self, magic: &'static [u8]) -> Self {
        Self { magic, ..self }
    }
    fn zips(self, zips: &'static Regex) -> Self {
        Self {
            zips: Some(zips),
            ..self
        }
    }
}
static FORMATS: LazyLock<[Format; 11]> = LazyLock::new(|| {
    use measure as m;
    [
        format(
            "chromeleon",
            &["header.xml", ".cmd"],
            vec![
                reads(pattern!(Regex, r"header\.xml$"), m::chromeleon_header),
                unread(pattern!(Regex, r"\.cmd$")),
                reads(pattern!(Regex, r"\.raw$"), m::chromeleon_raw),
            ],
        )
        .signal(pattern!(Regex, r"\.sfd$"))
        .binary(pattern!(Regex, r"\.(raw|sfd)$")),
        format(
            "andi",
            &[".cdf"],
            vec![reads(pattern!(Regex, r"\.cdf$"), m::andi_cdf)],
        )
        .binary(pattern!(Regex, r"\.cdf$")),
        format(
            "shimadzu",
            &[".lcd"],
            vec![reads(pattern!(Regex, r"\.lcd$"), m::shimadzu_lcd)],
        )
        .binary(pattern!(Regex, r"\.lcd$")),
        format(
            "waters",
            &["_header.txt"],
            vec![
                reads(pattern!(Regex, r"_header\.txt$"), m::waters_header),
                reads(pattern!(Regex, r"_extern\.inf$"), m::waters_extern),
                unread(pattern!(Regex, r"(_inlet\.inf|_history\.inf)$")),
            ],
        )
        .signal(pattern!(
            Regex,
            r"(_func\d+\.(dat|idx|sts)|_chro\d+\.(dat|idx|inf)|_functns\.inf)$"
        ))
        .binary(pattern!(
            Regex,
            r"(_func\d+\.(dat|idx|sts)|_chro\d+\.(dat|idx)|_functns\.inf|_history\.inf)$"
        )),
        format(
            "masshunter",
            &["acqdata/sample_info.xml"],
            vec![
                reads(
                    pattern!(Regex, r"(^|/)acqdata/(contents|msts|acqmethod)\.xml$"),
                    m::masshunter_run,
                ),
                unread(pattern!(Regex, r"\.xml$")),
                reads(pattern!(Regex, r"qualresult\.bin$"), m::masshunter_qual),
                reads(pattern!(Regex, r"(^|/)\d+_\d+\.stg$"), m::masshunter_stg),
                reads(pattern!(Regex, r"(^|/)[a-z]+\d*\.cd$"), m::masshunter_cd),
            ],
        )
        .signal(pattern!(
            Regex,
            r"/((msscan|msprofile|msperiodicactuals|mspeak)\.bin|msscan\.xsd|[a-z]+\d*\.cg)$"
        ))
        .binary(pattern!(Regex, r"\.(bin|stg|cg|cd)$")),
        format(
            "bruker",
            &["acqus"],
            vec![
                reads(pattern!(Regex, m::BRUKER_ACQUS), m::bruker_acqus),
                reads(pattern!(Regex, m::BRUKER_PROCS), m::bruker_procs),
                unread(pattern!(Regex, r".")),
            ],
        )
        .signal(pattern!(Regex, r"/(fid|ser|\d+[ri]+|peaks)$"))
        .binary(pattern!(
            Regex,
            r"/(fid|ser|\d+[ri]+|peaks|t1peaks|t1ints|t1elim|t1_disp|int|intgap)$"
        )),
        format(
            "thermo",
            &[".raw", ".sld"],
            vec![
                reads(pattern!(Regex, r"\.raw$"), m::thermo_raw),
                reads(pattern!(Regex, r"\.sld$"), m::thermo_sld),
            ],
        )
        .magic(crate::thermo::MAGIC)
        .binary(pattern!(Regex, r"\.(raw|sld)$")),
        format(
            "omnic",
            &[".spa"],
            vec![reads(pattern!(Regex, r"\.spa$"), m::omnic_spa)],
        )
        .magic(b"Spectral Data File")
        .binary(pattern!(Regex, r"\.spa$")),
        format(
            "mnova",
            &[".mnova"],
            vec![reads(pattern!(Regex, r"\.mnova$"), m::mnova_document)],
        )
        .magic(b"Mestrelab Research S.L.")
        .binary(pattern!(Regex, r"\.mnova$")),
        format(
            "uv",
            &[".spe", ".sp2", ".sp3", ".sp4"],
            vec![
                reads(pattern!(Regex, r"\.(spe|sp[234])$"), m::uv_spe),
                reads(pattern!(Regex, r"\.all$"), m::uv_text),
                unread(pattern!(Regex, r"\.(sca|xls|txt)$")),
            ],
        )
        .binary(pattern!(Regex, r"\.(spe|sp[234])$")),
        format(
            "openlab",
            &[".acaml", ".amx", ".pmx", ".mfx", ".rdl", ".sqx"],
            vec![
                reads(pattern!(Regex, r"\.acaml$"), m::openlab_acaml),
                reads(pattern!(Regex, r"\.rx$"), m::openlab_rx),
                reads(pattern!(Regex, r"\.dx$"), m::openlab_dx),
                unread(pattern!(Regex, r"\.(amx|pmx|mfx|rdl|sqx)$")),
            ],
        )
        .binary(pattern!(Regex, ZIPS))
        .zips(pattern!(Regex, ZIPS)),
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
        } else if path.ends_with(".mnova") && self.name != "mnova" {
            None
        } else if self.signal.is_some_and(|r| r.is_match(path)) {
            Some(SIGNAL)
        } else if self.parsed.iter().any(|p| p.path.is_match(path)) {
            Some(PARSED)
        } else {
            None
        }
    }

    #[must_use]
    pub fn content(&self, path: &str) -> Option<&'static str> {
        match self.kind(path) {
            Some(PARSED | SIGNAL) if self.binary.is_some_and(|r| r.is_match(path)) => Some(BINARY),
            Some(PARSED | SIGNAL) => Some(TEXT),
            _ => None,
        }
    }

    #[must_use]
    pub fn measures(&self) -> bool {
        self.parsed
            .iter()
            .any(|p| matches!(p.measure, Measure::Reads(_)))
    }

    #[must_use]
    pub fn measure(&self, path: &str) -> Option<Measure> {
        self.parsed
            .iter()
            .find(|p| p.path.is_match(path))
            .map(|p| p.measure)
    }

    pub(super) fn zipped(&self) -> Option<&'static Regex> {
        self.zips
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
pub fn contents(paths: &[&str]) -> Vec<Option<&'static str>> {
    let marker: Vec<_> = paths.iter().map(|&p| (p, None)).collect();
    let Some(f) = format_of(&marker) else {
        return vec![None; paths.len()];
    };
    paths.iter().map(|p| f.content(&p.to_lowercase())).collect()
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
