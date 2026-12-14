use std::collections::BTreeMap;

use super::masscal::{Calibration, load_calibration};
use super::{AGILENT_HEADER_LEN, MSSCAN_TYPE, bad, check_agilent_header, malformed, truncated};
use crate::Polarity;
use crate::binary::{
    decode_text_auto, read_f32_le, read_f64_le, read_i16_le, read_i32_le, read_i64_le, read_u32_le,
};
use crate::error::{Kind, Result};
use crate::xml::{elements, parse_xml, trimmed_text};
use roxmltree::Node;

const MSSCAN_BLOCK_COUNT_AT: usize = 0x4C;
const MSSCAN_RECORD_START_AT: usize = 0x58;
const MSSCAN_FIELD_TABLE_LEN: usize = 160;
const MSSCAN_RECORD_START: usize = AGILENT_HEADER_LEN + MSSCAN_FIELD_TABLE_LEN;
const SPECTRUM_BLOCK_COUNTS: std::ops::RangeInclusive<u32> = 1..=2;
const MSSCAN_FIELD_TABLE_BLOCKS_SLOT: usize = 2;
#[rustfmt::skip]
const MSSCAN_FIELD_TABLE: [u32; MSSCAN_FIELD_TABLE_LEN / 4] = [
    1, 6, 0, 2, 0, 228, 1, 2, 4096, 1,
    2, 1, 7, 0, 0x3FF0_0000, 6, 3, 2, 15, 0,
    0x3FF0_0000, 3, 2, 2, 3, 0, 8, 2, 1, 7,
    0, 0x3FF0_0000, 6, 2, 2, 15, 0, 0x3FF0_0000, 5, 2,
];
const PROFILE_FORMAT_ID: i64 = 1;
const MAX_XSD_DEPTH: usize = 16;

/// Index entry of one profile scan in `MSProfile.bin`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct MassHunterScan {
    /// Retention time, in minutes.
    pub minutes: f64,
    /// Ion polarity.
    pub polarity: Polarity,
    /// Total ion current.
    pub tic: f64,
    /// Byte offset of the spectrum in `MSProfile.bin`.
    pub offset: u64,
    /// Byte length of the spectrum.
    pub length: u64,
    /// Count of points in the spectrum.
    pub points: u32,
    /// Mass calibration coefficients.
    pub calibration: [f64; 10],
    /// Scan flags, when the file has them.
    pub flags: Option<u64>,
}

/// Reads the profile scan index of an Agilent MassHunter `.d` folder.
///
/// It uses `MSScan.bin` and `MSScan.xsd`. `MSTS.xml` gives the scan count to check.
/// `MassCal.bin` and `DefaultMassCal.xml` give the mass calibration.
///
/// # Errors
///
/// Returns [`Error::Invalid`](crate::Error::Invalid) when a file is damaged or the counts do not agree.
pub fn parse_profile_scans(
    msscan_bin: &[u8],
    msscan_xsd: &[u8],
    msts_xml: Option<&[u8]>,
    masscal_bin: Option<&[u8]>,
    default_masscal_xml: Option<&[u8]>,
) -> Result<Vec<MassHunterScan>> {
    let layout = ScanLayout::from_xsd(msscan_xsd).map_err(|e| e.in_file("MSScan.xsd"))?;
    let declared = msts_xml
        .map(count_scans_msts)
        .transpose()
        .map_err(|e| e.in_file("MSTS.xml"))?;
    let in_msscan = |e: crate::Error| e.in_file("MSScan.bin");
    let records = scan_records(msscan_bin, &layout, declared).map_err(in_msscan)?;
    let calibration_ids = records
        .iter()
        .map(|&rec| {
            layout
                .calibration_id
                .map(|slot| slot.int(msscan_bin, rec))
                .transpose()
        })
        .collect::<Result<Vec<_>>>()
        .map_err(in_msscan)?;
    let calibrations = load_calibration(masscal_bin, default_masscal_xml, &calibration_ids)?;
    let scans = records
        .iter()
        .zip(calibrations)
        .filter_map(|(&rec, calibration)| {
            profile_scan(&layout, msscan_bin, rec, calibration).transpose()
        })
        .collect::<Result<Vec<_>>>()
        .map_err(in_msscan)?;
    check_scan_order(&scans).map_err(in_msscan)?;
    Ok(scans)
}

fn profile_scan(
    layout: &ScanLayout,
    data: &[u8],
    rec: usize,
    calibration: Calibration,
) -> Result<Option<MassHunterScan>> {
    if layout.spectrum_format_id.int(data, rec)? != PROFILE_FORMAT_ID
        || layout.ms_level.int(data, rec)? != 1
    {
        return Ok(None);
    }
    let polarity = match layout.ion_polarity.int(data, rec)? {
        0 => Polarity::Positive,
        1 => Polarity::Negative,
        _ => return Ok(None),
    };
    Ok(Some(MassHunterScan {
        minutes: layout.scan_time.float(data, rec)?,
        polarity,
        tic: layout.tic.float(data, rec)?,
        offset: layout
            .spectrum_offset
            .convert(data, rec, "SpectrumOffset")?,
        length: layout.byte_count.convert(data, rec, "ByteCount")?,
        points: layout.point_count.convert(data, rec, "PointCount")?,
        calibration: calibration.coefficients,
        flags: calibration.use_flags,
    }))
}

pub(super) fn check_scan_order(scans: &[MassHunterScan]) -> Result<()> {
    let mut end = 0u64;
    for (i, scan) in scans.iter().enumerate() {
        if scan.offset < end {
            return Err(malformed(format!(
                "profile scan {i} starts at {} before the previous one ends at {end}",
                scan.offset
            )));
        }
        end = scan
            .offset
            .checked_add(scan.length)
            .ok_or_else(|| malformed(format!("profile scan {i} ends past 2^64")))?;
    }
    Ok(())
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
        match local_name(name) {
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
        let value = match self {
            Self::Byte => data.get(off).map(|&b| i64::from(b as i8)),
            Self::Short => read_i16_le(data, off).map(i64::from),
            Self::Int => read_i32_le(data, off).map(i64::from),
            Self::Long => read_i64_le(data, off),
            Self::Float | Self::Double => {
                return Err(malformed("a floating-point field where an integer belongs").at(off));
            }
        };
        value.ok_or_else(|| truncated(self.byte_size(), data.len(), off))
    }

    fn read_f64(self, data: &[u8], off: usize) -> Result<f64> {
        let value = match self {
            Self::Float => read_f32_le(data, off).map(f64::from),
            Self::Double => read_f64_le(data, off),
            _ => return Ok(self.read_i64(data, off)? as f64),
        };
        value.ok_or_else(|| truncated(self.byte_size(), data.len(), off))
    }
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

#[derive(Clone, Copy)]
struct FieldSlot {
    offset: usize,
    ty: XsdType,
}

impl FieldSlot {
    fn int(self, data: &[u8], record: usize) -> Result<i64> {
        self.ty.read_i64(data, record + self.offset)
    }

    fn float(self, data: &[u8], record: usize) -> Result<f64> {
        self.ty.read_f64(data, record + self.offset)
    }

    fn convert<T: TryFrom<i64>>(self, data: &[u8], record: usize, name: &'static str) -> Result<T> {
        let value = self.int(data, record)?;
        T::try_from(value).map_err(|_| {
            malformed(format!("{name} {value} is out of range")).at(record + self.offset)
        })
    }
}

struct ScanLayout {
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

type ComplexTypes<'a> = BTreeMap<&'a str, Vec<(&'a str, &'a str)>>;

impl ScanLayout {
    fn from_xsd(xsd: &[u8]) -> Result<Self> {
        let text = decode_text_auto(xsd);
        let doc = parse_xml(&text, crate::VendorFormat::AgilentMassHunter)?;
        let types = complex_types(&doc);
        let (block_size, _) = flatten_fields(&types, "SpectrumParamsType", "", 0, 0)?;
        let (record_size, slots) = flatten_fields(&types, "ScanRecordType", "", 0, 0)?;
        let slots: BTreeMap<String, FieldSlot> = slots.into_iter().collect();
        let scalar_size = record_size
            .checked_sub(block_size)
            .ok_or_else(|| malformed("ScanRecordType is smaller than SpectrumParamsType"))?;
        let required = |name: &'static str| {
            slots
                .get(name)
                .copied()
                .ok_or_else(|| bad(Kind::missing(name)))
        };
        Ok(Self {
            block_size,
            scalar_size,
            scan_time: required("ScanTime")?,
            ion_polarity: required("IonPolarity")?,
            ms_level: required("MSLevel")?,
            tic: required("TIC")?,
            calibration_id: slots.get("CalibrationID").copied(),
            spectrum_format_id: required("SpectrumParamValues.SpectrumFormatID")?,
            spectrum_offset: required("SpectrumParamValues.SpectrumOffset")?,
            byte_count: required("SpectrumParamValues.ByteCount")?,
            point_count: required("SpectrumParamValues.PointCount")?,
        })
    }
}

fn complex_types<'a>(doc: &'a roxmltree::Document<'_>) -> ComplexTypes<'a> {
    elements(doc.root(), "complexType")
        .filter_map(|ct| {
            let fields = elements(ct, "element")
                .filter_map(|el| Some((el.attribute("name")?, el.attribute("type")?)))
                .collect();
            Some((ct.attribute("name")?, fields))
        })
        .collect()
}

fn flatten_fields(
    types: &ComplexTypes<'_>,
    type_name: &str,
    prefix: &str,
    base_offset: usize,
    depth: usize,
) -> Result<(usize, Vec<(String, FieldSlot)>)> {
    if depth > MAX_XSD_DEPTH {
        return Err(malformed(format!(
            "type {type_name} nests deeper than {MAX_XSD_DEPTH} levels"
        )));
    }
    if let Some(ty) = XsdType::from_name(type_name) {
        let slot = FieldSlot {
            offset: base_offset,
            ty,
        };
        let slots = if prefix.is_empty() {
            Vec::new()
        } else {
            vec![(prefix.to_owned(), slot)]
        };
        return Ok((ty.byte_size(), slots));
    }
    let fields = types
        .get(local_name(type_name))
        .ok_or_else(|| bad(Kind::unsupported(format!("type {type_name}"))))?;
    let mut off = base_offset;
    let mut slots = Vec::new();
    for (name, ty) in fields {
        let key = if prefix.is_empty() {
            (*name).to_owned()
        } else {
            format!("{prefix}.{name}")
        };
        let (size, nested) = flatten_fields(types, ty, &key, off, depth + 1)?;
        slots.extend(nested);
        off = off
            .checked_add(size)
            .ok_or_else(|| malformed(format!("type {type_name} size overflows")))?;
    }
    Ok((off - base_offset, slots))
}

fn count_scans_msts(xml: &[u8]) -> Result<usize> {
    let text = decode_text_auto(xml);
    let doc = parse_xml(&text, crate::VendorFormat::AgilentMassHunter)?;
    declared_scans(doc.root())?.ok_or_else(|| bad(Kind::missing("NumOfScans")))
}

pub(super) fn declared_scans(root: Node<'_, '_>) -> Result<Option<usize>> {
    elements(root, "NumOfScans")
        .filter(|node| {
            node.parent_element()
                .is_some_and(|segment| segment.tag_name().name() == "TimeSegment")
        })
        .try_fold(None, |sum: Option<usize>, node| {
            let txt = trimmed_text(node).unwrap_or_default();
            let n = txt
                .parse::<usize>()
                .map_err(|_| malformed(format!("NumOfScans {txt:?} is not a count")))?;
            sum.unwrap_or(0)
                .checked_add(n)
                .map(Some)
                .ok_or_else(|| malformed("NumOfScans total overflows"))
        })
}

fn scan_records(
    msscan_bin: &[u8],
    layout: &ScanLayout,
    msts_scans: Option<usize>,
) -> Result<Vec<usize>> {
    check_agilent_header(msscan_bin, MSSCAN_TYPE)?;
    let table = msscan_bin
        .get(AGILENT_HEADER_LEN..MSSCAN_RECORD_START)
        .ok_or_else(|| truncated(MSSCAN_FIELD_TABLE_LEN, msscan_bin.len(), AGILENT_HEADER_LEN))?;
    let word = |at: usize| read_u32_le(table, at - AGILENT_HEADER_LEN).unwrap_or_default();
    let rec_start = word(MSSCAN_RECORD_START_AT) as usize;
    if rec_start != MSSCAN_RECORD_START {
        return Err(malformed(format!(
            "records start at byte {rec_start}, expected {MSSCAN_RECORD_START}"
        ))
        .at(MSSCAN_RECORD_START_AT));
    }
    let n_blocks = word(MSSCAN_BLOCK_COUNT_AT);
    if !SPECTRUM_BLOCK_COUNTS.contains(&n_blocks) {
        return Err(bad(Kind::unsupported(format!(
            "{n_blocks} spectrum blocks per record"
        )))
        .at(MSSCAN_BLOCK_COUNT_AT));
    }
    if table != msscan_field_table(n_blocks) {
        return Err(malformed(format!(
            "field table differs from the vendor table for {n_blocks} spectrum blocks"
        ))
        .at(AGILENT_HEADER_LEN));
    }
    let stride = (n_blocks as usize)
        .checked_mul(layout.block_size)
        .and_then(|b| b.checked_add(layout.scalar_size))
        .filter(|&s| s > 0)
        .ok_or_else(|| malformed("MSScan.xsd gives no usable record stride"))?;
    let body = msscan_bin.len() - rec_start;
    if !body.is_multiple_of(stride) {
        return Err(malformed(format!(
            "body of {body} bytes is not a whole number of {stride}-byte records"
        ))
        .at(rec_start));
    }
    let records = body / stride;
    if let Some(declared) = msts_scans
        && declared > records
    {
        return Err(malformed(format!(
            "MSTS.xml declares {declared} scans, MSScan.bin holds only {records}"
        )));
    }
    Ok((0..records).map(|i| rec_start + i * stride).collect())
}

fn msscan_field_table(n_blocks: u32) -> Vec<u8> {
    let mut table = MSSCAN_FIELD_TABLE;
    table[MSSCAN_FIELD_TABLE_BLOCKS_SLOT] = n_blocks;
    table.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> ScanLayout {
        let slot = FieldSlot {
            offset: 0,
            ty: XsdType::Int,
        };
        ScanLayout {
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

    fn refusal<T: std::fmt::Debug>(result: Result<T>) -> String {
        result.unwrap_err().to_string()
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
            assert!(scan_records(&bin, &layout(), None).is_err(), "byte {i}");
        }
    }

    #[test]
    fn msscan_layout_takes_its_block_count_from_the_field_table_and_agrees_with_msts() {
        let one = msscan(1, 3, 16);
        assert_eq!(
            scan_records(&one, &layout(), Some(3)).unwrap(),
            [228, 244, 260]
        );
        assert_eq!(scan_records(&one, &layout(), None).unwrap().len(), 3);
        let two = msscan(2, 2, 20);
        assert_eq!(scan_records(&two, &layout(), Some(2)).unwrap(), [228, 248]);
    }

    #[test]
    fn msscan_layout_refuses_a_cut_field_table_or_a_pointer_block_count_or_msts_that_disagree() {
        let good = msscan(1, 3, 16);
        for len in AGILENT_HEADER_LEN..MSSCAN_RECORD_START {
            assert!(
                scan_records(&good[..len], &layout(), None).is_err(),
                "{len}"
            );
        }
        assert!(refusal(scan_records(&good, &layout(), Some(4))).contains("declares 4 scans"));
        assert_eq!(scan_records(&good, &layout(), Some(2)).unwrap().len(), 3);
        assert!(refusal(scan_records(&msscan(1, 5, 12), &layout(), None)).contains("whole number"));
        for blocks in [0u32, 3, 8] {
            let mut bad = good.clone();
            bad[MSSCAN_BLOCK_COUNT_AT..MSSCAN_BLOCK_COUNT_AT + 4]
                .copy_from_slice(&blocks.to_le_bytes());
            assert!(refusal(scan_records(&bad, &layout(), None)).contains("spectrum blocks"));
        }
        let mut moved = good.clone();
        moved[MSSCAN_RECORD_START_AT..MSSCAN_RECORD_START_AT + 4]
            .copy_from_slice(&0x60u32.to_le_bytes());
        assert!(refusal(scan_records(&moved, &layout(), None)).contains("expected 228"));
        let mut untyped = good;
        untyped[..2].copy_from_slice(&[0x02, 0x01]);
        assert!(refusal(scan_records(&untyped, &layout(), None)).contains("type code"));
    }

    #[test]
    fn msts_scan_counts_must_all_parse() {
        let msts = |body: &str| format!("<TimeSegments>{body}</TimeSegments>").into_bytes();
        let seg = |n: &str| format!("<TimeSegment><NumOfScans>{n}</NumOfScans></TimeSegment>");
        assert_eq!(
            count_scans_msts(&msts(&(seg("3") + &seg(" 4 ")))).unwrap(),
            7
        );
        assert!(refusal(count_scans_msts(&msts(&(seg("3") + &seg("x"))))).contains("\"x\""));
        assert!(refusal(count_scans_msts(&msts(&seg("")))).contains("NumOfScans \"\""));
        assert_eq!(
            count_scans_msts(&msts("")).unwrap_err().kind(),
            Some(&Kind::missing("NumOfScans"))
        );
        assert!(count_scans_msts(b"<cut").is_err());
    }
}
