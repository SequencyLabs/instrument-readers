//! What each format's reader measures in a file, and the check that a clean copy measures what the lab's file does.
//!
//! Every file a format parses names how it is checked (`Measure`, `registry::Parsed`), so a format cannot ship a
//! parsed file without one: a reader that measures it, compared between the lab's file and its clean copy, or none,
//! when the file holds only what a person or the software writes, such as a title or an audit trail. Each changed copy
//! is also checked against what the cleaner masked (`outside`): it differs from the file the cleaner read only by an X
//! inside a field the reader locates in that file, after its text is decoded and its embedded files unpacked.
//!
//! A reader's measure is what it reads as numbers, units, times and counts, so a mask written over any of them changes
//! it. It leaves out every text a person or the software types, such as a sample's, a method's, an instrument's or a
//! file's name, which the cleaner masks or renames.
use super::{
    Error, Format, MaskEncoding, PARSED, archive::unpack_as, as_utf8, compressed, format_of,
    is_mnova, place, read,
};
use crate::{
    andi, bruker, chromeleon, masshunter, mnova, omnic, openlab, shimadzu, thermo, types, uvtext,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

/// A file the lab gave whose reader cannot read it, though masking changed it, so no check can say what masking did.
pub const UNMEASURED: &str = "its reader cannot read a file of the lab's that masking changed";

/// How a parsed file is checked once masking changes it.
#[derive(Clone, Copy)]
pub enum Measure {
    /// A reader's measure of the file, given the artifact's files by their lowercase path, which may read the files
    /// beside it.
    Reads(Read),
    /// The file holds no measurement a reader gives: what the lab or its software writes, checked by `outside` alone.
    Unread,
}

pub type Read = fn(&Lookup<'_>, &str) -> Result<Measures, Error>;
pub type Lookup<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

/// A digest of what a reader measures.
pub struct Measures(Sha256);

impl Measures {
    fn new() -> Self {
        Self(Sha256::new())
    }

    fn put<T: Measured + ?Sized>(mut self, x: &T) -> Self {
        x.measure(&mut self);
        self
    }

    fn bytes(&mut self, b: &[u8]) {
        self.0.update((b.len() as u64).to_le_bytes());
        self.0.update(b);
    }

    fn finish(self) -> [u8; 32] {
        self.0.finalize().into()
    }
}

/// What a reader's result measures.
pub trait Measured {
    fn measure(&self, m: &mut Measures);
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl Measured for $t {
            fn measure(&self, m: &mut Measures) {
                m.0.update(self.to_le_bytes());
            }
        }
    )*};
}
numbers!(f64, f32, u8, u32, u64, i32, i64);

impl Measured for usize {
    fn measure(&self, m: &mut Measures) {
        (*self as u64).measure(m);
    }
}

impl Measured for bool {
    fn measure(&self, m: &mut Measures) {
        u8::from(*self).measure(m);
    }
}

impl Measured for str {
    fn measure(&self, m: &mut Measures) {
        m.bytes(self.as_bytes());
    }
}

impl Measured for String {
    fn measure(&self, m: &mut Measures) {
        self.as_str().measure(m);
    }
}

impl<T: Measured> Measured for Option<T> {
    fn measure(&self, m: &mut Measures) {
        match self {
            None => 0u8.measure(m),
            Some(x) => {
                1u8.measure(m);
                x.measure(m);
            }
        }
    }
}

impl<T: Measured> Measured for [T] {
    fn measure(&self, m: &mut Measures) {
        self.len().measure(m);
        for x in self {
            x.measure(m);
        }
    }
}

impl<T: Measured> Measured for Vec<T> {
    fn measure(&self, m: &mut Measures) {
        self.as_slice().measure(m);
    }
}

impl<A: Measured, B: Measured> Measured for (A, B) {
    fn measure(&self, m: &mut Measures) {
        self.0.measure(m);
        self.1.measure(m);
    }
}

/// Bytes a reader gives as they are, such as an image's codestream.
struct Bytes<'a>(&'a [u8]);

impl Measured for Bytes<'_> {
    fn measure(&self, m: &mut Measures) {
        m.bytes(self.0);
    }
}

impl Measured for types::Trace {
    fn measure(&self, m: &mut Measures) {
        (&self.label, &self.x_unit, &self.y_unit).measure(m);
        self.points.measure(m);
    }
}

impl<A: Measured + ?Sized, B: Measured + ?Sized, C: Measured + ?Sized> Measured for (&A, &B, &C) {
    fn measure(&self, m: &mut Measures) {
        self.0.measure(m);
        self.1.measure(m);
        self.2.measure(m);
    }
}

impl Measured for types::Peak {
    fn measure(&self, m: &mut Measures) {
        (&self.rt_min, &self.area, &self.area_pct).measure(m);
        self.height.measure(m);
    }
}

impl Measured for () {
    fn measure(&self, _: &mut Measures) {}
}

/// An instrument's reading: its time, peaks and traces.
impl Measured for types::InstrumentReading {
    fn measure(&self, m: &mut Measures) {
        (&self.acquired_at, &self.peaks, &self.traces).measure(m);
    }
}

/// A netCDF chromatogram: its times, unit, timing, peaks and traces.
impl Measured for andi::AndiDataset {
    fn measure(&self, m: &mut Measures) {
        (
            &self.injection_date_time_stamp,
            &self.acquired_at,
            &self.detector_unit,
        )
            .measure(m);
        (
            &self.delay_time_s,
            &self.run_time_length_s,
            &self.sampling_interval_s,
        )
            .measure(m);
        self.traces.measure(m);
        for p in &self.peaks {
            (&p.rt_min, &p.area, &p.area_pct).measure(m);
            (&p.height, &p.width_min, &p.start_time_min).measure(m);
            p.end_time_min.measure(m);
        }
    }
}

/// A fully parsed Thermo run or sequence: its numeric injection fields, scan counts, times, mass
/// ranges, and per-scan retention times and TICs (excluding all masked strings).
impl Measured for thermo::ParsedThermo {
    fn measure(&self, m: &mut Measures) {
        self.version.measure(m);
        self.rows.len().measure(m);
        for r in &self.rows {
            (
                &r.injection.unknown1,
                &r.injection.row_number,
                &r.injection.unknown2,
            )
                .measure(m);
            (
                &r.injection.injection_volume,
                &r.injection.sample_weight,
                &r.injection.sample_volume,
            )
                .measure(m);
            (
                &r.injection.istd_amount,
                &r.injection.dilution_factor,
                &r.mid_u32,
            )
                .measure(m);
        }
        self.controllers.len().measure(m);
        for c in &self.controllers {
            (&c.kind, &c.number, &c.scan_count).measure(m);
            (&c.minutes, &c.low_mz, &c.high_mz).measure(m);
            c.max_ion_current.measure(m);
            for &(rt, tic, _, plen) in &c.scans {
                (&rt, &tic, &plen).measure(m);
            }
        }
    }
}

impl Measured for &str {
    fn measure(&self, m: &mut Measures) {
        (**self).measure(m);
    }
}

/// A Chromeleon export: how many sequences and injections it has, and each injection's time and number of files. The
/// cleaner masks every name it gives, a channel's and a technique's among them.
impl Measured for chromeleon::ChromeleonHeader {
    fn measure(&self, m: &mut Measures) {
        (&self.sequences.len(), &self.injections.len(), &()).measure(m);
        for i in &self.injections {
            (&i.acquired_at, &i.files.len(), &()).measure(m);
        }
    }
}

/// An infrared spectrum: its points, unit and time.
impl Measured for omnic::OmnicSpectrum {
    fn measure(&self, m: &mut Measures) {
        (&self.wavenumbers, &self.intensities, &self.y_unit).measure(m);
        self.acquired_epoch_secs.measure(m);
    }
}

impl Measured for uvtext::UvTextTable {
    fn measure(&self, m: &mut Measures) {
        (&self.wavelengths, &self.scans, &()).measure(m);
    }
}

/// A spectrum's image in a MestReNova document, with its axis.
impl Measured for mnova::MnovaJ2kFrame {
    fn measure(&self, m: &mut Measures) {
        (&self.at, &self.position, &self.nucleus).measure(m);
        (&self.low_hz, &self.mhz, &self.width_hz).measure(m);
        (&self.low_val, &self.high_val, &self.depth).measure(m);
        Bytes(&self.codestream).measure(m);
    }
}

/// A MassHunter run: its time, polarity and scans.
impl Measured for masshunter::MassHunterRun {
    fn measure(&self, m: &mut Measures) {
        (&self.acquired, &self.polarity, &self.scans).measure(m);
    }
}

/// An OpenLab result set's injections: each one's time and volume.
impl Measured for openlab::AcamlResultSet {
    fn measure(&self, m: &mut Measures) {
        self.injections.len().measure(m);
        for i in &self.injections {
            (&i.acquired_utc, &i.injection_volume_ul, &()).measure(m);
        }
    }
}

fn file<'a>(files: &Lookup<'a>, path: &str) -> Result<&'a [u8], Error> {
    files(path).ok_or_else(|| Error::MissingMember(path.to_owned()))
}

fn one<T: Measured>(x: Result<T, crate::InstrumentError>) -> Result<Measures, Error> {
    Ok(Measures::new().put(&x?))
}

pub(super) fn andi_cdf(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(andi::parse_cdf(file(files, path)?))
}

pub(super) fn shimadzu_lcd(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(shimadzu::read_lcd(file(files, path)?))
}

pub(super) fn thermo_raw(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    let parsed = thermo::parse_raw_document(data)?;
    let mut m = Measures::new().put(&parsed);
    for c in &parsed.controllers {
        for &(_, _, pstart, plen) in &c.scans {
            if let Some(slice) = data.get(pstart..pstart + plen) {
                m.bytes(slice);
            }
        }
    }
    Ok(m)
}

pub(super) fn thermo_sld(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(thermo::parse_sld_document(file(files, path)?))
}

pub(super) fn chromeleon_header(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(chromeleon::read_header(file(files, path)?))
}

/// A Chromeleon run's signal, or a Thermo run a Chromeleon export holds.
pub(super) fn chromeleon_raw(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    if data.starts_with(thermo::MAGIC) {
        return thermo_raw(files, path);
    }
    one(chromeleon::decode_signal(data))
}

pub(super) fn omnic_spa(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(omnic::parse_spa(file(files, path)?))
}

pub(super) fn uv_text(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(uvtext::parse_uvtext(file(files, path)?))
}

/// Every byte of a UV quantitation file but its operators and sample names (`spe::measured`).
pub(super) fn uv_spe(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    Ok(Measures::new().put(&Bytes(&super::spe::measured(file(files, path)?)?)))
}

pub(super) fn openlab_acaml(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(openlab::parse_acaml(file(files, path)?))
}

pub(super) fn openlab_rx(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(openlab::parse_rx_peaks(file(files, path)?))
}

pub(super) fn openlab_dx(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(openlab::read_dx(file(files, path)?))
}

/// A Waters run's header: when it was acquired.
pub(super) fn waters_header(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    one(crate::waters::read_header(file(files, path)?))
}

/// A MassHunter run, as its reader reads it from the five files of its acquisition folder: its time, polarity and
/// scans, which its `Contents.xml`, `MSTS.xml` and `AcqMethod.xml` give. Its `sample_info.xml` and `Devices.xml` hold
/// only what a person or the software types.
pub(super) fn masshunter_run(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let folder = path.rsplit_once('/').map_or("", |(f, _)| f);
    let get = |n: &str| files(&format!("{folder}/{n}"));
    one(masshunter::read_run(
        get("sample_info.xml"),
        get("contents.xml"),
        get("devices.xml"),
        get("msts.xml"),
        get("acqmethod.xml"),
    ))
}

/// Every numeric primitive and numeric array of a MassHunter qualitative result (`QualResult.bin`),
/// together with its string count, parsed through `masshunter::parse_qual_result`.
pub(super) fn masshunter_qual(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    let parsed = masshunter::parse_qual_result(data)?;
    let string_count = parsed
        .spans
        .iter()
        .filter(|s| matches!(s.kind, masshunter::FieldKind::String(..)))
        .count();
    let mut m = Measures::new().put(&string_count);
    for s in parsed.spans {
        if matches!(
            s.kind,
            masshunter::FieldKind::Number | masshunter::FieldKind::NumericArray
        ) {
            m.bytes(&data[s.start..s.end]);
        }
    }
    Ok(m)
}

/// Every non-masked byte of a MassHunter `*.stg` method file (`masshunter::stg::measured_bytes`).
pub(super) fn masshunter_stg(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    Ok(
        Measures::new().put(&Bytes(&masshunter::stg::measured_bytes(file(
            files, path,
        )?)?)),
    )
}

/// Every non-masked byte of a MassHunter `*.cd` chromatogram directory (`masshunter::cd::measured_bytes`).
pub(super) fn masshunter_cd(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    Ok(Measures::new().put(&Bytes(&masshunter::cd::measured_bytes(file(files, path)?)?)))
}

/// The parameters of a Bruker acquisition or processing file, each `##` entry but those that name a person or a
/// dataset's path, which the cleaner masks.
fn jcamp(data: &[u8]) -> Measures {
    let params = bruker::parse_jcamp(&String::from_utf8_lossy(data));
    let kept = |k: &String| {
        !super::pattern!(
            regex::Regex,
            r"(?i)^\$?(title|owner|user\w*|datpath\d*|du\d*|name\d*|multdisp\d*|ti|sampleid|compound|mol|nmr|rack_id|impurities|custom_impurities|shape_user_def|details|chemstr|fq\d+list|spnam|subnam|gpnam|cpdprg|wavemaker|suppfreq_file|masrlst|location|custregisterno|serviceno|curplot|curexp|curprin|autopos|orderno|uuid|datetimecreated|exp|description|probedescription|probhd|instrum|solvent|pulprog|layout|aunm|aunmp|vclist|vdlist|valist|vplist|vtlist|nuslist|pynm|pynmp|sreglst|xlist|zgoptns|grdprog|dfilt|phlist|bacsopt|funcmod|tube_type|panel_col|panel_row|shape_expand|shape_parameter|tcubeseqdevice|fcubeseqdevice|gcubeseqdevice|funcmodfrange|shl_expand|shl_gco|shl_man|shl_offs|shl_sf|epumacaddress|consolepnsn|cryoproaccpnsn|magncoilpnsn|magndewarpnsn|shimsysmatid|shimsysangle|shimsysoffset|.*(?:eth\d*|port|fw|pn|sn|partno|serno))$"
        )
        .is_match(k)
    };
    let scalars: BTreeMap<_, _> = params.scalars.iter().filter(|(k, _)| kept(k)).collect();
    let arrays: BTreeMap<_, _> = params.arrays.iter().filter(|(k, _)| kept(k)).collect();
    let mut m = Measures::new().put(&params.timestamp);
    for (k, v) in scalars {
        (k.as_str(), v.as_str()).measure(&mut m);
    }
    for (k, v) in arrays {
        k.measure(&mut m);
        v.measure(&mut m);
    }
    m
}

/// A Bruker acquisition file (`acqus`), which its reader refuses when it is not one.
pub(super) fn bruker_acqus(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    bruker::parse_acqus_bytes(data)?;
    Ok(jcamp(data))
}

/// A Bruker processing file (`procs`), which its reader refuses when it is not one.
pub(super) fn bruker_procs(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    bruker::parse_procs_bytes(data)?;
    Ok(jcamp(data))
}

/// A MestReNova document: each spectrum's image and axis, the bytes of each FID and processed trace it holds, and
/// each Bruker parameter file it embeds.
pub(super) fn mnova_document(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    let mut m = Measures::new().put(&mnova::parse_j2k_frames(data));
    for (a, b) in mnova::parse_measurements(data) {
        m.bytes(&data[a..b]);
    }
    for e in mnova::parse_embedded(data)? {
        if super::pattern!(regex::Regex, BRUKER_PARAMETERS).is_match(&e.name.to_lowercase()) {
            e.name.measure(&mut m);
            m.bytes(&jcamp(&e.text).finish());
        }
    }
    Ok(m)
}

/// The names of Bruker's acquisition and processing files: `acqus`, `acqu2s`, `procs`, `proc2s` and the like.
pub(super) const BRUKER_ACQUS: &str = r"(^|/)(acqus?|acqu\d+s?)$";
pub(super) const BRUKER_PROCS: &str = r"(^|/)(procs?|proc\d+s?)$";
const BRUKER_PARAMETERS: &str = r"^(acqus?|acqu\d+s?|procs?|proc\d+s?)$";

/// A file of an artifact the cleaner masked: where the lab's file sits and what it holds, where the cleaner read it
/// (its own name, `own_names`) and what it read, with each name it gives another file rewritten, and the clean copy,
/// if masking changed it, with each text field the cleaner translated in it (`Translated`).
pub struct Shipped<'a> {
    pub lab_path: &'a str,
    pub lab: &'a [u8],
    pub path: &'a str,
    pub input: &'a [u8],
    pub copy: Option<&'a [u8]>,
    pub translated: Vec<Translated<'a>>,
}

/// A text field the cleaner wrote in English (sequency_engine.masking): at byte `at` of the masked copy, the bytes
/// `was`, which the clean copy gives as `english`.
pub struct Translated<'a> {
    pub at: usize,
    pub was: &'a [u8],
    pub english: &'a [u8],
}

/// A translation that is not the English of a text field its reader locates, in place of the field's text, or that
/// holds a line break or a tab, which would end its field.
pub const MISTRANSLATED: &str = "a translation sits outside every text field its reader locates";

/// The digest of what the reader of `files`' format measures in the file at `path`, as `changed` compares a lab's
/// file with its copy: None when the format measures no file at `path`.
///
/// # Errors
///
/// No format reads `files`, or the reader refuses the file.
pub fn measured(files: &[(&str, &[u8])], path: &str) -> Result<Option<[u8; 32]>, Error> {
    let format = format_of(&files.iter().map(|&(p, d)| (p, Some(d))).collect::<Vec<_>>())
        .ok_or(Error::Refused(super::NO_READER))?;
    let held: HashMap<String, &[u8]> = files.iter().map(|&(p, d)| (p.to_lowercase(), d)).collect();
    let lookup = |p: &str| held.get(p).copied();
    let lower = path.to_lowercase();
    match format.measure(&lower) {
        Some(Measure::Reads(measure)) => Ok(Some(measure(&lookup, &lower)?.finish())),
        Some(Measure::Unread) | None => Ok(None),
    }
}

/// The lab paths of `files` whose clean copy measures other than the lab's file (`Measure::Reads`), or that its reader
/// cannot read though it reads the lab's file, or that differs from what the cleaner read other than by an X inside a
/// field its reader locates (`outside`). Refuses with `UNMEASURED` when a reader cannot read a lab's file that
/// masking changed, so the artifact is held, never shipped unchecked.
pub fn changed(files: &[Shipped<'_>]) -> Result<Vec<String>, Error> {
    let format = format_of(
        &files
            .iter()
            .map(|f| (f.lab_path, Some(f.lab)))
            .collect::<Vec<_>>(),
    )
    .ok_or(Error::Refused(super::NO_READER))?;
    let lab: HashMap<String, &[u8]> = files
        .iter()
        .map(|f| (f.lab_path.to_lowercase(), f.lab))
        .collect();
    let clean: HashMap<String, &[u8]> = files
        .iter()
        .map(|f| (f.lab_path.to_lowercase(), f.copy.unwrap_or(f.lab)))
        .collect();
    let lab_files = |p: &str| lab.get(p).copied();
    let clean_files = |p: &str| clean.get(p).copied();
    let mut out = Vec::new();
    for f in files {
        let Some(copy) = f.copy else {
            continue;
        };
        let lower = f.lab_path.to_lowercase();
        let masked = untranslated(format, f.path, f.input, copy, &f.translated)?;
        let differs = !outside(format, f.path, f.input, masked.as_deref().unwrap_or(copy))?
            || match format.measure(&lower) {
                Some(Measure::Reads(measure)) => {
                    let before = measure(&lab_files, &lower)
                        .map_err(|_| Error::Refused(UNMEASURED))?
                        .finish();
                    measure(&clean_files, &lower).map_or(true, |m| m.finish() != before)
                }
                Some(Measure::Unread) | None => false,
            };
        if differs {
            out.push(f.lab_path.to_owned());
        }
    }
    Ok(out)
}

/// The masked copy a clean `copy` was translated from: each of `translated` written back as it `was`, once each is
/// found to be the whole of, or part of, a text field the reader locates in `input`, decoded as the cleaner reads it
/// (`written::texts`), and the copy to give its English there. None when the cleaner translated nothing.
fn untranslated(
    format: &Format,
    path: &str,
    input: &[u8],
    copy: &[u8],
    translated: &[Translated<'_>],
) -> Result<Option<Vec<u8>>, Error> {
    if translated.is_empty() {
        return Ok(None);
    }
    let decoded = match format.kind(&path.to_lowercase()) {
        Some(PARSED) if place(path).0 == path => as_utf8(format, path, input)?,
        _ => None,
    };
    let input = decoded.as_ref().map_or(input, |d| d.utf8.as_slice());
    let fields = super::texts(format.name, path, input)?;
    let mut out = Vec::with_capacity(copy.len());
    let (mut from, mut was_end) = (0, 0);
    for t in translated {
        let end =
            t.at.checked_add(t.was.len())
                .ok_or(Error::Refused(MISTRANSLATED))?;
        if t.at < was_end
            || !fields.iter().any(|&(a, b, _)| a <= t.at && end <= b)
            || t.english.iter().any(|b| b"\r\n\t\0".contains(b))
        {
            return Err(Error::Refused(MISTRANSLATED));
        }
        let english_at = from + (t.at - was_end);
        if copy.get(english_at..english_at + t.english.len()) != Some(t.english) {
            return Err(Error::Refused(MISTRANSLATED));
        }
        out.extend_from_slice(&copy[from..english_at]);
        out.extend_from_slice(t.was);
        from = english_at + t.english.len();
        was_end = end;
    }
    out.extend_from_slice(&copy[from..]);
    let name = path.to_lowercase();
    if format.name == "openlab"
        && name.ends_with(".rdl")
        && crate::openlab::report::code(&name, &out)? != crate::openlab::report::code(&name, copy)?
    {
        return Err(Error::Refused(crate::openlab::report::UNRESOLVED));
    }
    Ok(Some(out))
}

/// Whether `copy`, the clean copy of the file at `path` the cleaner read as `input`, differs from it only by an X
/// inside a field the reader locates in it, once its text is decoded in the encoding its format declares, and each
/// file it embeds, in a MestReNova document or a zip, does too. A zip's own bytes are its members' slots and
/// checksums, which the cleaner rewrites, so its members alone are compared; a document's are compared outside the
/// streams it compresses. A checksum the cleaner rewrites, of a zip member (`.chk`) or of each file an OpenLab result
/// names (`.mfx`), may change too.
fn outside(format: &Format, path: &str, input: &[u8], copy: &[u8]) -> Result<bool, Error> {
    let decoded = match format.kind(&path.to_lowercase()) {
        Some(PARSED) if place(path).0 == path => as_utf8(format, path, input)?,
        _ => None,
    };
    let input = decoded.as_ref().map_or(input, |d| d.utf8.as_slice());
    let zip = format
        .zipped()
        .filter(|z| input.starts_with(b"PK") && z.is_match(&path.to_lowercase()));
    if zip.is_some() || is_mnova(path, input) {
        let before = unpack_as(&[(path, input)], zip)?;
        let after: HashMap<_, _> = unpack_as(&[(path, copy)], zip)?.into_iter().collect();
        if before.len() != after.len() {
            return Ok(false);
        }
        let named: HashMap<_, _> = after.iter().map(|(p, b)| (member_name(p), b)).collect();
        for (p, b) in &before {
            let Some(a) = after.get(p) else {
                return Ok(false);
            };
            let checksum = member_name(p)
                .strip_suffix(".chk")
                .and_then(|sibling| named.get(sibling));
            if !checksum.is_some_and(|s| sha1::Sha1::digest(s).as_slice() == a.as_slice())
                && !outside(format, p, b, a)?
            {
                return Ok(false);
            }
        }
        if zip.is_some() {
            return Ok(true);
        }
    }
    if input.len() != copy.len() {
        return Ok(false);
    }
    let fields = read(format.name, path, input)?;
    let mut encoded_spans: Vec<(usize, usize, MaskEncoding)> = fields
        .iter()
        .flat_map(|v| {
            v.starts(input)
                .into_iter()
                .map(|at| (at, at + v.value.len(), v.encoding))
        })
        .collect();
    encoded_spans.sort_unstable_by_key(|&(a, b, _)| (a, b));
    let mut frames = compressed(path, input)?;
    if path.to_lowercase().ends_with(".mfx") {
        frames.extend(
            super::pattern!(regex::bytes::Regex, super::patterns::MFX_FILE)
                .captures_iter(input)
                .filter_map(|c| c.get(4))
                .map(|h| (h.start(), h.end())),
        );
    }
    let frames = merged(frames);
    let (mut f, mut s) = (0, 0);
    for (i, (&a, &b)) in input.iter().zip(copy).enumerate() {
        if a == b {
            continue;
        }
        while f < encoded_spans.len() && encoded_spans[f].1 <= i {
            f += 1;
        }
        while s < frames.len() && frames[s].1 <= i {
            s += 1;
        }
        let masked = encoded_spans[f..]
            .iter()
            .take_while(|&&(start, _, _)| start <= i)
            .any(|&(start, end, enc)| i < end && is_masked_byte_at(b, i - start, enc));
        let recompressed = frames.get(s).is_some_and(|&(start, _)| start <= i);
        if !(masked || recompressed) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `byte`, `rel` bytes into a field in `encoding`, is part of a mask as the cleaner writes it (`clean::mask`).
fn is_masked_byte_at(byte: u8, rel: usize, encoding: MaskEncoding) -> bool {
    match encoding {
        MaskEncoding::Zero => byte == 0,
        _ => byte == encoding.x().map_or(b'X', |x| x[rel % 2]),
    }
}

/// `spans` sorted and joined where they overlap or touch, so each byte is in one at most.
fn merged(mut spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    spans.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (a, b) in spans {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The name of a file an archive holds, after its key's `!<offset>/` (`unpack`).
fn member_name(key: &str) -> &str {
    key.rsplit_once('!')
        .and_then(|(_, m)| m.split_once('/'))
        .map_or(key, |(_, name)| name)
}
