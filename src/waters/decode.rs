//! Binary `_FUNC*.IDX` and `_FUNC*.DAT` decoders for Waters MassLynx `.raw` acquisitions.

use crate::binary::{read_f32_le, read_i16_le, read_u16_le, read_u32_le, read_u64_le};
use crate::error::{InstrumentError, Result};
use crate::numpy::{argmax, pairwise_sum};

use super::{IDX_RECORD_LEN, MAX_MATRIX_CELLS};

#[derive(Clone, Copy)]
pub(super) enum DatFormat {
    Dat2,
    Dat4,
    Dat6,
    Dat8,
}

impl DatFormat {
    pub(super) const fn from_bytes_per_pair(n: usize) -> Option<Self> {
        match n {
            2 => Some(Self::Dat2),
            4 => Some(Self::Dat4),
            6 => Some(Self::Dat6),
            8 => Some(Self::Dat8),
            _ => None,
        }
    }

    pub(super) const fn record_len(self) -> usize {
        match self {
            Self::Dat2 => 2,
            Self::Dat4 => 4,
            Self::Dat6 => 6,
            Self::Dat8 => 8,
        }
    }

    fn intensity(self, record: &[u8]) -> f64 {
        match self {
            Self::Dat2 => decode_dat2_value(read_u16_le(record, 0).unwrap_or(0)),
            Self::Dat4 => decode_dat4_value(read_u32_le(record, 0).unwrap_or(0)),
            Self::Dat6 => {
                f64::from(read_i16_le(record, 0).unwrap_or(0))
                    * f64::from(1u32 << (2 * (record[2] & 15)))
            }
            Self::Dat8 => decode_dat8_value(read_u32_le(record, 0).unwrap_or(0) & 0x0fff_ffff),
        }
    }

    /// The uncalibrated m/z or wavelength of a record. DAT2 and DAT4 records hold no key.
    fn key(self, record: &[u8]) -> Option<f64> {
        match self {
            Self::Dat2 | Self::Dat4 => None,
            Self::Dat6 => {
                let raw = read_u32_le(record, 2)?;
                let scale = f64::from(1u32 << ((raw >> 4) & 31)) / f64::from(1u32 << 23);
                Some(f64::from(raw >> 9) * scale)
            }
            Self::Dat8 => {
                let key = read_u64_le(record, 0)? >> 28;
                let frac_bits = 31 - (key >> 31);
                Some((key & 0x7fff_ffff) as f64 / f64::from(1u32 << frac_bits))
            }
        }
    }

    fn sum_scan(self, slice: &[u8]) -> f64 {
        slice
            .chunks_exact(self.record_len())
            .map(|r| self.intensity(r))
            .sum()
    }
}

pub(super) struct IdxScan {
    pub(super) offset: usize,
    pub(super) pair_count: usize,
    pub(super) time_min: f64,
}

impl IdxScan {
    fn bytes<'a>(&self, data: &'a [u8], fmt: DatFormat) -> Result<&'a [u8]> {
        self.pair_count
            .checked_mul(fmt.record_len())
            .and_then(|len| self.offset.checked_add(len))
            .and_then(|end| data.get(self.offset..end))
            .ok_or_else(|| InstrumentError::InvalidWaters("truncated _FUNC*.DAT scan".to_owned()))
    }
}

pub(super) struct DecodedMatrix {
    pub(super) rt: Vec<f64>,
    pub(super) ylabels: Vec<f64>,
    pub(super) matrix: Vec<f64>,
}

pub(super) fn parse_idx(idx_bytes: &[u8], dat_len: usize) -> Option<(Vec<IdxScan>, DatFormat)> {
    let num_scans = idx_bytes.len() / IDX_RECORD_LEN;
    if num_scans == 0 {
        return None;
    }

    let mut scans = Vec::with_capacity(num_scans);
    let mut nonzero: Vec<(usize, usize)> = Vec::with_capacity(num_scans);

    for i in 0..num_scans {
        let base = i * IDX_RECORD_LEN;
        let offset = read_u32_le(idx_bytes, base)? as usize;
        let pair_count = (read_u32_le(idx_bytes, base + 4)? & 0x3F_FFFF) as usize;
        let time_min = f64::from(read_f32_le(idx_bytes, base + 12)?);
        if pair_count > 0 {
            nonzero.push((offset, pair_count));
        }
        scans.push(IdxScan {
            offset,
            pair_count,
            time_min,
        });
    }

    let &(final_offset, final_count) = nonzero.last()?;
    let tail_bytes = dat_len.checked_sub(final_offset)?;
    if tail_bytes == 0 || !tail_bytes.is_multiple_of(final_count) {
        return None;
    }
    let tail_width = tail_bytes / final_count;
    let fmt = DatFormat::from_bytes_per_pair(tail_width)?;

    let mut inferred_width: Option<usize> = None;
    for pair in nonzero.windows(2) {
        let (off, count) = pair[0];
        let (next_off, _) = pair[1];
        let span = next_off.checked_sub(off)?;
        if span == 0 || !span.is_multiple_of(count) {
            return None;
        }
        let width = span / count;
        DatFormat::from_bytes_per_pair(width)?;
        if let Some(prev) = inferred_width
            && prev != width
        {
            return None;
        }
        inferred_width = Some(width);
    }
    if let Some(width) = inferred_width
        && width != tail_width
    {
        return None;
    }
    if !nonzero.iter().all(|&(off, count)| {
        count
            .checked_mul(tail_width)
            .and_then(|len| off.checked_add(len))
            .is_some_and(|end| end <= dat_len)
    }) {
        return None;
    }

    Some((scans, fmt))
}

pub(super) fn decode_function_trace(
    dat_bytes: &[u8],
    scans: &[IdxScan],
    fmt: DatFormat,
) -> Option<Vec<(f64, f64)>> {
    scans
        .iter()
        .filter(|scan| scan.time_min.is_finite())
        .map(|scan| {
            let total = if scan.pair_count == 0 {
                0.0
            } else {
                fmt.sum_scan(scan.bytes(dat_bytes, fmt).ok()?)
            };
            Some((scan.time_min, total))
        })
        .collect()
}

/// One `_FUNC*.DAT` function and what decodes it: its scan index, record format, channel labels,
/// key calibration, and the width of the bins its keys round into.
pub(super) struct Function<'a> {
    pub(super) data: &'a [u8],
    pub(super) scans: Vec<IdxScan>,
    pub(super) fmt: DatFormat,
    pub(super) labels: &'a [f64],
    pub(super) calib: &'a [f64],
    pub(super) bin_width: f64,
}

/// Which bins of a DAT6 or DAT8 function become matrix columns.
#[derive(Clone, Copy)]
pub(super) enum Bins {
    /// Every bin from the lowest to the highest the run observed.
    Span,
    /// Only the bins some scan observed.
    Observed,
}

/// The labels of a function's columns, and the column each bin adds into.
struct Columns {
    labels: Vec<f64>,
    place: Place,
}

enum Place {
    /// Bin `lo` adds into the first column, and each later bin into the next, up to the last.
    From(i64),
    /// Each of these ascending bins adds into its own column; other bins add nowhere.
    Among(Vec<i64>),
}

impl Columns {
    /// Every bin from `lo` to `hi`, or none while `lo > hi`.
    fn span(lo: i64, hi: i64, bin_width: f64) -> Result<Self> {
        let len = if lo > hi {
            0
        } else {
            hi.checked_sub(lo)
                .and_then(|d| d.checked_add(1))
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&n| n <= MAX_MATRIX_CELLS)
                .ok_or_else(|| {
                    InstrumentError::InvalidWaters("m/z bin range overflow".to_owned())
                })?
        };
        Ok(Self {
            labels: (0..len)
                .map(|i| (lo + i as i64) as f64 * bin_width)
                .collect(),
            place: Place::From(lo),
        })
    }

    fn observed(bins: impl Iterator<Item = i64>, bin_width: f64) -> Self {
        let mut bins: Vec<i64> = bins.collect();
        bins.sort_unstable();
        bins.dedup();
        Self {
            labels: bins.iter().map(|&b| b as f64 * bin_width).collect(),
            place: Place::Among(bins),
        }
    }

    /// Adds each `(bin, intensity)` peak into its column of `row`.
    fn add(&self, peaks: impl Iterator<Item = (i64, f64)>, row: &mut [f64]) {
        match &self.place {
            Place::From(lo) => {
                for (bin, y) in peaks {
                    if let Some(cell) = row.get_mut((bin - lo) as usize) {
                        *cell += y;
                    }
                }
            }
            Place::Among(bins) => {
                for (bin, y) in peaks {
                    if let Ok(col) = bins.binary_search(&bin) {
                        row[col] += y;
                    }
                }
            }
        }
    }
}

impl<'a> Function<'a> {
    /// A scan's records with their bins: a DAT6 or DAT8 record's calibrated key in bin widths,
    /// rounded, when an `i64` holds it, and a DAT2 or DAT4 record's channel, its position, for as
    /// many records as there are channels.
    fn binned(&self, scan: &IdxScan) -> Result<impl Iterator<Item = (i64, &'a [u8])>> {
        let Self {
            fmt,
            calib,
            bin_width,
            ..
        } = *self;
        let channels = match fmt {
            DatFormat::Dat2 | DatFormat::Dat4 => self.labels.len().max(1),
            DatFormat::Dat6 | DatFormat::Dat8 => usize::MAX,
        };
        let bytes = scan.bytes(self.data, fmt)?;
        let records = bytes[..bytes.len().min(channels.saturating_mul(fmt.record_len()))]
            .chunks_exact(fmt.record_len());
        Ok(records.enumerate().filter_map(move |(channel, record)| {
            let Some(key) = fmt.key(record) else {
                return Some((channel as i64, record));
            };
            let bin = (apply_calibration(key, calib) / bin_width).round_ties_even();
            (bin >= i64::MIN as f64 && bin <= i64::MAX as f64).then_some((bin as i64, record))
        }))
    }

    /// A scan's records as `(bin, intensity)` peaks.
    fn peaks(&self, scan: &IdxScan) -> Result<impl Iterator<Item = (i64, f64)>> {
        Ok(self
            .binned(scan)?
            .map(|(bin, record)| (bin, self.fmt.intensity(record))))
    }

    /// The `_FUNCTNS.INF` channels of a DAT2 or DAT4 function, whose bins are their positions.
    fn channels(&self) -> Option<Columns> {
        matches!(self.fmt, DatFormat::Dat2 | DatFormat::Dat4).then(|| Columns {
            labels: if self.labels.is_empty() {
                vec![0.0]
            } else {
                self.labels.to_vec()
            },
            place: Place::From(0),
        })
    }
}

/// Below this absolute sum, a scan's DAT6 integers or DAT8 multiples of 2^-21 add exactly, in any
/// order. DAT2 and DAT4 values have no such bound.
const fn exact_sum_bound(fmt: DatFormat) -> Option<f64> {
    match fmt {
        DatFormat::Dat2 | DatFormat::Dat4 => None,
        DatFormat::Dat6 => Some((1u64 << 53) as f64),
        DatFormat::Dat8 => Some((1u64 << 32) as f64),
    }
}

fn matrix_cells(nrows: usize, ncols: usize) -> Result<usize> {
    nrows
        .checked_mul(ncols)
        .filter(|&c| c <= MAX_MATRIX_CELLS)
        .ok_or_else(|| {
            InstrumentError::InvalidWaters("decoded matrix exceeds size limit".to_owned())
        })
}

/// Decodes every scan of a function into one row of a scans-by-columns matrix.
pub(super) fn decode_function_matrix(func: &Function<'_>, bins: Bins) -> Result<DecodedMatrix> {
    let (mut lo, mut hi) = (i64::MAX, i64::MIN);
    let mut scan_peaks = Vec::with_capacity(func.scans.len());
    for scan in &func.scans {
        let peaks = func.peaks(scan)?;
        let mut kept = Vec::with_capacity(peaks.size_hint().1.unwrap_or(0));
        for (bin, y) in peaks {
            (lo, hi) = (lo.min(bin), hi.max(bin));
            kept.push((bin, y));
        }
        scan_peaks.push(kept);
    }
    let columns = match (func.channels(), bins) {
        (Some(channels), _) => channels,
        (None, Bins::Span) => Columns::span(lo, hi, func.bin_width)?,
        (None, Bins::Observed) => Columns::observed(
            scan_peaks.iter().flatten().map(|&(bin, _)| bin),
            func.bin_width,
        ),
    };
    let ncols = columns.labels.len();
    let mut matrix = vec![0.0; matrix_cells(func.scans.len(), ncols)?];
    for (peaks, row) in scan_peaks
        .into_iter()
        .zip(matrix.chunks_exact_mut(ncols.max(1)))
    {
        columns.add(peaks.into_iter(), row);
    }
    Ok(DecodedMatrix {
        rt: func.scans.iter().map(|s| s.time_min).collect(),
        ylabels: columns.labels,
        matrix,
    })
}

/// Sums the scans within four of the apex into one row, without decoding the full matrix.
///
/// The apex is the scan nearest `peak` or, without one, the scan with the largest TIC. One pass
/// finds the run's bin range and, when ranking by TIC, each scan's exact sum; only scans without
/// one are decoded into a row. The columns span the whole run, as in [`decode_function_matrix`],
/// and every sum adds in NumPy's order: a single column pairwise, wider rows one row at a time.
/// So the row matches summing the full matrix's window bit for bit.
pub(super) fn decode_plot_spectrum(
    func: &Function<'_>,
    peak: Option<f64>,
) -> Result<DecodedMatrix> {
    let tic_bound = exact_sum_bound(func.fmt).filter(|_| peak.is_none());
    let (mut lo, mut hi) = (i64::MAX, i64::MIN);
    let mut exact_tic = Vec::with_capacity(func.scans.len());
    for scan in &func.scans {
        let (mut sum, mut magnitude) = (0.0, 0.0);
        for (bin, record) in func.binned(scan)? {
            (lo, hi) = (lo.min(bin), hi.max(bin));
            if tic_bound.is_some() {
                let y = func.fmt.intensity(record);
                sum += y;
                magnitude += y.abs();
            }
        }
        exact_tic.push(tic_bound.filter(|&bound| magnitude < bound).map(|_| sum));
    }
    let columns = match func.channels() {
        Some(channels) => channels,
        None => Columns::span(lo, hi, func.bin_width)?,
    };
    let ncols = columns.labels.len();
    matrix_cells(func.scans.len(), ncols)?;

    let decode = |scan: &IdxScan, row: &mut Vec<f64>| {
        row.fill(0.0);
        columns.add(func.peaks(scan)?, row);
        Ok::<_, InstrumentError>(())
    };
    let mut row = vec![0.0; ncols];
    let apex = match peak {
        Some(t) => argmax(func.scans.iter().map(|s| -(s.time_min - t).abs())),
        None => {
            let tic = func
                .scans
                .iter()
                .zip(exact_tic)
                .map(|(scan, exact)| match exact {
                    Some(total) => Ok(total),
                    None => decode(scan, &mut row).map(|()| pairwise_sum(&row)),
                })
                .collect::<Result<Vec<_>>>()?;
            argmax(tic.into_iter())
        }
    };

    let mut spectrum = vec![0.0; ncols];
    let mut single = Vec::new();
    for scan in &func.scans[apex.saturating_sub(4)..func.scans.len().min(apex + 5)] {
        decode(scan, &mut row)?;
        if ncols == 1 {
            single.push(row[0]);
        } else {
            for (sum, y) in spectrum.iter_mut().zip(&row) {
                *sum += y;
            }
        }
    }
    if ncols == 1 {
        spectrum[0] = pairwise_sum(&single);
    }
    Ok(DecodedMatrix {
        rt: vec![func.scans[apex].time_min],
        ylabels: columns.labels,
        matrix: spectrum,
    })
}

fn apply_calibration(key: f64, coeffs: &[f64]) -> f64 {
    if coeffs.is_empty() {
        return key;
    }
    let mut acc = 0.0;
    let mut power = 1.0;
    for &c in coeffs {
        acc += c * power;
        power *= key;
    }
    acc
}

fn decode_dat2_value(raw: u16) -> f64 {
    let base = f64::from(raw >> 3);
    let pow = i32::from(raw & 0x7);
    base * 4.0_f64.powi(pow)
}

fn decode_dat4_value(raw: u32) -> f64 {
    let powers = (raw >> 22) as i32;
    let base = f64::from(raw & 0x1F_FFFF) / 1024.0;
    base * 2.0_f64.powi(powers - 10)
}

fn decode_dat8_value(val_bits: u32) -> f64 {
    let raw_int_bits = val_bits >> 22;
    let (num_int_bits, shift) = if raw_int_bits > 21 {
        (21, raw_int_bits - 21)
    } else {
        (raw_int_bits, 0)
    };
    let num_frac_bits = 21 - num_int_bits;
    let int_mask = (1u32 << num_int_bits) - 1;
    let frac_mask = (1u32 << num_frac_bits) - 1;
    let int_part = u64::from((val_bits >> num_frac_bits) & int_mask) << shift;
    let frac_part = if num_frac_bits == 0 {
        0.0
    } else {
        ((val_bits & frac_mask) as f64) / ((1u32 << num_frac_bits) as f64)
    };
    (int_part as f64) + frac_part
}
