//! Byte-complete parsers for Bruker TopSpin binary processed files (`t1_disp`, `t1elim`,
//! `t1peaks`, `t1ints`, `intgap`, `int`).

use crate::bruker::types::{BrukerFileKind, ParsedBrukerFile, SpanBuilder};
use crate::error::{InstrumentError, Result};

const MAX_T1_DISP_POINTS: f32 = 10_000.0;
const MAX_T1_DISP_X: f32 = 1.0e6;
const MAX_SIGNAL_MAGNITUDE: f32 = 1.0e14;
const MAX_T1_ELIM_ENTRIES: usize = 100_000;
const MAX_T1_SLICE_RECORDS: i32 = 10_000;
const MAX_SPECTRUM_POINTS: i32 = 4_194_304;
const MAX_INTGAP_REGIONS: i32 = 100_000;
const MAX_INT_POINTS: usize = 4_194_304;

fn read_i32_le(data: &[u8], offset: usize) -> Result<i32> {
    let bytes: [u8; 4] = data
        .get(offset..offset + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| InstrumentError::InvalidBruker(format!("truncated i32 at byte {offset}")))?;
    Ok(i32::from_le_bytes(bytes))
}

fn read_u16_le(data: &[u8], offset: usize) -> Result<u16> {
    let bytes: [u8; 2] = data
        .get(offset..offset + 2)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| InstrumentError::InvalidBruker(format!("truncated u16 at byte {offset}")))?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_f32_le(data: &[u8], offset: usize) -> Result<f32> {
    let bytes: [u8; 4] = data
        .get(offset..offset + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| InstrumentError::InvalidBruker(format!("truncated f32 at byte {offset}")))?;
    Ok(f32::from_le_bytes(bytes))
}

/// Parses a Bruker `t1_disp` binary display curve file.
///
/// Layout (little-endian `f32`):
/// - Bytes `0..4`: curve tag `1.0_f32` (`Fixed`)
/// - Bytes `4..8`: point count `N` as an exact non-negative integer `f32` (`Number`)
/// - Bytes `8..8 + 8*N`: `N` finite `(x, y)` `f32` pairs (`NumericArray`)
/// - Bytes `8 + 8*N..16 + 8*N`: trailing zero sentinel `(0.0_f32, 0.0_f32)` (`Fixed`)
pub fn parse_t1_disp(data: &[u8]) -> Result<ParsedBrukerFile> {
    if data.len() < 16 || !data.len().is_multiple_of(4) {
        return Err(InstrumentError::InvalidBruker(format!(
            "t1_disp length {} is invalid",
            data.len()
        )));
    }
    let tag = read_f32_le(data, 0)?;
    if tag != 1.0 {
        return Err(InstrumentError::InvalidBruker(format!(
            "t1_disp at byte 0: expected 1.0, got {tag}"
        )));
    }
    let count_f = read_f32_le(data, 4)?;
    if !count_f.is_finite()
        || count_f < 1.0
        || count_f.fract() != 0.0
        || count_f > MAX_T1_DISP_POINTS
    {
        return Err(InstrumentError::InvalidBruker(format!(
            "t1_disp at byte 4: invalid point count {count_f}"
        )));
    }
    let count = count_f as usize;
    let body_end = 8usize
        .checked_add(count.checked_mul(8).ok_or_else(|| {
            InstrumentError::InvalidBruker("t1_disp point count overflow".to_owned())
        })?)
        .ok_or_else(|| InstrumentError::InvalidBruker("t1_disp length overflow".to_owned()))?;
    let expected_len = body_end
        .checked_add(8)
        .ok_or_else(|| InstrumentError::InvalidBruker("t1_disp length overflow".to_owned()))?;
    if data.len() != expected_len {
        return Err(InstrumentError::InvalidBruker(format!(
            "t1_disp length {} does not match count {count} (expected {expected_len})",
            data.len()
        )));
    }
    for i in 0..count {
        let x_offset = 8 + i * 8;
        let y_offset = x_offset + 4;
        let x = read_f32_le(data, x_offset)?;
        let y = read_f32_le(data, y_offset)?;
        if !x.is_finite() || !(0.0..=MAX_T1_DISP_X).contains(&x) {
            return Err(InstrumentError::InvalidBruker(format!(
                "t1_disp out-of-range x value {x} at byte {x_offset}"
            )));
        }
        if !y.is_finite() || !(-MAX_SIGNAL_MAGNITUDE..=MAX_SIGNAL_MAGNITUDE).contains(&y) {
            return Err(InstrumentError::InvalidBruker(format!(
                "t1_disp out-of-range y value {y} at byte {y_offset}"
            )));
        }
    }
    if data[body_end..expected_len] != [0u8; 8] {
        return Err(InstrumentError::InvalidBruker(format!(
            "t1_disp at byte {body_end}: expected zero trailer"
        )));
    }
    let mut b = SpanBuilder::new(data);
    b.emit_fixed(&1.0_f32.to_le_bytes())?;
    b.emit_number(8)?;
    b.emit_numeric_array(body_end)?;
    b.emit_fixed(&[0u8; 8])?;
    b.finish(BrukerFileKind::BinaryT1Disp)
}

/// Parses a Bruker `t1elim` binary elimination-mask file.
///
/// Layout: non-empty contiguous array of little-endian `u16` flags, each `0` or `1`.
pub fn parse_t1_elim(data: &[u8]) -> Result<ParsedBrukerFile> {
    if data.is_empty() || !data.len().is_multiple_of(2) || data.len() / 2 > MAX_T1_ELIM_ENTRIES {
        return Err(InstrumentError::InvalidBruker(format!(
            "t1elim length {} is invalid",
            data.len()
        )));
    }
    for offset in (0..data.len()).step_by(2) {
        let v = read_u16_le(data, offset)?;
        if v > 1 {
            return Err(InstrumentError::InvalidBruker(format!(
                "t1elim at byte {offset}: expected 0 or 1, got {v}"
            )));
        }
    }
    let mut b = SpanBuilder::new(data);
    b.emit_numeric_array(data.len())?;
    b.finish(BrukerFileKind::BinaryT1Elim)
}

/// Parses a Bruker `t1peaks` or `t1ints` binary relaxation-series table.
///
/// Layout: sequence of 16-byte little-endian `(i32, f32, f32, i32)` records:
/// - Each slice starts with two header records:
///   - `(0, x_value, 0.0, 0)` where `x_value` is a finite `f32`
///   - `(0, 0.0, 0.0, count)` where `count >= 0`
/// - Followed by `count` peak or integral records `(left_idx, position, value, right_idx)` with
///   non-negative integer bounds and finite `f32` values.
/// - Terminated by one 16-byte sentinel record `(0, -1.0_f32, 0.0_f32, 0)` at EOF.
pub fn parse_t1_records(data: &[u8], kind: BrukerFileKind) -> Result<ParsedBrukerFile> {
    if data.len() < 16 || !data.len().is_multiple_of(16) {
        return Err(InstrumentError::InvalidBruker(format!(
            "t1 table length {} is not a positive multiple of 16",
            data.len()
        )));
    }
    let mut b = SpanBuilder::new(data);
    let mut pos = 0usize;
    let mut saw_sentinel = false;

    while pos < data.len() {
        let f0 = read_i32_le(data, pos)?;
        let f1 = read_f32_le(data, pos + 4)?;
        let f2 = read_f32_le(data, pos + 8)?;
        let f3 = read_i32_le(data, pos + 12)?;

        if f0 == 0 && f1 == -1.0 && f2 == 0.0 && f3 == 0 {
            b.emit_fixed(&[0, 0, 0, 0, 0, 0, 0x80, 0xbf, 0, 0, 0, 0, 0, 0, 0, 0])?;
            saw_sentinel = true;
            break;
        }
        if f0 != 0
            || !f1.is_finite()
            || !(-MAX_SIGNAL_MAGNITUDE..=MAX_SIGNAL_MAGNITUDE).contains(&f1)
            || f2 != 0.0
            || f3 != 0
        {
            return Err(InstrumentError::InvalidBruker(format!(
                "t1 slice header record 0 invalid at byte {pos}"
            )));
        }
        if pos + 32 > data.len() {
            return Err(InstrumentError::InvalidBruker(format!(
                "truncated t1 slice header at byte {pos}"
            )));
        }
        let g0 = read_i32_le(data, pos + 16)?;
        let g1 = read_f32_le(data, pos + 20)?;
        let g2 = read_f32_le(data, pos + 24)?;
        let count_i = read_i32_le(data, pos + 28)?;
        if g0 != 0 || g1 != 0.0 || g2 != 0.0 || !(0..=MAX_T1_SLICE_RECORDS).contains(&count_i) {
            return Err(InstrumentError::InvalidBruker(format!(
                "t1 slice header record 1 invalid at byte {}",
                pos + 16
            )));
        }
        let count = count_i as usize;
        let records_end = (pos + 32)
            .checked_add(count.checked_mul(16).ok_or_else(|| {
                InstrumentError::InvalidBruker("t1 slice record count overflow".to_owned())
            })?)
            .ok_or_else(|| InstrumentError::InvalidBruker("t1 slice length overflow".to_owned()))?;
        if records_end > data.len() {
            return Err(InstrumentError::InvalidBruker(format!(
                "t1 slice at byte {pos} declares {count} records past EOF"
            )));
        }
        b.emit_fixed(&[0u8; 4])?;
        b.emit_number(pos + 8)?;
        b.emit_fixed(&[0u8; 20])?;
        b.emit_number(pos + 32)?;

        for i in 0..count {
            let rec = pos + 32 + i * 16;
            let left = read_i32_le(data, rec)?;
            let center = read_f32_le(data, rec + 4)?;
            let area = read_f32_le(data, rec + 8)?;
            let right = read_i32_le(data, rec + 12)?;
            if left < 0
                || right < left
                || right > MAX_SPECTRUM_POINTS
                || !center.is_finite()
                || !(-MAX_SIGNAL_MAGNITUDE..=MAX_SIGNAL_MAGNITUDE).contains(&center)
                || !area.is_finite()
                || !(-MAX_SIGNAL_MAGNITUDE..=MAX_SIGNAL_MAGNITUDE).contains(&area)
            {
                return Err(InstrumentError::InvalidBruker(format!(
                    "t1 record invalid at byte {rec}"
                )));
            }
        }
        b.emit_numeric_array(records_end)?;
        pos = records_end;
    }

    if !saw_sentinel {
        return Err(InstrumentError::InvalidBruker(
            "t1 table missing -1.0 EOF sentinel record".to_owned(),
        ));
    }
    b.finish(kind)
}

/// Parses a Bruker `intgap` binary integral-region index file.
///
/// Layout: `count: i32` (`>= 0`, LE) followed by `count` pairs `(start_pt: i32, end_pt: i32)`
/// with `0 <= start_pt <= end_pt`.
pub fn parse_intgap(data: &[u8]) -> Result<ParsedBrukerFile> {
    if data.len() < 4 || !(data.len() - 4).is_multiple_of(8) {
        return Err(InstrumentError::InvalidBruker(format!(
            "intgap length {} is invalid",
            data.len()
        )));
    }
    let count_i = read_i32_le(data, 0)?;
    if !(0..=MAX_INTGAP_REGIONS).contains(&count_i) {
        return Err(InstrumentError::InvalidBruker(format!(
            "intgap out-of-range region count {count_i}"
        )));
    }
    let count = count_i as usize;
    let expected =
        4usize
            .checked_add(count.checked_mul(8).ok_or_else(|| {
                InstrumentError::InvalidBruker("intgap count overflow".to_owned())
            })?)
            .ok_or_else(|| InstrumentError::InvalidBruker("intgap length overflow".to_owned()))?;
    if data.len() != expected {
        return Err(InstrumentError::InvalidBruker(format!(
            "intgap length {} does not match count {count} (expected {expected})",
            data.len()
        )));
    }
    for i in 0..count {
        let offset = 4 + i * 8;
        let start = read_i32_le(data, offset)?;
        let end = read_i32_le(data, offset + 4)?;
        if start < 0 || end < start || end > MAX_SPECTRUM_POINTS {
            return Err(InstrumentError::InvalidBruker(format!(
                "intgap invalid region [{start}, {end}] at byte {offset}"
            )));
        }
    }
    let mut b = SpanBuilder::new(data);
    b.emit_number(4)?;
    b.emit_numeric_array(expected)?;
    b.finish(BrukerFileKind::BinaryIntGap)
}

/// Parses a Bruker `int` binary cumulative-integral curve file.
///
/// Layout: non-empty contiguous array of finite little-endian IEEE-754 `f32` values.
pub fn parse_int(data: &[u8]) -> Result<ParsedBrukerFile> {
    if data.is_empty() || !data.len().is_multiple_of(4) || data.len() / 4 > MAX_INT_POINTS {
        return Err(InstrumentError::InvalidBruker(format!(
            "int length {} is invalid",
            data.len()
        )));
    }
    for offset in (0..data.len()).step_by(4) {
        let v = read_f32_le(data, offset)?;
        if !v.is_finite() || !(-MAX_SIGNAL_MAGNITUDE..=MAX_SIGNAL_MAGNITUDE).contains(&v) {
            return Err(InstrumentError::InvalidBruker(format!(
                "int out-of-range float {v} at byte {offset}"
            )));
        }
    }
    let mut b = SpanBuilder::new(data);
    b.emit_numeric_array(data.len())?;
    b.finish(BrukerFileKind::BinaryInt)
}
