//! Pure-Rust byte-complete reader and by-field mask selector for Thermo Finnigan v66 `.raw` runs
//! and `.sld` sequence files.
//!
//! Walks every section of a v66 `.raw` run or `.sld` sequence from byte 0 to EOF, assigning every
//! byte to a typed [`FieldKind`] (including embedded OLE2 method files, auxiliary/status
//! controllers, scan data packets, scan index, trailers, and tune data). See `src/thermo/README.md`
//! for the full binary specification.
//!
//! Also provides Python-facing metadata views (`parse_run`, `parse_sequence`, `read_raw`) and
//! ranged-read helpers (`ms_header_offset`, `ms_header_ranges`, `decode_scan_range`,
//! `decode_scan_index`, `decode_peak_record`, `decode_peak_pairs`) built on the single shared
//! parser in `src/thermo/parser.rs`.

use std::collections::BTreeSet;

mod cursor;
pub mod mask;
mod parser;
mod schema;
mod types;

pub use mask::{MaskedField, classify_strings, select_fields_to_mask};
pub use parser::{parse_document, parse_raw_document, parse_sld_document};
pub use types::{
    ByteSpan, FILE_HEADER_LEN, FILE_TYPE_METHOD, FILE_TYPE_RAW, FILE_TYPE_SLD, FieldKind,
    INJECTION_LEN, PEAK_RECORD_LEN, ParsedController, ParsedInjectionData, ParsedMethodFile,
    ParsedOleStream, ParsedSeqRow, ParsedThermo, RUN_HEADER_LEN, SCAN_ENTRY_LEN, StringEncoding,
    StringField, StringRole, ThermoKind, VERSION,
};

use crate::binary::{
    file_name, format_unix_timestamp, read_f32_le, read_f64_le, read_u32_le, read_u64_le,
};
use crate::error::{InstrumentError, Result};
use crate::types::{InstrumentMethod, InstrumentReading, Technique, Trace, VendorFormat};

pub const MAGIC: &[u8] = types::MAGIC;
const SCAN_INDEX_OFF: usize = 0x1CF0;
const FILETIME_EPOCH_DIFF_SECS: i64 = 11_644_473_600;

/// One sample row from a Thermo Finnigan `.raw` run or `.sld` sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ThermoRow {
    pub sample_name: String,
    pub sample_id: String,
    pub data_file: String,
    pub vial: String,
    pub method: String,
}

/// Parsed Thermo Finnigan `.raw` or `.sld` metadata header and sample rows.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ThermoFile {
    pub first: String,
    pub second: String,
    pub logins: BTreeSet<String>,
    pub rows: Vec<ThermoRow>,
    pub instrument: Option<String>,
    pub scans: u32,
    pub minutes: Option<(f64, f64)>,
}

/// Scan index summary from a Thermo Finnigan `.raw` mass spectrometer controller.
#[derive(Debug, Clone, PartialEq)]
pub struct ThermoScans {
    pub minutes: Vec<f64>,
    pub tic: Vec<f64>,
    pub offsets: Vec<u64>,
    pub data_offset: u64,
}

fn format_filetime_plus_0800(ticks: u64) -> String {
    let secs = (ticks / 10_000_000) as i64 - FILETIME_EPOCH_DIFF_SECS;
    format_unix_timestamp(secs, 0, 'T', "+08:00")
}

fn format_instrument(name: Option<&str>, model: Option<&str>) -> Option<String> {
    if let Some(m) = model.filter(|s| !s.is_empty()) {
        Some(format!("Thermo {m}"))
    } else {
        name.filter(|s| !s.is_empty()).map(str::to_owned)
    }
}

fn row_from_parsed(r: &ParsedSeqRow) -> ThermoRow {
    ThermoRow {
        sample_name: r.sample_name.clone(),
        sample_id: r.sample_id.clone(),
        method: file_name(&r.instrument_method).to_owned(),
        data_file: file_name(&r.data_file).to_owned(),
        vial: r.vial.clone(),
    }
}

fn logins_set(logins: &[String]) -> BTreeSet<String> {
    logins
        .iter()
        .map(|s| s.split('\0').next().unwrap_or("").to_owned())
        .collect()
}

/// Parses the header, sample row, scan count, and instrument model from a Thermo `.raw` buffer
/// (full file or leading prefix for ranged reads) using the shared v66 parser.
pub fn parse_run(data: &[u8]) -> Result<ThermoFile> {
    if let Ok(doc) = parse_raw_document(data) {
        let ms = doc.controllers.iter().find(|c| c.kind == 0);
        return Ok(ThermoFile {
            first: format_filetime_plus_0800(doc.audit_first_ticks),
            second: format_filetime_plus_0800(doc.audit_second_ticks),
            logins: logins_set(&doc.audit_logins),
            rows: doc.rows.iter().map(row_from_parsed).collect(),
            instrument: ms.and_then(|c| format_instrument(Some(&c.inst_name), Some(&c.inst_model))),
            scans: ms.map_or(0, |c| c.scan_count),
            minutes: ms.map(|c| c.minutes),
        });
    }
    let prefix = parser::parse_run_prefix(data)?;
    Ok(ThermoFile {
        first: format_filetime_plus_0800(prefix.first_ticks),
        second: format_filetime_plus_0800(prefix.second_ticks),
        logins: logins_set(&prefix.logins),
        rows: vec![row_from_parsed(&prefix.row)],
        instrument: format_instrument(prefix.inst_name.as_deref(), prefix.inst_model.as_deref()),
        scans: prefix.scans,
        minutes: prefix.minutes,
    })
}

/// Parses the header and all sample rows from a Thermo `.sld` sequence file using the shared
/// byte-complete v66 parser.
pub fn parse_sequence(data: &[u8]) -> Result<ThermoFile> {
    let doc = parse_sld_document(data)?;
    Ok(ThermoFile {
        first: format_filetime_plus_0800(doc.audit_first_ticks),
        second: format_filetime_plus_0800(doc.audit_second_ticks),
        logins: logins_set(&doc.audit_logins),
        rows: doc.rows.iter().map(row_from_parsed).collect(),
        instrument: None,
        scans: 0,
        minutes: None,
    })
}

/// Returns the `(offset, length)` byte ranges to read scan bounds and index pointers from an MS run header.
pub fn ms_header_ranges(header_offset: u64) -> Result<((u64, usize), (u64, usize))> {
    let bounds_off = header_offset.checked_add(8).ok_or_else(truncated)?;
    let index_off = header_offset
        .checked_add(SCAN_INDEX_OFF as u64)
        .ok_or_else(truncated)?;
    Ok(((bounds_off, 8), (index_off, 16)))
}

/// Decodes the 8-byte scan bounds and 16-byte index/data pointers into `(index_offset, index_bytes, data_offset)`.
pub fn decode_scan_range(bounds: &[u8], pointers: &[u8]) -> Result<(u64, usize, u64)> {
    let first = read_u32_le(bounds, 0).ok_or_else(truncated)?;
    let last = read_u32_le(bounds, 4).ok_or_else(truncated)?;
    let index_offset = read_u64_le(pointers, 0).ok_or_else(truncated)?;
    let data_offset = read_u64_le(pointers, 8).ok_or_else(truncated)?;
    let count = if last != 0 && last >= first {
        u64::from(last) - u64::from(first) + 1
    } else {
        0
    };
    let count_usize = usize::try_from(count).map_err(|_| truncated())?;
    let index_bytes = count_usize
        .checked_mul(SCAN_ENTRY_LEN)
        .ok_or_else(truncated)?;
    Ok((index_offset, index_bytes, data_offset))
}

/// Returns the mass spectrometer run header file offset (controller type 0), if present.
pub fn ms_header_offset(data: &[u8]) -> Result<Option<u64>> {
    Ok(parser::parse_run_prefix(data)?.ms_header_offset)
}

/// Decodes raw 88-byte scan index entries into retention times (min), TIC values, and peak offsets.
pub fn decode_scan_index(entries: &[u8], data_offset: u64) -> Result<ThermoScans> {
    if !entries.len().is_multiple_of(SCAN_ENTRY_LEN) {
        return Err(InstrumentError::InvalidThermo(
            "scan index byte length is not a multiple of 88".to_owned(),
        ));
    }
    let count = entries.len() / SCAN_ENTRY_LEN;
    let mut minutes = Vec::with_capacity(count);
    let mut tic = Vec::with_capacity(count);
    let mut offsets = Vec::with_capacity(count);

    for i in 0..count {
        let base = i * SCAN_ENTRY_LEN;
        minutes.push(read_f64_le(entries, base + 24).ok_or_else(truncated)?);
        tic.push(read_f64_le(entries, base + 32).ok_or_else(truncated)?);
        offsets.push(read_u64_le(entries, base + 72).ok_or_else(truncated)?);
    }

    Ok(ThermoScans {
        minutes,
        tic,
        offsets,
        data_offset,
    })
}

/// Decodes a 56-byte scan peak record into `(relative_start, byte_len)`.
pub fn decode_peak_record(record: &[u8]) -> Result<(u32, u32)> {
    if record.len() < PEAK_RECORD_LEN {
        return Err(truncated());
    }
    let start = read_u32_le(record, 20).ok_or_else(truncated)?;
    let size = read_u32_le(record, 48).ok_or_else(truncated)?;
    Ok((start, size))
}

/// Decodes packed little-endian `f32` `(m/z, intensity)` peak pairs.
pub fn decode_peak_pairs(bytes: &[u8]) -> Result<(Vec<f64>, Vec<f64>)> {
    if !bytes.len().is_multiple_of(8) {
        return Err(InstrumentError::InvalidThermo(
            "peak pairs byte length is not a multiple of 8".to_owned(),
        ));
    }
    let n = bytes.len() / 8;
    let mut mz = Vec::with_capacity(n);
    let mut intensity = Vec::with_capacity(n);
    for i in 0..n {
        let base = i * 8;
        mz.push(f64::from(read_f32_le(bytes, base).ok_or_else(truncated)?));
        intensity.push(f64::from(
            read_f32_le(bytes, base + 4).ok_or_else(truncated)?,
        ));
    }
    Ok((mz, intensity))
}

/// Parses a complete Thermo Finnigan `.raw` file into a unified [`InstrumentReading`].
pub fn read_raw(data: &[u8]) -> Result<InstrumentReading> {
    let doc = parse_raw_document(data)?;
    let ms = doc.controllers.iter().find(|c| c.kind == 0);
    let mut traces = Vec::new();
    if let Some(ctrl) = ms
        && !ctrl.scans.is_empty()
    {
        let points = ctrl
            .scans
            .iter()
            .map(|&(rt, tic, _, _)| (rt, tic))
            .collect();
        traces.push(Trace {
            label: "TIC".to_owned(),
            x_unit: "min".to_owned(),
            y_unit: "counts".to_owned(),
            points,
        });
    }

    let first_row = doc.rows.first().map(row_from_parsed);
    Ok(InstrumentReading {
        technique: Technique::LcMs,
        vendor_format: VendorFormat::ThermoRaw,
        acquired_at: Some(format_filetime_plus_0800(doc.audit_second_ticks)),
        sample_name: first_row
            .as_ref()
            .map(|r| r.sample_name.clone())
            .filter(|s| !s.is_empty()),
        instrument: ms.and_then(|c| format_instrument(Some(&c.inst_name), Some(&c.inst_model))),
        method: InstrumentMethod {
            name: first_row
                .as_ref()
                .map(|r| r.method.clone())
                .filter(|s| !s.is_empty()),
            ..InstrumentMethod::default()
        },
        traces,
        ..InstrumentReading::default()
    })
}

fn truncated() -> InstrumentError {
    InstrumentError::InvalidThermo("Finnigan file truncated".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ms_header_ranges_and_decode_scan_range_match_layout() {
        let ((b_off, b_len), (p_off, p_len)) = ms_header_ranges(1000).expect("ranges");
        assert_eq!((b_off, b_len), (1008, 8));
        assert_eq!((p_off, p_len), (1000 + SCAN_INDEX_OFF as u64, 16));

        let mut bounds = Vec::new();
        bounds.extend_from_slice(&1u32.to_le_bytes());
        bounds.extend_from_slice(&10u32.to_le_bytes());
        let mut pointers = Vec::new();
        pointers.extend_from_slice(&4096u64.to_le_bytes());
        pointers.extend_from_slice(&8192u64.to_le_bytes());
        assert_eq!(
            decode_scan_range(&bounds, &pointers).expect("scan range"),
            (4096, 10 * SCAN_ENTRY_LEN, 8192)
        );
    }
}
