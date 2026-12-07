//! Whether a signal file, which a release ships as the lab wrote it, fits its format's layout byte for byte: header
//! fields at known offsets of known types, then the numeric arrays the header or a file beside it declares. A file
//! that fits holds nothing but numbers where its layout puts numbers, so it ships with no scan for names. Text that
//! happens to read as valid numbers inside such a region fits by design. A file that does not fit, or of a class no
//! layout here describes, is held, with where it first departs from the layout (`Misfit`).
use crate::binary::read_u32_le;
use crate::bruker::parse_jcamp;
use crate::{masshunter, waters};
use sha2::{Digest, Sha256};
use std::fmt;

/// Where a signal file first departs from its format's layout: its format, its class of file, the offset, and what the
/// layout expects there. It names no byte the file holds, nor its path, since a hold's cause reaches buyers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misfit {
    pub format: &'static str,
    pub class: &'static str,
    pub at: usize,
    pub expected: &'static str,
}

impl fmt::Display for Misfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a signal file does not fit its layout: {} {}, at byte {}, expected {}",
            self.format, self.class, self.at, self.expected
        )
    }
}

/// What a signal file is to its format's layout, by its lowercase path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Fid,
    Ser,
    Processed(usize),
    Peaks,
    Index,
    Scans,
    Functions,
    Statuses,
    Schema,
    ScanIndex,
    Actuals,
    Profile,
    Peak,
    Chromatogram,
    Unknown(&'static str),
}

const BRUKER: &str = "bruker";
const WATERS: &str = "waters";
const MASSHUNTER: &str = "masshunter";
/// The header every Agilent MassHunter binary file begins with: a two-byte type, then zeros to this length.
const AGILENT_HEADER: usize = 68;
/// The type `MSScan.bin`'s header gives.
const SCAN_TYPE: [u8; 2] = [0x01, 0x01];
/// Where `MSScan.bin`'s scan records start, after its header and the table of its fields.
const SCAN_RECORDS: usize = 228;
/// The SHA-256 of the table of fields between `MSScan.bin`'s header and its records when each scan holds one
/// `SpectrumParamsType` block (`0x4c == 1`).
const SCAN_FIELDS_SHA256: &str = "b6b8cecad8b734a2114576d7ae1ff725379e3ade8e18f37a60b624bb258c7f14";
/// The SHA-256 of the table of fields between `MSScan.bin`'s header and its records when each scan holds two
/// `SpectrumParamsType` blocks (`0x4c == 2`, profile and centroid).
const SCAN_FIELDS_2_SHA256: &str =
    "98d291b8ace80a859a2333375ac6313e69df3f942e0cf9a3b4b4b329a9d8a485";
/// The SHA-256 of `MSScan.xsd`, the schema of `MSScan.bin`'s records, the same in every run the lab has written: names
/// of fields and types MassHunter gives, no text of the lab's.
const SCAN_SCHEMA_SHA256: &str = "2f1d3de114d7b1ef0ba6e133d7326420d6c487450b598c3e27e9bc421582177c";
/// The type `MSPeriodicActuals.bin`'s header gives.
const ACTUALS_TYPE: [u8; 2] = [0x09, 0x01];
/// An `MSPeriodicActuals.bin` record: the id of the actual as a `u32`, then its time and its value, each an `f64`.
const ACTUALS_RECORD: usize = 20;
/// The type `MSProfile.bin`'s header gives.
const PROFILE_TYPE: [u8; 2] = [0x02, 0x01];
/// The type `MSPeak.bin`'s header gives.
const PEAK_TYPE: [u8; 2] = [0x03, 0x01];
/// The type `*.cg` chromatogram data files' header gives.
const CHROMATOGRAM_TYPE: [u8; 2] = [0x01, 0x02];
/// A Bruker row of acquired points is padded with zeros to a whole number of these.
const BRUKER_BLOCK: usize = 1024;
/// A Bruker `peaks` file's header: three `f32` values, then the count of its records.
const PEAKS_HEADER: usize = 16;
const PEAKS_RECORD: usize = 16;
/// A Waters `_FUNC*.STS` header: where its records start, 1, the size of a record and the count of its fields, each a
/// `u16`, then zeros.
const STS_HEADER: usize = 32;
/// A Waters `_FUNC*.STS` field: its id, its kind, its offset in a record, each a `u16`, its name in ASCII padded with
/// zeros to 26 bytes, the width of its value as a `u16`, then zeros.
const STS_FIELD: usize = 48;
const STS_NAME: std::ops::Range<usize> = 6..32;
/// Each field a Waters `_FUNC*.STS` may describe, as MassLynx names it, with the width of its value in bytes: the 46
/// every such file the lab has written describes. A name not here does not fit, so no text a person types in one
/// ships.
const STS_FIELDS: &[(&str, u16)] = &[
    ("Accurate Mass", 1),
    ("Accurate Mass Flags", 2),
    ("Aim X Position", 4),
    ("Aim Y Position", 4),
    ("Bipolar Reflectron Voltag", 4),
    ("Collision Energy", 4),
    ("Collision Energy2", 4),
    ("Cone", 2),
    ("Current TFM Well", 2),
    ("FAIMS Compensation Volts", 4),
    ("Laser Energy Coarse", 2),
    ("Laser Energy Fine", 2),
    ("Laser Repetition Rate", 2),
    ("Linear Detector Voltage", 2),
    ("Linear Sensitivity", 2),
    ("Lock mass correction", 4),
    ("Major PSD Step Constant", 4),
    ("Minor PSD Step Constant", 4),
    ("No. Shots Performed", 2),
    ("No. Shots Summed", 2),
    ("PIC Channel Number", 4),
    ("PIC Function Number", 4),
    ("PIC Retention Time", 4),
    ("PSD Factor1", 4),
    ("PSD Segment Type", 2),
    ("Pusher Frequency", 2),
    ("Reference Scan", 1),
    ("Reflectron Detector Volta", 2),
    ("Reflectron Length Alt", 4),
    ("Reflectron Path Length Al", 4),
    ("Reflectron Sensitivity", 2),
    ("Reflectron Voltage", 2),
    ("Relectron Length", 4),
    ("Relectron Path Length", 4),
    ("Sample Plate Voltage", 2),
    ("Scanwave Normalisation Fa", 4),
    ("Segment Number", 2),
    ("Set Mass", 4),
    ("Source Region1", 4),
    ("Source Region2", 4),
    ("TIC Trace A", 4),
    ("TIC Trace B", 4),
    ("Temperature coefficient", 4),
    ("Temperature correction", 4),
    ("Use lock mass correction", 1),
    ("Use temp correction", 1),
];

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn beside(path: &str, name: &str) -> String {
    match path.rsplit_once('/') {
        Some((d, _)) => format!("{d}/{name}"),
        None => name.to_owned(),
    }
}

fn class(format: &str, path: &str) -> Class {
    let n = name(path);
    let digits = n.bytes().take_while(u8::is_ascii_digit).count();
    match format {
        BRUKER if n == "fid" => Class::Fid,
        BRUKER if n == "ser" => Class::Ser,
        BRUKER if n == "peaks" => Class::Peaks,
        BRUKER
            if digits > 0
                && n.len() > digits
                && n.len() - digits <= 3
                && n[digits..].bytes().all(|b| b == b'r' || b == b'i') =>
        {
            Class::Processed(n.len() - digits)
        }
        WATERS if n == "_functns.inf" => Class::Functions,
        WATERS if n.starts_with("_func") && n.ends_with(".idx") => Class::Index,
        WATERS if n.starts_with("_func") && n.ends_with(".dat") => Class::Scans,
        WATERS if n.starts_with("_func") && n.ends_with(".sts") => Class::Statuses,
        WATERS => Class::Unknown("signal file"),
        MASSHUNTER if n == "msprofile.bin" => Class::Profile,
        MASSHUNTER if n == "msscan.bin" => Class::ScanIndex,
        MASSHUNTER if n == "msscan.xsd" => Class::Schema,
        MASSHUNTER if n == "mspeak.bin" => Class::Peak,
        MASSHUNTER if n == "msperiodicactuals.bin" => Class::Actuals,
        MASSHUNTER if n.ends_with(".cg") => Class::Chromatogram,
        "chromeleon" if n.ends_with(".sfd") => Class::Unknown("*.sfd"),
        _ => Class::Unknown("signal file"),
    }
}

/// The lowercase paths of the files beside a signal file at `path` whose layout it needs to be checked against, such
/// as the `acqus` that gives a Bruker `fid` its point count, whether or not the artifact holds them.
#[must_use]
pub fn needs(format: &str, path: &str) -> Vec<String> {
    let path = path.to_lowercase();
    let at = |names: &[&str]| names.iter().map(|n| beside(&path, n)).collect();
    match class(format, &path) {
        Class::Fid => at(&["acqus"]),
        Class::Ser => at(&["acqus", "acqu2s", "acqu3s"]),
        Class::Processed(_) => at(&["procs", "proc2s", "proc3s"]),
        Class::Scans => vec![format!("{}.idx", &path[..path.len() - ".dat".len()])],
        Class::Profile | Class::Peak => at(&["msscan.bin", "msscan.xsd", "msts.xml"]),
        Class::ScanIndex => at(&["msscan.xsd"]),
        Class::Chromatogram => vec![format!("{}.cd", &path[..path.len() - ".cg".len()])],
        _ => Vec::new(),
    }
}

/// Where the signal file of `format` at `path`, holding `data`, first departs from its layout, checked against the files
/// beside it that it needs (`needs`), given by lowercase path, or None when every byte fits. An empty file fits, since
/// it holds nothing, as a Waters function with no scans writes one.
#[must_use]
pub fn misfit(format: &str, path: &str, data: &[u8], files: &[(&str, &[u8])]) -> Option<Misfit> {
    if data.is_empty() {
        return None;
    }
    let path = path.to_lowercase();
    let file = |n: &str| {
        let p = beside(&path, n);
        files
            .iter()
            .find(|(q, _)| q.to_lowercase() == p)
            .map(|&(_, b)| b)
    };
    let class = class(format, &path);
    let fail = |name: &'static str, at: usize, expected: &'static str| {
        Some(Misfit {
            format: static_format(format),
            class: name,
            at,
            expected,
        })
    };
    match class {
        Class::Fid => acquired(data, file("acqus"), &[]).and_then(|(at, e)| fail("fid", at, e)),
        Class::Ser => acquired(data, file("acqus"), &[file("acqu2s"), file("acqu3s")])
            .and_then(|(at, e)| fail("ser", at, e)),
        Class::Processed(dims) => {
            let params = [file("procs"), file("proc2s"), file("proc3s")];
            processed(data, &params[..dims]).and_then(|(at, e)| fail("processed spectrum", at, e))
        }
        Class::Peaks => peaks(data).and_then(|(at, e)| fail("peaks", at, e)),
        Class::Index => (!data.len().is_multiple_of(waters::IDX_RECORD_LEN))
            .then(|| data.len() - data.len() % waters::IDX_RECORD_LEN)
            .and_then(|at| fail("_FUNC*.IDX", at, "22-byte scan records")),
        Class::Scans => {
            let idx = path[..path.len() - ".dat".len()].to_owned() + ".idx";
            let idx = files
                .iter()
                .find(|(q, _)| q.to_lowercase() == idx)
                .map(|&(_, b)| b);
            tiled(data, idx.and_then(|i| waters::scan_spans(i, data.len()))).and_then(|at| {
                fail(
                    "_FUNC*.DAT",
                    at,
                    "the scans its _FUNC*.IDX lists, end to end",
                )
            })
        }
        Class::Functions => functions(data).and_then(|(at, e)| fail("_FUNCTNS.INF", at, e)),
        Class::Statuses => statuses(data).and_then(|(at, e)| fail("_FUNC*.STS", at, e)),
        Class::Schema => (!schema(data))
            .then_some(0)
            .and_then(|at| fail("MSScan.xsd", at, "the MSScan.xsd MassHunter writes")),
        Class::ScanIndex => {
            scan_index(data, file("msscan.xsd")).and_then(|(at, e)| fail("MSScan.bin", at, e))
        }
        Class::Actuals => actuals(data).and_then(|(at, e)| fail("MSPeriodicActuals.bin", at, e)),
        Class::Profile => profile(
            data,
            file("msscan.bin"),
            file("msscan.xsd"),
            file("msts.xml"),
        )
        .and_then(|(at, e)| fail("MSProfile.bin", at, e)),
        Class::Peak => peak(
            data,
            file("msscan.bin"),
            file("msscan.xsd"),
            file("msts.xml"),
        )
        .and_then(|(at, e)| fail("MSPeak.bin", at, e)),
        Class::Chromatogram => {
            let cd_path = format!("{}.cd", &path[..path.len() - ".cg".len()]);
            let cd = files
                .iter()
                .find(|(q, _)| q.to_lowercase() == cd_path)
                .map(|&(_, b)| b);
            chromatogram(data, cd).and_then(|(at, e)| fail("*.cg", at, e))
        }
        Class::Unknown(name) => fail(name, 0, "a layout the cleaner knows"),
    }
}

fn static_format(format: &str) -> &'static str {
    super::format_named(format).map_or("unknown", |f| f.name)
}

/// The value of `key` in a Bruker parameter file, as a whole number.
fn param(file: Option<&[u8]>, key: &str) -> Option<usize> {
    parse_jcamp(&String::from_utf8_lossy(file?))
        .scalars
        .get(key)?
        .trim()
        .parse()
        .ok()
}

/// The bytes of a Bruker point of data type `kind` (`DTYPA`, `DTYPP`): 0 for `i32`, 2 for `f64`.
fn width(kind: Option<usize>) -> Option<usize> {
    match kind? {
        0 => Some(4),
        2 => Some(8),
        _ => None,
    }
}

/// Where a Bruker `fid` or `ser` departs from rows of `TD` points of `DTYPA`'s type, from `acqus`, as many rows as the
/// `TD` of each further dimension's file (`more`) multiplies to, each row as written or padded with zeros to a whole
/// number of `BRUKER_BLOCK` bytes.
fn acquired(
    data: &[u8],
    acqus: Option<&[u8]>,
    more: &[Option<&[u8]>],
) -> Option<(usize, &'static str)> {
    let declared = "TD points of DTYPA's type in each row, from acqus";
    let (Some(td), Some(w)) = (param(acqus, "TD"), width(param(acqus, "DTYPA"))) else {
        return Some((0, "TD and DTYPA of 0 or 2 in an acqus beside it"));
    };
    let mut rows = 1usize;
    for (i, file) in more.iter().enumerate() {
        match (file, param(*file, "TD")) {
            (Some(_), Some(n)) => match rows.checked_mul(n) {
                Some(r) => rows = r,
                None => return Some((0, declared)),
            },
            (Some(_), None) => return Some((0, "TD in each acqu2s or acqu3s beside it")),
            (None, _) if i == 0 && !more.is_empty() => return Some((0, "an acqu2s beside it")),
            (None, _) => {}
        }
    }
    let (Some(row), Some(padded)) = (
        td.checked_mul(w),
        td.checked_mul(w)
            .and_then(|r| r.div_ceil(BRUKER_BLOCK).checked_mul(BRUKER_BLOCK)),
    ) else {
        return Some((0, declared));
    };
    if rows.checked_mul(row) == Some(data.len()) {
        return None;
    }
    if rows.checked_mul(padded) != Some(data.len()) {
        return Some((data.len().min(rows.saturating_mul(row)), declared));
    }
    (0..rows)
        .flat_map(|r| r * padded + row..(r + 1) * padded)
        .find(|&at| data[at] != 0)
        .map(|at| (at, "zeros padding a row to 1024 bytes"))
}

/// Where a Bruker processed spectrum departs from `SI` points of `DTYPP`'s type in each dimension, from `procs` and,
/// for each further dimension, `proc2s` and `proc3s`.
fn processed(data: &[u8], params: &[Option<&[u8]>]) -> Option<(usize, &'static str)> {
    let Some(w) = width(param(params.first().copied().flatten(), "DTYPP")) else {
        return Some((0, "DTYPP of 0 or 2 in a procs beside it"));
    };
    let mut size = w;
    for file in params {
        let Some(si) = param(*file, "SI") else {
            return Some((
                0,
                "SI in a procs, proc2s or proc3s beside it for each dimension",
            ));
        };
        let Some(more) = size.checked_mul(si) else {
            return Some((0, "SI points of DTYPP's type in each dimension"));
        };
        size = more;
    }
    (data.len() != size).then(|| {
        (
            data.len().min(size),
            "SI points of DTYPP's type in each dimension",
        )
    })
}

/// Where a Bruker `peaks` file departs from its header, three `f32` values and a `u32` count of records, then that
/// many records of 16 bytes, each two `u32` and two `f32` values.
fn peaks(data: &[u8]) -> Option<(usize, &'static str)> {
    let Some(count) = read_u32_le(data, PEAKS_HEADER - 4) else {
        return Some((data.len(), "a 16-byte header"));
    };
    let expected = "as many 16-byte records as the count at byte 12";
    let Some(size) = (count as usize)
        .checked_mul(PEAKS_RECORD)
        .and_then(|n| n.checked_add(PEAKS_HEADER))
    else {
        return Some((PEAKS_HEADER - 4, expected));
    };
    (data.len() != size).then(|| (data.len().min(size), expected))
}

/// The numeric fields of a Waters `_FUNCTNS.INF` record, each its first byte and the byte after its last: the function's
/// type and flags as a `u16`, then `f32` and `u32` settings, the 32 `f32` channel labels the reader reads
/// (`FUNCTNS_MZ_OFFSET`), and one more `f32`. Every other byte of every record the lab has written is zero.
const FUNCTNS_FIELDS: &[(usize, usize)] = &[
    (0, 2),
    (2, 6),
    (6, 10),
    (14, 18),
    (20, 24),
    (28, 32),
    (32, 36),
    (160, 288),
    (288, 292),
];

/// Where a Waters `_FUNCTNS.INF` departs from whole records of `FUNCTNS_RECORD_LEN` bytes, each its numeric fields
/// (`FUNCTNS_FIELDS`) and zeros between them.
fn functions(data: &[u8]) -> Option<(usize, &'static str)> {
    let len = waters::FUNCTNS_RECORD_LEN;
    if !data.len().is_multiple_of(len) {
        return Some((data.len() - data.len() % len, "416-byte function records"));
    }
    (0..data.len())
        .find(|&at| {
            data[at] != 0
                && !FUNCTNS_FIELDS
                    .iter()
                    .any(|&(a, b)| (a..b).contains(&(at % len)))
        })
        .map(|at| (at, "zeros between a function's numeric fields"))
}

/// Where a Waters `_FUNC*.STS` departs from its header (`STS_HEADER`), its fields (`STS_FIELD`), each one MassLynx
/// writes (`STS_FIELDS`), at the offset after the one before, of the kind its width gives (0 for a byte, 1 for two, 3 for
/// four), then records of the size its header gives, as wide as its fields together.
fn statuses(data: &[u8]) -> Option<(usize, &'static str)> {
    let header =
        "a header of where its records start, 1, their size and its count of fields, then zeros";
    let u16_at = |at: usize| {
        data.get(at..at + 2)
            .map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])))
    };
    let (Some(start), Some(one), Some(size), Some(count)) =
        (u16_at(0), u16_at(2), u16_at(4), u16_at(6))
    else {
        return Some((data.len().min(STS_HEADER), header));
    };
    if one != 1 {
        return Some((2, header));
    }
    if let Some(at) = zeros(data, 8, STS_HEADER) {
        return Some((at, header));
    }
    if start != STS_HEADER + STS_FIELD * count || data.len() < start {
        return Some((0, header));
    }
    let mut offset = 0;
    for field in (0..count).map(|i| STS_HEADER + STS_FIELD * i) {
        let name = &data[field + STS_NAME.start..field + STS_NAME.end];
        let text = name.split(|&b| b == 0).next().unwrap_or_default();
        let Some(&(_, width)) = STS_FIELDS.iter().find(|(n, _)| n.as_bytes() == text) else {
            return Some((field + STS_NAME.start, "a field name MassLynx writes"));
        };
        if let Some(at) = zeros(
            data,
            field + STS_NAME.start + text.len(),
            field + STS_NAME.end,
        ) {
            return Some((at, "zeros after a field's name"));
        }
        let kind = match width {
            1 => 0,
            2 => 1,
            _ => 3,
        };
        if u16_at(field + 2) != Some(kind) {
            return Some((field + 2, "the kind of the field it names"));
        }
        if u16_at(field + 4) != Some(offset) {
            return Some((field + 4, "a field's offset, after the field before it"));
        }
        if u16_at(field + 32) != Some(usize::from(width)) {
            return Some((field + 32, "the width of the field it names"));
        }
        if let Some(at) = zeros(data, field + 34, field + STS_FIELD) {
            return Some((at, "zeros after a field's width"));
        }
        offset += usize::from(width);
    }
    if size != offset || size == 0 {
        return Some((4, "a record size, its fields' widths together"));
    }
    let tail = (data.len() - start) % size;
    (tail != 0).then(|| (data.len() - tail, "records of the size its header gives"))
}

/// The first byte of `data[from..to]` that is not zero, or the end of `data` when it ends before `to`, if any.
fn zeros(data: &[u8], from: usize, to: usize) -> Option<usize> {
    match data.get(from..to) {
        Some(part) => part.iter().position(|&b| b != 0).map(|i| from + i),
        None => Some(data.len()),
    }
}

/// The first byte of `data` that no span of `spans` covers, when the spans do not tile it from its first byte to its
/// last in order, or 0 when there are none.
fn tiled(data: &[u8], spans: Option<Vec<(usize, usize)>>) -> Option<usize> {
    let Some(spans) = spans else {
        return Some(0);
    };
    let mut at = 0;
    for (start, end) in spans {
        if start != at || end < start {
            return Some(at.min(start));
        }
        at = end;
    }
    (at != data.len()).then_some(at.min(data.len()))
}

/// Where `MSProfile.bin` departs from its header, its type then zeros, then the run-length-encoded scans a walk of the
/// file finds end to end (`masshunter::profile_blocks`), each where the scan index of `MSScan.bin` puts one
/// (`masshunter::profile_spans`), and no others.
fn profile(
    data: &[u8],
    msscan_bin: Option<&[u8]>,
    msscan_xsd: Option<&[u8]>,
    msts_xml: Option<&[u8]>,
) -> Option<(usize, &'static str)> {
    if let Some(at) = header(data, PROFILE_TYPE) {
        return Some((at, "the MSProfile.bin header, its type then zeros"));
    }
    let blocks = match masshunter::profile_blocks(data) {
        Ok(blocks) => blocks,
        Err(at) => return Some((at, "a run-length-encoded scan")),
    };
    let (Some(bin), Some(xsd)) = (msscan_bin, msscan_xsd) else {
        return Some((
            AGILENT_HEADER,
            "the scan index of an MSScan.bin and MSScan.xsd beside it",
        ));
    };
    let Ok(mut spans) = masshunter::profile_spans(bin, xsd, msts_xml) else {
        return Some((
            AGILENT_HEADER,
            "the scan index of an MSScan.bin and MSScan.xsd beside it",
        ));
    };
    spans.sort_unstable();
    spans.dedup();
    if spans == blocks {
        return None;
    }
    let first = blocks
        .iter()
        .zip(&spans)
        .position(|(b, s)| b != s)
        .unwrap_or_else(|| blocks.len().min(spans.len()));
    Some((
        blocks.get(first).map_or(data.len(), |b| b.0),
        "a scan where MSScan.bin's index puts one",
    ))
}

/// Where `MSPeak.bin` departs from its header (`03 01` then zeros) and the centroid peak scans
/// (`SpectrumFormatID == 2`, each `PointCount * 12` bytes of `f64` X values then `f32` Y
/// intensities) listed by `MSScan.bin`, end to end.
fn peak(
    data: &[u8],
    msscan_bin: Option<&[u8]>,
    msscan_xsd: Option<&[u8]>,
    msts_xml: Option<&[u8]>,
) -> Option<(usize, &'static str)> {
    if let Some(at) = header(data, PEAK_TYPE) {
        return Some((at, "the MSPeak.bin header, its type then zeros"));
    }
    let (Some(bin), Some(xsd)) = (msscan_bin, msscan_xsd) else {
        return Some((
            AGILENT_HEADER,
            "the scan index of an MSScan.bin and MSScan.xsd beside it",
        ));
    };
    let Ok(mut spans) = masshunter::peak_spans(bin, xsd, msts_xml) else {
        return Some((
            AGILENT_HEADER,
            "the scan index of an MSScan.bin and MSScan.xsd beside it",
        ));
    };
    spans.sort_unstable();
    spans.dedup();
    let mut at = AGILENT_HEADER;
    for (start, end) in spans {
        if start != at || end < start || end > data.len() {
            return Some((
                at.min(start).min(data.len()),
                "the centroid peak scans MSScan.bin lists, end to end",
            ));
        }
        at = end;
    }
    (at != data.len()).then_some((
        at.min(data.len()),
        "the centroid peak scans MSScan.bin lists, end to end",
    ))
}

/// Where a MassHunter `*.cg` chromatogram data file departs from its header (`01 02` then zeros)
/// followed end to end by the `(start_time: f64, step_time: f64, values: [f64; point_count])`
/// blocks declared by its sibling `*.cd` directory file.
fn chromatogram(data: &[u8], cd_bytes: Option<&[u8]>) -> Option<(usize, &'static str)> {
    if let Some(at) = header(data, CHROMATOGRAM_TYPE) {
        return Some((at, "the *.cg header, its type then zeros"));
    }
    let Some(cd) = cd_bytes.and_then(|b| masshunter::parse_cd(b).ok()) else {
        return Some((AGILENT_HEADER, "a valid *.cd directory file beside it"));
    };
    let mut at = AGILENT_HEADER;
    for sig in &cd.signals {
        let Ok(offset) = usize::try_from(sig.cg_offset) else {
            return Some((
                AGILENT_HEADER,
                "the chromatogram channel blocks its *.cd declares, end to end",
            ));
        };
        let Some(len) = sig.cg_byte_len() else {
            return Some((
                at.min(data.len()),
                "the chromatogram channel blocks its *.cd declares, end to end",
            ));
        };
        let Some(end) = offset.checked_add(len) else {
            return Some((
                at.min(data.len()),
                "the chromatogram channel blocks its *.cd declares, end to end",
            ));
        };
        if offset != at || end > data.len() {
            return Some((
                at.min(offset).min(data.len()),
                "the chromatogram channel blocks its *.cd declares, end to end",
            ));
        }
        at = end;
    }
    (at != data.len()).then_some((
        at.min(data.len()),
        "the chromatogram channel blocks its *.cd declares, end to end",
    ))
}

/// Whether `data` is the `MSScan.xsd` MassHunter writes (`SCAN_SCHEMA_SHA256`).
fn schema(data: &[u8]) -> bool {
    hex(&Sha256::digest(data)) == SCAN_SCHEMA_SHA256
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where `MSScan.bin` departs from its header, its type then zeros, the table of fields MassHunter writes
/// (`SCAN_FIELDS_SHA256` for 1 spectrum block or `SCAN_FIELDS_2_SHA256` for 2 spectrum blocks), then whole scan
/// records of the size the `MSScan.xsd` MassHunter writes gives them.
fn scan_index(data: &[u8], msscan_xsd: Option<&[u8]>) -> Option<(usize, &'static str)> {
    if let Some(at) = header(data, SCAN_TYPE) {
        return Some((at, "the MSScan.bin header, its type then zeros"));
    }
    let blocks = match data
        .get(AGILENT_HEADER..SCAN_RECORDS)
        .map(|t| hex(&Sha256::digest(t)))
        .as_deref()
    {
        Some(SCAN_FIELDS_SHA256) => 1usize,
        Some(SCAN_FIELDS_2_SHA256) => 2usize,
        _ => return Some((AGILENT_HEADER, "the table of fields MassHunter writes")),
    };
    let size = msscan_xsd
        .filter(|x| schema(x))
        .and_then(|x| masshunter::scan_record_sizes(x).ok())
        .and_then(|(scalar, block)| scalar.checked_add(blocks.checked_mul(block)?))
        .filter(|&s| s > 0);
    let Some(size) = size else {
        return Some((
            SCAN_RECORDS,
            "records the MSScan.xsd MassHunter writes, beside it, lays out",
        ));
    };
    let tail = (data.len() - SCAN_RECORDS) % size;
    (tail != 0).then(|| (data.len() - tail, "whole scan records"))
}

/// Where `MSPeriodicActuals.bin` departs from its header, its type then zeros, a `u32` of 1, then whole records of
/// `ACTUALS_RECORD` bytes.
fn actuals(data: &[u8]) -> Option<(usize, &'static str)> {
    if let Some(at) = header(data, ACTUALS_TYPE) {
        return Some((at, "the MSPeriodicActuals.bin header, its type then zeros"));
    }
    if read_u32_le(data, AGILENT_HEADER) != Some(1) {
        return Some((AGILENT_HEADER, "a u32 of 1"));
    }
    let tail = (data.len() - AGILENT_HEADER - 4) % ACTUALS_RECORD;
    (tail != 0).then(|| {
        (
            data.len() - tail,
            "20-byte records of an id, a time and a value",
        )
    })
}

/// The first byte of an Agilent MassHunter file's header that is not as it should be, `kind` then zeros, if any.
fn header(data: &[u8], kind: [u8; 2]) -> Option<usize> {
    let Some(head) = data.get(..AGILENT_HEADER) else {
        return Some(data.len());
    };
    head.iter()
        .enumerate()
        .find(|&(i, &b)| b != kind.get(i).copied().unwrap_or(0))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn misfit_at(
        format: &str,
        path: &str,
        data: &[u8],
        files: &[(&str, &[u8])],
    ) -> Option<(usize, &'static str)> {
        misfit(format, path, data, files).map(|m| (m.at, m.class))
    }

    /// A Bruker `fid` fits when its size is what `acqus` declares, as written or padded with zeros, and a byte of
    /// text in its padding, or a size its `acqus` does not give, is where it departs.
    #[test]
    fn a_fid_fits_the_points_acqus_declares() {
        let acqus = b"##$TD= 300\n##$DTYPA= 0\n";
        let files = [("x/1/acqus", &acqus[..])];
        assert_eq!(misfit_at("bruker", "x/1/fid", &[7; 1200], &files), None);
        assert_eq!(
            misfit_at(
                "bruker",
                "x/1/fid",
                &[&[7; 1200][..], &[0; 848]].concat(),
                &files
            ),
            None
        );
        let mut named = [&[7; 1200][..], &[0; 848]].concat();
        named[1300..1304].copy_from_slice(b"Wang");
        assert_eq!(
            misfit_at("bruker", "x/1/fid", &named, &files),
            Some((1300, "fid"))
        );
        assert_eq!(
            misfit_at("bruker", "x/1/fid", &[7; 1204], &files),
            Some((1200, "fid"))
        );
        assert_eq!(
            misfit_at("bruker", "x/1/fid", &[7; 1200], &[]),
            Some((0, "fid"))
        );
        let huge = [(
            "x/1/acqus",
            &b"##$TD= 18446744073709551615\n##$DTYPA= 2\n"[..],
        )];
        assert_eq!(
            misfit_at("bruker", "x/1/fid", &[7; 1200], &huge),
            Some((0, "fid"))
        );
        let huge = [(
            "x/1/pdata/1/procs",
            &b"##$SI= 18446744073709551615\n##$DTYPP= 2\n"[..],
        )];
        assert_eq!(
            misfit_at("bruker", "x/1/pdata/1/1r", &[7; 8], &huge),
            Some((0, "processed spectrum"))
        );
    }

    /// A Bruker `ser` has as many rows as `acqu2s` gives, and a `2rr` the points of `procs` and `proc2s`.
    #[test]
    fn a_ser_and_a_2rr_fit_each_dimension() {
        let files = [
            ("x/2/acqus", &b"##$TD= 256\n##$DTYPA= 2\n"[..]),
            ("x/2/acqu2s", &b"##$TD= 3\n"[..]),
            ("x/2/pdata/1/procs", &b"##$SI= 8\n##$DTYPP= 0\n"[..]),
            ("x/2/pdata/1/proc2s", &b"##$SI= 4\n"[..]),
        ];
        assert_eq!(misfit_at("bruker", "x/2/ser", &[1; 6144], &files), None);
        assert_eq!(
            misfit_at("bruker", "x/2/ser", &[1; 2048], &files),
            Some((2048, "ser"))
        );
        assert_eq!(
            misfit_at("bruker", "x/2/pdata/1/2rr", &[1; 128], &files),
            None
        );
        assert_eq!(
            misfit_at("bruker", "x/2/pdata/1/2rr", &[1; 32], &files),
            Some((32, "processed spectrum"))
        );
        assert_eq!(
            misfit_at("bruker", "x/2/pdata/1/1r", &[1; 32], &files),
            None
        );
    }

    /// A Bruker `peaks` fits when it holds as many records as its header counts.
    #[test]
    fn peaks_hold_the_records_their_header_counts() {
        let head = [&[0; 12][..], &2u32.to_le_bytes()].concat();
        assert_eq!(
            misfit_at("bruker", "p/peaks", &[&head[..], &[9; 32]].concat(), &[]),
            None
        );
        assert_eq!(
            misfit_at("bruker", "p/peaks", &[&head[..], &[9; 36]].concat(), &[]),
            Some((48, "peaks"))
        );
    }

    /// A Waters `.DAT` fits when the scans its `.IDX` lists cover it end to end, an index of whole records fits, and so
    /// do the empty files of a function with no scans.
    #[test]
    fn a_waters_dat_is_the_scans_its_index_lists() {
        let record = |offset: u32, count: u32| {
            [offset.to_le_bytes(), count.to_le_bytes(), [0; 4], [0; 4]].concat()
        };
        let idx = [record(0, 2), vec![0; 6], record(16, 2), vec![0; 6]].concat();
        let files = [("r.raw/_func001.idx", &idx[..])];
        assert_eq!(
            misfit_at("waters", "r.raw/_FUNC001.DAT", &[3; 32], &files),
            None
        );
        assert_eq!(misfit_at("waters", "r.raw/_func001.idx", &idx, &[]), None);
        assert_eq!(
            misfit_at("waters", "r.raw/_func001.idx", &idx[..30], &[]),
            Some((22, "_FUNC*.IDX"))
        );
        assert_eq!(
            misfit_at("waters", "r.raw/_FUNC001.DAT", &[3; 32], &[]),
            Some((0, "_FUNC*.DAT"))
        );
        assert_eq!(misfit_at("waters", "r.raw/_FUNC002.DAT", b"", &[]), None);
        assert_eq!(misfit_at("waters", "r.raw/_func002.idx", b"", &[]), None);
    }

    /// A Waters `.STS` fits when each field it describes is one MassLynx writes, at its offset, and its records are whole;
    /// a name no field has, such as one a person typed, does not.
    #[test]
    fn a_waters_sts_describes_fields_masslynx_writes_then_holds_records() {
        let field = |name: &str, kind: u16, offset: u16, width: u16| {
            let mut out = [
                &1u16.to_le_bytes()[..],
                &kind.to_le_bytes(),
                &offset.to_le_bytes(),
            ]
            .concat();
            out.extend(name.bytes());
            out.resize(32, 0);
            out.extend(width.to_le_bytes());
            out.resize(STS_FIELD, 0);
            out
        };
        let head = [
            &80u16.to_le_bytes()[..],
            &1u16.to_le_bytes(),
            &2u16.to_le_bytes(),
            &1u16.to_le_bytes(),
            &[0; 24],
        ]
        .concat();
        let sts = [head.clone(), field("Cone", 1, 0, 2), vec![9; 6]].concat();
        assert_eq!(misfit_at("waters", "r.raw/_FUNC001.STS", &sts, &[]), None);
        assert_eq!(
            misfit_at("waters", "r.raw/_FUNC001.STS", &sts[..85], &[]),
            Some((84, "_FUNC*.STS"))
        );
        let typed = [head, field("Zhang San", 1, 0, 2), vec![9; 6]].concat();
        assert_eq!(
            misfit_at("waters", "r.raw/_FUNC001.STS", &typed, &[]),
            Some((38, "_FUNC*.STS"))
        );
    }

    /// A Waters `_FUNCTNS.INF` fits when each record holds its numeric fields and zeros between them.
    #[test]
    fn a_waters_functions_file_is_numeric_fields_and_zeros() {
        let mut record = vec![0; 416];
        record[..10].copy_from_slice(&[0, 0x31, 0x66, 0x66, 0x66, 0x3f, 0xcd, 0xcc, 0xcc, 0x3d]);
        record[160..164].copy_from_slice(&50f32.to_le_bytes());
        let two = [record.clone(), record.clone()].concat();
        assert_eq!(misfit_at("waters", "r.raw/_FUNCTNS.INF", &two, &[]), None);
        let mut typed = two;
        typed[416 + 40..416 + 44].copy_from_slice(b"Wang");
        assert_eq!(
            misfit_at("waters", "r.raw/_FUNCTNS.INF", &typed, &[]),
            Some((456, "_FUNCTNS.INF"))
        );
        assert_eq!(
            misfit_at("waters", "r.raw/_FUNCTNS.INF", &record[..400], &[]),
            Some((0, "_FUNCTNS.INF"))
        );
    }

    /// MassHunter's periodic actuals fit as a header, a 1, then whole 20-byte records, and its scan index as a header,
    /// the table of fields MassHunter writes, then whole records, which it does not without that table.
    #[test]
    fn masshunter_actuals_and_scans_fit_their_records() {
        let head = |kind: [u8; 2]| [&kind[..], &[0; 66]].concat();
        let actuals = [head(ACTUALS_TYPE), 1u32.to_le_bytes().to_vec(), vec![5; 40]].concat();
        assert_eq!(
            misfit_at(
                "masshunter",
                "x.d/AcqData/MSPeriodicActuals.bin",
                &actuals,
                &[]
            ),
            None
        );
        let short = &actuals[..actuals.len() - 1];
        assert_eq!(
            misfit_at(
                "masshunter",
                "x.d/AcqData/MSPeriodicActuals.bin",
                short,
                &[]
            ),
            Some((92, "MSPeriodicActuals.bin"))
        );
        let scans = [head(SCAN_TYPE), vec![0; 160], vec![1; 64]].concat();
        assert_eq!(
            misfit_at("masshunter", "x.d/AcqData/MSScan.bin", &scans, &[]),
            Some((68, "MSScan.bin"))
        );
        assert_eq!(
            misfit_at("masshunter", "x.d/AcqData/MSScan.xsd", b"<xs:schema/>", &[]),
            Some((0, "MSScan.xsd"))
        );
    }

    /// A class no layout here describes is held from its first byte.
    #[test]
    fn a_file_of_no_known_layout_does_not_fit() {
        assert_eq!(
            misfit_at("chromeleon", "a/1_2.sfd", b"3DRawSpc", &[]),
            Some((0, "*.sfd"))
        );
        assert_eq!(
            misfit("chromeleon", "a/1_2.sfd", b"3DRawSpc", &[]).map(|m| m.to_string()),
            Some("a signal file does not fit its layout: chromeleon *.sfd, at byte 0, expected a layout the cleaner knows".to_owned())
        );
    }

    /// `needs` names the files a class is checked against, beside it.
    #[test]
    fn needs_names_the_files_beside_it() {
        assert_eq!(needs("bruker", "X/1/fid"), ["x/1/acqus"]);
        assert_eq!(
            needs("waters", "R.raw/_FUNC002.DAT"),
            ["r.raw/_func002.idx"]
        );
        assert!(needs("bruker", "x/1/pdata/1/peaks").is_empty());
    }
}
