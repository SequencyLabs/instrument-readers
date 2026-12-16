mod decode;
mod mask;
mod parse;
mod readiness;
mod types;

use std::collections::BTreeMap;

use crate::binary::{file_name, is_ascii_digits};
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentReading, Polarity, Technique, Trace, VendorFormat};

use self::decode::{
    Bins, DatFormat, DecodedMatrix, Function, IdxScan, Index, decode_function_matrix,
    decode_function_trace, decode_plot_spectrum, parse_idx,
};

pub(crate) use self::mask::select_fields_to_mask;
pub(crate) use self::parse::{parse_file, read_extern};
pub use self::readiness::{WatersBundleFile, is_bundle_ready};

pub(crate) const IDX_RECORD_LEN: usize = 22;
pub(crate) const FUNCTNS_RECORD_LEN: usize = 416;
const FUNCTNS_MZ_OFFSET: usize = 160;
const FUNCTNS_MZ_SLOTS: usize = 32;
const FUNC_TYPE_DIODE_ARRAY: u8 = 12;
pub(crate) const MAX_MATRIX_CELLS: usize = 50_000_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WatersExternFunction {
    pub polarity: Option<Polarity>,
    pub params: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WatersHeader {
    pub sample_name: Option<String>,
    pub acquired_at: Option<String>,
    pub instrument: Option<String>,
    pub inlet_method: Option<String>,
    pub ms_method: Option<String>,
    pub calibrations: BTreeMap<u32, Vec<f64>>,
}

/// One UV channel of a Waters run.
#[derive(Debug, Clone, PartialEq)]
pub struct WatersUvChannel {
    /// Wavelength, in nm.
    pub wavelength: f64,
    /// Absorbance at each time of [`WatersPolarityRun::uv_rt`].
    pub values: Vec<f64>,
}

/// MS data of one polarity of a Waters run.
#[derive(Debug, Clone, PartialEq)]
pub struct WatersPolarityRun {
    /// Acquisition time as the header states it.
    pub acquired: Option<String>,
    /// Instrument name.
    pub instrument: Option<String>,
    /// Inlet method name.
    pub inlet_method: Option<String>,
    /// MS method name.
    pub ms_method: Option<String>,
    /// Retention time of each row, in minutes.
    pub rt: Vec<f64>,
    /// m/z of each column.
    pub mz: Vec<f64>,
    /// Intensities, row by row: `rt.len()` rows of `mz.len()` values.
    pub intensity: Vec<f64>,
    /// Times of the UV values, in minutes. `None` when the run has no UV data.
    pub uv_rt: Option<Vec<f64>>,
    /// UV channels.
    pub uv: Vec<WatersUvChannel>,
}

pub(crate) fn read_header(data: &[u8]) -> Result<InstrumentReading> {
    let meta = parse::parse_header(data)?;
    Ok(InstrumentReading {
        technique: Technique::LcMs,
        vendor_format: VendorFormat::WatersRaw,
        acquired_at: meta.acquired_at,
        sample_name: meta.sample_name,
        instrument: meta.instrument,
        ..InstrumentReading::default()
    })
}

pub(crate) fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let bundle = collect_bundle(files)?;
    let mut traces = Vec::new();

    for &func_num in bundle.func_dats.keys() {
        let Some((dat_bytes, scans, fmt)) = bundle.scans(func_num)? else {
            continue;
        };
        let Some(points) = decode_function_trace(dat_bytes, &scans, fmt) else {
            continue;
        };
        if points.is_empty() {
            continue;
        }

        let (label, y_unit) = if bundle.is_uv(func_num) {
            (format!("UV (Func {func_num})"), "AU")
        } else {
            let ion = match bundle.polarity(func_num) {
                Some(Polarity::Positive) => "ESI+",
                Some(Polarity::Negative) => "ESI-",
                None => "MS",
            };
            (format!("{ion} TIC (Func {func_num})"), "counts")
        };
        traces.push(Trace {
            label,
            x_unit: "min".to_owned(),
            y_unit: y_unit.to_owned(),
            points,
            ..Trace::default()
        });
    }

    if traces.is_empty() && bundle.meta.sample_name.is_none() && bundle.meta.instrument.is_none() {
        return Err(bad(Kind::missing(
            "readable _HEADER.TXT or _FUNC*.DAT/IDX file",
        )));
    }

    Ok(InstrumentReading {
        technique: Technique::LcMs,
        vendor_format: VendorFormat::WatersRaw,
        acquired_at: bundle.meta.acquired_at,
        sample_name: bundle.meta.sample_name,
        instrument: bundle.meta.instrument,
        traces,
        ..InstrumentReading::default()
    })
}

/// Reads each MS polarity of a Waters `.raw` folder as a matrix.
///
/// `files` holds the path and bytes of each file of the folder. Profile data is
/// binned in steps of `bin_width` m/z.
///
/// # Errors
///
/// Returns [`Error::Invalid`] when a file is damaged or missing.
pub fn parse_polarities(
    files: &[(&str, &[u8])],
    bin_width: f64,
) -> Result<BTreeMap<Polarity, WatersPolarityRun>> {
    read_ms(files, bin_width, |ms, _| {
        decode_function_matrix(ms, Bins::Span)
    })
}

/// Reads one mass spectrum for each polarity of a Waters `.raw` folder.
///
/// The spectrum is the sum of the scans near the apex of the total ion current.
/// It has one row. The UV data is as [`parse_polarities`] gives it.
///
/// # Errors
///
/// As [`parse_polarities`].
pub fn parse_plot_spectra(
    files: &[(&str, &[u8])],
    bin_width: f64,
) -> Result<BTreeMap<Polarity, WatersPolarityRun>> {
    read_ms(files, bin_width, decode_plot_spectrum)
}

fn read_ms(
    files: &[(&str, &[u8])],
    bin_width: f64,
    decode: impl Fn(&Function<'_>, Option<f64>) -> Result<DecodedMatrix>,
) -> Result<BTreeMap<Polarity, WatersPolarityRun>> {
    if !bin_width.is_finite() || bin_width <= 0.0 {
        return Err(bad(Kind::malformed(format!(
            "bin width {bin_width} is not positive and finite"
        ))));
    }

    let bundle = collect_bundle(files)?;
    if let Some(inf) = bundle.functns {
        let functions = bundle.func_dats.len();
        if inf.len() != FUNCTNS_RECORD_LEN.saturating_mul(functions) {
            return Err(bad(Kind::malformed(format!(
                "{} bytes do not hold {functions} function records",
                inf.len()
            )))
            .in_file("_FUNCTNS.INF"));
        }
    }

    let mut uv_rt: Option<Vec<f64>> = None;
    let mut uv_channels: Vec<WatersUvChannel> = Vec::new();
    let mut ms_functions = Vec::new();

    for (&func_num, dat) in &bundle.func_dats {
        let Some((dat_bytes, scans, fmt)) = bundle.scans(func_num)? else {
            if dat.is_empty()
                && bundle
                    .func_idxs
                    .get(&func_num)
                    .is_some_and(|i| i.is_empty())
            {
                return Err(bad(Kind::malformed("function holds no scans"))
                    .in_file(format!("_FUNC{func_num:03}.DAT")));
            }
            continue;
        };

        let is_uv = bundle.is_uv(func_num);
        let func = Function {
            data: dat_bytes,
            scans,
            fmt,
            labels: bundle
                .info(func_num)
                .map_or(&[][..], |info| info.labels.as_slice()),
            calib: bundle.calibration(func_num),
            bin_width: if is_uv { 1.0 } else { bin_width },
        };

        if !is_uv {
            if let Some(pol) = bundle.polarity(func_num) {
                ms_functions.push((pol, func));
            }
            continue;
        }

        let decoded = decode_function_matrix(&func, Bins::Observed)?;
        if uv_rt.is_none() {
            let ncols = decoded.ylabels.len();
            uv_channels = decoded
                .ylabels
                .iter()
                .enumerate()
                .map(|(col, &wavelength)| WatersUvChannel {
                    wavelength,
                    values: decoded
                        .matrix
                        .chunks_exact(ncols)
                        .map(|row| row[col])
                        .collect(),
                })
                .collect();
            uv_rt = Some(decoded.rt);
        }
    }

    let peak = uv_rt
        .as_ref()
        .and_then(|rt| first_channel_peak(rt, &uv_channels));
    let mut out = BTreeMap::new();
    for (pol, func) in ms_functions {
        let ms = decode(&func, peak)?;
        out.entry(pol).or_insert_with(|| WatersPolarityRun {
            acquired: bundle.meta.acquired_at.clone(),
            instrument: bundle.meta.instrument.clone(),
            inlet_method: bundle.meta.inlet_method.clone(),
            ms_method: bundle.meta.ms_method.clone(),
            rt: ms.rt,
            mz: ms.ylabels,
            intensity: ms.matrix,
            uv_rt: uv_rt.clone(),
            uv: uv_channels.clone(),
        });
    }

    Ok(out)
}

fn first_channel_peak(rt: &[f64], channels: &[WatersUvChannel]) -> Option<f64> {
    let wavelength = channels.first()?.wavelength;
    let channel = channels.iter().rfind(|c| c.wavelength == wavelength)?;
    Some(rt[crate::numpy::argmax(channel.values.iter().copied())])
}

struct WatersBundle<'a> {
    meta: WatersHeader,
    extern_funcs: BTreeMap<u32, WatersExternFunction>,
    functns: Option<&'a [u8]>,
    infos: Vec<WatersFunctionInfo>,
    func_dats: BTreeMap<u32, &'a [u8]>,
    func_idxs: BTreeMap<u32, &'a [u8]>,
}

type IndexedData<'a> = (&'a [u8], Vec<IdxScan>, DatFormat);

impl<'a> WatersBundle<'a> {
    fn scans(&self, func_num: u32) -> Result<Option<IndexedData<'a>>> {
        let (Some(&dat), Some(&idx)) =
            (self.func_dats.get(&func_num), self.func_idxs.get(&func_num))
        else {
            return Ok(None);
        };
        if dat.is_empty() && !idx.is_empty() {
            return Err(bad(Kind::malformed(
                "empty data file beside a non-empty scan index",
            ))
            .in_file(format!("_FUNC{func_num:03}.DAT")));
        }
        match parse_idx(idx, dat.len()) {
            Index::Empty => Ok(None),
            Index::Scans(scans, fmt) => Ok(Some((dat, scans, fmt))),
            Index::Mismatch => Err(
                bad(Kind::malformed("scan index does not match its data file"))
                    .in_file(format!("_FUNC{func_num:03}.IDX")),
            ),
        }
    }

    fn info(&self, func_num: u32) -> Option<&WatersFunctionInfo> {
        self.infos
            .get(usize::try_from(func_num.checked_sub(1)?).ok()?)
    }

    fn polarity(&self, func_num: u32) -> Option<Polarity> {
        self.extern_funcs.get(&func_num)?.polarity
    }

    fn calibration(&self, func_num: u32) -> &[f64] {
        self.meta
            .calibrations
            .get(&func_num)
            .map_or(&[], Vec::as_slice)
    }

    fn is_uv(&self, func_num: u32) -> bool {
        if self.functns.is_some() {
            self.info(func_num).is_some_and(|info| info.diode_array)
        } else {
            self.polarity(func_num).is_none()
        }
    }
}

struct WatersFunctionInfo {
    diode_array: bool,
    labels: Vec<f64>,
}

fn collect_bundle<'a>(files: &[(&str, &'a [u8])]) -> Result<WatersBundle<'a>> {
    let mut header_bytes: Option<&[u8]> = None;
    let mut extern_bytes: Option<&[u8]> = None;
    let mut functns: Option<&[u8]> = None;
    let mut func_dats: BTreeMap<u32, &[u8]> = BTreeMap::new();
    let mut func_idxs: BTreeMap<u32, &[u8]> = BTreeMap::new();

    for &(path, bytes) in files {
        let upper = file_name(path).to_ascii_uppercase();
        if upper == "_HEADER.TXT" {
            header_bytes = Some(bytes);
        } else if upper == "_EXTERN.INF" {
            extern_bytes = Some(bytes);
        } else if upper == "_FUNCTNS.INF" {
            functns = Some(bytes);
        } else if let Some(num) = parse_func_number(&upper, ".DAT") {
            func_dats.insert(num, bytes);
        } else if let Some(num) = parse_func_number(&upper, ".IDX") {
            func_idxs.insert(num, bytes);
        }
    }

    let meta = header_bytes
        .map(parse::parse_header)
        .transpose()?
        .unwrap_or_default();
    let extern_funcs = extern_bytes
        .map(parse::read_extern)
        .transpose()?
        .unwrap_or_default();

    Ok(WatersBundle {
        meta,
        extern_funcs,
        functns,
        infos: functns.map(parse_functns_inf).unwrap_or_default(),
        func_dats,
        func_idxs,
    })
}

fn parse_func_number(upper_name: &str, suffix: &str) -> Option<u32> {
    let middle = upper_name.strip_prefix("_FUNC")?.strip_suffix(suffix)?;
    if !is_ascii_digits(middle.as_bytes()) {
        return None;
    }
    middle.parse::<u32>().ok()
}

fn parse_functns_inf(data: &[u8]) -> Vec<WatersFunctionInfo> {
    let (records, _) = data.as_chunks::<FUNCTNS_RECORD_LEN>();
    records
        .iter()
        .map(|record| {
            let (slots, _) = record[FUNCTNS_MZ_OFFSET..].as_chunks::<4>();
            WatersFunctionInfo {
                diode_array: record[0] & 0x1F == FUNC_TYPE_DIODE_ARRAY,
                labels: slots[..FUNCTNS_MZ_SLOTS]
                    .iter()
                    .map(|&slot| f32::from_le_bytes(slot))
                    .filter(|val| *val != 0.0 && val.is_finite())
                    .map(f64::from)
                    .collect(),
            }
        })
        .collect()
}

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::WatersRaw, kind)
}
