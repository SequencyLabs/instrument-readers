use super::masscal::TofCalibrator;
use super::{malformed, truncated};
use crate::binary::{read_f64_le, read_i16_le, read_i32_le, read_u32_le};
use crate::error::{Error, Result};

const MAX_RLE_POINTS: u32 = 0x00FF_FFFF;
pub(super) const RUN_LENGTH_MARKER: u32 = 0x90;
const SCAN_WORD_AT: usize = 16;
const FIRST_INDEX_AT: usize = 20;
const STREAM_AT: usize = 24;

pub(crate) fn decode_profile_spectrum(
    segment: &[u8],
    num_points: u32,
    calibration: &[f64; 10],
    use_flags: Option<u64>,
) -> Result<(Vec<f64>, Vec<f32>)> {
    if num_points > MAX_RLE_POINTS {
        return Err(malformed(format!(
            "{num_points} points exceed the 24-bit run-length limit"
        )));
    }
    if read_u32_le(segment, SCAN_WORD_AT) != Some(num_points | (RUN_LENGTH_MARKER << 24)) {
        return Err(malformed("scan is not run-length encoded").at(SCAN_WORD_AT));
    }
    let [first_tof, step_tof] = [0, 8].map(|at| read_f64_le(segment, at).unwrap_or(f64::NAN));
    if !first_tof.is_finite() || !step_tof.is_finite() {
        return Err(malformed("non-finite TOF axis").at(0));
    }
    let calibrator = TofCalibrator::new(calibration, use_flags)?;

    let mut rle = Rle::new(segment, num_points)?;
    let mut mz = Vec::new();
    let mut intensity = Vec::new();
    while rle.offset < segment.len() {
        if let Some((index, value)) = rle.step()?
            && value > 0
        {
            mz.push(calibrator.calibrate(first_tof + step_tof * (index as f64)));
            intensity.push(value as f32);
        }
    }
    Ok((mz, intensity))
}

struct Rle<'a> {
    data: &'a [u8],
    points: usize,
    offset: usize,
    width: u8,
    index: usize,
}

impl<'a> Rle<'a> {
    fn new(data: &'a [u8], points: u32) -> Result<Self> {
        let first = read_i32_le(data, FIRST_INDEX_AT)
            .ok_or_else(|| truncated(4, data.len(), FIRST_INDEX_AT))?;
        let index = usize::try_from(-i64::from(first))
            .map_err(|_| malformed("negative initial index").at(FIRST_INDEX_AT))?;
        Ok(Self {
            data,
            points: points as usize,
            offset: STREAM_AT,
            width: 4,
            index,
        })
    }

    fn step(&mut self) -> Result<Option<(usize, i64)>> {
        let at = self.offset;
        let refuse = |what| -> Error { malformed(what).at(at) };
        let value = match self.width {
            1 => self.data.get(at).map(|&b| i64::from(b as i8)),
            2 => read_i16_le(self.data, at).map(i64::from),
            _ => read_i32_le(self.data, at).map(i64::from),
        }
        .ok_or_else(|| truncated(self.width.into(), self.data.len(), at))?;
        self.offset += usize::from(self.width);
        if value >= 0 {
            if self.index >= self.points {
                return Err(refuse("run-length point past the point count"));
            }
            self.index += 1;
            return Ok(Some((self.index - 1, value)));
        }
        let run = value.unsigned_abs();
        self.width = match run % 4 {
            1 => 1,
            2 => 2,
            3 => 4,
            _ => return Err(refuse("run-length marker with no value width")),
        };
        self.index = usize::try_from(run / 4)
            .ok()
            .and_then(|zeros| self.index.checked_add(zeros))
            .ok_or_else(|| refuse("run-length skip overflows"))?;
        Ok(None)
    }
}
