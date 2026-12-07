use super::measure::{self, Measure};
use super::own_names::{Layout, Reference};
use super::{Error, Kept, pattern};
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
    text: &'static [(&'static str, &'static str)],
    zips: Option<&'static Regex>,
    pub(super) layout: Layout,
    held: Option<&'static str>,
}
/// Why every MestReNova document is held: its reader does not yet read every byte of one, so text it does not place
/// could ship. A byte-complete reader replaces this.
pub const MNOVA_INCOMPLETE: &str = "MestReNova reader incomplete";
pub const UTF_8: &str = "utf-8";
pub const GBK: &str = "gbk";
pub const WINDOWS_1252: &str = "windows-1252";
/// The files of a format its reader parses, by their lowercase path, with how a clean copy of each is checked: a file
/// is parsed only through one of these, so none ships with no check named (`Measure`).
struct Parsed {
    path: &'static Regex,
    measure: Measure,
    classify: Option<Classify>,
}

/// A reader that reads every byte of a file at a path, lowercase, and says what each string in it is (`Kind`): one
/// it masks, a number, or a vendor's constant from a closed table.
pub type Classify = fn(&str, &[u8]) -> Result<Vec<Kept>, Error>;

impl Parsed {
    /// Marks files matching this entry as read byte for byte by `classify`, which says what each string is, so the
    /// cleaner refuses an unknown one and does not scan the rest for a name (`UNLOCATED`). A file is byte-complete
    /// only through this, so no reader skips the scan without saying what every string is.
    fn byte_complete(self, classify: Classify) -> Self {
        Self {
            classify: Some(classify),
            ..self
        }
    }
}

/// Files at `path` whose reader measures them (`Measure::Reads`).
fn reads(path: &'static Regex, read: measure::Read) -> Parsed {
    Parsed {
        path,
        measure: Measure::Reads(read),
        classify: None,
    }
}

/// Files at `path` that hold no measurement a reader gives (`Measure::Unread`).
fn unread(path: &'static Regex) -> Parsed {
    Parsed {
        path,
        measure: Measure::Unread,
        classify: None,
    }
}

/// A format whose files are parsed as `parsed` says, with no signal files, no binary files and no magic, and whose
/// text files are in UTF-8.
fn format(name: &'static str, ends: &'static [&'static str], parsed: Vec<Parsed>) -> Format {
    Format {
        name,
        ends,
        parsed,
        signal: None,
        binary: None,
        magic: b"",
        text: &[("", UTF_8)],
        zips: None,
        layout: Layout::default(),
        held: None,
    }
}
impl Format {
    /// The encoding of each of the format's text files, by the end of its lowercase path, the first that ends it
    /// (`text_encoding`).
    fn encoding(self, text: &'static [(&'static str, &'static str)]) -> Self {
        Self { text, ..self }
    }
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
    /// The names a release gives the format's files (`own_names`).
    fn layout(self, layout: Layout) -> Self {
        Self { layout, ..self }
    }
    /// Holds every artifact of this format, for `cause`, before its files are fetched (`Format::held`).
    fn held_for(self, cause: &'static str) -> Self {
        Self {
            held: Some(cause),
            ..self
        }
    }
    /// The files of this format that are zip archives whose members its reader reads (`zipped`).
    fn zips(self, zips: &'static Regex) -> Self {
        Self {
            zips: Some(zips),
            ..self
        }
    }
}
/// A list built once, which lives as long as the registry.
fn leak<T>(items: Vec<T>) -> &'static [T] {
    Box::leak(items.into_boxed_slice())
}
static FORMATS: LazyLock<[Format; 11]> = LazyLock::new(|| {
    use measure as m;
    [
        format("chromeleon", &["header.xml", ".cmd"], vec![
            reads(pattern!(Regex, r"header\.xml$"), m::chromeleon_header),
            unread(pattern!(Regex, r"\.cmd$")),
            reads(pattern!(Regex, r"\.raw$"), m::chromeleon_raw),
        ])
            .signal(pattern!(Regex, r"\.sfd$"))
            .binary(pattern!(Regex, r"\.(raw|sfd)$"))
            .layout(Layout {
                kept: Some(pattern!(Regex, r"(?i)^(?:header\.xml|\d+_\d+\.(raw|sfd))$")),
                suffixes: &[".cmd"],
                references: leak(vec![Reference {
                    holder: pattern!(Regex, r"(?i)^(?:header\.xml)$"),
                    pattern: pattern!(regex::bytes::Regex, r#"(Filename=")([^"]*)(")"#),
                    stem: "",
                    path: false,
                }]),
                ..Layout::default()
            }),
        format("andi", &[".cdf"], vec![reads(pattern!(Regex, r"\.cdf$"), m::andi_cdf)])
            .binary(pattern!(Regex, r"\.cdf$"))
            .layout(Layout { labels: &[(".cdf", "chromatogram")], ..Layout::default() }),
        format("shimadzu", &[".lcd"], vec![reads(pattern!(Regex, r"\.lcd$"), m::shimadzu_lcd)])
            .binary(pattern!(Regex, r"\.lcd$"))
            .layout(Layout { labels: &[(".lcd", "chromatogram")], ..Layout::default() }),
        format("waters", &["_header.txt"], vec![
            reads(pattern!(Regex, r"_header\.txt$"), m::waters_header).byte_complete(super::waters_strings),
            unread(pattern!(Regex, r"(_extern\.inf|_inlet\.inf|_history\.inf)$"))
                .byte_complete(super::waters_strings),
        ])
            .signal(pattern!(Regex, r"(_func\d+\.(dat|idx|sts)|_chro\d+\.(dat|idx|inf)|_functns\.inf)$"))
            .binary(pattern!(Regex, r"(_func\d+\.(dat|idx|sts)|_chro\d+\.(dat|idx)|_functns\.inf|_history\.inf)$"))
            .encoding(&[("_header.txt", UTF_8), ("_extern.inf", GBK), ("_inlet.inf", WINDOWS_1252)])
            .layout(Layout {
                kept: Some(pattern!(Regex, r"(?i)^(?:_FUNC\d+\.(DAT|IDX|STS)|_HEADER\.TXT|_FUNCTNS\.INF|_extern\.inf|_INLET\.INF|_HISTORY\.INF)$")),
                labels: &[(".raw", "run")],
                ..Layout::default()
            }),
        format("masshunter", &["acqdata/sample_info.xml"], vec![
            reads(pattern!(Regex, r"(^|/)acqdata/(contents|msts|acqmethod)\.xml$"), m::masshunter_run).byte_complete(super::masshunter_file_strings),
            unread(pattern!(Regex, r"\.xml$")).byte_complete(super::masshunter_file_strings),
            reads(pattern!(Regex, r"qualresult\.bin$"), m::masshunter_qual).byte_complete(super::masshunter_file_strings),
            reads(pattern!(Regex, r"(^|/)\d+_\d+\.stg$"), m::masshunter_stg).byte_complete(super::masshunter_stg_strings),
            reads(pattern!(Regex, r"(^|/)[a-z]+\d*\.cd$"), m::masshunter_cd).byte_complete(super::masshunter_cd_strings),
        ])
            .signal(pattern!(Regex, r"/((msscan|msprofile|msperiodicactuals|mspeak)\.bin|msscan\.xsd|[a-z]+\d*\.cg)$"))
            .binary(pattern!(Regex, r"\.(bin|stg|cg|cd)$"))
            .layout(Layout {
                kept: Some(pattern!(Regex, r"(?i)^(?:AcqData|Results|Qual|Quant|Bioconfirm|DaMethod|MethodDA|Reports|Version\d+|(Contents|DeviceConfigInfo|sample_info|AcqMethod|method|info|InstrConfig|MSActualDefs|DefaultMassCal|Devices|MSTS|checksum|qualitative|bioconfirm)\.xml|MS(Scan|Profile|PeriodicActuals|Peak|MassCal)\.bin|MSScan\.xsd|QualResult\.bin|bioconfirm\.bin|InstrConfig\.pdf|\d+_\d+\.stg|(ALS|BinPump|QuatPump|TCC|VWD|Valve)(\d+\.(cg|cd)|_\d+(_(Pretreatment|MethodMetaData))?\.xml))$")),
                labels: &[(".d", "run"), (".m", "method")],
                ..Layout::default()
            }),
        format("bruker", &["acqus"], vec![
            reads(pattern!(Regex, m::BRUKER_ACQUS), m::bruker_acqus).byte_complete(super::bruker_strings),
            reads(pattern!(Regex, m::BRUKER_PROCS), m::bruker_procs).byte_complete(super::bruker_strings),
            unread(pattern!(Regex, r".")),
        ])
            .signal(pattern!(Regex, r"/(fid|ser|\d+[ri]+|peaks)$"))
            .binary(pattern!(Regex, r"/(fid|ser|\d+[ri]+|peaks|t1peaks|t1ints|t1elim|t1_disp|int|intgap)$"))
            .layout(Layout {
                kept: Some(pattern!(Regex, r"(?i)^(?:pdata|lists|au|src|pp|cpd|gp|wave|form|f\d|vd|vc|vp|ds|scl|mac|py|acqu\d*s?|proc\d*s?|fid|ser|\d+[ri]+|title|outd|uxnmr\.(par|info)|specpar|audit[apc]\.txt|format\.(temp|ased)|scon\d*|pulseprogram(\.precomp)?|shimvalues|vtc_pid_settings|prosol_History|adcInfo_\w+\.xml|topshimreport|intrng|peaks|peakrng|peaklist\.xml|integrals\.txt|thumb\.png|clevels|curdat\d*|cmcq|used_from|portf|assocs|f\dproj[np]|priority|baslpnts|difflist|nuslist|vclist|vdlist|t1peaks|t1ints|t1elim|t1_disp|int|intgap)$")),
                suffixes: &[".incl", ".form", ".txt", ".par", ".dx", ".stc", ".reg", ".f1list", ".xml", ".por", ".prop",
                    ".output", ".p31", ".p61", ".1", ".2", ".3", ".4", ".10", ".100", ".1000"],
                numbered_in: Some(pattern!(Regex, r"(?i)^(?:pdata)$")),
                numbered_for: Some(pattern!(Regex, r"(?i)^(?:acqu\d*s?|fid|ser)$")),
                ..Layout::default()
            }),
        format("thermo", &[".raw", ".sld"], vec![
            reads(pattern!(Regex, r"\.raw$"), m::thermo_raw).byte_complete(super::thermo_strings),
            reads(pattern!(Regex, r"\.sld$"), m::thermo_sld).byte_complete(super::thermo_strings),
        ])
            .magic(crate::thermo::MAGIC)
            .binary(pattern!(Regex, r"\.(raw|sld)$"))
            .layout(Layout { labels: &[(".raw", "run"), (".sld", "sequence")], ..Layout::default() }),
        format("omnic", &[".spa"], vec![reads(pattern!(Regex, r"\.spa$"), m::omnic_spa)])
            .magic(b"Spectral Data File")
            .binary(pattern!(Regex, r"\.spa$"))
            .layout(Layout { labels: &[(".spa", "spectrum")], ..Layout::default() }),
        format("mnova", &[".mnova"], vec![reads(pattern!(Regex, r"\.mnova$"), m::mnova_document)])
            .magic(b"Mestrelab Research S.L.")
            .binary(pattern!(Regex, r"\.mnova$"))
            .layout(Layout { labels: &[(".mnova", "document")], ..Layout::default() })
            .held_for(MNOVA_INCOMPLETE),
        format("uv", &[".spe", ".sp2", ".sp3", ".sp4"], vec![
            reads(pattern!(Regex, r"\.(spe|sp[234])$"), m::uv_spe).byte_complete(super::uv_spe_strings),
            reads(pattern!(Regex, r"\.all$"), m::uv_text).byte_complete(super::uv_text_strings),
            unread(pattern!(Regex, r"\.(sca|xls|txt)$")).byte_complete(super::uv_text_strings),
        ])
            .binary(pattern!(Regex, r"\.(spe|sp[234])$"))
            .encoding(&[(".sca", GBK), (".xls", GBK), (".all", UTF_8), (".txt", UTF_8)])
            .layout(Layout {
                labels: &[(".spe", "spectrum"), (".sp2", "spectrum"), (".sp3", "spectrum"), (".sp4", "spectrum"),
                    (".all", "spectrum"), (".sca", "spectrum"), (".xls", "spectrum"), (".txt", "spectrum")],
                ..Layout::default()
            }),
        format("openlab", &[".acaml", ".amx", ".pmx", ".mfx", ".rdl", ".sqx"], vec![
            reads(pattern!(Regex, r"\.acaml$"), m::openlab_acaml),
            reads(pattern!(Regex, r"\.rx$"), m::openlab_rx),
            reads(pattern!(Regex, r"\.dx$"), m::openlab_dx),
            unread(pattern!(Regex, r"\.(amx|pmx|mfx|rdl|sqx)$")),
        ])
            .binary(pattern!(Regex, ZIPS))
            .zips(pattern!(Regex, ZIPS))
            .layout(Layout {
                labels: &[(".acaml", "result"), (".mfx", "result"), (".rx", "injection"), (".dx", "injection"),
                    (".amx", "acquisition"), (".pmx", "processing"), (".rdl", "report"), (".sqx", "sequence"),
                    (".rslt", "result")],
                references: leak(vec![
                    Reference {
                        holder: pattern!(Regex, r"(?i)^(?:.*\.acaml)$"),
                        pattern: pattern!(regex::bytes::Regex, r"(<ExternalResultPath>)([^<]*)(</ExternalResultPath>)"),
                        stem: "",
                        path: true,
                    },
                    Reference {
                        holder: pattern!(Regex, r"(?i)^(?:.*\.acaml)$"),
                        pattern: pattern!(regex::bytes::Regex, r#"(RawDataFileName=")([^"]*)(")"#),
                        stem: ".dx",
                        path: false,
                    },
                    Reference {
                        holder: pattern!(Regex, r"(?i)^(?:.*\.acaml)$"),
                        pattern: pattern!(regex::bytes::Regex, r"(<DataItem>(?:\s|<!--(?:[^-]|-[^-])*-->)*<Name>)([^<]*)(</Name>)"),
                        stem: "",
                        path: false,
                    },
                    Reference {
                        holder: pattern!(Regex, r"(?i)^(?:.*\.acaml)$"),
                        pattern: pattern!(regex::bytes::Regex, r"(<OriginalFilePath>)([^<]*)(</OriginalFilePath>)"),
                        stem: "",
                        path: true,
                    },
                    Reference {
                        holder: pattern!(Regex, r"(?i)^(?:.*\.acaml)$"),
                        pattern: pattern!(regex::bytes::Regex, r"(<DataFileReference>(?:\s|<!--(?:[^-]|-[^-])*-->)*<Path>)([^<]*)(</Path>)"),
                        stem: "",
                        path: true,
                    },
                    Reference {
                        holder: pattern!(Regex, r"(?i)^(?:.*\.mfx)$"),
                        pattern: pattern!(regex::bytes::Regex, r#"(<File Path=")([^"]*)(")"#),
                        stem: "",
                        path: false,
                    },
                ]),
                ..Layout::default()
            }),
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
    /// What the format's file at `path`, lowercase, is to a release: a report, a signal file or a file its reader
    /// parses, or None for one it does not ship. A MestReNova document is a file of its own format alone, which a run
    /// holds whole (`MNOVA_INCOMPLETE`), so one in another format's artifact, such as a Bruker experiment's folder,
    /// ships nowhere, rather than as a file Bruker's reader leaves unread.
    #[must_use]
    pub fn kind(&self, path: &str) -> Option<&'static str> {
        if pattern!(Regex, REPORTS).is_match(path) {
            Some(REPORT)
        } else if path.ends_with(".mnova") && self.held != Some(MNOVA_INCOMPLETE) {
            None
        } else if self.signal.is_some_and(|r| r.is_match(path)) {
            Some(SIGNAL)
        } else if self.parsed.iter().any(|p| p.path.is_match(path)) {
            Some(PARSED)
        } else {
            None
        }
    }

    /// The encoding a text file of the format at `path` is in, or None when the format declares none for it. What a
    /// lab's software writes decides it, as the files on the snapshot show (#1564): a Waters run's `_extern.inf`
    /// gives a degree sign in GBK and its `_inlet.inf` in Windows-1252, and a UV export's `.sca` and `.xls` hold
    /// Chinese in GBK. Every other text file is ASCII or UTF-8.
    #[must_use]
    pub fn text_encoding(&self, path: &str) -> Option<&'static str> {
        let path = path.to_lowercase();
        self.text
            .iter()
            .find(|(end, _)| path.ends_with(end))
            .map(|&(_, e)| e)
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

    /// Why a cleaning run holds every artifact of the format, whatever its files hold, before it fetches them, when it
    /// does. Its reader still reads and masks the format's files, so the work it builds on stays tested.
    #[must_use]
    pub const fn held(&self) -> Option<&'static str> {
        self.held
    }

    /// Whether a reader of the format measures any file it parses (`Measure::Reads`).
    #[must_use]
    pub fn measures(&self) -> bool {
        self.parsed
            .iter()
            .any(|p| matches!(p.measure, Measure::Reads(_)))
    }

    /// How a clean copy of the parsed file at `path`, lowercase, is checked, or None for a file the format does not
    /// parse.
    #[must_use]
    pub fn measure(&self, path: &str) -> Option<Measure> {
        self.parsed
            .iter()
            .find(|p| p.path.is_match(path))
            .map(|p| p.measure)
    }

    /// The pattern of the zip archives whose members this format's reader reads, as the format declares (`zips`).
    pub(super) fn zipped(&self) -> Option<&'static Regex> {
        self.zips
    }

    /// The reader that reads every byte of the parsed file at `path`, lowercase, and says what each string is, or
    /// None when the cleaner scans the file for a name (`UNLOCATED`).
    #[must_use]
    pub fn classify(&self, path: &str) -> Option<Classify> {
        if self.kind(path) != Some(PARSED) {
            return None;
        }
        self.parsed
            .iter()
            .find(|p| p.path.is_match(path))
            .and_then(|p| p.classify)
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
