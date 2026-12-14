use super::msscan::check_scan_order;
use super::{MassHunterScan, decode_profile_spectrum, malformed};
use crate::Polarity;
use crate::error::Result;

/// A retention time by m/z matrix of one polarity.
#[derive(Debug, Clone, PartialEq)]
pub struct MassHunterTraces {
    /// Ion polarity.
    pub polarity: Polarity,
    /// Retention time of each row, in minutes.
    pub rt: Vec<f64>,
    /// Low m/z of each column bin.
    pub mz: Vec<f64>,
    /// Intensities, row by row: `rt.len()` rows of `mz.len()` values.
    pub intensity: Vec<f32>,
}

struct Grid {
    polarity: Polarity,
    per_row: usize,
    seen: usize,
    minutes: Vec<f64>,
    counted: Vec<f64>,
    intensity: Vec<f32>,
    touched: Vec<bool>,
}

/// Bins MassHunter profile spectra into matrices, one byte range at a time.
///
/// Use it to read a large `MSProfile.bin` without loading all of it:
/// call [`wanted`](Self::wanted), read that range, give it to [`feed`](Self::feed),
/// and repeat until `wanted` returns `None`. Then call [`finish`](Self::finish).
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
    /// Makes a binner for `scans`.
    ///
    /// It keeps at most `max_rows` rows for each polarity, bins m/z in steps of
    /// `bin_width` up to `max_mz`, and asks for at most `chunk` bytes at a time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`](crate::Error::Invalid) when the bins or the matrix are too large,
    /// or the scans are not in file order.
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
            return Err(malformed(format!(
                "cannot bin up to m/z {max_mz} in bins of {bin_width}"
            )));
        }
        check_scan_order(&scans)?;
        let columns = (max_mz / bin_width) as usize + 1;
        let mut polarities: Vec<Polarity> = Vec::new();
        let grid_of: Vec<usize> = scans
            .iter()
            .map(|scan| {
                polarities
                    .iter()
                    .position(|&p| p == scan.polarity)
                    .unwrap_or_else(|| {
                        polarities.push(scan.polarity);
                        polarities.len() - 1
                    })
            })
            .collect();
        let grids = polarities
            .into_iter()
            .enumerate()
            .map(|(at, polarity)| {
                let n = grid_of.iter().filter(|&&g| g == at).count();
                let per_row = n.div_ceil(max_rows.max(1));
                let rows = n.div_ceil(per_row);
                let cells = rows
                    .checked_mul(columns)
                    .filter(|&c| c <= MAX_GRID_CELLS)
                    .ok_or_else(|| {
                        malformed(format!(
                            "a grid of {rows} rows and {columns} columns is too large"
                        ))
                    })?;
                Ok(Grid {
                    polarity,
                    per_row,
                    seen: 0,
                    minutes: vec![0.0; rows],
                    counted: vec![0.0; rows],
                    intensity: vec![0.0; cells],
                    touched: vec![false; columns],
                })
            })
            .collect::<Result<Vec<_>>>()?;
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

    /// Returns the next `(offset, length)` range of `MSProfile.bin` to read.
    /// `None` when all scans are binned.
    #[must_use]
    pub fn wanted(&self) -> Option<(u64, u64)> {
        self.plan().map(|(start, length, _)| (start, length))
    }

    /// Bins the scans in `chunk`, the bytes of the range that [`wanted`](Self::wanted) gave.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`](crate::Error::Invalid) when a scan is damaged.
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

    /// Returns one matrix for each polarity. It drops empty rows and columns.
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
    use super::super::profile::RUN_LENGTH_MARKER;
    use super::*;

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

    fn scans(profile: &[(f64, Polarity, Vec<u8>)]) -> (Vec<MassHunterScan>, Vec<u8>) {
        let mut data = Vec::new();
        let mut found = Vec::new();
        for (minutes, polarity, segment) in profile {
            found.push(MassHunterScan {
                minutes: *minutes,
                polarity: *polarity,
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
            (1.0, Polarity::Negative, segment(4_142, 5)),
            (1.0, Polarity::Positive, segment(4_142, 5)),
            (2.0, Polarity::Positive, segment(4_142, 7)),
            (3.0, Polarity::Positive, segment(7_320, 1)),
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
            traces.iter().map(|t| t.polarity).collect::<Vec<_>>(),
            [Polarity::Negative, Polarity::Positive]
        );
        let plus = &traces[1];
        assert_eq!(plus.rt, [1.5, 3.0]);
        assert_eq!(plus.mz.len(), 2);
        assert!((plus.mz[0] - 200.0).abs() < 1e-9, "{:?}", plus.mz);
        assert_eq!(plus.intensity, [12.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_profile_cut_short_keeps_the_scans_it_holds() {
        let (all, data) = scans(&[
            (1.0, Polarity::Positive, segment(4_142, 5)),
            (2.0, Polarity::Positive, segment(4_142, 5)),
        ]);
        let mut binner = MassHunterBinner::new(all, 1200, 0.1, 4000.0, 1 << 20).unwrap();
        bin(&mut binner, &data[..data.len() - 1]);
        assert_eq!(binner.finish()[0].rt, [1.0]);
    }

    #[test]
    fn a_binner_refuses_bins_that_are_not_positive_and_scans_out_of_order() {
        let scan = |offset| MassHunterScan {
            minutes: 1.0,
            polarity: Polarity::Positive,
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
