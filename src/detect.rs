use crate::binary::{decode_text_auto, file_name};
use crate::error::{Error, Kind, Result};
use crate::ole::{CompoundFile, OLE_MAGIC, ReadAt};
use crate::types::{InstrumentReading, Technique, Trace, VendorFormat};
use crate::zip_archive::{ZIP_EOCD_MAGIC, ZIP_LOCAL_MAGIC, ZipArchive};
use crate::{
    andi, bruker, chemstation, chromeleon, masshunter, mnova, newstyle, omnic, openlab, shimadzu,
    thermo, uvspe, uvtext, waters,
};

pub(crate) const MNOVA_MAGIC: &[u8] = b"Mestrelab Research S.L.";

/// Finds the format of a file from its name and its first bytes.
///
/// It does not parse the file. It returns [`VendorFormat::Unknown`] when no reader knows the file.
///
/// ```
/// use sequency_instruments::{VendorFormat, detect};
///
/// assert_eq!(detect(Some("run.cdf"), b"CDF\x01"), VendorFormat::AndiCdf);
/// assert_eq!(detect(None, b"hello"), VendorFormat::Unknown);
/// ```
#[must_use]
pub fn detect(filename: Option<&str>, data: &[u8]) -> VendorFormat {
    let base = filename.map(file_name).unwrap_or("");
    let base_lower = base.to_ascii_lowercase();

    if let Some(by_magic) = detect_by_magic(&base_lower, data) {
        return by_magic;
    }
    detect_by_filename(filename.unwrap_or(""), &base_lower)
}

fn detect_by_magic(base_lower: &str, data: &[u8]) -> Option<VendorFormat> {
    if data.starts_with(&OLE_MAGIC) {
        return Some(detect_ole2(base_lower, data));
    }

    if data.starts_with(&ZIP_LOCAL_MAGIC) || data.starts_with(&ZIP_EOCD_MAGIC) {
        if base_lower.ends_with(".rx") {
            return Some(VendorFormat::OpenLabRx);
        }
        if base_lower.ends_with(".dx") {
            return Some(VendorFormat::OpenLabDx);
        }
        if let Ok(zip) = ZipArchive::parse(data, VendorFormat::Unknown) {
            if zip.names().any(|name| name == "Base/InjectionACAML") {
                return Some(VendorFormat::OpenLabRx);
            }
            if zip.names().any(|name| {
                name.eq_ignore_ascii_case("injection.acmd")
                    || (name.len() > 3
                        && name.as_bytes()[name.len() - 3..].eq_ignore_ascii_case(b".ch"))
            }) {
                return Some(VendorFormat::OpenLabDx);
            }
        }
    }

    if data
        .strip_prefix(MNOVA_MAGIC)
        .is_some_and(|rest| rest.starts_with(b"\xf1\xe2\xd3\xc4"))
    {
        return Some(VendorFormat::MestReNova);
    }

    if data.starts_with(thermo::MAGIC) {
        return Some(VendorFormat::ThermoRaw);
    }

    if data.starts_with(crate::chromeleon::SIGNAL_TAG) {
        return Some(VendorFormat::ChromeleonRaw);
    }

    if data.starts_with(b"CDF\x01") || data.starts_with(b"CDF\x02") {
        return Some(VendorFormat::AndiCdf);
    }

    if chemstation::is_ms(data) || chemstation::is_ch(data) {
        return Some(VendorFormat::ChemStation);
    }

    if data.starts_with(b"%PDF-") {
        return Some(VendorFormat::Unknown);
    }

    if data.starts_with(omnic::MAGIC)
        || (data.len() >= 30 && &data[..2] == b"\x00\x04" && base_lower.ends_with(".spa"))
    {
        return Some(VendorFormat::OmnicSpa);
    }

    if base_lower.ends_with(".txt") && data.starts_with(b"SPECTRUM,") {
        return Some(VendorFormat::UvText);
    }

    if by_extension(base_lower) == Some(VendorFormat::UvSpe) && uvspe::fits(data.len()) {
        return Some(VendorFormat::UvSpe);
    }

    let head = &data[..data.len().min(4096)];
    if !head.is_empty() {
        let text = decode_text_auto(head);
        let trimmed = text.trim_start();
        if looks_like_jcamp(trimmed) {
            return Some(VendorFormat::BrukerNmr);
        }
        if trimmed.contains("<ACAML") || trimmed.contains("urn:schemas-agilent-com:acaml21") {
            return Some(VendorFormat::OpenLabAcaml);
        }
        if trimmed.contains("<SampleInfo>") && trimmed.contains("<Field>") {
            return Some(VendorFormat::AgilentMassHunter);
        }
        if trimmed.contains("Dionex.Chromeleon.Data.") {
            return Some(VendorFormat::ChromeleonRaw);
        }
        if trimmed.starts_with("<Data ")
            || trimmed.starts_with("<FilterData ")
            || (trimmed.contains("<Chrom ") && trimmed.contains("samplingRate="))
        {
            return Some(VendorFormat::NewstyleNu3000);
        }
        if trimmed.starts_with("$$ Version") || trimmed.contains("$$ Acquired Name:") {
            return Some(VendorFormat::WatersRaw);
        }
    }

    None
}

const BY_EXTENSION: &[(&str, VendorFormat)] = &[
    (".lcd", VendorFormat::ShimadzuLcd),
    (".lcm", VendorFormat::ShimadzuLcm),
    (".acaml", VendorFormat::OpenLabAcaml),
    (".dx", VendorFormat::OpenLabDx),
    (".rx", VendorFormat::OpenLabRx),
    (".cdf", VendorFormat::AndiCdf),
    (".ch", VendorFormat::ChemStation),
    (".icm", VendorFormat::NewstyleNu3000),
    (".filterdata", VendorFormat::NewstyleNu3000),
    (".orgmth", VendorFormat::NewstyleNu3000),
    (".data", VendorFormat::NewstyleNu3000),
    (".spa", VendorFormat::OmnicSpa),
    (".mnova", VendorFormat::MestReNova),
    (".wkl", VendorFormat::AgilentMassHunter),
    (".all", VendorFormat::UvText),
    (".sca", VendorFormat::UvText),
    (".spe", VendorFormat::UvSpe),
    (".sp2", VendorFormat::UvSpe),
    (".sp3", VendorFormat::UvSpe),
    (".sp4", VendorFormat::UvSpe),
];

const MASSHUNTER_FILES: &[&str] = &[
    "MSScan.bin",
    "sample_info.xml",
    "Contents.xml",
    "Devices.xml",
    "MSTS.xml",
    "AcqMethod.xml",
];

const BRUKER_FILES: &[&str] = &[
    "acqus", "acqu", "acqu2s", "procs", "proc", "proc2s", "1r", "1i", "fid", "ser",
];

fn by_extension(base_lower: &str) -> Option<VendorFormat> {
    BY_EXTENSION
        .iter()
        .find(|(ext, _)| base_lower.ends_with(ext))
        .map(|&(_, format)| format)
}

fn detect_by_filename(full_path: &str, base_lower: &str) -> VendorFormat {
    if let Some(format) = by_extension(base_lower) {
        return format;
    }
    if BRUKER_FILES.contains(&base_lower) {
        return VendorFormat::BrukerNmr;
    }

    let path_lower = full_path.to_ascii_lowercase();
    if base_lower == "_header.txt" || path_lower.contains(".raw/") || path_lower.contains(".raw\\")
    {
        return VendorFormat::WatersRaw;
    }
    if base_lower == "sample_info.xml" || path_lower.contains(".d/") || path_lower.contains(".d\\")
    {
        return VendorFormat::AgilentMassHunter;
    }
    if base_lower.ends_with(".ms") {
        return VendorFormat::ChemStation;
    }
    if base_lower.ends_with(".raw") || base_lower.ends_with(".sld") {
        return VendorFormat::ThermoRaw;
    }

    VendorFormat::Unknown
}

fn detect_ole2(base_lower: &str, data: &[u8]) -> VendorFormat {
    if base_lower.ends_with(".lcm") {
        return VendorFormat::ShimadzuLcm;
    }
    if base_lower.ends_with(".lcd") {
        return VendorFormat::ShimadzuLcd;
    }
    CompoundFile::parse(data)
        .ok()
        .and_then(|ole| shimadzu::classify(&ole))
        .unwrap_or(VendorFormat::Ole2)
}

fn looks_like_jcamp(trimmed: &str) -> bool {
    if trimmed.starts_with("##TITLE=")
        || trimmed.starts_with("##JCAMPDX=")
        || trimmed.starts_with("##$")
    {
        return true;
    }
    trimmed.starts_with("$$ ") && trimmed.contains("\n##")
}

/// Reads one instrument file.
///
/// `filename` helps to find the format. It can be a path.
/// For a run that is a folder of files, use [`read_files`].
///
/// # Errors
///
/// Returns [`Error::Unrecognized`] when no reader knows the file,
/// and [`Error::Invalid`] when the file is damaged or incomplete.
pub fn read(filename: Option<&str>, data: &[u8]) -> Result<InstrumentReading> {
    let base_lower = filename.map(file_name).unwrap_or("").to_ascii_lowercase();
    match detect(filename, data) {
        VendorFormat::ShimadzuLcd => shimadzu::read_lcd(data),
        VendorFormat::ShimadzuLcm => {
            let mut reading = shimadzu::read_lcm(data)?;
            if reading.method.name.is_none() {
                reading.method.name = filename
                    .map(file_name)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
            }
            Ok(reading)
        }
        VendorFormat::OpenLabAcaml => openlab::read_acaml(data),
        VendorFormat::OpenLabDx => openlab::read_dx(data),
        VendorFormat::OpenLabRx => openlab::read_rx(data),
        VendorFormat::AndiCdf => andi::read_cdf(data),
        VendorFormat::OmnicSpa => omnic::read_spa(data),
        VendorFormat::UvText if base_lower.ends_with(".sca") => uvtext::read_sca(data),
        VendorFormat::UvText if base_lower.ends_with(".all") => uvtext::read(data),
        VendorFormat::UvText => uvtext::read_txt(data),
        VendorFormat::UvSpe => uvspe::read(data),
        VendorFormat::ThermoRaw if base_lower.ends_with(".sld") => thermo::read_sequence(data),
        VendorFormat::ThermoRaw => thermo::read_raw(data),
        VendorFormat::ChromeleonRaw if data.starts_with(chromeleon::SIGNAL_TAG) => {
            chromeleon::read_signal(data)
        }
        VendorFormat::ChromeleonRaw => chromeleon::read_header(data, &[]),
        VendorFormat::WatersRaw => waters::read_header(data),
        VendorFormat::ChemStation if chemstation::is_ms(data) => chemstation::read_ms(data),
        VendorFormat::ChemStation => chemstation::read_ch(data),
        VendorFormat::NewstyleNu3000 => {
            let head = &data[..data.len().min(512)];
            if base_lower.ends_with(".icm") || decode_text_auto(head).contains("<Chrom ") {
                newstyle::read_icm(data)
            } else {
                newstyle::read_data(data)
            }
        }
        VendorFormat::BrukerNmr
            if matches!(base_lower.as_str(), "procs" | "proc" | "1r" | "1i") =>
        {
            Err(Error::invalid(
                VendorFormat::BrukerNmr,
                Kind::missing("the rest of the run; pass procs and 1r to read_files"),
            ))
        }
        VendorFormat::BrukerNmr => bruker::read(bruker::Experiment {
            acqus: Some(data),
            ..bruker::Experiment::default()
        }),
        VendorFormat::AgilentMassHunter if base_lower.ends_with(".wkl") => {
            masshunter::read_worklist(data)
        }
        VendorFormat::AgilentMassHunter => {
            masshunter::read_bundle(&[(filename.unwrap_or_default(), data)])
        }
        VendorFormat::MestReNova => mnova::read(data),
        VendorFormat::Ole2 => Err(Error::invalid(
            VendorFormat::Ole2,
            Kind::unsupported("compound file that is not a Shimadzu .lcd or .lcm"),
        )),
        VendorFormat::Unknown => Err(Error::Unrecognized),
    }
}

/// Reads one instrument run from its files.
///
/// `files` holds the path and bytes of each file, such as the files of a Bruker
/// experiment, an Agilent `.d` folder or a Waters `.raw` folder.
/// Paths are relative to the run folder.
///
/// # Errors
///
/// Returns [`Error::NoFiles`] when `files` is empty, [`Error::Unrecognized`] when
/// no reader knows the files, and [`Error::Invalid`] when a file is damaged.
pub fn read_files(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let Some(&(first_path, first_data)) = files.first() else {
        return Err(Error::NoFiles);
    };

    let find_base = |want: &str| {
        files
            .iter()
            .find(|(p, _)| file_name(p).eq_ignore_ascii_case(want))
            .map(|(_, b)| *b)
    };

    let acqus = find_base("acqus");
    let procs = find_base("procs");
    let data_1r = find_base("1r");
    let pdata = procs.zip(data_1r);
    if pdata.is_some() || acqus.is_some() {
        return bruker::read_folder(
            files,
            bruker::Experiment {
                acqus,
                procs: pdata.map(|(p, _)| p),
                data_1r: pdata.map(|(_, r)| r),
                title: find_base("title"),
            },
        );
    }

    let formats: Vec<VendorFormat> = files.iter().map(|&(p, b)| detect(Some(p), b)).collect();
    let find = |want: VendorFormat| {
        files
            .iter()
            .zip(&formats)
            .find_map(|(file, &format)| (format == want).then_some(*file))
    };

    if formats.iter().any(|f| {
        matches!(
            f,
            VendorFormat::OpenLabAcaml | VendorFormat::OpenLabDx | VendorFormat::OpenLabRx
        )
    }) {
        return openlab::read_bundle(files);
    }

    if let Some((path, lcd)) = find(VendorFormat::ShimadzuLcd) {
        return shimadzu::read_lcd(lcd).map_err(|err| match err {
            Error::Invalid {
                format: VendorFormat::Ole2,
                ..
            } => err.in_file(path.to_owned()),
            other => other,
        });
    }

    if let Some((_, cdf)) = find(VendorFormat::AndiCdf) {
        return andi::read_cdf(cdf);
    }

    if MASSHUNTER_FILES
        .iter()
        .any(|name| find_base(name).is_some())
    {
        return masshunter::read_bundle(files);
    }

    let is_waters_file = |path: &str| {
        let upper = file_name(path).to_ascii_uppercase();
        upper == "_HEADER.TXT"
            || (upper.starts_with("_FUNC") && (upper.ends_with(".DAT") || upper.ends_with(".IDX")))
    };
    if formats.contains(&VendorFormat::WatersRaw) || files.iter().any(|(p, _)| is_waters_file(p)) {
        return waters::read_bundle(files);
    }

    if files
        .iter()
        .any(|(_, b)| chemstation::is_ch(b) || chemstation::is_ms(b))
    {
        return chemstation::read_bundle(files);
    }

    if formats.contains(&VendorFormat::NewstyleNu3000) {
        return newstyle::read_bundle(files);
    }

    if formats.contains(&VendorFormat::ChromeleonRaw) {
        return chromeleon::read_bundle(files);
    }

    read(Some(first_path), first_data)
}

const SNIFF: usize = 128;
const HEAD: usize = 1 << 16;

/// Reads one instrument file through [`ReadAt`], without loading all of it.
///
/// Shimadzu `.lcd` and Thermo `.raw` readers load only the ranges that they need.
/// Other formats load the full file and use [`read`].
///
/// # Errors
///
/// As [`read`]. It also returns the errors of `src`.
pub fn read_ranged(filename: Option<&str>, src: &mut impl ReadAt) -> Result<InstrumentReading> {
    let sniff = src.read_at(0, src.file_len().min(SNIFF))?;
    let sniff = sniff.as_ref();
    let base_lower = filename.map(file_name).unwrap_or("").to_ascii_lowercase();
    match detect(filename, sniff) {
        VendorFormat::ChromeleonRaw if sniff.starts_with(chromeleon::SIGNAL_TAG) => {
            chromeleon::read_signal_head(sniff)
        }
        VendorFormat::ShimadzuLcd | VendorFormat::Ole2 => Ok(InstrumentReading {
            technique: Technique::Hplc,
            vendor_format: VendorFormat::ShimadzuLcd,
            traces: shimadzu::chromatograms_ranged(src)?,
            ..InstrumentReading::default()
        }),
        VendorFormat::ThermoRaw if !base_lower.ends_with(".sld") => {
            let head = src.read_at(0, src.file_len().min(HEAD))?;
            thermo::read_ranged(head.as_ref(), src)
        }
        _ => {
            let all = src.read_at(0, src.file_len())?;
            read(filename, all.as_ref())
        }
    }
}

/// Reads one mass spectrum from a Thermo `.raw` file.
///
/// `scan` counts from zero. The trace has m/z on x and counts on y.
///
/// # Errors
///
/// Returns [`Error::Invalid`] when the file has no MS data or no scan `scan`.
pub fn read_scan(src: &mut impl ReadAt, scan: usize) -> Result<Trace> {
    let head = src.read_at(0, src.file_len().min(HEAD))?;
    thermo::read_scan(head.as_ref(), src, scan)
}
