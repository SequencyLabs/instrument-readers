use super::{
    Encoding, Error, Format, Refusal,
    archive::{is_mnova, unpack_as},
    compressed, read, reader,
};
use crate::{
    andi, bruker, chromeleon, masshunter, mnova, omnic, openlab, shimadzu, thermo, types, uvspe,
    uvtext,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
#[derive(Clone, Copy)]
pub(super) enum Measure {
    Reads(Read),
    Unread,
}

pub(super) type Read = fn(&Lookup<'_>, &str) -> Result<Measures, Error>;
pub(super) type Lookup<'a> = dyn Fn(&str) -> Option<&'a [u8]> + 'a;

pub(super) struct Measures(Sha256);

impl Measures {
    fn new() -> Self {
        Self(Sha256::new())
    }

    fn put<T: Measured + ?Sized>(mut self, x: &T) -> Self {
        x.measure(&mut self);
        self
    }

    fn all(&mut self, xs: &[&dyn Measured]) {
        for x in xs {
            x.measure(self);
        }
    }

    fn bytes(&mut self, b: &[u8]) {
        self.0.update((b.len() as u64).to_le_bytes());
        self.0.update(b);
    }

    fn finish(self) -> [u8; 32] {
        self.0.finalize().into()
    }
}

trait Measured {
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

struct Bytes<'a>(&'a [u8]);

impl Measured for Bytes<'_> {
    fn measure(&self, m: &mut Measures) {
        m.bytes(self.0);
    }
}

impl Measured for types::Trace {
    fn measure(&self, m: &mut Measures) {
        m.all(&[&self.label, &self.x_unit, &self.y_unit, &self.points]);
    }
}

impl Measured for types::Peak {
    fn measure(&self, m: &mut Measures) {
        m.all(&[&self.rt_min, &self.area, &self.area_pct, &self.height]);
    }
}

impl Measured for types::InstrumentReading {
    fn measure(&self, m: &mut Measures) {
        m.all(&[&self.acquired_at, &self.peaks, &self.traces]);
    }
}

impl Measured for andi::AndiDataset {
    fn measure(&self, m: &mut Measures) {
        m.all(&[
            &self.injection_date_time_stamp,
            &self.acquired_at,
            &self.detector_unit,
            &self.delay_time_s,
            &self.run_time_length_s,
            &self.sampling_interval_s,
            &self.traces,
        ]);
        for p in &self.peaks {
            m.all(&[
                &p.rt_min,
                &p.area,
                &p.area_pct,
                &p.height,
                &p.width_min,
                &p.start_time_min,
                &p.end_time_min,
            ]);
        }
    }
}

impl Measured for thermo::ParsedThermo {
    fn measure(&self, m: &mut Measures) {
        m.all(&[&self.header().version, &self.rows().len()]);
        for r in self.rows() {
            let i = &r.injection;
            m.all(&[
                &0u32,
                &i.row_number,
                &0u32,
                &i.injection_volume,
                &i.sample_weight,
                &i.sample_volume,
                &i.istd_amount,
                &i.dilution_factor,
                &0u32,
            ]);
        }
        self.controllers().len().measure(m);
        for c in self.controllers() {
            m.all(&[
                &c.kind().wire(),
                &c.number,
                &c.scan_count(),
                &c.minutes,
                &c.low_mz,
                &c.high_mz,
                &c.max_ion_current,
            ]);
            for s in c.ms.iter().flat_map(|ms| &ms.scans) {
                m.all(&[&s.start_time_min, &s.total_ion_current, &(8 * s.mz.len())]);
            }
        }
    }
}

impl Measured for &str {
    fn measure(&self, m: &mut Measures) {
        (**self).measure(m);
    }
}

struct ChromeleonHeader(types::InstrumentReading);

impl Measured for ChromeleonHeader {
    fn measure(&self, m: &mut Measures) {
        let injections = || self.0.runs.iter().flat_map(|s| &s.runs);
        m.all(&[&self.0.runs.len(), &injections().count()]);
        for i in injections() {
            m.all(&[&i.acquired_at, &i.files.len()]);
        }
    }
}

impl Measured for omnic::OmnicSpectrum {
    fn measure(&self, m: &mut Measures) {
        m.all(&[
            &self.wavenumbers,
            &self.intensities,
            &self.y_unit,
            &self.acquired_epoch_secs,
        ]);
    }
}

impl Measured for uvtext::UvTextTable {
    fn measure(&self, m: &mut Measures) {
        m.all(&[&self.wavelengths, &self.scans]);
    }
}

impl Measured for mnova::Jpeg2000Frame {
    fn measure(&self, m: &mut Measures) {
        m.all(&[
            &self.at,
            &self.position,
            &self.nucleus,
            &self.low_hz,
            &self.mhz,
            &self.width_hz,
            &self.low_val,
            &self.high_val,
            &self.depth,
            &Bytes(&self.codestream),
        ]);
    }
}

impl Measured for masshunter::MassHunterRun {
    fn measure(&self, m: &mut Measures) {
        m.all(&[
            &self.acquired,
            &self.polarity.map(crate::Polarity::as_str),
            &self.scans,
        ]);
    }
}

impl Measured for openlab::AcamlResultSet {
    fn measure(&self, m: &mut Measures) {
        self.injections.len().measure(m);
        for i in &self.injections {
            m.all(&[&i.acquired_utc, &i.injection_volume_ul]);
        }
    }
}

fn file<'a>(files: &Lookup<'a>, path: &str) -> Result<&'a [u8], Error> {
    files(path).ok_or_else(|| Error::MissingMember(path.to_owned()))
}

fn one<T: Measured>(x: Result<T, crate::Error>) -> Result<Measures, Error> {
    Ok(Measures::new().put(&x?))
}

macro_rules! reads {
    ($($name:ident: $parse:expr;)*) => {$(
        pub(super) fn $name(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
            one($parse(file(files, path)?))
        }
    )*};
}

reads! {
    andi_cdf: andi::parse_cdf;
    shimadzu_lcd: shimadzu::read_lcd_strict;
    thermo_sld: |d| thermo::parse_sld_document(d).map(|sld| thermo::ParsedThermo::Sld(Box::new(sld)));
    chromeleon_header: |d| chromeleon::read_header(d, &[]).map(ChromeleonHeader);
    omnic_spa: omnic::parse_spa;
    uv_text: uvtext::parse_table;
    openlab_acaml: openlab::parse_acaml;
    openlab_rx: openlab::parse_rx_peaks;
    openlab_dx: openlab::read_dx;
    waters_header: crate::waters::read_header;
}

pub(super) fn thermo_raw(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    let parsed = thermo::ParsedThermo::Raw(Box::new(thermo::parse_raw_document(data)?));
    let mut m = Measures::new().put(&parsed);
    for s in parsed
        .controllers()
        .iter()
        .flat_map(|c| c.ms.iter().flat_map(|ms| &ms.scans))
    {
        if let Some(slice) = data.get(s.peaks_at..s.peaks_at + 8 * s.mz.len()) {
            m.bytes(slice);
        }
    }
    Ok(m)
}

pub(super) fn chromeleon_raw(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    if data.starts_with(thermo::MAGIC) {
        return thermo_raw(files, path);
    }
    one(chromeleon::decode_signal(data))
}

pub(super) fn uv_spe(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    let doc = uvspe::parse_document(data)?;
    let mut kept = data.to_vec();
    for f in uvspe::select_fields_to_mask(&doc) {
        kept[f.start..f.end].fill(0);
    }
    Ok(Measures::new().put(&Bytes(&kept)))
}

pub(super) fn waters_extern(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let mut m = Measures::new();
    for (n, f) in crate::waters::read_extern(file(files, path)?)? {
        (n as usize).measure(&mut m);
        f.polarity.map(crate::Polarity::as_str).measure(&mut m);
        f.params.measure(&mut m);
    }
    Ok(m)
}

pub(super) fn masshunter_run(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let folder = path.rsplit_once('/').map_or("", |(f, _)| f);
    let get = |n: &str| files(&format!("{folder}/{n}"));
    one(masshunter::parse_run(
        get("sample_info.xml"),
        get("contents.xml"),
        get("devices.xml"),
        get("msts.xml"),
        get("acqmethod.xml"),
    ))
}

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

pub(super) fn masshunter_stg(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    Ok(Measures::new().put(&Bytes(file(files, path)?)))
}

pub(super) fn masshunter_cd(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    Ok(Measures::new().put(&Bytes(file(files, path)?)))
}

fn jcamp(path: &str, data: &[u8]) -> Result<Measures, Error> {
    let parsed = bruker::parse_file(path, data)?;
    let mut m = Measures::new();
    let mut at = 0;
    for s in parsed.strings().filter(|s| s.role.is_personal()) {
        m.bytes(&data[at..s.start]);
        at = s.end;
    }
    m.bytes(&data[at..]);
    Ok(m)
}

pub(super) fn bruker_parameters(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    jcamp(path, file(files, path)?)
}

pub(super) fn mnova_document(files: &Lookup<'_>, path: &str) -> Result<Measures, Error> {
    let data = file(files, path)?;
    let streams = mnova::Streams::scan(data);
    let mut m = Measures::new().put(&streams.j2k_frames());
    for (a, b) in mnova::parse_measurements(data) {
        m.bytes(&data[a..b]);
    }
    for e in streams.embedded()? {
        if crate::pattern!(regex::Regex, r"^(acqu|proc)\d*s?$").is_match(&e.name.to_lowercase()) {
            e.name.measure(&mut m);
            m.bytes(&jcamp(&e.name, &e.text)?.finish());
        }
    }
    Ok(m)
}

/// A file and its masked copy.
pub struct Shipped<'a> {
    /// Path of the file.
    pub path: &'a str,
    /// Bytes of the original file.
    pub lab: &'a [u8],
    /// Bytes of the masked copy. `None` when the copy is the original.
    pub copy: Option<&'a [u8]>,
}

/// Returns the SHA-256 of the readings of the file at `path`.
///
/// It returns `None` when no reader measures that file.
///
/// # Errors
///
/// Returns [`Error`] when no reader knows `files` or the reader fails.
pub fn measured(files: &[(&str, &[u8])], path: &str) -> Result<Option<[u8; 32]>, Error> {
    let format = reader(files)?;
    let held: HashMap<String, &[u8]> = files.iter().map(|&(p, d)| (p.to_lowercase(), d)).collect();
    let lookup = |p: &str| held.get(p).copied();
    let lower = path.to_lowercase();
    match format.measure(&lower) {
        Some(Measure::Reads(measure)) => Ok(Some(measure(&lookup, &lower)?.finish())),
        Some(Measure::Unread) | None => Ok(None),
    }
}

/// Returns the paths whose readings differ between the original and the copy.
///
/// # Errors
///
/// Returns [`Error`] when no reader knows the files or the reader fails.
pub fn changed(files: &[Shipped<'_>]) -> Result<Vec<String>, Error> {
    let format = reader(&files.iter().map(|f| (f.path, f.lab)).collect::<Vec<_>>())?;
    let lab: HashMap<String, &[u8]> = files
        .iter()
        .map(|f| (f.path.to_lowercase(), f.lab))
        .collect();
    let clean: HashMap<String, &[u8]> = files
        .iter()
        .map(|f| (f.path.to_lowercase(), f.copy.unwrap_or(f.lab)))
        .collect();
    let lab_files = |p: &str| lab.get(p).copied();
    let clean_files = |p: &str| clean.get(p).copied();
    let mut out = Vec::new();
    for f in files {
        let Some(copy) = f.copy else {
            continue;
        };
        let lower = f.path.to_lowercase();
        let differs = !outside(format, f.path, f.lab, copy)?
            || match format.measure(&lower) {
                Some(Measure::Reads(measure)) => {
                    let before = measure(&lab_files, &lower)
                        .map_err(|_| Refusal::Unmeasured)?
                        .finish();
                    measure(&clean_files, &lower).map_or(true, |m| m.finish() != before)
                }
                Some(Measure::Unread) | None => false,
            };
        if differs {
            out.push(f.path.to_owned());
        }
    }
    Ok(out)
}

fn outside(format: Format, path: &str, input: &[u8], copy: &[u8]) -> Result<bool, Error> {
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
    let fields = read(format, path, input)?;
    let mut encoded_spans: Vec<(usize, usize, Encoding)> = fields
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
            crate::pattern!(regex::bytes::Regex, super::patterns::MFX_FILE)
                .captures_iter(input)
                .filter_map(|c| c.get(4))
                .map(|h| (h.start(), h.end())),
        );
    }
    if super::clean::is_audit(path)
        && let Some(hash) = crate::bruker::audit_hash(input)
    {
        frames.push((hash.digest.start, hash.digest.end));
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

fn is_masked_byte_at(byte: u8, rel: usize, encoding: Encoding) -> bool {
    byte == super::mask_unit(encoding).map_or(b'X', |x| x[rel % 2])
}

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

fn member_name(key: &str) -> &str {
    key.rsplit_once('!')
        .and_then(|(_, m)| m.split_once('/'))
        .map_or(key, |(_, name)| name)
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;
    use uvspe::{HEADER_LEN as HEADER, RECORD_LEN as RECORD, SLOT_LEN as SLOT};

    const OPERATOR: usize = 337;

    fn slot(text: &[u8]) -> Vec<u8> {
        let mut s = vec![text.len() as u8];
        s.extend(text);
        s.resize(SLOT, 0);
        s
    }

    fn spe(operator: &[u8], samples: &[&[u8]]) -> Vec<u8> {
        let mut d = [
            slot(b"2025-06-18"),
            slot(b"0"),
            slot(b"0"),
            slot(b"10"),
            slot(b"2640"),
            slot(b"ug/l"),
        ]
        .concat();
        d.resize(OPERATOR - 1, 0);
        d.extend(slot(operator));
        d.resize(HEADER, 0);
        for (i, s) in samples.iter().enumerate() {
            let at = d.len();
            d.extend(slot(format!("{}", i + 1).as_bytes()));
            d.extend(slot(s));
            d.extend(slot(b"0.4309"));
            d.extend(slot(b"264.0"));
            d.resize(at + OPERATOR, 0);
            d.extend(operator);
            d.resize(at + RECORD, 0);
        }
        d
    }

    fn operators(data: &[u8]) -> Result<Vec<Range<usize>>, Error> {
        Ok(read(Format::Uv, "q.spe", data)?
            .iter()
            .filter_map(|v| v.at.map(|at| at..at + v.value.len()))
            .collect())
    }

    fn measure(data: &[u8]) -> Option<[u8; 32]> {
        measured(&[("q.spe", data)], "q.spe").ok().flatten()
    }

    #[test]
    fn a_file_gives_its_operators_and_measures_the_rest() {
        let data = spe(b"wangwu", &[b"TBP-1", b"TBP-2"]);
        let found = operators(&data).unwrap();
        let typed: Vec<_> = found.iter().map(|r| &data[r.clone()]).collect();
        assert_eq!(typed, [&b"wangwu"[..]; 3]);
        let mut masked = data.clone();
        for r in &found {
            masked[r.clone()].fill(b'X');
        }
        assert_eq!(measure(&masked), measure(&data));
        assert!(measure(&data).is_some());
        let mut renamed = data.clone();
        renamed[HEADER + SLOT + 1] = b'X';
        assert_ne!(measure(&renamed), measure(&data));
        let mut moved = data.clone();
        moved[HEADER + 42 + 1] = b'1';
        assert_ne!(measure(&moved), measure(&data));
        let mut stale = data.clone();
        stale[OPERATOR + 12] = b'k';
        assert!(
            operators(&stale)
                .unwrap()
                .contains(&(OPERATOR + 12..OPERATOR + 13))
        );
    }

    #[test]
    fn a_bruker_parameter_file_measures_all_but_who_wrote_it() {
        let acqus = |stamp: &str, login: &str, ns: &str| {
            format!("##TITLE= Parameter file\n##$NS= {ns}\n$$ {stamp} +0800  {login}\n##END=\n")
        };
        let measure = |text: String| measured(&[("e/1/acqus", text.as_bytes())], "e/1/acqus");
        let lab = measure(acqus("2025-09-05 15:39:33.540", "someone@host", "16")).unwrap();
        assert!(lab.is_some());
        assert_eq!(
            measure(acqus("2025-09-05 15:39:33.540", "XXXXXXX@XXXX", "16")).unwrap(),
            lab
        );
        assert_ne!(
            measure(acqus("2025-09-05 15:39:33.540", "someone@host", "32")).unwrap(),
            lab
        );
        assert_ne!(
            measure(acqus("2025-09-06 15:39:33.540", "someone@host", "16")).unwrap(),
            lab
        );
        assert!(measure("##TITLE= x\nno record\n".to_owned()).is_err());
    }

    proptest::proptest! {
        #[test]
        fn a_bruker_parameter_file_of_any_bytes_measures_without_panic(
            data in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512),
        ) {
            let _ = measured(&[("e/1/acqus", &data)], "e/1/acqus");
        }
    }

    #[test]
    fn a_file_of_a_part_record_or_an_overrun_slot_is_refused() {
        let data = spe(b"wangwu", &[b"TBP-1"]);
        assert!(operators(&data[..data.len() - 1]).is_err());
        let mut long = data.clone();
        long[HEADER + 63] = 30;
        assert!(operators(&long).is_err());
    }
}
