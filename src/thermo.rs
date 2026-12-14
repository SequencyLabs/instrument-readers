use std::borrow::Cow;
use std::collections::BTreeSet;

mod cursor;
mod ions;
mod mask;
mod parser;
mod types;

pub(crate) use mask::select_fields_to_mask;
pub(crate) use parser::{parse_document, parse_raw_document, parse_sld_document};
pub(crate) use types::PEAK_RECORD_LEN;
use types::{ParsedController, ParsedRaw, ParsedSeqRow};
pub(crate) use types::{ParsedThermo, SCAN_ENTRY_LEN};

use crate::binary::{FILETIME_UNIX_EPOCH_SECS, file_name, format_unix_timestamp};
use crate::error::{Error, Kind, Result};
use crate::ole::ReadAt;
use crate::types::{InstrumentMethod, InstrumentReading, Technique, Trace, VendorFormat};

pub(crate) const MAGIC: &[u8] = types::MAGIC;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ByteRange {
    pub(crate) offset: u64,
    pub(crate) len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MsHeader {
    pub(crate) bounds: ByteRange,
    pub(crate) pointers: ByteRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScanRange {
    pub(crate) index: ByteRange,
    pub(crate) data_offset: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ThermoScans {
    pub(crate) minutes: Vec<f64>,
    pub(crate) tic: Vec<f64>,
    pub(crate) offsets: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ThermoPeaks {
    pub(crate) mz: Vec<f64>,
    pub(crate) intensity: Vec<f64>,
}

fn format_filetime_plus_0800(ticks: u64) -> String {
    let secs = (ticks / 10_000_000) as i64 - FILETIME_UNIX_EPOCH_SECS;
    format_unix_timestamp(secs, 0, 'T', "+08:00")
}

fn format_instrument(name: &str, model: &str) -> Option<String> {
    if model.is_empty() {
        (!name.is_empty()).then(|| name.to_owned())
    } else {
        Some(format!("Thermo {model}"))
    }
}

fn present(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

fn row_reading(r: &ParsedSeqRow) -> InstrumentReading {
    InstrumentReading {
        vendor_format: VendorFormat::ThermoRaw,
        sample_name: present(&r.sample_name),
        method: InstrumentMethod {
            name: present(file_name(&r.instrument_method)),
            ..InstrumentMethod::default()
        },
        id: present(&r.sample_id),
        data_file: present(file_name(&r.data_file)),
        vial: present(&r.vial),
        ..InstrumentReading::default()
    }
}

const PACKET_LOW_RESOLUTION_TYPE_4: u32 = 24;

fn read_document(data: &[u8]) -> Result<ParsedRaw> {
    let doc = parser::parse_raw_document(data)?;
    let scans = doc.controllers.iter().filter_map(|c| c.ms.as_ref());
    if let Some(packet_type) = scans
        .flat_map(|ms| &ms.scans)
        .map(|s| s.packet_type)
        .find(|&t| t != PACKET_LOW_RESOLUTION_TYPE_4)
    {
        return Err(bad(Kind::unsupported(format!("packet type {packet_type}"))));
    }
    Ok(doc)
}

fn ms_controller(doc: &ParsedRaw) -> Option<&ParsedController> {
    doc.controllers.iter().find(|c| c.ms.is_some())
}

fn logins<'a>(logins: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    logins
        .into_iter()
        .map(|s| {
            s.split_once('\0')
                .map_or(s.as_str(), |(login, _)| login)
                .to_owned()
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn head_reading(head: &[u8]) -> Result<InstrumentReading> {
    let prefix = parser::parse_run_prefix(head)?;
    let mut reading = row_reading(&prefix.row);
    reading.technique = Technique::LcMs;
    reading.acquired_at = Some(format_filetime_plus_0800(prefix.second_ticks));
    reading.instrument = prefix
        .inst_id
        .as_ref()
        .and_then(|(name, model)| format_instrument(name, model));
    reading.method.scans = Some(prefix.scans);
    reading.logins = logins(&prefix.logins);
    Ok(reading)
}

fn tic(points: Vec<(f64, f64)>) -> Option<Trace> {
    (!points.is_empty()).then(|| Trace {
        label: "TIC".to_owned(),
        x_unit: "min".to_owned(),
        y_unit: "counts".to_owned(),
        points,
        ..Trace::default()
    })
}

pub(crate) fn read_sequence(data: &[u8]) -> Result<InstrumentReading> {
    let doc = parse_sld_document(data)?;
    Ok(InstrumentReading {
        vendor_format: VendorFormat::ThermoRaw,
        acquired_at: Some(format_filetime_plus_0800(doc.header.audit_second_ticks)),
        logins: logins(&doc.header.audit_logins),
        runs: doc.rows.iter().map(row_reading).collect(),
        ..InstrumentReading::default()
    })
}

pub(crate) fn ms_header(data: &[u8]) -> Result<Option<MsHeader>> {
    let Some(offset) = parser::parse_run_prefix(data)?.ms_header_offset else {
        return Ok(None);
    };
    let at = |rel: usize, len| -> Result<ByteRange> {
        let offset = offset
            .checked_add(rel as u64)
            .ok_or_else(|| overflow("MS run header offset"))?;
        Ok(ByteRange { offset, len })
    };
    Ok(Some(MsHeader {
        bounds: at(types::RUN_HEADER_SCAN_BOUNDS, 8)?,
        pointers: at(types::RUN_HEADER_SCAN_POINTERS, 16)?,
    }))
}

pub(crate) fn decode_scan_range(bounds: &[u8], pointers: &[u8]) -> Result<ScanRange> {
    within(0, 8, bounds.len())?;
    within(0, 16, pointers.len())?;
    let mut state = cursor::ParseState::default();
    let scan_bounds = types::ScanBounds::read(&mut cursor::Cursor::new(bounds, 0, 8, &mut state))?;
    let scan_pointers =
        types::ScanPointers::read(&mut cursor::Cursor::new(pointers, 0, 16, &mut state))?;
    let len = (scan_bounds.count() as usize)
        .checked_mul(SCAN_ENTRY_LEN)
        .ok_or_else(|| overflow("scan index byte size"))?;
    Ok(ScanRange {
        index: ByteRange {
            offset: scan_pointers.index_addr,
            len,
        },
        data_offset: scan_pointers.data_addr,
    })
}

pub(crate) fn decode_scan_index(entries: &[u8]) -> Result<ThermoScans> {
    if !entries.len().is_multiple_of(SCAN_ENTRY_LEN) {
        return Err(bad(Kind::malformed(format!(
            "scan index of {} bytes is not a multiple of {SCAN_ENTRY_LEN}",
            entries.len()
        ))));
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
    })
}

pub(crate) fn decode_peak_record(record: &[u8]) -> Result<ByteRange> {
    within(0, PEAK_RECORD_LEN, record.len())?;
    let mut state = cursor::ParseState::default();
    let header = types::PacketHeader::read(&mut cursor::Cursor::new(
        record,
        0,
        PEAK_RECORD_LEN,
        &mut state,
    ))?;
    Ok(ByteRange {
        offset: header.peaks_start.into(),
        len: header.peaks_bytes as usize,
    })
}

pub(crate) fn decode_peak_pairs(bytes: &[u8]) -> Result<ThermoPeaks> {
    let (mz, intensity) = types::peak_pairs(bytes).ok_or_else(|| {
        bad(Kind::malformed(format!(
            "peak pairs of {} bytes are not a multiple of 8",
            bytes.len()
        )))
    })?;
    Ok(ThermoPeaks {
        mz: mz.into_iter().map(f64::from).collect(),
        intensity: intensity.into_iter().map(f64::from).collect(),
    })
}

fn read_range<R: ReadAt>(src: &mut R, offset: u64, len: usize) -> Result<R::Bytes> {
    let start = usize::try_from(offset).map_err(|_| overflow("byte offset"))?;
    src.read_at(start, len)
}

fn read_scans(head: &[u8], src: &mut impl ReadAt) -> Result<Option<(ThermoScans, u64)>> {
    let Some(header) = ms_header(head)? else {
        return Ok(None);
    };
    let bounds = read_range(src, header.bounds.offset, header.bounds.len)?;
    let pointers = read_range(src, header.pointers.offset, header.pointers.len)?;
    let range = decode_scan_range(bounds.as_ref(), pointers.as_ref())?;
    let index = read_range(src, range.index.offset, range.index.len)?;
    Ok(Some((
        decode_scan_index(index.as_ref())?,
        range.data_offset,
    )))
}

fn read_scan_peaks(
    src: &mut impl ReadAt,
    data_offset: u64,
    packet_offset: u64,
) -> Result<ThermoPeaks> {
    let at = |rel: u64| {
        data_offset
            .checked_add(rel)
            .ok_or_else(|| overflow("scan packet offset"))
    };
    let record = read_range(src, at(packet_offset)?, PEAK_RECORD_LEN)?;
    let peaks = decode_peak_record(record.as_ref())?;
    decode_peak_pairs(read_range(src, at(peaks.offset)?, peaks.len)?.as_ref())
}

pub(crate) fn read_ranged(head: &[u8], src: &mut impl ReadAt) -> Result<InstrumentReading> {
    let mut reading = head_reading(head)?;
    match read_scans(head, src) {
        Ok(Some((scans, _))) => {
            reading
                .traces
                .extend(tic(scans.minutes.into_iter().zip(scans.tic).collect()))
        }
        Ok(None) | Err(Error::Invalid { .. }) => {}
        Err(err) => return Err(err),
    }
    Ok(reading)
}

pub(crate) fn read_scan(head: &[u8], src: &mut impl ReadAt, scan: usize) -> Result<Trace> {
    let (scans, data_offset) =
        read_scans(head, src)?.ok_or_else(|| bad(Kind::missing("mass spectrometer")))?;
    let &packet = scans
        .offsets
        .get(scan)
        .ok_or_else(|| bad(Kind::missing(format!("scan {scan}"))))?;
    let peaks = read_scan_peaks(src, data_offset, packet)?;
    Ok(Trace {
        label: format!("Scan {scan}"),
        x_unit: "m/z".to_owned(),
        y_unit: "counts".to_owned(),
        points: peaks.mz.into_iter().zip(peaks.intensity).collect(),
        ..Trace::default()
    })
}

pub(crate) fn read_raw(data: &[u8]) -> Result<InstrumentReading> {
    let doc = read_document(data)?;
    let mut reading = head_reading(data)?;
    if let Some(scans) = ms_controller(&doc)
        .and_then(|c| c.ms.as_ref())
        .map(|m| &m.scans)
    {
        reading.traces.extend(tic(scans
            .iter()
            .map(|s| (s.start_time_min, s.total_ion_current))
            .collect()));
    }
    reading.peaks = ions::strongest_ions(&doc, 15);
    Ok(reading)
}

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::ThermoRaw, kind)
}

fn err(at: usize, text: impl Into<Cow<'static, str>>) -> Error {
    bad(Kind::malformed(text)).at(at)
}

fn unsupported(at: usize, text: impl Into<Cow<'static, str>>) -> Error {
    bad(Kind::unsupported(text)).at(at)
}

fn overflow(what: &str) -> Error {
    bad(Kind::malformed(format!("{what} overflows")))
}

fn within(start: usize, need: usize, len: usize) -> Result<usize> {
    start
        .checked_add(need)
        .filter(|&end| end <= len)
        .ok_or_else(|| {
            bad(Kind::Truncated {
                need,
                have: len.saturating_sub(start),
            })
            .at(start)
        })
}

#[cfg(test)]
mod tests;
