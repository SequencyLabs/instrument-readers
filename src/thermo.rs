//! Pure-Rust byte-complete reader and by-field mask selector for Thermo Finnigan v66 `.raw` runs
//! and `.sld` sequence files.
//!
//! Walks every section of a v66 `.raw` run or `.sld` sequence from byte 0 to EOF, assigning every
//! byte to a typed [`FieldKind`] (including embedded OLE2 method files, auxiliary/status
//! controllers, scan data packets, scan index, trailers, and tune data). See `src/thermo/README.md`
//! for the full binary specification.
//!
//! [`read_raw_document`] decodes the full measurement into a typed [`ThermoRawDocument`]: every
//! scan with its arrays, and every controller's status log as channels.
//!
//! Also provides Python-facing metadata views (`parse_run`, `parse_run_head`, `parse_sequence`,
//! `read_raw`) and
//! ranged-read helpers (`ms_header_offset`, `ms_header_ranges`, `decode_scan_range`,
//! `decode_scan_index`, `decode_peak_record`, `decode_peak_pairs`) built on the single shared
//! parser in `src/thermo/parser.rs`.

use std::collections::{BTreeMap, BTreeSet};

mod cursor;
pub mod document;
pub mod mask;
mod parser;
mod schema;
mod types;

pub use document::{ThermoRawDocument, read_raw_document};
pub use mask::{MaskedField, select_fields_to_mask};
pub use parser::{parse_document, parse_raw_document, parse_sld_document};
pub use types::{
    ByteSpan, Domain, FILE_HEADER_LEN, FILE_TYPE_METHOD, FILE_TYPE_RAW, FILE_TYPE_SLD, FieldKind,
    GenericField, GenericValue, INJECTION_LEN, PEAK_RECORD_LEN, ParsedController,
    ParsedInjectionData, ParsedMethodFile, ParsedOleStream, ParsedReaction, ParsedScan,
    ParsedScanEvent, ParsedSeqRow, ParsedThermo, RUN_HEADER_LEN, RUN_HEADER_SCAN_BOUNDS,
    RUN_HEADER_SCAN_POINTERS, SCAN_ENTRY_LEN, StringEncoding, StringField, StringRole, ThermoKind,
    VERSION, domain,
};

use crate::binary::{file_name, format_unix_timestamp};
use crate::error::{InstrumentError, Result};
use crate::types::{InstrumentMethod, InstrumentReading, Technique, Trace, VendorFormat};

pub const MAGIC: &[u8] = types::MAGIC;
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

/// One strongest ion extracted from a Thermo GC-MS `.raw` run (strictly numeric).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct ThermoIon {
    pub mz: f64,
    pub rel_intensity: f64,
    pub rt_min: f64,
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

fn row_from_document(s: &document::Sample) -> ThermoRow {
    ThermoRow {
        sample_name: s.sample_name.as_str().to_owned(),
        sample_id: s.sample_id.as_str().to_owned(),
        method: file_name(s.instrument_method.as_str()).to_owned(),
        data_file: file_name(s.data_file.as_str()).to_owned(),
        vial: s.vial.as_str().to_owned(),
    }
}

fn ms_controller(doc: &ThermoRawDocument) -> Option<&document::Controller> {
    doc.controllers
        .iter()
        .find(|c| c.kind == document::ControllerKind::MassSpectrometer)
}

fn instrument_of(c: &document::Controller) -> Option<String> {
    format_instrument(
        Some(c.instrument.name.as_str()),
        Some(c.instrument.model.as_str()),
    )
}

fn logins_set(logins: &[String]) -> BTreeSet<String> {
    logins
        .iter()
        .map(|s| s.split('\0').next().unwrap_or("").to_owned())
        .collect()
}

/// Parses the header, sample row, scan count, and instrument model of a whole Thermo `.raw` run
/// through its typed document. A file the document refuses, including one cut short, fails with
/// the document's error. [`parse_run_head`] reads a buffer that may stop early.
pub fn parse_run(data: &[u8]) -> Result<ThermoFile> {
    let doc = read_raw_document(data)?;
    let ms = ms_controller(&doc);
    let logins: Vec<String> = doc
        .audit_logins
        .iter()
        .map(|t| t.as_str().to_owned())
        .collect();
    Ok(ThermoFile {
        first: format_filetime_plus_0800(doc.audit_filetimes[0]),
        second: format_filetime_plus_0800(doc.audit_filetimes[1]),
        logins: logins_set(&logins),
        rows: vec![row_from_document(&doc.sample)],
        instrument: ms.and_then(instrument_of),
        scans: ms.map_or(0, |c| types::scan_count(c.first_scan, c.last_scan)),
        minutes: ms
            .and_then(|c| c.run.as_ref())
            .map(|r| (r.start_time.value, r.end_time.value)),
    })
}

/// Parses the same fields as [`parse_run`] from only a run's leading headers: the `FileHeader`,
/// sample row, `RawFileInfo` and the MS `RunHeader` and `InstID`, where the buffer holds them. It
/// reads neither scans nor logs, so it also reads a run cut short, and it vouches for nothing
/// past those headers. A caller that needs the measurement reads the document.
pub fn parse_run_head(data: &[u8]) -> Result<ThermoFile> {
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
    let bounds_off = header_offset
        .checked_add(types::RUN_HEADER_SCAN_BOUNDS as u64)
        .ok_or_else(truncated)?;
    let index_off = header_offset
        .checked_add(types::RUN_HEADER_SCAN_POINTERS as u64)
        .ok_or_else(truncated)?;
    Ok(((bounds_off, 8), (index_off, 16)))
}

/// Decodes the 8-byte scan bounds and 16-byte index/data pointers into `(index_offset, index_bytes, data_offset)`.
pub fn decode_scan_range(bounds: &[u8], pointers: &[u8]) -> Result<(u64, usize, u64)> {
    if bounds.len() < 8 || pointers.len() < 16 {
        return Err(truncated());
    }
    let mut state = cursor::ParseState::default();
    let scan_bounds = types::ScanBounds::read(&mut cursor::Cursor::new(bounds, 0, 8, &mut state))?;
    let scan_pointers =
        types::ScanPointers::read(&mut cursor::Cursor::new(pointers, 0, 16, &mut state))?;
    let index_bytes = (scan_bounds.count() as usize)
        .checked_mul(SCAN_ENTRY_LEN)
        .ok_or_else(truncated)?;
    Ok((
        scan_pointers.index_addr,
        index_bytes,
        scan_pointers.data_addr,
    ))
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

    let mut state = cursor::ParseState::default();
    let mut cur = cursor::Cursor::new(entries, 0, entries.len(), &mut state);
    for _ in 0..count {
        let e = types::IndexEntry::read(&mut cur)?;
        minutes.push(e.start_time_min);
        tic.push(e.total_ion_current);
        offsets.push(e.packet_offset);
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
    let mut state = cursor::ParseState::default();
    let header = types::PacketHeader::read(&mut cursor::Cursor::new(
        record,
        0,
        PEAK_RECORD_LEN,
        &mut state,
    ))?;
    Ok((header.peaks_start, header.peaks_bytes))
}

/// Decodes packed little-endian `f32` `(m/z, intensity)` peak pairs.
pub fn decode_peak_pairs(bytes: &[u8]) -> Result<(Vec<f64>, Vec<f64>)> {
    let (mz, intensity) = types::peak_pairs(bytes).ok_or_else(|| {
        InstrumentError::InvalidThermo("peak pairs byte length is not a multiple of 8".to_owned())
    })?;
    Ok((
        mz.into_iter().map(f64::from).collect(),
        intensity.into_iter().map(f64::from).collect(),
    ))
}

/// Parses a complete Thermo Finnigan `.raw` file into a unified [`InstrumentReading`].
pub fn read_raw(data: &[u8]) -> Result<InstrumentReading> {
    let doc = read_raw_document(data)?;
    let ms = ms_controller(&doc);
    let mut traces = Vec::new();
    if let Some(scans) = ms.and_then(|c| c.ms.as_ref()).map(|m| &m.scans)
        && !scans.is_empty()
    {
        traces.push(Trace {
            label: "TIC".to_owned(),
            x_unit: "min".to_owned(),
            y_unit: "counts".to_owned(),
            points: scans
                .iter()
                .map(|s| (s.start_time.value, s.total_ion_current.value))
                .collect(),
        });
    }

    let row = row_from_document(&doc.sample);
    Ok(InstrumentReading {
        technique: Technique::LcMs,
        vendor_format: VendorFormat::ThermoRaw,
        acquired_at: Some(format_filetime_plus_0800(doc.audit_filetimes[1])),
        sample_name: Some(row.sample_name).filter(|s| !s.is_empty()),
        instrument: ms.and_then(instrument_of),
        method: InstrumentMethod {
            name: Some(row.method).filter(|s| !s.is_empty()),
            ..InstrumentMethod::default()
        },
        traces,
        ..InstrumentReading::default()
    })
}

fn sparse_median(entries: &[(usize, f64)], n: usize) -> f64 {
    let zeros = n.saturating_sub(entries.len());
    if zeros > n / 2 {
        return 0.0;
    }
    let mut vals: Vec<f64> = entries.iter().map(|&(_, v)| v).collect();
    vals.sort_by(f64::total_cmp);
    let at = |k: usize| {
        if k < zeros { 0.0 } else { vals[k - zeros] }
    };
    if n % 2 == 1 {
        at(n / 2)
    } else {
        0.5 * (at(n / 2 - 1) + at(n / 2))
    }
}

/// Extracts up to `max_ions` strongest background-subtracted ions from a Thermo GC-MS `.raw` run,
/// mirroring `sequency_engine.instruments.ms.strongest_ions` (0.1 Da binning, median subtraction,
/// 5-scan smoothing, 1.5 Da deduplication).
pub fn strongest_ions(data: &[u8], max_ions: usize) -> Result<Vec<ThermoIon>> {
    const SMOOTH: usize = 5;
    const SKIP_START_MIN: f64 = 0.3;
    const SKIP_END_FRAC: f64 = 0.1;
    const MIN_MZ_GAP: f64 = 1.5;

    if max_ions == 0 {
        return Ok(Vec::new());
    }
    let doc = read_raw_document(data)?;
    let Some(scans) = ms_controller(&doc)
        .and_then(|c| c.ms.as_ref())
        .map(|m| &m.scans)
    else {
        return Ok(Vec::new());
    };
    let n = scans.len();
    if n == 0 {
        return Ok(Vec::new());
    }

    let rt: Vec<f64> = scans.iter().map(|s| s.start_time.value).collect();
    let max_rt = rt.iter().copied().fold(f64::NEG_INFINITY, f64::max);

    let mut bins: BTreeMap<i64, Vec<(usize, f64)>> = BTreeMap::new();
    for (scan_idx, scan) in scans.iter().enumerate() {
        for (&mz, &intensity) in scan.mz.values.iter().zip(&scan.intensity.values) {
            let mz_f = f64::from(mz);
            let int_f = f64::from(intensity);
            if !mz_f.is_finite() || !int_f.is_finite() || int_f <= 0.0 {
                continue;
            }
            let bin = (mz_f * 10.0).round() as i64;
            let list = bins.entry(bin).or_default();
            if let Some(last) = list.last_mut()
                && last.0 == scan_idx
            {
                last.1 += int_f;
            } else {
                list.push((scan_idx, int_f));
            }
        }
    }

    let mut candidates: Vec<(f64, f64, f64)> = Vec::with_capacity(bins.len());
    if n >= SMOOTH {
        let smooth_len = n - SMOOTH + 1;
        let max_keep_rt = max_rt * (1.0 - SKIP_END_FRAC);
        let kept: Vec<usize> = (0..smooth_len)
            .filter(|&j| {
                let t = rt[j + SMOOTH / 2];
                t >= SKIP_START_MIN && t <= max_keep_rt
            })
            .collect();
        let mut rise = vec![0.0; n];
        for (bin, entries) in bins {
            let median = sparse_median(&entries, n);
            rise.fill(-median);
            for &(idx, val) in &entries {
                rise[idx] = val - median;
            }
            let mut window: f64 = rise[..SMOOTH].iter().sum();
            let mut best_height = f64::NEG_INFINITY;
            let mut best_rt = 0.0;
            let use_kept = !kept.is_empty();
            let mut next_kept = 0;
            for j in 0..smooth_len {
                if j > 0 {
                    window += rise[j + SMOOTH - 1] - rise[j - 1];
                }
                let include = if use_kept {
                    if next_kept < kept.len() && kept[next_kept] == j {
                        next_kept += 1;
                        true
                    } else {
                        false
                    }
                } else {
                    true
                };
                if include {
                    let avg = window / (SMOOTH as f64);
                    if avg > best_height {
                        best_height = avg;
                        best_rt = rt[j + SMOOTH / 2];
                    }
                }
            }
            if best_height > 0.0 {
                candidates.push((bin as f64 / 10.0, best_height, best_rt));
            }
        }
    } else {
        for (bin, entries) in bins {
            let mut best_height = 0.0;
            let mut best_rt = 0.0;
            for &(idx, val) in &entries {
                if val > best_height {
                    best_height = val;
                    best_rt = rt[idx];
                }
            }
            if best_height > 0.0 {
                candidates.push((bin as f64 / 10.0, best_height, best_rt));
            }
        }
    }

    candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.total_cmp(&b.0)));

    let mut picked: Vec<(f64, f64, f64)> = Vec::with_capacity(max_ions.min(candidates.len()));
    for (mz, height, apex_rt) in candidates {
        if picked.len() == max_ions {
            break;
        }
        if picked.iter().all(|&(m, _, _)| (mz - m).abs() >= MIN_MZ_GAP) {
            picked.push((mz, height, apex_rt));
        }
    }

    let Some(&(_, top_height, _)) = picked.first() else {
        return Ok(Vec::new());
    };
    Ok(picked
        .into_iter()
        .map(|(mz, height, rt_min)| ThermoIon {
            mz,
            rel_intensity: 100.0 * height / top_height,
            rt_min,
        })
        .collect())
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
        assert_eq!(
            (p_off, p_len),
            (1000 + types::RUN_HEADER_SCAN_POINTERS as u64, 16)
        );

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
