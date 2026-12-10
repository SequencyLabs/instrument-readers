use std::collections::BTreeMap;

use crate::binary::{
    decode_text_auto, file_name, read_f32_le, read_f64_le, read_i16_le, read_i32_le, read_i64_le,
    read_u32_le,
};
use crate::error::{InstrumentError, Result};
use crate::types::{InstrumentMethod, InstrumentReading, Technique, Trace, VendorFormat};
use crate::xml::{elements, parse_xml, trimmed_text};

mod binner;
pub(crate) mod cd;
mod qual_result;
mod qual_tables;
mod run;
pub(crate) mod stg;
pub mod types;
mod xml_schema;
mod xml_tables;
mod xml_vocab;

pub use binner::{MassHunterBinner, MassHunterTraces};
pub use cd::{ParsedCd, check_cg, parse_cd};
pub use qual_result::parse_qual_result;
pub use run::{MassHunterRun, MassHunterWorklistRow, read_run, read_worklist};
pub use stg::{ParsedStg, parse_stg};
pub use types::{ByteSpan, FieldKind, MaskSpan, ParsedFile, StringEncoding, StringRole};
pub use xml_schema::parse_xml_file;

pub const AGILENT_HEADER_LEN: usize = 68;
pub const MSSCAN_TYPE: [u8; 2] = [0x01, 0x01];
pub const MSPROFILE_TYPE: [u8; 2] = [0x02, 0x01];
pub const MSPEAK_TYPE: [u8; 2] = [0x03, 0x01];
pub const MSPERIODIC_ACTUALS_TYPE: [u8; 2] = [0x09, 0x01];
pub const CD_TYPE: [u8; 2] = [0x00, 0x02];
pub const CG_TYPE: [u8; 2] = [0x01, 0x02];

const MSSCAN_BLOCK_COUNT_AT: usize = 0x4C;
const MSSCAN_RECORD_START_AT: usize = 0x58;
const MSSCAN_FIELD_TABLE_LEN: usize = 160;
pub const MSSCAN_RECORD_START: usize = AGILENT_HEADER_LEN + MSSCAN_FIELD_TABLE_LEN;
const SPECTRUM_BLOCK_COUNTS: std::ops::RangeInclusive<u32> = 1..=2;
const MSSCAN_FIELD_TABLE_BLOCKS_SLOT: usize = 2;
const MSSCAN_FIELD_TABLE: [u32; MSSCAN_FIELD_TABLE_LEN / 4] = [
    1,
    6,
    0,
    2,
    0,
    228,
    1,
    2,
    4096,
    1,
    2,
    1,
    7,
    0,
    0x3FF0_0000,
    6,
    3,
    2,
    15,
    0,
    0x3FF0_0000,
    3,
    2,
    2,
    3,
    0,
    8,
    2,
    1,
    7,
    0,
    0x3FF0_0000,
    6,
    2,
    2,
    15,
    0,
    0x3FF0_0000,
    5,
    2,
];
const MAX_RLE_POINTS: u32 = 0x00FF_FFFF;
const PROFILE_FORMAT_ID: i64 = 1;
const PEAK_FORMAT_ID: i64 = 2;
pub const PEAK_BYTES_PER_POINT: usize = 12;
const RUN_LENGTH_MARKER: u32 = 0x90;

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct MassHunterScan {
    pub minutes: f64,
    pub polarity: String,
    pub tic: f64,
    pub offset: u64,
    pub length: u64,
    pub points: u32,
    pub calibration: [f64; 10],
    pub flags: Option<u64>,
}

#[derive(Clone, Copy)]
enum XsdType {
    Byte,
    Short,
    Int,
    Long,
    Float,
    Double,
}

impl XsdType {
    fn from_name(name: &str) -> Option<Self> {
        match name.rsplit(':').next().unwrap_or(name) {
            "byte" => Some(Self::Byte),
            "short" => Some(Self::Short),
            "int" => Some(Self::Int),
            "long" => Some(Self::Long),
            "float" => Some(Self::Float),
            "double" => Some(Self::Double),
            _ => None,
        }
    }

    const fn byte_size(self) -> usize {
        match self {
            Self::Byte => 1,
            Self::Short => 2,
            Self::Int | Self::Float => 4,
            Self::Long | Self::Double => 8,
        }
    }

    fn read_i64(self, data: &[u8], off: usize) -> Result<i64> {
        match self {
            Self::Byte => Ok(i64::from(
                *data
                    .get(off)
                    .ok_or_else(|| invalid("truncated MSScan.bin"))? as i8,
            )),
            Self::Short => Ok(i64::from(
                read_i16_le(data, off).ok_or_else(|| invalid("truncated MSScan.bin"))?,
            )),
            Self::Int => Ok(i64::from(
                read_i32_le(data, off).ok_or_else(|| invalid("truncated MSScan.bin"))?,
            )),
            Self::Long => read_i64_le(data, off).ok_or_else(|| invalid("truncated MSScan.bin")),
            Self::Float | Self::Double => Err(invalid("expected integer field in MSScan.bin")),
        }
    }

    fn read_f64(self, data: &[u8], off: usize) -> Result<f64> {
        match self {
            Self::Float => Ok(f64::from(
                read_f32_le(data, off).ok_or_else(|| invalid("truncated MSScan.bin"))?,
            )),
            Self::Double => read_f64_le(data, off).ok_or_else(|| invalid("truncated MSScan.bin")),
            _ => Ok(self.read_i64(data, off)? as f64),
        }
    }
}

#[derive(Clone, Copy)]
struct FieldSlot {
    offset: usize,
    ty: XsdType,
}

struct ScanLayout {
    full_rec: usize,
    block_size: usize,
    scalar_size: usize,
    scan_time: FieldSlot,
    ion_polarity: FieldSlot,
    ms_level: FieldSlot,
    tic: FieldSlot,
    calibration_id: Option<FieldSlot>,
    spectrum_format_id: FieldSlot,
    spectrum_offset: FieldSlot,
    byte_count: FieldSlot,
    point_count: FieldSlot,
}

struct TofCalibrator {
    coeff: f64,
    base: f64,
    lo: f64,
    hi: f64,
    poly: [f64; 64],
    max_order: Option<usize>,
}

impl TofCalibrator {
    fn new(calib: &[f64; 10], use_flags: Option<u64>) -> Result<Self> {
        if calib.iter().any(|v| !v.is_finite()) {
            return Err(invalid("non-finite mass calibration value"));
        }
        let mut poly = [0.0f64; 64];
        let mut max_order = None;
        if let Some(flags) = use_flags.filter(|&f| f != 0) {
            let mut n_terms = 0usize;
            for (bit, slot) in poly.iter_mut().enumerate() {
                if (flags >> bit) & 1 != 0 && n_terms < 6 {
                    *slot = calib[4 + n_terms];
                    max_order = Some(bit);
                    n_terms += 1;
                }
            }
        }
        let (lo, hi) = if calib[2] <= calib[3] {
            (calib[2], calib[3])
        } else {
            (calib[3], calib[2])
        };
        Ok(Self {
            coeff: calib[0],
            base: calib[1],
            lo,
            hi,
            poly,
            max_order,
        })
    }

    fn calibrate(&self, tof: f64) -> f64 {
        let traditional = (self.coeff * (tof - self.base)).powi(2);
        let Some(top) = self.max_order else {
            return traditional;
        };
        let clamped = tof.clamp(self.lo, self.hi);
        let mut correction = 0.0f64;
        for &c in self.poly[..=top].iter().rev() {
            correction = correction * clamped + c;
        }
        traditional - correction
    }
}

type SchemaMap = BTreeMap<String, Vec<(String, String)>>;
type CalibrationSet = (Vec<[f64; 10]>, BTreeMap<i64, u64>);
type DefaultMassCal = (BTreeMap<i64, [f64; 10]>, BTreeMap<i64, u64>);

pub fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let find = |want: &str| {
        files
            .iter()
            .find(|(p, _)| file_name(p).eq_ignore_ascii_case(want))
            .map(|(_, b)| *b)
    };
    let msscan_bin = find("MSScan.bin").ok_or_else(|| {
        InstrumentError::InvalidMassHunter("MassHunter bundle missing MSScan.bin".to_owned())
    })?;
    let msscan_xsd = find("MSScan.xsd").ok_or_else(|| {
        InstrumentError::InvalidMassHunter("MassHunter bundle missing MSScan.xsd".to_owned())
    })?;
    let scans = parse_profile_scans(
        msscan_bin,
        msscan_xsd,
        find("MSTS.xml"),
        find("MSMassCal.bin"),
        find("DefaultMassCal.xml"),
    )?;

    let mut by_pol: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
    for scan in scans {
        if scan.minutes.is_finite() && scan.tic.is_finite() {
            by_pol
                .entry(scan.polarity)
                .or_default()
                .push((scan.minutes, scan.tic));
        }
    }
    let traces = by_pol
        .into_iter()
        .map(|(pol, points)| Trace {
            label: format!("TIC ({pol})"),
            x_unit: "min".to_owned(),
            y_unit: "counts".to_owned(),
            points,
        })
        .collect();

    let meta = run::read_run(
        find("sample_info.xml"),
        find("Contents.xml"),
        find("Devices.xml"),
        find("MSTS.xml"),
        find("AcqMethod.xml"),
    )?;

    Ok(InstrumentReading {
        technique: Technique::LcMs,
        vendor_format: VendorFormat::AgilentMassHunter,
        sample_name: meta.sample_name,
        instrument: meta.instrument,
        method: InstrumentMethod::default(),
        acquired_at: meta.acquired,
        traces,
        peaks: Vec::new(),
    })
}

pub fn scan_record_size(msscan_xsd: &[u8]) -> Result<usize> {
    Ok(resolve_scan_layout(&parse_scan_xsd(msscan_xsd)?)?.full_rec)
}

pub fn scan_record_sizes(msscan_xsd: &[u8]) -> Result<(usize, usize)> {
    let layout = resolve_scan_layout(&parse_scan_xsd(msscan_xsd)?)?;
    Ok((layout.scalar_size, layout.block_size))
}

pub fn profile_spans(
    msscan_bin: &[u8],
    msscan_xsd: &[u8],
    msts_xml: Option<&[u8]>,
) -> Result<Vec<(usize, usize)>> {
    let layout = resolve_scan_layout(&parse_scan_xsd(msscan_xsd)?)?;
    let (offsets, n_blocks) = scan_record_layout(
        msscan_bin,
        &layout,
        msts_xml.map(count_scans_msts).transpose()?,
    )?;
    let mut spans = Vec::new();
    for rec_pos in offsets {
        for blk in 0..n_blocks {
            let delta = blk * layout.block_size;
            let field =
                |slot: &FieldSlot| slot.ty.read_i64(msscan_bin, rec_pos + delta + slot.offset);
            if field(&layout.spectrum_format_id)? != PROFILE_FORMAT_ID {
                continue;
            }
            let offset = usize::try_from(field(&layout.spectrum_offset)?)
                .map_err(|_| invalid("invalid SpectrumOffset"))?;
            let length = usize::try_from(field(&layout.byte_count)?)
                .map_err(|_| invalid("invalid ByteCount"))?;
            spans.push((
                offset,
                offset
                    .checked_add(length)
                    .ok_or_else(|| invalid("profile scan offset overflow"))?,
            ));
        }
    }
    Ok(spans)
}

pub fn peak_spans(
    msscan_bin: &[u8],
    msscan_xsd: &[u8],
    msts_xml: Option<&[u8]>,
) -> Result<Vec<(usize, usize)>> {
    let layout = resolve_scan_layout(&parse_scan_xsd(msscan_xsd)?)?;
    let (offsets, n_blocks) = scan_record_layout(
        msscan_bin,
        &layout,
        msts_xml.map(count_scans_msts).transpose()?,
    )?;
    let mut spans = Vec::new();
    for rec_pos in offsets {
        for blk in 0..n_blocks {
            let delta = blk * layout.block_size;
            let field =
                |slot: &FieldSlot| slot.ty.read_i64(msscan_bin, rec_pos + delta + slot.offset);
            if field(&layout.spectrum_format_id)? != PEAK_FORMAT_ID {
                continue;
            }
            let offset = usize::try_from(field(&layout.spectrum_offset)?)
                .map_err(|_| invalid("invalid SpectrumOffset"))?;
            let length = usize::try_from(field(&layout.byte_count)?)
                .map_err(|_| invalid("invalid ByteCount"))?;
            let points = usize::try_from(field(&layout.point_count)?)
                .map_err(|_| invalid("invalid PointCount"))?;
            let expected = points
                .checked_mul(PEAK_BYTES_PER_POINT)
                .ok_or_else(|| invalid("peak scan point count overflow"))?;
            if length != expected {
                return Err(invalid(format!(
                    "centroid scan ByteCount {length} != PointCount {points} * {PEAK_BYTES_PER_POINT}"
                )));
            }
            if points == 0 {
                if offset != 0 {
                    return Err(invalid("empty centroid scan has non-zero SpectrumOffset"));
                }
                continue;
            }
            spans.push((
                offset,
                offset
                    .checked_add(length)
                    .ok_or_else(|| invalid("peak scan offset overflow"))?,
            ));
        }
    }
    Ok(spans)
}

pub fn parse_profile_scans(
    msscan_bin: &[u8],
    msscan_xsd: &[u8],
    msts_xml: Option<&[u8]>,
    masscal_bin: Option<&[u8]>,
    default_masscal_xml: Option<&[u8]>,
) -> Result<Vec<MassHunterScan>> {
    let schema = parse_scan_xsd(msscan_xsd)?;
    let layout = resolve_scan_layout(&schema)?;
    let msts_scans = msts_xml.map(count_scans_msts).transpose()?;
    let rec_offsets = scan_record_layout(msscan_bin, &layout, msts_scans)?.0;

    let mut calib_ids = Vec::with_capacity(rec_offsets.len());
    for &rec_pos in &rec_offsets {
        let cid = layout
            .calibration_id
            .map(|slot| slot.ty.read_i64(msscan_bin, rec_pos + slot.offset))
            .transpose()?;
        calib_ids.push(cid);
    }

    let (calibrations, flags_map) = load_calibration(masscal_bin, default_masscal_xml, &calib_ids)?;

    let mut scans = Vec::new();
    for (idx, &rec_pos) in rec_offsets.iter().enumerate() {
        let fmt_id = layout
            .spectrum_format_id
            .ty
            .read_i64(msscan_bin, rec_pos + layout.spectrum_format_id.offset)?;
        if fmt_id != PROFILE_FORMAT_ID {
            continue;
        }
        let ms_level = layout
            .ms_level
            .ty
            .read_i64(msscan_bin, rec_pos + layout.ms_level.offset)?;
        if ms_level != 1 {
            continue;
        }
        let polarity = match layout
            .ion_polarity
            .ty
            .read_i64(msscan_bin, rec_pos + layout.ion_polarity.offset)?
        {
            0 => "+".to_owned(),
            1 => "-".to_owned(),
            _ => continue,
        };
        let minutes = layout
            .scan_time
            .ty
            .read_f64(msscan_bin, rec_pos + layout.scan_time.offset)?;
        let tic = layout
            .tic
            .ty
            .read_f64(msscan_bin, rec_pos + layout.tic.offset)?;
        let offset = u64::try_from(
            layout
                .spectrum_offset
                .ty
                .read_i64(msscan_bin, rec_pos + layout.spectrum_offset.offset)?,
        )
        .map_err(|_| invalid("invalid SpectrumOffset"))?;
        let length = u64::try_from(
            layout
                .byte_count
                .ty
                .read_i64(msscan_bin, rec_pos + layout.byte_count.offset)?,
        )
        .map_err(|_| invalid("invalid ByteCount"))?;
        let points = u32::try_from(
            layout
                .point_count
                .ty
                .read_i64(msscan_bin, rec_pos + layout.point_count.offset)?,
        )
        .map_err(|_| invalid("invalid PointCount"))?;

        let calib = *calibrations
            .get(idx)
            .ok_or_else(|| invalid("calibration row missing for scan"))?;
        let flags = calib_ids[idx].and_then(|cid| flags_map.get(&cid).copied());

        scans.push(MassHunterScan {
            minutes,
            polarity,
            tic,
            offset,
            length,
            points,
            calibration: calib,
            flags,
        });
    }

    for pair in scans.windows(2) {
        let end = pair[0]
            .offset
            .checked_add(pair[0].length)
            .ok_or_else(|| invalid("profile scan offset overflow"))?;
        if pair[1].offset < end {
            return Err(invalid("MSScan.bin lists its profile scans out of order"));
        }
    }

    Ok(scans)
}

pub fn check_agilent_header(data: &[u8], type_code: [u8; 2], what: &str) -> Result<()> {
    let header = data.get(..AGILENT_HEADER_LEN).ok_or_else(|| {
        invalid(format!(
            "{what} is shorter than its {AGILENT_HEADER_LEN}-byte header"
        ))
    })?;
    if header[..2] != type_code {
        return Err(invalid(format!(
            "{what} has type code {:02x?}, expected {type_code:02x?}",
            &header[..2]
        )));
    }
    if let Some(at) = header[2..].iter().position(|&b| b != 0) {
        return Err(invalid(format!(
            "{what} header byte {} is not zero",
            at + 2
        )));
    }
    Ok(())
}

pub fn check_peak_file(mspeak: &[u8], spans: &[(usize, usize)]) -> Result<()> {
    check_agilent_header(mspeak, MSPEAK_TYPE, "MSPeak.bin")?;
    let mut cursor = AGILENT_HEADER_LEN;
    for &(start, end) in spans {
        if start != cursor {
            return Err(invalid(format!(
                "MSPeak.bin centroid scan starts at byte {start}, expected {cursor}"
            )));
        }
        cursor = end;
    }
    if cursor != mspeak.len() {
        return Err(invalid(format!(
            "MSPeak.bin centroid scans end at byte {cursor}, file has {} bytes",
            mspeak.len()
        )));
    }
    Ok(())
}

pub fn profile_blocks(data: &[u8]) -> std::result::Result<Vec<(usize, usize)>, usize> {
    if check_agilent_header(data, MSPROFILE_TYPE, "MSProfile.bin").is_err() {
        return Err(0);
    }
    let mut at = AGILENT_HEADER_LEN;
    let mut out = Vec::new();
    while at < data.len() {
        let end = profile_block_end(data, at).ok_or(at)?;
        out.push((at, end));
        at = end;
    }
    Ok(out)
}

fn starts_scan(data: &[u8], at: usize, step: &[u8], points: u32) -> bool {
    data.get(at + 8..at + 16) == Some(step)
        && read_u32_le(data, at + 16) == Some(points | (RUN_LENGTH_MARKER << 24))
}

fn profile_block_end(data: &[u8], start: usize) -> Option<usize> {
    let step = data.get(start.checked_add(8)?..start + 16)?;
    let word = read_u32_le(data, start + 16)?;
    if word >> 24 != RUN_LENGTH_MARKER {
        return None;
    }
    let points = (word & MAX_RLE_POINTS) as usize;
    let mut index = usize::try_from(-i64::from(read_i32_le(data, start + 20)?)).ok()?;
    let (mut offset, mut width) = (start + 24, 4u8);
    while offset < data.len() && !starts_scan(data, offset, step, word & MAX_RLE_POINTS) {
        let value = match width {
            1 => i64::from(*data.get(offset)? as i8),
            2 => i64::from(read_i16_le(data, offset)?),
            _ => i64::from(read_i32_le(data, offset)?),
        };
        offset += usize::from(width);
        if value >= 0 {
            if index >= points {
                return None;
            }
            index += 1;
        } else {
            let run = value.unsigned_abs();
            width = match run % 4 {
                1 => 1,
                2 => 2,
                3 => 4,
                _ => return None,
            };
            index = index.checked_add(usize::try_from(run / 4).ok()?)?;
        }
    }
    (offset <= data.len()).then_some(offset)
}

pub fn decode_profile_spectrum(
    segment: &[u8],
    num_points: u32,
    calibration: &[f64; 10],
    use_flags: Option<u64>,
) -> Result<(Vec<f64>, Vec<f32>)> {
    if num_points > MAX_RLE_POINTS {
        return Err(invalid(
            "MSProfile.bin point count exceeds 24-bit RLE limit",
        ));
    }
    let expected_word = num_points | (RUN_LENGTH_MARKER << 24);
    let header_word = read_u32_le(segment, 16)
        .ok_or_else(|| invalid("an MSProfile.bin scan is not run-length encoded"))?;
    if header_word != expected_word {
        return Err(invalid("an MSProfile.bin scan is not run-length encoded"));
    }
    let first_tof =
        read_f64_le(segment, 0).ok_or_else(|| invalid("truncated MSProfile.bin segment header"))?;
    let step_tof =
        read_f64_le(segment, 8).ok_or_else(|| invalid("truncated MSProfile.bin segment header"))?;
    if !first_tof.is_finite() || !step_tof.is_finite() {
        return Err(invalid("non-finite TOF axis in MSProfile.bin segment"));
    }

    let calibrator = TofCalibrator::new(calibration, use_flags)?;
    let num_mz = num_points as usize;
    let comp = &segment[16..];
    let init_zero_repeat =
        read_i32_le(comp, 4).ok_or_else(|| invalid("Malformed MSProfile.bin RLE segment."))?;
    let cur_idx_i64 = -i64::from(init_zero_repeat);
    if cur_idx_i64 < 0 {
        return Err(invalid(
            "Malformed MSProfile.bin RLE segment: negative initial index.",
        ));
    }
    let mut cur_idx = usize::try_from(cur_idx_i64)
        .map_err(|_| invalid("Malformed MSProfile.bin RLE segment."))?;

    let mut mz_out = Vec::new();
    let mut inten_out = Vec::new();
    let mut offset = 8usize;
    let mut width: u8 = 4;

    while offset < comp.len() {
        let value: i64 = match width {
            1 => {
                let b = *comp
                    .get(offset)
                    .ok_or_else(|| invalid("Malformed MSProfile.bin RLE segment."))?;
                offset += 1;
                i64::from(b as i8)
            }
            2 => {
                let v = read_i16_le(comp, offset)
                    .ok_or_else(|| invalid("Malformed MSProfile.bin RLE segment."))?;
                offset += 2;
                i64::from(v)
            }
            4 => {
                let v = read_i32_le(comp, offset)
                    .ok_or_else(|| invalid("Malformed MSProfile.bin RLE segment."))?;
                offset += 4;
                i64::from(v)
            }
            _ => return Err(invalid("Malformed MSProfile.bin RLE segment.")),
        };

        if value >= 0 {
            if cur_idx >= num_mz {
                return Err(invalid("Malformed MSProfile.bin RLE segment."));
            }
            if value > 0 {
                let tof = first_tof + step_tof * (cur_idx as f64);
                mz_out.push(calibrator.calibrate(tof));
                inten_out.push(value as f32);
            }
            cur_idx += 1;
        } else {
            let mag = (-value) as u64;
            let num_zeros = usize::try_from(mag / 4)
                .map_err(|_| invalid("Malformed MSProfile.bin RLE segment."))?;
            width = match mag % 4 {
                1 => 1,
                2 => 2,
                3 => 4,
                _ => return Err(invalid("Malformed MSProfile.bin RLE segment.")),
            };
            cur_idx = cur_idx
                .checked_add(num_zeros)
                .ok_or_else(|| invalid("Malformed MSProfile.bin RLE segment."))?;
        }
    }

    Ok((mz_out, inten_out))
}

fn parse_scan_xsd(xsd: &[u8]) -> Result<SchemaMap> {
    let text = decode_text_auto(xsd);
    let doc = parse_xml(&text).map_err(|e| InstrumentError::Xml(e.to_string()))?;
    let mut schema = SchemaMap::new();
    for ct in elements(doc.root(), "complexType") {
        let Some(name) = ct.attribute("name") else {
            continue;
        };
        let mut fields = Vec::new();
        for el in elements(ct, "element") {
            if let (Some(fname), Some(ftype)) = (el.attribute("name"), el.attribute("type")) {
                fields.push((fname.to_owned(), ftype.to_owned()));
            }
        }
        schema.insert(name.to_owned(), fields);
    }
    Ok(schema)
}

fn count_scans_msts(xml: &[u8]) -> Result<usize> {
    let text = decode_text_auto(xml);
    let doc = parse_xml(&text).map_err(|e| InstrumentError::Xml(e.to_string()))?;
    let mut sum = None::<usize>;
    for node in elements(doc.root(), "NumOfScans") {
        let txt = trimmed_text(node).unwrap_or_default();
        let n = txt
            .parse::<usize>()
            .map_err(|_| invalid(format!("MSTS.xml gives {txt:?} scans")))?;
        sum = Some(
            sum.unwrap_or(0)
                .checked_add(n)
                .ok_or_else(|| invalid("MSTS.xml scan count overflow"))?,
        );
    }
    sum.ok_or_else(|| invalid("MSTS.xml has no NumOfScans"))
}

fn flatten_fields(
    schema: &SchemaMap,
    type_name: &str,
    prefix: &str,
    base_offset: usize,
    depth: usize,
    out: &mut BTreeMap<String, FieldSlot>,
) -> Result<usize> {
    if depth > 16 {
        return Err(invalid("cyclic XSD type definition"));
    }
    if let Some(simple) = XsdType::from_name(type_name) {
        if !prefix.is_empty() {
            out.insert(
                prefix.to_owned(),
                FieldSlot {
                    offset: base_offset,
                    ty: simple,
                },
            );
        }
        return Ok(simple.byte_size());
    }
    let short = type_name.rsplit(':').next().unwrap_or(type_name);
    let fields = schema
        .get(short)
        .ok_or_else(|| invalid(format!("unknown XSD type {type_name}")))?;
    let mut off = base_offset;
    for (fname, ftype) in fields {
        let key = if prefix.is_empty() {
            fname.clone()
        } else {
            format!("{prefix}.{fname}")
        };
        let size = flatten_fields(schema, ftype, &key, off, depth + 1, out)?;
        off = off
            .checked_add(size)
            .ok_or_else(|| invalid("XSD type size overflow"))?;
    }
    Ok(off - base_offset)
}

fn resolve_scan_layout(schema: &SchemaMap) -> Result<ScanLayout> {
    let mut dummy = BTreeMap::new();
    let block_size = flatten_fields(schema, "SpectrumParamsType", "", 0, 0, &mut dummy)?;
    let mut slots = BTreeMap::new();
    let full_rec = flatten_fields(schema, "ScanRecordType", "", 0, 0, &mut slots)?;
    let scalar_size = full_rec
        .checked_sub(block_size)
        .ok_or_else(|| invalid("ScanRecordType smaller than SpectrumParamsType"))?;

    let req = |name: &str| -> Result<FieldSlot> {
        slots
            .get(name)
            .copied()
            .ok_or_else(|| invalid(format!("missing XSD field {name}")))
    };

    Ok(ScanLayout {
        full_rec,
        block_size,
        scalar_size,
        scan_time: req("ScanTime")?,
        ion_polarity: req("IonPolarity")?,
        ms_level: req("MSLevel")?,
        tic: req("TIC")?,
        calibration_id: slots.get("CalibrationID").copied(),
        spectrum_format_id: req("SpectrumParamValues.SpectrumFormatID")?,
        spectrum_offset: req("SpectrumParamValues.SpectrumOffset")?,
        byte_count: req("SpectrumParamValues.ByteCount")?,
        point_count: req("SpectrumParamValues.PointCount")?,
    })
}

fn scan_record_layout(
    msscan_bin: &[u8],
    layout: &ScanLayout,
    msts_scans: Option<usize>,
) -> Result<(Vec<usize>, usize)> {
    check_agilent_header(msscan_bin, MSSCAN_TYPE, "MSScan.bin")?;
    let rec_start = read_u32_le(msscan_bin, MSSCAN_RECORD_START_AT)
        .ok_or_else(|| invalid("truncated MSScan.bin field table"))? as usize;
    if rec_start != MSSCAN_RECORD_START {
        return Err(invalid(format!(
            "MSScan.bin records start at byte {rec_start}, expected {MSSCAN_RECORD_START}"
        )));
    }
    let n_blocks = read_u32_le(msscan_bin, MSSCAN_BLOCK_COUNT_AT)
        .ok_or_else(|| invalid("truncated MSScan.bin field table"))?;
    if !SPECTRUM_BLOCK_COUNTS.contains(&n_blocks) {
        return Err(invalid(format!(
            "MSScan.bin declares {n_blocks} spectrum blocks per record, expected {SPECTRUM_BLOCK_COUNTS:?}"
        )));
    }
    let table = msscan_bin
        .get(AGILENT_HEADER_LEN..MSSCAN_RECORD_START)
        .ok_or_else(|| invalid("truncated MSScan.bin field table"))?;
    if table != msscan_field_table(n_blocks) {
        return Err(invalid(format!(
            "MSScan.bin field table differs from the vendor table for {n_blocks} spectrum blocks"
        )));
    }
    let n_blocks = n_blocks as usize;
    let stride = n_blocks
        .checked_mul(layout.block_size)
        .and_then(|b| b.checked_add(layout.scalar_size))
        .filter(|&s| s > 0)
        .ok_or_else(|| invalid("invalid MSScan.bin record stride"))?;
    let body = msscan_bin.len() - rec_start;
    if !body.is_multiple_of(stride) {
        return Err(invalid(format!(
            "MSScan.bin body ({body} bytes) is not a whole number of {stride}-byte records"
        )));
    }
    let records = body / stride;
    if let Some(declared) = msts_scans
        && declared > records
    {
        return Err(invalid(format!(
            "MSTS.xml declares {declared} scans, MSScan.bin holds only {records}"
        )));
    }
    let offsets = (0..records).map(|i| rec_start + i * stride).collect();
    Ok((offsets, n_blocks))
}

fn msscan_field_table(n_blocks: u32) -> Vec<u8> {
    let mut table = MSSCAN_FIELD_TABLE;
    table[MSSCAN_FIELD_TABLE_BLOCKS_SLOT] = n_blocks;
    table.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn load_calibration(
    masscal_bin: Option<&[u8]>,
    default_masscal_xml: Option<&[u8]>,
    calib_ids: &[Option<i64>],
) -> Result<CalibrationSet> {
    let (default_rows, flags) = default_masscal_xml
        .map(parse_default_masscal)
        .transpose()?
        .unwrap_or_default();

    if let Some(bin) = masscal_bin {
        let mut rows = Vec::with_capacity(calib_ids.len());
        for i in 0..calib_ids.len() {
            let base = 0x4Cusize
                .checked_add(
                    i.checked_mul(84)
                        .ok_or_else(|| invalid("MSMassCal offset overflow"))?,
                )
                .ok_or_else(|| invalid("MSMassCal offset overflow"))?;
            let mut row = [0.0f64; 10];
            for (j, slot) in row.iter_mut().enumerate() {
                let off = base
                    .checked_add(j * 8)
                    .ok_or_else(|| invalid("MSMassCal offset overflow"))?;
                *slot = read_f64_le(bin, off).ok_or_else(|| invalid("truncated MSMassCal.bin"))?;
            }
            rows.push(row);
        }
        return Ok((rows, flags));
    }

    let Some((_, &fallback)) = default_rows.iter().next() else {
        return Err(invalid("no mass calibration"));
    };
    let rows = calib_ids
        .iter()
        .map(|cid| match cid {
            None => Ok(fallback),
            Some(id) => default_rows.get(id).copied().ok_or_else(|| {
                invalid(format!(
                    "MSScan.bin names CalibrationID {id}, which DefaultMassCal.xml lacks"
                ))
            }),
        })
        .collect::<Result<_>>()?;
    Ok((rows, flags))
}

fn masscal_values(step: roxmltree::Node<'_, '_>) -> Result<Vec<f64>> {
    elements(step, "Value")
        .map(|v| {
            let txt = trimmed_text(v).unwrap_or_default();
            txt.parse::<f64>()
                .map_err(|_| invalid(format!("DefaultMassCal.xml value {txt:?} is not a number")))
        })
        .collect()
}

fn parse_default_masscal(xml: &[u8]) -> Result<DefaultMassCal> {
    let mut rows = BTreeMap::new();
    let mut flags = BTreeMap::new();
    let text = decode_text_auto(xml);
    let doc = parse_xml(&text).map_err(|e| InstrumentError::Xml(e.to_string()))?;
    for cal in elements(doc.root(), "DefaultCalibration") {
        let raw_id = cal.attribute("DefaultCalibrationID").unwrap_or_default();
        let cid = raw_id.trim().parse::<i64>().map_err(|_| {
            invalid(format!(
                "DefaultMassCal.xml calibration ID {raw_id:?} is not an integer"
            ))
        })?;
        let mut traditional = Vec::new();
        let mut polynomial = Vec::new();
        for step in elements(cal, "Step") {
            let formula = elements(step, "CalibrationFormula")
                .next()
                .and_then(trimmed_text);
            match formula.as_deref() {
                Some("Traditional") => traditional = masscal_values(step)?,
                Some("Polynomial") => {
                    polynomial = masscal_values(step)?;
                    let use_flags = match elements(step, "ValueUseFlags").next() {
                        None => 0,
                        Some(node) => {
                            let txt = trimmed_text(node).unwrap_or_default();
                            txt.parse::<u64>().map_err(|_| {
                                invalid(format!(
                                    "DefaultMassCal.xml ValueUseFlags {txt:?} is not an integer"
                                ))
                            })?
                        }
                    };
                    flags.insert(cid, use_flags);
                }
                other => {
                    return Err(invalid(format!(
                        "DefaultMassCal.xml has unknown calibration formula {other:?}"
                    )));
                }
            }
        }
        let [coeff, base] = traditional[..] else {
            return Err(invalid(format!(
                "DefaultMassCal.xml calibration {cid} has {} Traditional values, expected 2",
                traditional.len()
            )));
        };
        if polynomial.len() > 8 {
            return Err(invalid(format!(
                "DefaultMassCal.xml calibration {cid} has {} Polynomial values, at most 8 fit",
                polynomial.len()
            )));
        }
        let mut row = [0.0f64; 10];
        row[0] = coeff;
        row[1] = base;
        row[2..2 + polynomial.len()].copy_from_slice(&polynomial);
        rows.insert(cid, row);
    }
    Ok((rows, flags))
}

fn invalid(msg: impl Into<String>) -> InstrumentError {
    InstrumentError::InvalidMassHunter(msg.into())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn layout() -> ScanLayout {
        let slot = FieldSlot {
            offset: 0,
            ty: XsdType::Int,
        };
        ScanLayout {
            full_rec: 16,
            block_size: 4,
            scalar_size: 12,
            scan_time: slot,
            ion_polarity: slot,
            ms_level: slot,
            tic: slot,
            calibration_id: None,
            spectrum_format_id: slot,
            spectrum_offset: slot,
            byte_count: slot,
            point_count: slot,
        }
    }

    fn msscan(blocks: u32, records: usize, stride: usize) -> Vec<u8> {
        let mut bin = vec![0u8; MSSCAN_RECORD_START + records * stride];
        bin[..2].copy_from_slice(&MSSCAN_TYPE);
        bin[AGILENT_HEADER_LEN..MSSCAN_RECORD_START].copy_from_slice(&msscan_field_table(blocks));
        bin
    }

    #[test]
    fn msscan_field_tables_are_the_two_vendor_tables() {
        use sha2::{Digest, Sha256};
        let sha = |n| {
            Sha256::digest(msscan_field_table(n))
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        assert_eq!(
            sha(1),
            "b6b8cecad8b734a2114576d7ae1ff725379e3ade8e18f37a60b624bb258c7f14"
        );
        assert_eq!(
            sha(2),
            "98d291b8ace80a859a2333375ac6313e69df3f942e0cf9a3b4b4b329a9d8a485"
        );
        let table = msscan_field_table(1);
        let at = |offset: usize| offset - AGILENT_HEADER_LEN;
        assert_eq!(table[at(MSSCAN_BLOCK_COUNT_AT)], 1);
        assert_eq!(
            table[at(MSSCAN_RECORD_START_AT)..at(MSSCAN_RECORD_START_AT) + 4],
            (MSSCAN_RECORD_START as u32).to_le_bytes()
        );
        for i in 0..table.len() {
            let mut bin = msscan(1, 1, 16);
            bin[AGILENT_HEADER_LEN + i] ^= 0x10;
            assert!(
                scan_record_layout(&bin, &layout(), None).is_err(),
                "byte {i}"
            );
        }
    }

    fn refusal<T: std::fmt::Debug>(result: Result<T>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn agilent_header_needs_its_type_code_and_66_zero_bytes() {
        let mut header = [0u8; AGILENT_HEADER_LEN];
        header[..2].copy_from_slice(&MSPERIODIC_ACTUALS_TYPE);
        check_agilent_header(&header, MSPERIODIC_ACTUALS_TYPE, "MSPeriodicActuals.bin").unwrap();
        assert!(
            refusal(check_agilent_header(&header, MSSCAN_TYPE, "MSScan.bin")).contains("type code")
        );
        assert!(
            refusal(check_agilent_header(
                &header[..67],
                MSPERIODIC_ACTUALS_TYPE,
                "x"
            ))
            .contains("shorter")
        );
        header[67] = 1;
        assert!(
            refusal(check_agilent_header(&header, MSPERIODIC_ACTUALS_TYPE, "x"))
                .contains("byte 67")
        );
        let codes = [
            MSSCAN_TYPE,
            MSPROFILE_TYPE,
            MSPEAK_TYPE,
            MSPERIODIC_ACTUALS_TYPE,
            CD_TYPE,
            CG_TYPE,
        ];
        assert_eq!(
            codes
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            codes.len()
        );
    }

    #[test]
    fn msscan_layout_takes_its_block_count_from_the_field_table_and_agrees_with_msts() {
        let one = msscan(1, 3, 16);
        assert_eq!(
            scan_record_layout(&one, &layout(), Some(3)).unwrap(),
            (vec![228, 244, 260], 1)
        );
        assert_eq!(
            scan_record_layout(&one, &layout(), None).unwrap().0.len(),
            3
        );
        let two = msscan(2, 2, 20);
        assert_eq!(
            scan_record_layout(&two, &layout(), Some(2)).unwrap(),
            (vec![228, 248], 2)
        );
    }

    #[test]
    fn msscan_layout_refuses_a_file_cut_inside_its_field_table() {
        let good = msscan(1, 1, 16);
        for len in AGILENT_HEADER_LEN..MSSCAN_RECORD_START {
            assert!(
                scan_record_layout(&good[..len], &layout(), None).is_err(),
                "{len}"
            );
        }
    }

    #[test]
    fn msscan_layout_refuses_when_pointer_block_count_or_msts_disagree() {
        let good = msscan(1, 3, 16);
        assert!(
            refusal(scan_record_layout(&good, &layout(), Some(4))).contains("declares 4 scans")
        );
        assert_eq!(
            scan_record_layout(&good, &layout(), Some(2))
                .unwrap()
                .0
                .len(),
            3
        );
        assert!(
            refusal(scan_record_layout(&msscan(1, 5, 12), &layout(), None))
                .contains("whole number")
        );
        for blocks in [0u32, 3, 8] {
            let mut bad = good.clone();
            bad[MSSCAN_BLOCK_COUNT_AT..MSSCAN_BLOCK_COUNT_AT + 4]
                .copy_from_slice(&blocks.to_le_bytes());
            assert!(refusal(scan_record_layout(&bad, &layout(), None)).contains("spectrum blocks"));
        }
        let mut moved = good.clone();
        moved[MSSCAN_RECORD_START_AT..MSSCAN_RECORD_START_AT + 4]
            .copy_from_slice(&0x60u32.to_le_bytes());
        assert!(refusal(scan_record_layout(&moved, &layout(), None)).contains("expected 228"));
        let mut untyped = good;
        untyped[..2].copy_from_slice(&MSPROFILE_TYPE);
        assert!(refusal(scan_record_layout(&untyped, &layout(), None)).contains("type code"));
    }

    #[test]
    fn msts_scan_counts_must_all_parse() {
        let msts = |body: &str| format!("<TimeSegments>{body}</TimeSegments>").into_bytes();
        let seg = |n: &str| format!("<TimeSegment><NumOfScans>{n}</NumOfScans></TimeSegment>");
        assert_eq!(
            count_scans_msts(&msts(&(seg("3") + &seg(" 4 ")))).unwrap(),
            7
        );
        assert!(refusal(count_scans_msts(&msts(&(seg("3") + &seg("x"))))).contains("\"x\" scans"));
        assert!(refusal(count_scans_msts(&msts(&seg("")))).contains("scans"));
        assert!(refusal(count_scans_msts(&msts(""))).contains("no NumOfScans"));
        assert!(count_scans_msts(b"<cut").is_err());
    }

    #[test]
    fn default_mass_calibration_refuses_values_it_cannot_read() {
        let cal = |id: &str, traditional: &str, polynomial: &str| {
            format!(
                "<DefaultMassCalibration><DefaultCalibration DefaultCalibrationID=\"{id}\">\
                 <Step><CalibrationFormula>Traditional</CalibrationFormula>{traditional}</Step>\
                 <Step><CalibrationFormula>Polynomial</CalibrationFormula>{polynomial}</Step>\
                 </DefaultCalibration></DefaultMassCalibration>"
            )
            .into_bytes()
        };
        let values = |vs: &[&str]| {
            vs.iter()
                .map(|v| format!("<Value>{v}</Value>"))
                .collect::<String>()
        };
        let (rows, flags) = parse_default_masscal(&cal(
            "1",
            &values(&["0.001", "0"]),
            &(values(&["1", "2"]) + "<ValueUseFlags>3</ValueUseFlags>"),
        ))
        .unwrap();
        assert_eq!(rows[&1][..4], [0.001, 0.0, 1.0, 2.0]);
        assert_eq!(flags[&1], 3);

        let two = values(&["0.001", "0"]);
        assert!(refusal(parse_default_masscal(&cal("x", &two, ""))).contains("calibration ID"));
        assert!(
            refusal(parse_default_masscal(&cal(
                "1",
                &values(&["0.001", "y"]),
                ""
            )))
            .contains("not a number")
        );
        assert!(
            refusal(parse_default_masscal(&cal(
                "1",
                &values(&["0.001", "0", "1"]),
                ""
            )))
            .contains("expected 2")
        );
        assert!(
            refusal(parse_default_masscal(&cal("1", &values(&["0.001"]), "")))
                .contains("Traditional")
        );
        assert!(
            refusal(parse_default_masscal(&cal("1", &two, &values(&["1"; 9]))))
                .contains("Polynomial")
        );
        assert!(
            refusal(parse_default_masscal(&cal(
                "1",
                &two,
                "<ValueUseFlags>-1</ValueUseFlags>"
            )))
            .contains("ValueUseFlags")
        );
        assert!(parse_default_masscal(b"<cut").is_err());
        let other_formula = String::from_utf8(cal("1", &two, ""))
            .unwrap()
            .replace(">Polynomial<", ">Quadratic<");
        assert!(refusal(parse_default_masscal(other_formula.as_bytes())).contains("formula"));

        let known = cal("1", &two, "");
        assert_eq!(
            load_calibration(None, Some(&known), &[Some(1), None])
                .unwrap()
                .0
                .len(),
            2
        );
        assert!(
            refusal(load_calibration(None, Some(&known), &[Some(2)])).contains("CalibrationID 2")
        );
    }

    #[test]
    fn mspeak_scans_tile_the_file_from_its_header_to_eof() {
        let mut peak = vec![0u8; AGILENT_HEADER_LEN + 2 * PEAK_BYTES_PER_POINT];
        peak[..2].copy_from_slice(&MSPEAK_TYPE);
        check_peak_file(&peak, &[(68, 80), (80, 92)]).unwrap();
        assert!(check_peak_file(&peak, &[(68, 80)]).is_err());
        assert!(check_peak_file(&peak, &[(80, 92), (68, 80)]).is_err());
        assert!(check_peak_file(&peak, &[(68, 80), (84, 92)]).is_err());
        peak[0] = MSSCAN_TYPE[0];
        assert!(check_peak_file(&peak, &[(68, 80), (80, 92)]).is_err());
    }
}
