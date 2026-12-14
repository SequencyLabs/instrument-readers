use super::Error;
use super::measure::{self, Measure, Read};
use regex::Regex;
use std::str::FromStr;
use std::sync::LazyLock;

/// Regex for the paths of report files, such as PDF and image files.
pub const REPORTS: &str = r#"\.(pdf|png|jpe?g|gif|bmp|tiff?|emf|wmf|docx?)$"#;
const ZIPS: &str = r#"\.(rx|dx|amx|pmx|sqx)$"#;

/// Instrument format whose person fields [`clean`](super::clean) masks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    /// Thermo Chromeleon.
    Chromeleon,
    /// ANDI netCDF.
    Andi,
    /// Shimadzu LabSolutions.
    Shimadzu,
    /// Waters MassLynx.
    Waters,
    /// Agilent MassHunter.
    MassHunter,
    /// Bruker TopSpin.
    Bruker,
    /// Thermo Finnigan.
    Thermo,
    /// Thermo OMNIC.
    Omnic,
    /// Mestrelab MestReNova.
    Mnova,
    /// UV-Vis spectrophotometer.
    Uv,
    /// Agilent OpenLab CDS.
    OpenLab,
}

/// What a file of a format holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// Text or values that a reader parses.
    Parsed,
    /// Signal data only.
    Signal,
    /// A report, such as a PDF.
    Report,
}

/// How [`clean`](super::clean) treats the bytes of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Content {
    /// Text.
    Text,
    /// Binary data.
    Binary,
}

impl Role {
    #[must_use]
    /// Returns the stable name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Parsed => "parsed",
            Self::Signal => "signal",
            Self::Report => "report",
        }
    }
}

impl Content {
    #[must_use]
    /// Returns the stable name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Binary => "binary",
        }
    }
}

#[derive(Default)]
struct Spec {
    ends: &'static [&'static str],
    parsed: Vec<(&'static Regex, Measure)>,
    signal: Option<&'static Regex>,
    binary: Option<&'static Regex>,
    magic: &'static [u8],
    zips: Option<&'static Regex>,
}

static SPECS: LazyLock<[Spec; 11]> = LazyLock::new(|| Format::ALL.map(Spec::of));

impl Spec {
    fn binary(
        ends: &'static [&'static str],
        file: &'static Regex,
        read: Read,
        magic: &'static [u8],
    ) -> Self {
        Self {
            ends,
            parsed: vec![(file, Measure::Reads(read))],
            binary: Some(file),
            magic,
            ..Self::default()
        }
    }

    fn of(format: Format) -> Self {
        use Measure::{Reads, Unread};
        use measure as m;
        match format {
            Format::Chromeleon => Self {
                ends: &["header.xml", ".cmd"],
                parsed: vec![
                    (
                        pattern!(Regex, r"header\.xml$"),
                        Reads(m::chromeleon_header),
                    ),
                    (pattern!(Regex, r"\.cmd$"), Unread),
                    (pattern!(Regex, r"\.raw$"), Reads(m::chromeleon_raw)),
                ],
                signal: Some(pattern!(Regex, r"\.sfd$")),
                binary: Some(pattern!(Regex, r"\.(raw|sfd)$")),
                ..Self::default()
            },
            Format::Andi => Self::binary(&[".cdf"], pattern!(Regex, r"\.cdf$"), m::andi_cdf, b""),
            Format::Shimadzu => {
                Self::binary(&[".lcd"], pattern!(Regex, r"\.lcd$"), m::shimadzu_lcd, b"")
            }
            Format::Waters => Self {
                ends: &["_header.txt"],
                parsed: vec![
                    (pattern!(Regex, r"_header\.txt$"), Reads(m::waters_header)),
                    (pattern!(Regex, r"_extern\.inf$"), Reads(m::waters_extern)),
                    (pattern!(Regex, r"(_inlet\.inf|_history\.inf)$"), Unread),
                ],
                signal: Some(pattern!(
                    Regex,
                    r"(_func\d+\.(dat|idx|sts)|_chro\d+\.(dat|idx|inf)|_functns\.inf)$"
                )),
                binary: Some(pattern!(
                    Regex,
                    r"(_func\d+\.(dat|idx|sts)|_chro\d+\.(dat|idx)|_functns\.inf|_history\.inf)$"
                )),
                ..Self::default()
            },
            Format::MassHunter => Self {
                ends: &["acqdata/sample_info.xml"],
                parsed: vec![
                    (
                        pattern!(Regex, r"(^|/)acqdata/(contents|msts|acqmethod)\.xml$"),
                        Reads(m::masshunter_run),
                    ),
                    (pattern!(Regex, r"\.xml$"), Unread),
                    (
                        pattern!(Regex, r"qualresult\.bin$"),
                        Reads(m::masshunter_qual),
                    ),
                    (
                        pattern!(Regex, r"(^|/)\d+_\d+\.stg$"),
                        Reads(m::masshunter_stg),
                    ),
                    (
                        pattern!(Regex, r"(^|/)[a-z]+\d*\.cd$"),
                        Reads(m::masshunter_cd),
                    ),
                ],
                signal: Some(pattern!(
                    Regex,
                    r"/((msscan|msprofile|msperiodicactuals|mspeak)\.bin|msscan\.xsd|[a-z]+\d*\.cg)$"
                )),
                binary: Some(pattern!(Regex, r"\.(bin|stg|cg|cd)$")),
                ..Self::default()
            },
            Format::Bruker => Self {
                ends: &["acqus"],
                parsed: vec![
                    (
                        pattern!(Regex, r"(^|/)(acqu|proc)\d*s?$"),
                        Reads(m::bruker_parameters),
                    ),
                    (pattern!(Regex, r"."), Unread),
                ],
                signal: Some(pattern!(Regex, r"/(fid|ser|\d+[ri]+|peaks)$")),
                binary: Some(pattern!(
                    Regex,
                    r"/(fid|ser|\d+[ri]+|peaks|t1peaks|t1ints|t1elim|t1_disp|int|intgap)$"
                )),
                ..Self::default()
            },
            Format::Thermo => Self {
                ends: &[".raw", ".sld"],
                parsed: vec![
                    (pattern!(Regex, r"\.raw$"), Reads(m::thermo_raw)),
                    (pattern!(Regex, r"\.sld$"), Reads(m::thermo_sld)),
                ],
                magic: crate::thermo::MAGIC,
                binary: Some(pattern!(Regex, r"\.(raw|sld)$")),
                ..Self::default()
            },
            Format::Omnic => Self::binary(
                &[".spa"],
                pattern!(Regex, r"\.spa$"),
                m::omnic_spa,
                crate::omnic::MAGIC,
            ),
            Format::Mnova => Self::binary(
                &[".mnova"],
                pattern!(Regex, r"\.mnova$"),
                m::mnova_document,
                crate::detect::MNOVA_MAGIC,
            ),
            Format::Uv => Self {
                ends: &[".spe", ".sp2", ".sp3", ".sp4"],
                parsed: vec![
                    (pattern!(Regex, r"\.(spe|sp[234])$"), Reads(m::uv_spe)),
                    (pattern!(Regex, r"\.all$"), Reads(m::uv_text)),
                    (pattern!(Regex, r"\.(sca|xls|txt)$"), Unread),
                ],
                binary: Some(pattern!(Regex, r"\.(spe|sp[234]|xls)$")),
                ..Self::default()
            },
            Format::OpenLab => Self {
                ends: &[".acaml", ".amx", ".pmx", ".mfx", ".rdl", ".sqx"],
                parsed: vec![
                    (pattern!(Regex, r"\.acaml$"), Reads(m::openlab_acaml)),
                    (pattern!(Regex, r"\.rx$"), Reads(m::openlab_rx)),
                    (pattern!(Regex, r"\.dx$"), Reads(m::openlab_dx)),
                    (pattern!(Regex, r"\.(amx|pmx|mfx|rdl|sqx)$"), Unread),
                ],
                binary: Some(pattern!(Regex, ZIPS)),
                zips: Some(pattern!(Regex, ZIPS)),
                ..Self::default()
            },
        }
    }
}

impl Format {
    /// Every format.
    pub const ALL: [Self; 11] = [
        Self::Chromeleon,
        Self::Andi,
        Self::Shimadzu,
        Self::Waters,
        Self::MassHunter,
        Self::Bruker,
        Self::Thermo,
        Self::Omnic,
        Self::Mnova,
        Self::Uv,
        Self::OpenLab,
    ];

    /// Returns the stable name, such as `openlab`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Chromeleon => "chromeleon",
            Self::Andi => "andi",
            Self::Shimadzu => "shimadzu",
            Self::Waters => "waters",
            Self::MassHunter => "masshunter",
            Self::Bruker => "bruker",
            Self::Thermo => "thermo",
            Self::Omnic => "omnic",
            Self::Mnova => "mnova",
            Self::Uv => "uv",
            Self::OpenLab => "openlab",
        }
    }

    fn spec(self) -> &'static Spec {
        &SPECS[self as usize]
    }

    /// Returns the path endings that identify the format.
    #[must_use]
    pub fn ends(self) -> &'static [&'static str] {
        self.spec().ends
    }

    #[must_use]
    pub(crate) fn role(self, path: &str) -> Option<Role> {
        let spec = self.spec();
        if pattern!(Regex, REPORTS).is_match(path) {
            Some(Role::Report)
        } else if path.ends_with(".mnova") && self != Self::Mnova {
            None
        } else if spec.signal.is_some_and(|r| r.is_match(path)) {
            Some(Role::Signal)
        } else if spec.parsed.iter().any(|(p, _)| p.is_match(path)) {
            Some(Role::Parsed)
        } else {
            None
        }
    }

    #[must_use]
    pub(crate) fn content(self, path: &str) -> Option<Content> {
        self.role(path)
            .filter(|k| *k != Role::Report)
            .map(|_| match self.spec().binary {
                Some(r) if r.is_match(path) => Content::Binary,
                _ => Content::Text,
            })
    }

    /// Returns `true` when a reader measures some files of the format.
    #[must_use]
    pub fn measures(self) -> bool {
        self.spec()
            .parsed
            .iter()
            .any(|(_, m)| matches!(m, Measure::Reads(_)))
    }

    pub(super) fn measure(self, path: &str) -> Option<Measure> {
        self.spec()
            .parsed
            .iter()
            .find(|(p, _)| p.is_match(path))
            .map(|&(_, m)| m)
    }

    pub(super) fn zipped(self) -> Option<&'static Regex> {
        self.spec().zips
    }
}

impl FromStr for Format {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self, Error> {
        Self::ALL
            .into_iter()
            .find(|f| f.name() == name)
            .ok_or_else(|| Error::UnknownFormat(name.to_owned()))
    }
}

/// Finds the format of a set of files from their paths and, when given, their bytes.
///
/// It returns `None` when no format matches.
#[must_use]
pub fn format_of(files: &[(&str, Option<&[u8]>)]) -> Option<Format> {
    let files: Vec<_> = files
        .iter()
        .map(|(path, data)| (path.to_lowercase(), data))
        .collect();
    Format::ALL.into_iter().find(|f| {
        let spec = f.spec();
        files.iter().any(|(name, data)| {
            spec.ends.iter().any(|s| name.ends_with(s))
                && data.is_none_or(|b| b.starts_with(spec.magic))
        })
    })
}

pub(super) fn reader(files: &[(&str, &[u8])]) -> Result<Format, super::Refusal> {
    format_of(&files.iter().map(|&(p, b)| (p, Some(b))).collect::<Vec<_>>())
        .ok_or(super::Refusal::NoReader)
}

fn classify<T>(paths: &[&str], of: impl Fn(Format, &str) -> Option<T>) -> Vec<Option<T>> {
    let marker: Vec<_> = paths.iter().map(|&p| (p, None)).collect();
    match format_of(&marker) {
        Some(f) => paths.iter().map(|p| of(f, &p.to_lowercase())).collect(),
        None => paths.iter().map(|_| None).collect(),
    }
}

/// Returns the role of each path, in order. A path has `None` when no role applies.
#[must_use]
pub fn roles(paths: &[&str]) -> Vec<Option<Role>> {
    classify(paths, Format::role)
}

/// Returns the content kind of each path, in order. A path has `None` when it has no parsed or signal role.
#[must_use]
pub fn contents(paths: &[&str]) -> Vec<Option<Content>> {
    classify(paths, Format::content)
}

pub(super) fn place(path: &str) -> Option<(&str, &str)> {
    if !path.contains('!') {
        return None;
    }
    let re = pattern!(
        Regex,
        r"(?i)\A(.+?\.(?:mnova|rx|dx|amx|pmx|sqx))!(\d+)/(.*)\z"
    );
    let (_, [parent, at, _]) = re.captures(path)?.extract();
    Some((parent, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_format_reads_back_from_its_name_and_an_unknown_name_is_refused() {
        for f in Format::ALL {
            assert_eq!(f.name().parse::<Format>().ok(), Some(f));
        }
        assert!(matches!(
            "nope".parse::<Format>(),
            Err(Error::UnknownFormat(_))
        ));
    }
}
