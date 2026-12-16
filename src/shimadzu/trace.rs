use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::binary::{
    is_ascii_digits, latin_1, read_f64_le, read_i32_le, read_u16_le, read_u32_le, round_digits,
};
use crate::error::{Error, Kind, Result};
use crate::ole::{self, CompoundFile, ReadAt, StreamInfo};
use crate::types::{Peak, Trace, VendorFormat};

use super::stream_names;

const PROCESSED_STORAGE: &str = "LSS Data Processing";
const ORIGINAL_STORAGE: &str = "LSS Data Processing Original";
const MAX_PLOT_STREAM: &str = "PDA 3D Raw Data/Max Plot";
const MAX_PLOT_STATUS: &str = "PDA 3D Raw Data/Max Plot Status";
const CHANNEL_PREFIX: &str = "LSS Raw Data/Chromatogram Ch";
const CHANNEL_STATUS: &str = "LSS Raw Data/Chromatogram Status";

pub(super) const TRACE_HEADER_LEN: usize = 24;
const PEAK_RECORD_MIN_LEN: usize = 32;
const STATUS_RECORD_LEN: usize = 64;

pub(super) fn chromatograms(ole: &CompoundFile<'_>) -> Result<Vec<Trace>> {
    chromatogram_streams(stream_names(ole.streams()), |name| Ok(ole.stream(name)))
}

pub(crate) fn chromatograms_ranged(src: &mut impl ReadAt) -> Result<Vec<Trace>> {
    let streams = ole::read_streams(src)?;
    let by_name: BTreeMap<&str, &StreamInfo> =
        streams.iter().map(|s| (s.name.as_str(), s)).collect();
    let mut prefetched = Vec::new();
    chromatogram_streams(streams.iter().map(|s| s.name.as_str()), |name| {
        let Some(&stream) = by_name.get(name) else {
            return Ok(None);
        };
        let family = TraceFamily::of(name);
        if !prefetched.contains(&family) {
            src.prefetch(&family.extents(&streams))?;
            prefetched.push(family);
        }
        Ok(Some(Cow::Owned(ole::read_stream(src, stream)?)))
    })
}

pub(super) fn parse_peak_table(stream: &[u8]) -> Vec<Peak> {
    if stream.len() < 8 {
        return Vec::new();
    }
    let (count_raw, header) = if stream.starts_with(b"VER1") {
        if stream.len() < 20 {
            return Vec::new();
        }
        (read_i32_le(stream, 4).unwrap_or(0), 20usize)
    } else {
        (read_i32_le(stream, 0).unwrap_or(0), 8usize)
    };

    if count_raw <= 0 {
        return Vec::new();
    }
    let count = count_raw as usize;
    let record_size = (stream.len() - header) / count;
    if record_size < PEAK_RECORD_MIN_LEN {
        return Vec::new();
    }

    let Some(rows) = (0..count)
        .map(|i| {
            let base = header + i * record_size;
            Some((
                read_i32_le(stream, base + 4)?,
                read_f64_le(stream, base + 8)?,
                read_f64_le(stream, base + 24)?,
            ))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Vec::new();
    };
    let total_area = rows.iter().fold(0.0, |total, &(_, area, _)| total + area);
    let denom = if total_area != 0.0 { total_area } else { 1.0 };
    rows.into_iter()
        .map(|(rt_ms, area, height)| Peak {
            rt_min: Some(round_digits(f64::from(rt_ms) / 60_000.0, 3)),
            area: Some(area),
            area_pct: Some(round_digits(area / denom * 100.0, 2)),
            height: Some(height),
            ..Peak::default()
        })
        .collect()
}

pub(super) fn decode_deltas(sub_block: &[u8], base: usize) -> Result<Vec<i64>> {
    let mut out = Vec::with_capacity(sub_block.len());
    let mut acc = 0i64;
    let mut i = 0usize;

    while i < sub_block.len() {
        let lead = sub_block[i];
        if lead == 0x82 {
            i += 1;
            continue;
        }
        let digit = lead >> 4;
        if digit >= 8 {
            return Err(
                bad_trace(format!("delta sign digit {digit} exceeds 4-byte encoding")).at(base + i),
            );
        }
        let size = 1 + usize::from(digit / 2);
        let Some(tail) = sub_block.get(i + 1..i + size) else {
            return Err(Error::invalid(
                VendorFormat::ShimadzuLcd,
                Kind::Truncated {
                    need: size,
                    have: sub_block.len() - i,
                },
            )
            .at(base + i));
        };
        let raw = tail
            .iter()
            .fold(i64::from(lead & 0x0F), |raw, &b| (raw << 8) | i64::from(b));
        let delta = if digit % 2 == 1 {
            raw - (1i64 << (8 * size - 4))
        } else {
            raw
        };
        acc += delta;
        out.push(acc);
        i += size;
    }

    Ok(out)
}

pub(super) fn parse_trace(stream: &[u8]) -> Result<(Vec<f64>, Vec<i64>)> {
    let interval_ms = read_u32_le(stream, 4).unwrap_or(0);
    let count = read_u32_le(stream, 8).unwrap_or(0) as usize;
    let declared_len = read_i32_le(stream, 12).unwrap_or(0);
    let end = usize::try_from(declared_len)
        .map_err(|_| bad_trace(format!("negative byte length {declared_len}")).at(12))?
        .min(stream.len());

    let mut values = Vec::with_capacity(count.min(65_536));
    let mut pos = TRACE_HEADER_LEN;

    while values.len() < count && pos + 2 <= end {
        let block_len = read_u16_le(stream, pos).unwrap_or(0) as usize;
        let block_end = (pos + 2 + block_len).min(stream.len());
        if pos + 2 > block_end {
            break;
        }
        let sub = decode_deltas(&stream[pos + 2..block_end], pos + 2)?;
        values.extend_from_slice(&sub);
        pos = pos.saturating_add(block_len + 4);
    }

    values.truncate(count);
    let step_min = f64::from(interval_ms) / 60_000.0;
    let minutes = (0..values.len()).map(|idx| idx as f64 * step_min).collect();
    Ok((minutes, values))
}

fn bad_trace(text: String) -> Error {
    Error::invalid(VendorFormat::ShimadzuLcd, Kind::malformed(text))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TraceFamily {
    Pda,
    Channels,
    Other,
}

impl TraceFamily {
    fn of(name: &str) -> Self {
        if name == MAX_PLOT_STREAM || name == MAX_PLOT_STATUS {
            Self::Pda
        } else if name == CHANNEL_STATUS || channel_number(name).is_some() {
            Self::Channels
        } else {
            Self::Other
        }
    }

    fn extents(self, streams: &[StreamInfo]) -> Vec<(usize, usize)> {
        streams
            .iter()
            .filter(|s| Self::of(&s.name) == self)
            .flat_map(|s| s.extents.iter().copied())
            .collect()
    }
}

fn channel_number(name: &str) -> Option<usize> {
    let suffix = name.strip_prefix(CHANNEL_PREFIX)?;
    if !is_ascii_digits(suffix.as_bytes()) {
        return None;
    }
    suffix.parse::<usize>().ok().filter(|&n| n > 0)
}

fn chromatogram_streams<'a>(
    names: impl Iterator<Item = &'a str>,
    mut stream: impl FnMut(&str) -> Result<Option<Cow<'a, [u8]>>>,
) -> Result<Vec<Trace>> {
    if let Some(pda) = read_channel_trace(
        &mut stream,
        MAX_PLOT_STREAM,
        MAX_PLOT_STATUS,
        0,
        "Max absorbance",
    )? {
        return Ok(vec![pda]);
    }

    let mut channels: Vec<_> = names
        .filter_map(|name| Some((channel_number(name)?, name)))
        .collect();
    channels.sort_by_key(|(n, _)| *n);

    let mut traces = Vec::new();
    for (n, stream_name) in channels {
        let label = format!("Ch{n}");
        if let Some(trace) =
            read_channel_trace(&mut stream, stream_name, CHANNEL_STATUS, n - 1, &label)?
        {
            traces.push(trace);
        }
    }
    Ok(traces)
}

fn read_channel_trace<'a>(
    mut stream: impl FnMut(&str) -> Result<Option<Cow<'a, [u8]>>>,
    stream_name: &str,
    status_name: &str,
    status_index: usize,
    base_label: &str,
) -> Result<Option<Trace>> {
    let Some(raw_stream) = stream(stream_name)?.filter(|bytes| bytes.len() > TRACE_HEADER_LEN)
    else {
        return Ok(None);
    };
    let (minutes, raw_values) =
        parse_trace(&raw_stream).map_err(|err| err.in_file(stream_name.to_owned()))?;
    if raw_values.is_empty() {
        return Ok(None);
    }

    let (scale, unit) = stream(status_name)?
        .and_then(|status| parse_status_record(&status, status_index))
        .unwrap_or((1.0, String::new()));

    let (label, y_unit) = if unit.is_empty() {
        (base_label.to_owned(), "intensity".to_owned())
    } else {
        (format!("{base_label} ({unit})"), unit)
    };
    let points = minutes
        .into_iter()
        .zip(raw_values.into_iter().map(|v| (v as f64) * scale))
        .collect();

    Ok(Some(Trace {
        label,
        x_unit: "min".to_owned(),
        y_unit,
        points,
        ..Trace::default()
    }))
}

fn parse_status_record(status: &[u8], index: usize) -> Option<(f64, String)> {
    let start = index.checked_mul(STATUS_RECORD_LEN)?;
    let record = status.get(start..start + STATUS_RECORD_LEN)?;
    let cf = read_f64_le(record, 16)?;
    let vf = read_f64_le(record, 32)?;
    let cf_norm = if cf > 0.0 { cf } else { 1.0 };
    let vf_norm = if vf > 0.0 { vf } else { 1.0 };
    let unit_bytes = record[40..].split(|&b| b == 0).next().unwrap_or(&[]);
    Some((cf_norm / vf_norm, latin_1(unit_bytes).trim().to_owned()))
}

pub(super) fn read_best_peaks(ole: &CompoundFile<'_>) -> Vec<Peak> {
    let mut tables: Vec<&str> = stream_names(ole.streams())
        .filter_map(|path| {
            let name = path.strip_prefix(PROCESSED_STORAGE)?.strip_prefix('/')?;
            (!name.contains('/') && name.starts_with("PT-")).then_some(name)
        })
        .collect();
    tables.sort_unstable();

    let Some(chosen) = tables
        .iter()
        .find(|t| t.ends_with(".1"))
        .or_else(|| tables.first())
    else {
        return Vec::new();
    };

    for storage in [PROCESSED_STORAGE, ORIGINAL_STORAGE] {
        let full = format!("{storage}/{chosen}");
        if let Some(bytes) = ole.stream(&full) {
            let peaks = parse_peak_table(&bytes);
            if !peaks.is_empty() {
                return peaks;
            }
        }
    }
    Vec::new()
}
