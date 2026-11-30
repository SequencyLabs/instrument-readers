//! A run's profile scans binned onto one m/z axis, polarity by polarity, read a chunk of `MSProfile.bin` at a time.

use super::{MassHunterScan, decode_profile_spectrum, invalid};
use crate::error::Result;

/// One polarity's binned scans ([`MassHunterBinner::finish`]): the mean minute of each row that read a scan, the
/// m/z of each bin some scan measured, and the summed intensities, row by row.
#[derive(Debug, Clone, PartialEq)]
pub struct MassHunterTraces {
    pub polarity: String,
    pub rt: Vec<f64>,
    pub mz: Vec<f64>,
    /// `rt.len()` rows of `mz.len()` intensities.
    pub intensity: Vec<f32>,
}

/// A polarity's grid: consecutive scans summed into each row.
struct Grid {
    polarity: String,
    per_row: usize,
    seen: usize,
    minutes: Vec<f64>,
    counted: Vec<f64>,
    intensity: Vec<f32>,
    /// The columns some scan added to: the only ones that can hold anything.
    touched: Vec<bool>,
}

/// Each polarity's profile scans on one m/z axis of `bin_width` bins up to `max_mz`, with consecutive scans summed
/// into at most `max_rows` rows, read from `MSProfile.bin` a chunk at a time, since one can hold gigabytes: the
/// caller reads each range [`wanted`](Self::wanted) names and gives it to [`feed`](Self::feed).
///
/// Each scan's intensities add up in `f64` in its bins, then join its row in `f32`, as NumPy's `bincount` into a
/// `float32` grid does.
pub struct MassHunterBinner {
    scans: Vec<MassHunterScan>,
    grid_of: Vec<usize>,
    grids: Vec<Grid>,
    chunk: u64,
    bin_width: f64,
    columns: usize,
    next: usize,
    sums: Vec<f64>,
    marked: Vec<bool>,
    touched: Vec<usize>,
}

const MAX_COLUMNS: usize = 1_000_000;
const MAX_GRID_CELLS: usize = 256 * 1024 * 1024;

impl MassHunterBinner {
    /// A binner for `scans`, in the order `MSScan.bin` lists them, each segment after the one before. Each read asks
    /// for at most `chunk` bytes, unless one scan's segment is longer. Fails on non-finite or non-positive
    /// `bin_width`, negative or non-finite `max_mz`, grid dimensions exceeding internal limits, or scans out of order.
    pub fn new(
        scans: Vec<MassHunterScan>,
        max_rows: usize,
        bin_width: f64,
        max_mz: f64,
        chunk: u64,
    ) -> Result<Self> {
        let ok = bin_width.is_finite()
            && bin_width > 0.0
            && max_mz >= 0.0
            && max_mz / bin_width < MAX_COLUMNS as f64;
        if !ok {
            return Err(invalid(format!(
                "cannot bin up to m/z {max_mz} in bins of {bin_width}"
            )));
        }
        let mut end = 0;
        for scan in &scans {
            if scan.offset < end {
                return Err(invalid("the profile scans are out of order"));
            }
            end = scan
                .offset
                .checked_add(scan.length)
                .ok_or_else(|| invalid("profile scan offset overflow"))?;
        }
        let columns = (max_mz / bin_width) as usize + 1;
        let mut grids: Vec<Grid> = Vec::new();
        let mut grid_of = Vec::with_capacity(scans.len());
        let mut counts: Vec<usize> = Vec::new();
        for scan in &scans {
            let at = grids
                .iter()
                .position(|g| g.polarity == scan.polarity)
                .unwrap_or_else(|| {
                    grids.push(Grid {
                        polarity: scan.polarity.clone(),
                        per_row: 0,
                        seen: 0,
                        minutes: Vec::new(),
                        counted: Vec::new(),
                        intensity: Vec::new(),
                        touched: Vec::new(),
                    });
                    counts.push(0);
                    grids.len() - 1
                });
            counts[at] += 1;
            grid_of.push(at);
        }
        for (grid, &n) in grids.iter_mut().zip(&counts) {
            grid.per_row = n.div_ceil(max_rows.max(1));
            let rows = n.div_ceil(grid.per_row);
            let cells = rows
                .checked_mul(columns)
                .filter(|&c| c <= MAX_GRID_CELLS)
                .ok_or_else(|| invalid("binner grid size exceeds limit"))?;
            grid.minutes = vec![0.0; rows];
            grid.counted = vec![0.0; rows];
            grid.intensity = vec![0.0; cells];
            grid.touched = vec![false; columns];
        }
        Ok(Self {
            scans,
            grid_of,
            grids,
            chunk,
            bin_width,
            columns,
            next: 0,
            sums: vec![0.0; columns],
            marked: vec![false; columns],
            touched: Vec::new(),
        })
    }

    /// The range of `MSProfile.bin` the next scans need, as (start, length), or `None` once every scan is read or a
    /// chunk came back short.
    #[must_use]
    pub fn wanted(&self) -> Option<(u64, u64)> {
        self.plan().map(|(start, length, _)| (start, length))
    }

    /// Bins the scans whose segments `chunk`, the bytes of the range [`wanted`](Self::wanted) named, holds. A chunk
    /// that ends before a scan's segment does, as an interrupted acquisition leaves, ends the reading there. Fails
    /// on a segment that does not decode.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<()> {
        let Some((start, _, end)) = self.plan() else {
            return Ok(());
        };
        for i in self.next..end {
            let scan = &self.scans[i];
            let from = usize::try_from(scan.offset - start).unwrap_or(usize::MAX);
            let Some(segment) = usize::try_from(scan.length)
                .ok()
                .and_then(|length| chunk.get(from..from.checked_add(length)?))
            else {
                self.next = self.scans.len();
                return Ok(());
            };
            let (mz, intensity) =
                decode_profile_spectrum(segment, scan.points, &scan.calibration, scan.flags)?;
            for (&m, &x) in mz.iter().zip(&intensity) {
                let bin = (m / self.bin_width).round_ties_even();
                if bin >= 0.0 && bin < self.columns as f64 {
                    let bin = bin as usize;
                    if !self.marked[bin] {
                        self.marked[bin] = true;
                        self.touched.push(bin);
                    }
                    self.sums[bin] += f64::from(x);
                }
            }
            let grid = &mut self.grids[self.grid_of[i]];
            let row = grid.seen / grid.per_row;
            grid.seen += 1;
            let cells = &mut grid.intensity[row * self.columns..(row + 1) * self.columns];
            for &bin in &self.touched {
                grid.touched[bin] = true;
                cells[bin] += self.sums[bin] as f32;
                self.sums[bin] = 0.0;
                self.marked[bin] = false;
            }
            self.touched.clear();
            grid.minutes[row] += scan.minutes;
            grid.counted[row] += 1.0;
        }
        self.next = end;
        Ok(())
    }

    /// Each polarity's traces, in the order its first scan comes. Rows that read no scan, and m/z no scan measured,
    /// are left out.
    #[must_use]
    pub fn finish(self) -> Vec<MassHunterTraces> {
        let columns = self.columns;
        self.grids
            .into_iter()
            .map(|g| {
                let read: Vec<usize> = (0..g.counted.len())
                    .filter(|&r| g.counted[r] > 0.0)
                    .collect();
                let rows: Vec<&[f32]> = read
                    .iter()
                    .map(|&r| &g.intensity[r * columns..(r + 1) * columns])
                    .collect();
                let measured: Vec<usize> = (0..columns)
                    .filter(|&c| g.touched[c] && rows.iter().any(|row| row[c] != 0.0))
                    .collect();
                MassHunterTraces {
                    rt: read.iter().map(|&r| g.minutes[r] / g.counted[r]).collect(),
                    mz: measured
                        .iter()
                        .map(|&c| c as f64 * self.bin_width)
                        .collect(),
                    intensity: rows
                        .iter()
                        .flat_map(|row| measured.iter().map(|&c| row[c]))
                        .collect(),
                    polarity: g.polarity,
                }
            })
            .collect()
    }

    /// Where the next chunk starts, its length, and the scan after the last one it holds.
    fn plan(&self) -> Option<(u64, u64, usize)> {
        let start = self.scans.get(self.next)?.offset;
        let ends = |s: &MassHunterScan| s.offset + s.length - start;
        let mut end = self.next + 1;
        while end < self.scans.len() && ends(&self.scans[end]) <= self.chunk {
            end += 1;
        }
        Some((start, ends(&self.scans[end - 1]), end))
    }
}

#[cfg(test)]
mod tests {
    use super::super::RUN_LENGTH_MARKER;
    use super::*;

    /// A profile of one point, at flight time `point`, run-length encoded after the zeros before it.
    fn segment(point: i32, value: i32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(10_000f64.to_le_bytes());
        out.extend(1f64.to_le_bytes());
        out.extend((30_000u32 | RUN_LENGTH_MARKER << 24).to_le_bytes());
        out.extend(0i32.to_le_bytes());
        out.extend((-(4 * point + 3)).to_le_bytes());
        out.extend(value.to_le_bytes());
        out
    }

    fn scans(profile: &[(f64, &str, Vec<u8>)]) -> (Vec<MassHunterScan>, Vec<u8>) {
        let mut data = Vec::new();
        let mut found = Vec::new();
        for (minutes, polarity, segment) in profile {
            found.push(MassHunterScan {
                minutes: *minutes,
                polarity: (*polarity).to_owned(),
                tic: 0.0,
                offset: data.len() as u64,
                length: segment.len() as u64,
                points: 30_000,
                calibration: [0.001, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                flags: None,
            });
            data.extend(segment);
        }
        (found, data)
    }

    /// Reads every range the binner asks for from `data`, as a caller does.
    fn bin(binner: &mut MassHunterBinner, data: &[u8]) -> Vec<(u64, u64)> {
        let mut asked = Vec::new();
        while let Some((start, length)) = binner.wanted() {
            asked.push((start, length));
            let (start, end) = (start as usize, (start + length) as usize);
            binner.feed(&data[start..end.min(data.len())]).unwrap();
        }
        asked
    }

    #[test]
    fn consecutive_scans_sum_into_rows_of_one_m_z_axis() {
        let (all, data) = scans(&[
            (1.0, "-", segment(4_142, 5)),
            (1.0, "+", segment(4_142, 5)),
            (2.0, "+", segment(4_142, 7)),
            (3.0, "+", segment(7_320, 1)),
        ]);
        let mut binner = MassHunterBinner::new(all, 2, 0.1, 4000.0, 64).unwrap();
        let asked = bin(&mut binner, &data);
        assert_eq!(
            asked,
            [(0, 64), (64, 64)],
            "each read holds the 32-byte segments that fit in 64 bytes"
        );
        let traces = binner.finish();
        assert_eq!(
            traces
                .iter()
                .map(|t| t.polarity.as_str())
                .collect::<Vec<_>>(),
            ["-", "+"]
        );
        let plus = &traces[1];
        assert_eq!(plus.rt, [1.5, 3.0]);
        assert_eq!(plus.mz.len(), 2);
        assert!((plus.mz[0] - 200.0).abs() < 1e-9, "{:?}", plus.mz);
        assert_eq!(plus.intensity, [12.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_profile_cut_short_keeps_the_scans_it_holds() {
        let (all, data) = scans(&[(1.0, "+", segment(4_142, 5)), (2.0, "+", segment(4_142, 5))]);
        let mut binner = MassHunterBinner::new(all, 1200, 0.1, 4000.0, 1 << 20).unwrap();
        bin(&mut binner, &data[..data.len() - 1]);
        assert_eq!(binner.finish()[0].rt, [1.0]);
    }
}

#[cfg(test)]
mod refusals {
    use super::*;

    #[test]
    fn a_binner_refuses_bins_that_are_not_positive_and_scans_out_of_order() {
        let scan = |offset| MassHunterScan {
            minutes: 1.0,
            polarity: "+".to_owned(),
            tic: 0.0,
            offset,
            length: 32,
            points: 1,
            calibration: [0.0; 10],
            flags: None,
        };
        for width in [0.0, -0.1, f64::NAN, f64::INFINITY] {
            assert!(MassHunterBinner::new(vec![scan(0)], 1, width, 4000.0, 64).is_err());
        }
        assert!(MassHunterBinner::new(vec![scan(0)], 1, 0.1, -1.0, 64).is_err());
        assert!(MassHunterBinner::new(vec![scan(0)], 1, 4.0e145, 8.7e207, 64).is_err());
        assert!(MassHunterBinner::new(vec![scan(0)], 1, 1e-12, 4000.0, 64).is_err());
        assert!(MassHunterBinner::new(vec![scan(32), scan(0)], 1, 0.1, 4000.0, 64).is_err());
        assert!(MassHunterBinner::new(vec![scan(u64::MAX)], 1, 0.1, 4000.0, 64).is_err());
        assert!(MassHunterBinner::new(vec![scan(0), scan(32)], 1, 0.1, 4000.0, 64).is_ok());
    }
}
