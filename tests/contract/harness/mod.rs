//! The checks every format on the one-reader, two-writers contract must pass (`WRITERS.md`), generic over
//! [`Document`]. A format plugs in by implementing [`Format`] and calling [`run`] from one test.
//!
//! Each check returns why it failed rather than panicking, so `toy.rs` can prove that each one fails on a document
//! built to break it.

mod honesty;
mod injection;
pub mod registry;

use std::collections::BTreeMap;

use sequency_instruments::andi::document::{Data, Numbers, read_document};
use sequency_instruments::document::Points;
use sequency_instruments::document::{
    Counts, Decoded, Document, Encoding, FieldKind, FileIndex, Measurement, Region,
};
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::jcamp_spectrum::{Ordinate, Technique};
use sequency_instruments::export::{self, OpenFile};
use sequency_instruments::types::VendorFormat;

pub use honesty::{dropped_flips, honesty};
pub use injection::injection;

pub use registry::{Contract, OPEN_WRITER_GAPS, contract, unhit_writer_gaps};

use crate::andi_writer::{NC_FILL_FLOAT, channel_fidelity};

/// A measurement's files as its reader takes them, each with its name in the folder or archive: `files[i]` is
/// [`FileIndex`] `i`. The names are the fixtures' own, never a lab's.
pub type Files = Vec<(String, Vec<u8>)>;

/// Formats whose vendor writer is not built yet. Read-back is a no-op for exactly these: [`run`] fails if a format
/// here has a vendor writer, or a format with none is missing here, so the list shrinks as writers land.
pub const NO_VENDOR_WRITER_YET: &[&str] = &["ANDI .cdf", "OMNIC .spa", "toy"];

/// Measurements whose open writer is not built yet. [`open_files`] and [`fidelity`] skip exactly these, and fail if
/// one of them is written or another is not.
pub const NO_OPEN_WRITER_YET: &[&str] = &[];

/// A measurement's kind, as [`NO_OPEN_WRITER_YET`] lists it.
fn kind(m: &Measurement) -> &'static str {
    match m {
        Measurement::MsRun(_) => "mzML run",
        Measurement::Channel(_) => "ANDI channel",
        Measurement::Nmr(_) => "JCAMP-DX NMR",
        Measurement::NmrNd(_) => "JCAMP-DX multidimensional NMR",
        Measurement::Spectrum(_) => "JCAMP-DX spectrum",
    }
}

/// What the open writer made of one measurement.
pub enum Written {
    /// Its open files.
    Files(Vec<OpenFile>),
    /// Nothing: [`NO_OPEN_WRITER_YET`] lists its kind.
    NoWriterYet,
    /// Nothing: the writer withheld it for a gap [`OPEN_WRITER_GAPS`] lists for its format.
    Gap(export::NotWritten),
}

/// What the open writer made of measurement `m` of `format`, titled `m_id`, or why the writer and the lists disagree: a
/// writer for a kind [`NO_OPEN_WRITER_YET`] lists, none for a kind it does not, or a gap [`OPEN_WRITER_GAPS`] does not
/// list for `format`.
fn write_open(format: VendorFormat, m: &Measurement, m_id: &ExportId) -> Result<Written, String> {
    let listed = NO_OPEN_WRITER_YET.contains(&kind(m));
    match (export::write(m, m_id), listed) {
        (Ok(files), false) => Ok(Written::Files(files)),
        (Err(export::NotWritten::NoWriterYet), true) => Ok(Written::NoWriterYet),
        (Ok(_), true) => Err(format!(
            "{} has an open writer, so remove it from NO_OPEN_WRITER_YET",
            kind(m)
        )),
        (Err(export::NotWritten::NoWriterYet), false) => Err(format!(
            "{} has no open writer, and NO_OPEN_WRITER_YET does not list it",
            kind(m)
        )),
        (Err(e), false) if OPEN_WRITER_GAPS.contains(&(format, e)) => Ok(Written::Gap(e)),
        (Err(e), _) => Err(format!(
            "the open writer withheld a measurement for {e}, which OPEN_WRITER_GAPS does not list for {format:?}"
        )),
    }
}

/// One format's hooks.
pub trait Format {
    type Doc: Document;

    /// The format's name, as [`NO_VENDOR_WRITER_YET`] lists it.
    const NAME: &'static str;

    /// The vendor format this is. [`run`] fails unless [`contract`] places it on the contract. The toy, which
    /// is no vendor format, says [`VendorFormat::Unknown`] and runs through [`run_toy`] instead.
    const VENDOR: VendorFormat;

    /// Synthetic fixtures, each a measurement's files. No lab file or lab text, since the crate is mirrored publicly.
    fn fixtures() -> Vec<Files>;

    /// The format's reader: the document, and beside it the review store of the lab's text. A refusal is a `String`
    /// for the failure message only.
    fn read(files: &Files) -> Result<Decoded<Self::Doc>, String>;

    /// Recomputes the files' checksums and lengths after a probe is planted, so the read does not fail on them.
    fn fix_up(files: &mut Files);

    /// The counts the files declare in their own headers, read by this hook from the bytes, not by the reader. Injection
    /// also calls it on every probed fixture the reader accepts.
    fn declared(files: &Files) -> Counts;

    /// The vendor writer, once it exists: the document's files, rebuilt from nothing.
    fn vendor_write(_doc: &Self::Doc) -> Option<Files> {
        None
    }

    /// Every file either writer makes from the document. A real format keeps this default.
    fn outputs(doc: &Self::Doc) -> Result<Vec<Vec<u8>>, String> {
        let mut out: Vec<Vec<u8>> = open_files(Self::VENDOR, doc)?
            .into_iter()
            .map(|f| f.bytes)
            .collect();
        out.extend(
            Self::vendor_write(doc)
                .unwrap_or_default()
                .into_iter()
                .map(|(_, bytes)| bytes),
        );
        Ok(out)
    }
}

/// The release name every open file in the harness carries.
pub fn id() -> ExportId {
    ExportId::release_name(
        NameKind::Product,
        0xC0FFEE,
        &[NamePart::Step(1), NamePart::Serial(1)],
    )
}

/// Every open file of every measurement of `doc`, a document of `format`. A measurement [`NO_OPEN_WRITER_YET`] or
/// [`OPEN_WRITER_GAPS`] lists writes nothing.
pub fn open_files<D: Document>(format: VendorFormat, doc: &D) -> Result<Vec<OpenFile>, String> {
    let measurements = doc.measurements();
    let mut out = Vec::new();
    for (m, m_id) in measurements.iter().zip(export::ids(&measurements, &id())) {
        if let Written::Files(files) = write_open(format, m, &m_id)? {
            out.extend(files);
        }
    }
    Ok(out)
}

/// The gap of each measurement of `doc`, a document of `format`, that the open writer withheld for one
/// [`OPEN_WRITER_GAPS`] lists for `format`.
pub fn writer_gaps<D: Document>(
    format: VendorFormat,
    doc: &D,
) -> Result<Vec<export::NotWritten>, String> {
    let measurements = doc.measurements();
    let mut out = Vec::new();
    for (m, m_id) in measurements.iter().zip(export::ids(&measurements, &id())) {
        if let Written::Gap(gap) = write_open(format, m, &m_id)? {
            out.push(gap);
        }
    }
    Ok(out)
}

/// Counts each of `gaps`, gaps of `format`, in `tally`.
pub fn count_gaps(tally: &mut Tally, format: VendorFormat, gaps: &[export::NotWritten]) {
    for gap in gaps {
        *tally
            .writer_gaps
            .entry((format!("{format:?}"), gap.to_string()))
            .or_default() += 1;
    }
}

/// What one fixture's checks saw.
#[derive(Debug, Default)]
pub struct Tally {
    /// Planted fixtures the reader refused.
    pub refused: usize,
    /// Accepted probes that lay wholly in held measured or number values, which the writers carry as numbers.
    pub in_held: usize,
    /// Accepted probes that touched a text slot.
    pub in_text: usize,
    /// Accepted probes whose outputs were searched.
    pub searched: usize,
    /// The searched probes that touched no text slot, by the kinds of field they touched, such as
    /// `"Measured+Structure"`.
    pub searched_outside_text: BTreeMap<String, usize>,
    /// Bits the honesty check flipped, in fields of every kind.
    pub flipped: usize,
    /// Bits the dropped-flip check flipped, in dropped regions.
    pub dropped_flipped: usize,
    /// Coder-tail flips the honesty check found left the document equal.
    pub coder_slack: usize,
    /// Measurements of fixtures, as read and with accepted probes, that the open writer withheld for a gap
    /// [`OPEN_WRITER_GAPS`] lists, by format and gap.
    pub writer_gaps: BTreeMap<(String, String), usize>,
}

impl Tally {
    fn add(&mut self, other: Self) {
        self.refused += other.refused;
        self.in_held += other.in_held;
        self.in_text += other.in_text;
        self.searched += other.searched;
        for (k, v) in other.searched_outside_text {
            *self.searched_outside_text.entry(k).or_default() += v;
        }
        self.flipped += other.flipped;
        self.dropped_flipped += other.dropped_flipped;
        self.coder_slack += other.coder_slack;
        for (k, v) in other.writer_gaps {
            *self.writer_gaps.entry(k).or_default() += v;
        }
    }
}

/// Runs every check on every fixture of `F`, and fails on the first failure. It also fails when no probe was read in
/// a measured value, or in a text slot when the fixtures have one, since a fix-up hook that breaks every read would
/// otherwise pass injection; and when no fixture or probe hits a gap [`OPEN_WRITER_GAPS`] lists for `F`. Returns what
/// injection and the flip checks saw, and the writer gaps the fixtures and probes hit, summed over the fixtures.
///
/// It fails first unless the exhaustive match in [`contract`] places [`Format::VENDOR`] on the contract, so a
/// format cannot run the harness while that match still says it is not on the contract yet.
pub fn run<F: Format>() -> Tally {
    assert_eq!(
        contract(F::VENDOR),
        Contract::On,
        "{} runs the harness, so place {:?} on the contract in harness/registry.rs",
        F::NAME,
        F::VENDOR
    );
    run_checks::<F>()
}

/// [`run`] for the toy alone, which is no vendor format: its [`Format::VENDOR`] must be [`VendorFormat::Unknown`],
/// which [`contract`] says is not a format, so no real format can take this way around the registration check.
pub fn run_toy<F: Format>() -> Tally {
    assert_eq!(
        F::VENDOR,
        VendorFormat::Unknown,
        "{} is not the toy",
        F::NAME
    );
    assert_eq!(contract(F::VENDOR), Contract::NotAFormat);
    run_checks::<F>()
}

fn run_checks<F: Format>() -> Tally {
    let fixtures = F::fixtures();
    assert!(!fixtures.is_empty(), "{} has no fixtures", F::NAME);
    let mut total = Tally::default();
    let mut has_text = false;
    for (n, files) in fixtures.iter().enumerate() {
        let checks = check_fixture::<F>(files)
            .unwrap_or_else(|(check, e)| panic!("{} fixture {n}: {check}: {e}", F::NAME));
        total.add(checks.tally);
        has_text |= checks.has_text_slot;
    }
    eprintln!("{}: {total:?}", F::NAME);
    assert!(
        !has_text || total.in_text > 0,
        "{}: no probe was read in a text slot",
        F::NAME
    );
    assert!(
        total.in_held > 0,
        "{}: no probe was read in a held value",
        F::NAME
    );
    let unhit = unhit_writer_gaps(F::VENDOR, &total);
    assert!(
        unhit.is_empty(),
        "{}: no fixture or probe hit {unhit:?}, which OPEN_WRITER_GAPS lists for it",
        F::NAME
    );
    total
}

/// What every check saw on one fixture that passed them all.
#[derive(Debug)]
pub struct FixtureChecks {
    /// What injection and the flip checks saw.
    pub tally: Tally,
    /// Whether the document has a text slot, so [`run`] can require that some probe was read in one.
    pub has_text_slot: bool,
}

/// Runs every check on one fixture, in order: the read, the review store, coverage, read-back, fidelity, injection,
/// honesty and dropped flips. Returns what they saw, or the name of the first check that failed and why.
pub fn check_fixture<F: Format>(files: &Files) -> Result<FixtureChecks, (&'static str, String)> {
    let decoded = F::read(files).map_err(|e| ("read", e))?;
    review_store(&decoded, files).map_err(|e| ("review store", e))?;
    let doc = decoded.document;
    let gaps = writer_gaps(F::VENDOR, &doc).map_err(|e| ("open writer", e))?;
    coverage(&doc, files).map_err(|e| ("coverage", e))?;
    read_back::<F>(&doc).map_err(|e| ("read-back", e))?;
    fidelity(F::VENDOR, &doc, files, &F::declared(files)).map_err(|e| ("fidelity", e))?;
    let mut tally = injection::<F>(files).map_err(|e| ("injection", e))?;
    count_gaps(&mut tally, F::VENDOR, &gaps);
    tally.add(honesty::<F>(files).map_err(|e| ("honesty", e))?);
    tally.add(dropped_flips::<F>(files).map_err(|e| ("dropped flips", e))?);
    Ok(FixtureChecks {
        tally,
        has_text_slot: !doc.text_slots().is_empty(),
    })
}

/// The reader's review store holds exactly the document's text slots, each with its encoding, and each slot's value
/// is the file's bytes at its region, decoded with its encoding. So every slot's value is in the store, whole, and
/// nothing else is.
pub fn review_store<D: Document>(decoded: &Decoded<D>, files: &Files) -> Result<(), String> {
    let mut slots = decoded.document.text_slots();
    let mut stored: Vec<_> = decoded.review.slots().collect();
    slots.sort_by_key(|t| t.region());
    stored.sort_by_key(|t| t.region());
    if slots != stored {
        return Err(format!(
            "the review store holds {} slots and the document names {}, or their regions or encodings differ",
            stored.len(),
            slots.len()
        ));
    }
    for t in &slots {
        let want = decode(slice(files, t.region())?, t.encoding());
        if decoded.review.value(t.region()).as_deref() != Some(want.as_str()) {
            return Err(format!(
                "the review store's value for the slot at {:?} is not the file's bytes there",
                t.region()
            ));
        }
    }
    Ok(())
}

/// `raw` decoded with `encoding`, written here apart from the store's own decoder. A byte the encoding cannot decode
/// becomes U+FFFD.
fn decode(raw: &[u8], encoding: Encoding) -> String {
    let decoder = match encoding {
        Encoding::Ascii | Encoding::Utf8 => return String::from_utf8_lossy(raw).into_owned(),
        Encoding::Bytes => return raw.iter().map(|b| format!("{b:02x}")).collect(),
        Encoding::Latin1 => return raw.iter().map(|&b| char::from(b)).collect(),
        Encoding::Utf16Le => encoding_rs::UTF_16LE,
        Encoding::Utf16Be => encoding_rs::UTF_16BE,
        Encoding::Gbk => encoding_rs::GBK,
        Encoding::Windows1252 => encoding_rs::WINDOWS_1252,
    };
    decoder.decode_without_bom_handling(raw).0.into_owned()
}

/// Every byte of every file maps to exactly one field, text slot or dropped region, and a dropped region whose bytes
/// are not all zero is named in `ALLOWED_DROPPED`. A [`FieldKind::CoderTail`] is at most 2 bytes, and the region before
/// it in its file is a [`FieldKind::Measured`] field, so a reader cannot excuse other bytes as coder slack.
pub fn coverage<D: Document>(doc: &D, files: &Files) -> Result<(), String> {
    let mut allowed = BTreeMap::new();
    for a in D::ALLOWED_DROPPED {
        if a.reason.trim().is_empty() || allowed.insert(a.name, a.reason).is_some() {
            return Err(format!(
                "ALLOWED_DROPPED entry {:?} is repeated or has no reason",
                a.name
            ));
        }
    }
    let mut regions: Vec<(Region, &str, Option<FieldKind>)> = Vec::new();
    regions.extend(
        doc.fields()
            .into_iter()
            .map(|f| (f.region, "a field", Some(f.kind))),
    );
    regions.extend(
        doc.text_slots()
            .into_iter()
            .map(|t| (t.region(), "a text slot", None)),
    );
    for d in doc.dropped() {
        let bytes = slice(files, d.region)?;
        if bytes.iter().any(|&b| b != 0) && !allowed.contains_key(d.name) {
            return Err(format!(
                "dropped region {:?} at {:?} is not all zero and ALLOWED_DROPPED does not name it",
                d.name, d.region
            ));
        }
        regions.push((d.region, "a dropped region", None));
    }
    if let Some((r, what, _)) = regions.iter().find(|(r, _, _)| r.length == 0) {
        return Err(format!("{what} at {r:?} is empty"));
    }
    regions.sort_by_key(|(r, _, _)| *r);
    for (i, (_, file)) in files.iter().enumerate() {
        let file_index = FileIndex(u32::try_from(i).map_err(|e| e.to_string())?);
        let mut at = 0;
        let mut previous = None;
        for &(r, what, kind) in regions.iter().filter(|(r, _, _)| r.file == file_index) {
            if r.offset < at {
                return Err(format!(
                    "{what} at {r:?} overlaps bytes already mapped, up to {at}"
                ));
            }
            if r.offset > at {
                return Err(format!("file {i} bytes {at}..{} map to nothing", r.offset));
            }
            if kind == Some(FieldKind::CoderTail) {
                if r.length > 2 {
                    return Err(format!("coder tail {r:?} is longer than 2 bytes"));
                }
                if previous != Some(FieldKind::Measured) {
                    return Err(format!(
                        "coder tail {r:?} does not directly follow a measured field"
                    ));
                }
            }
            at = r.end();
            previous = kind;
        }
        if at != file.len() {
            return Err(format!(
                "file {i} bytes {at}..{} map to nothing, or past its end",
                file.len()
            ));
        }
    }
    if let Some((r, what, _)) = regions
        .iter()
        .find(|(r, _, _)| r.file.0 as usize >= files.len())
    {
        return Err(format!(
            "{what} at {r:?} names a file the reader was not given"
        ));
    }
    Ok(())
}

fn slice(files: &Files, r: Region) -> Result<&[u8], String> {
    files
        .get(r.file.0 as usize)
        .and_then(|(_, f)| f.get(r.offset..r.end()))
        .ok_or_else(|| format!("region {r:?} is outside its file"))
}

/// The vendor writer's output passes coverage and reads back to an equal document (the document's `PartialEq`, which
/// compares what it holds, floats by their bits), with every text slot blank (all zero bytes) and no dropped regions. A format in [`NO_VENDOR_WRITER_YET`] has no vendor writer, and the check says so
/// instead of passing silently. A slot the writer blanks to a zero length may read back as no slot at all.
pub fn read_back<F: Format>(doc: &F::Doc) -> Result<(), String> {
    let listed = NO_VENDOR_WRITER_YET.contains(&F::NAME);
    let Some(files) = F::vendor_write(doc) else {
        return if listed {
            Ok(())
        } else {
            Err("no vendor writer, and NO_VENDOR_WRITER_YET does not list the format".to_owned())
        };
    };
    if listed {
        return Err(
            "a vendor writer exists, so remove the format from NO_VENDOR_WRITER_YET".to_owned(),
        );
    }
    let again = F::read(&files)
        .map_err(|e| format!("the vendor file does not read back: {e}"))?
        .document;
    if again != *doc {
        return Err("the vendor file reads back to a different document".to_owned());
    }
    for t in again.text_slots() {
        if slice(&files, t.region())?.iter().any(|&b| b != 0) {
            return Err(format!(
                "the text slot at {:?} in the vendor file is not blank",
                t.region()
            ));
        }
    }
    if !again.dropped().is_empty() {
        return Err("the vendor file has dropped regions".to_owned());
    }
    coverage(&again, &files)
}

/// The counts the files declare equal the measurements' with the withheld data's ([`withheld_counts`]), the
/// measurements' counts equal the open files', and every point of every measurement is
/// in its open file bit for bit, as an independent parser here reads it: an `f32` point parsed as an `f32`, an `f64`
/// as an `f64`. A spectrum's units, factor, x axis and acquisition time are in its file as the measurement holds them.
pub fn fidelity<D: Document>(
    format: VendorFormat,
    doc: &D,
    files: &Files,
    declared: &Counts,
) -> Result<(), String> {
    let measurements = doc.measurements();
    let counted: Counts = measurements.iter().map(Measurement::counts).sum();
    let kept = withheld_counts(doc, files)?;
    if counted + kept != *declared {
        return Err(format!(
            "the files declare {declared:?}, the measurements hold {counted:?} and the withheld data {kept:?}"
        ));
    }
    let mut open = Counts::default();
    let mut written = Counts::default();
    for (m, m_id) in measurements.iter().zip(export::ids(&measurements, &id())) {
        let Written::Files(files) = write_open(format, m, &m_id)? else {
            continue;
        };
        let (counts, pages) = parse_open(&files)?;
        open = open + counts;
        written = written + m.counts();
        let want = arrays_of(m);
        if pages.len() != want.len() || pages.iter().zip(&want).any(|(p, w)| !p.holds(w)) {
            return Err("an open file's points differ from the measurement's".to_owned());
        }
        if let Measurement::Channel(c) = m {
            channel_fidelity(c, &files[0].bytes)?;
        }
        if let Measurement::Spectrum(spectrum) = m {
            let text = std::str::from_utf8(&files[0].bytes).map_err(|e| e.to_string())?;
            let label = |name: &str| -> Option<f64> {
                text.lines()
                    .find_map(|l| l.strip_prefix(&format!("##{name}= ")))
                    .and_then(|v| v.parse().ok())
            };
            let word = |name: &str| {
                text.lines()
                    .find_map(|l| l.strip_prefix(&format!("##{name}= ")))
            };
            let x_units = match spectrum.technique {
                Technique::Infrared => "1/CM",
                Technique::UvVis => "NANOMETERS",
            };
            let (y_units, y_factor) = y_unit(spectrum.ordinate);
            if word("XUNITS") != Some(x_units)
                || word("YUNITS") != Some(y_units)
                || label("YFACTOR").map(f64::to_bits) != Some(y_factor.to_bits())
            {
                return Err(
                    "an open file's units or y factor differ from the measurement's".to_owned(),
                );
            }
            let axis = [label("FIRSTX"), label("LASTX")];
            if axis != [Some(spectrum.first_x), Some(spectrum.last_x)]
                || axis
                    .iter()
                    .flatten()
                    .zip([spectrum.first_x, spectrum.last_x])
                    .any(|(a, b)| a.to_bits() != b.to_bits())
            {
                return Err("an open file's x axis differs from the measurement's".to_owned());
            }
            let date = word("LONGDATE").map(parse_longdate).transpose()?;
            if date != spectrum.acquired_unix {
                return Err(
                    "an open file's acquisition time differs from the measurement's".to_owned(),
                );
            }
            let first = pages
                .first()
                .and_then(Page::first_text)
                .and_then(|t| t.parse::<f64>().ok());
            let first_y = label("FIRSTY").map(f64::to_bits);
            if first.map(|v| (v * y_factor).to_bits()) != first_y {
                return Err(
                    "an open file's FIRSTY differs from its first data value times YFACTOR"
                        .to_owned(),
                );
            }
        }
    }
    if open != written {
        return Err(format!(
            "the measurements written hold {written:?}, the open files hold {open:?}"
        ));
    }
    Ok(())
}

/// The JCAMP-DX `##YUNITS` an ordinate takes, and the factor that scales a stored value to it.
fn y_unit(o: Ordinate) -> (&'static str, f64) {
    match o {
        Ordinate::Absorbance => ("ABSORBANCE", 1.0),
        Ordinate::TransmittancePercent => ("TRANSMITTANCE", 0.01),
        Ordinate::ReflectancePercent => ("REFLECTANCE", 0.01),
        Ordinate::Arbitrary => ("ARBITRARY UNITS", 1.0),
    }
}

/// A `##LONGDATE` value, `YYYY/MM/DD HH:MM:SS +0000`, as Unix seconds, by Howard Hinnant's `days_from_civil`: the
/// inverse of the writer's conversion, so a slip in either shows.
pub fn parse_longdate(text: &str) -> Result<i64, String> {
    let bad = || format!("a LONGDATE that is not YYYY/MM/DD HH:MM:SS +0000: {text:?}");
    let rest = text.strip_suffix(" +0000").ok_or_else(bad)?;
    let (date, time) = rest.split_once(' ').ok_or_else(bad)?;
    let num = |s: &str| s.parse::<i64>().map_err(|_| bad());
    let d: Vec<&str> = date.split('/').collect();
    let t: Vec<&str> = time.split(':').collect();
    let ([y, m, day], [hh, mm, ss]) = (d.as_slice(), t.as_slice()) else {
        return Err(bad());
    };
    let (y, m, day) = (num(y)?, num(m)?, num(day)?);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Ok(days * 86_400 + num(hh)? * 3_600 + num(mm)? * 60 + num(ss)?)
}

/// One array of a measurement, in the type it is stored in.
enum Array {
    F32(Vec<f32>),
    F64(Vec<f64>),
}

/// One array of an open file, as the harness reads it: binary `f64`s from mzML or netCDF, binary `f32`s from netCDF, or
/// a JCAMP-DX page's numbers as text.
enum Page {
    Binary(Vec<f64>),
    BinaryF32(Vec<f32>),
    Text(Vec<String>),
}

impl Page {
    /// Whether the page holds `want` bit for bit, each text value parsed as `want`'s type.
    fn holds(&self, want: &Array) -> bool {
        fn bits<T: Copy, B: Eq>(a: &[T], b: &[T], f: impl Fn(T) -> B) -> bool {
            a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| f(x) == f(y))
        }
        match (self, want) {
            (Self::Binary(got), Array::F64(want)) => bits(got, want, f64::to_bits),
            (Self::BinaryF32(got), Array::F32(want)) => bits(got, want, f32::to_bits),
            (Self::Text(got), Array::F64(want)) => got
                .iter()
                .map(|t| t.parse::<f64>())
                .collect::<Result<Vec<f64>, _>>()
                .is_ok_and(|got| bits(&got, want, f64::to_bits)),
            (Self::Text(got), Array::F32(want)) => got
                .iter()
                .map(|t| t.parse::<f32>())
                .collect::<Result<Vec<f32>, _>>()
                .is_ok_and(|got| bits(&got, want, f32::to_bits)),
            (Self::Binary(_), Array::F32(_)) | (Self::BinaryF32(_), Array::F64(_)) => false,
        }
    }

    /// The first value as printed, for a JCAMP-DX page.
    fn first_text(&self) -> Option<&str> {
        match self {
            Self::Text(v) => v.first().map(String::as_str),
            Self::Binary(_) | Self::BinaryF32(_) => None,
        }
    }
}

/// Every array a measurement holds, in the order its open files hold them.
fn arrays_of(m: &Measurement) -> Vec<Array> {
    let f64s = |arrays: Vec<Vec<f64>>| arrays.into_iter().map(Array::F64).collect();
    match m {
        Measurement::MsRun(run) => f64s(
            run.scans
                .iter()
                .flat_map(|s| [s.mz.clone(), s.intensity.clone()])
                .chain(
                    run.absorption
                        .iter()
                        .flat_map(|a| [a.wavelength_nm.clone(), a.absorbance.clone()]),
                )
                .chain(
                    run.chromatograms
                        .iter()
                        .flat_map(|c| [c.time_minutes.clone(), c.intensity.clone()]),
                )
                .collect(),
        ),
        Measurement::Nmr(e) => {
            e.fid
                .iter()
                .flat_map(|f| [whole(&f.real), whole(&f.imag)])
                .chain(e.spectra.iter().flat_map(|s| {
                    std::iter::once(whole(&s.real)).chain(s.imag.as_ref().map(whole))
                }))
                .collect()
        }
        Measurement::NmrNd(e) => {
            let mut out = Vec::new();
            if let Some(ser) = &e.ser {
                let rows: usize = e.indirect.iter().map(|a| a.size).product();
                let n = ser.real.len() / rows.max(1);
                for k in 0..rows {
                    out.push(row(&ser.real, k, n));
                    out.push(row(&ser.imag, k, n));
                }
            }
            for s in &e.spectra {
                let n = s.axes.first().map_or(1, |a| a.size.max(1));
                for q in &s.quadrants {
                    out.extend((0..q.values.len() / n).map(|k| row(&q.values, k, n)));
                }
            }
            out
        }
        Measurement::Spectrum(s) => vec![match &s.y {
            Points::F32(v) => Array::F32(v.clone()),
            Points::F64(v) => Array::F64(v.clone()),
        }],
        Measurement::Channel(c) => {
            #[allow(clippy::cast_possible_truncation)]
            let values = Array::F32(
                c.values
                    .iter()
                    .map(|&p| if p.is_nan() { NC_FILL_FLOAT } else { p as f32 })
                    .collect(),
            );
            #[allow(clippy::cast_possible_truncation)]
            let listed = c
                .times
                .listed
                .as_ref()
                .map(|t| Array::F32(t.iter().map(|&v| v as f32).collect()));
            std::iter::once(values).chain(listed).collect()
        }
    }
}

/// Every point of `points`.
fn whole(points: &Points) -> Array {
    row(points, 0, points.len())
}

/// Row `k` of a row-major array of rows of `n` points.
fn row(points: &Points, k: usize, n: usize) -> Array {
    match points {
        Points::F32(v) => Array::F32(v[k * n..(k + 1) * n].to_vec()),
        Points::F64(v) => Array::F64(v[k * n..(k + 1) * n].to_vec()),
    }
}

/// Reads open files back without the writers' code: mzML spectra, chromatograms and arrays, JCAMP-DX data pages, and
/// ANDI netCDF `ordinate_values` and `raw_data_retention`, with the crate's ANDI reader.
fn parse_open(files: &[OpenFile]) -> Result<(Counts, Vec<Page>), String> {
    let mut counts = Counts::default();
    let mut arrays = Vec::new();
    for f in files {
        if f.name.ends_with(".cdf") {
            let doc = read_document(&f.bytes)
                .map_err(|e| format!("{}: {e}", f.name))?
                .document;
            let mut floats = |name: &str| -> Result<(), String> {
                match doc.variable(name).map(|v| &v.data) {
                    Some(Data::Numbers(Numbers::Floats(v))) => {
                        arrays.push(Page::BinaryF32(v.clone()));
                        Ok(())
                    }
                    Some(_) => Err(format!("{}: {name} is not float", f.name)),
                    None => Err(format!("{}: no {name}", f.name)),
                }
            };
            floats("ordinate_values")?;
            if doc.variable("raw_data_retention").is_some() {
                floats("raw_data_retention")?;
            }
            let n = doc.signal().map_or(0, |v| v.data.len());
            counts.chromatograms += 1;
            counts.points += n;
            continue;
        }
        let text = std::str::from_utf8(&f.bytes).map_err(|_| format!("{} is not UTF-8", f.name))?;
        if f.name.ends_with(".mzML") {
            let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
            for node in doc
                .descendants()
                .filter(|n| n.has_tag_name("spectrum") || n.has_tag_name("chromatogram"))
            {
                let n: usize = node
                    .attribute("defaultArrayLength")
                    .and_then(|v| v.parse().ok())
                    .ok_or("a spectrum without a length")?;
                if node.has_tag_name("spectrum") {
                    counts.spectra += 1;
                } else {
                    counts.chromatograms += 1;
                }
                counts.points += n;
                for binary in node.descendants().filter(|b| b.has_tag_name("binary")) {
                    let bytes = base64(binary.text().unwrap_or(""))?;
                    let values: Vec<f64> = bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|&c| f64::from_le_bytes(c))
                        .collect();
                    if values.len() != n {
                        return Err(
                            "an mzML array's length differs from defaultArrayLength".to_owned()
                        );
                    }
                    arrays.push(Page::Binary(values));
                }
            }
        } else if f.name.ends_with(".jdx") {
            let (data_type, npoints, pages) = jcamp_pages(text)?;
            match data_type.as_str() {
                "NMR FID" | "nD NMR FID" => counts.fids += 1,
                _ => counts.spectra += 1,
            }
            if pages.iter().any(|p| p.len() != npoints) {
                return Err(format!("{}: a page's count differs from NPOINTS", f.name));
            }
            counts.points += match data_type.as_str() {
                "nD NMR FID" => pages.len() / 2 * npoints,
                "nD NMR SPECTRUM" => pages.len() * npoints,
                _ => npoints,
            };
            arrays.extend(pages.into_iter().map(Page::Text));
        } else {
            return Err(format!("{} is no open format the harness reads", f.name));
        }
    }
    Ok((counts, arrays))
}

/// A JCAMP-DX file's data type, its `##NPOINTS`, and each data page's y values as printed, each scaled back by
/// nothing: the writers print stored values. Every value must be a positional decimal, digits with an optional `-` and
/// `.`: no exponent, which some JCAMP-DX readers misread.
fn jcamp_pages(text: &str) -> Result<(String, usize, Vec<Vec<String>>), String> {
    let mut data_type = String::new();
    let mut npoints = None;
    let mut pages: Vec<Vec<String>> = Vec::new();
    let mut in_data = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("##") {
            let (label, value) = rest.split_once('=').ok_or("a label without '='")?;
            let value = value.trim();
            in_data = false;
            match label {
                "DATA TYPE" => data_type = value.to_owned(),
                "NPOINTS" => npoints = Some(value.parse::<usize>().map_err(|e| e.to_string())?),
                "XYDATA" | "DATA TABLE" => {
                    in_data = true;
                    pages.push(Vec::new());
                }
                _ => {}
            }
        } else if in_data {
            let page = pages.last_mut().ok_or("data before a data label")?;
            for item in line.split(' ').skip(1) {
                if !item
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'-' || b == b'.')
                {
                    return Err(format!(
                        "a data value that is not a positional decimal: {item}"
                    ));
                }
                page.push(item.to_owned());
            }
        } else {
            return Err("a line outside the data that is not a label".to_owned());
        }
    }
    Ok((data_type, npoints.ok_or("no NPOINTS")?, pages))
}

fn base64(text: &str) -> Result<Vec<u8>, String> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Ok(c - b'A'),
        b'a'..=b'z' => Ok(c - b'a' + 26),
        b'0'..=b'9' => Ok(c - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err("not base64".to_owned()),
    };
    let digits = text
        .bytes()
        .filter(|&c| c != b'=')
        .map(value)
        .collect::<Result<Vec<u8>, _>>()?;
    let mut out = Vec::new();
    for chunk in digits.chunks(4) {
        let n = chunk.iter().fold(0u32, |n, &d| n << 6 | u32::from(d)) << (6 * (4 - chunk.len()));
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    Ok(out)
}

/// Whether every byte of `r` lies in a field of one of `kinds`.
fn wholly_in<D: Document>(doc: &D, r: Region, kinds: &[FieldKind]) -> bool {
    let mut measured: Vec<Region> = doc
        .fields()
        .into_iter()
        .filter(|f| kinds.contains(&f.kind) && f.region.file == r.file)
        .map(|f| f.region)
        .collect();
    measured.sort();
    let mut at = r.offset;
    for m in measured {
        if m.offset <= at && at < m.end() {
            at = m.end();
        }
        if at >= r.end() {
            return true;
        }
    }
    false
}

/// The withheld data's counts. Fails when `ALLOWED_WITHHELD` repeats a name or gives one no reason, when withheld
/// data has a name `ALLOWED_WITHHELD` does not list, or when it names no region, or a region that is empty, outside
/// the files, or not wholly in [`FieldKind::Measured`] fields: the honesty check then proves the document holds what
/// it withholds, so a reader cannot balance its counts with data it never read.
pub fn withheld_counts<D: Document>(doc: &D, files: &Files) -> Result<Counts, String> {
    let mut allowed = BTreeMap::new();
    for a in D::ALLOWED_WITHHELD {
        if a.reason.trim().is_empty() || allowed.insert(a.name, a.reason).is_some() {
            return Err(format!(
                "ALLOWED_WITHHELD entry {:?} is repeated or has no reason",
                a.name
            ));
        }
    }
    let mut total = Counts::default();
    for w in doc.withheld() {
        if !allowed.contains_key(w.name) {
            return Err(format!(
                "withheld data {:?} is not named in ALLOWED_WITHHELD",
                w.name
            ));
        }
        if w.regions.is_empty() {
            return Err(format!("withheld data {:?} names no region", w.name));
        }
        for &r in &w.regions {
            let inside = files
                .get(r.file.0 as usize)
                .is_some_and(|(_, bytes)| r.end() <= bytes.len());
            if r.length == 0 || !inside || !wholly_in(doc, r, &[FieldKind::Measured]) {
                return Err(format!(
                    "withheld data {:?} at {r:?} is not wholly in measured fields of the files",
                    w.name
                ));
            }
        }
        total = total + w.counts;
    }
    Ok(total)
}
