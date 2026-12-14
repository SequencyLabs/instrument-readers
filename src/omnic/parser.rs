use std::borrow::Cow;

use crate::binary::{read_f32_le, read_i32_le, read_u16_le, read_u32_le};
use crate::document::Encoding;
use crate::error::{Error, Kind, Result};
use crate::export::jcamp_spectrum::Ordinate;
use crate::omnic::bad;
use crate::omnic::types::{ParsedSpa, SpaBlock, XUnit};

const Y_UNITS: &[(u32, Ordinate)] = &[
    (0x0B, Ordinate::ReflectancePercent),
    (0x10, Ordinate::TransmittancePercent),
    (0x11, Ordinate::Absorbance),
];
const Y_SINGLE_BEAM: u32 = 0x0F;
const Y_DETECTOR_VOLTS: u32 = 0x16;

pub(crate) const MAGIC: &[u8] = b"Spectral Data File";
const HEADER_LEN: usize = 304;
const DIR_ENTRY_LEN: usize = 16;
const TITLE: (usize, usize) = (30, 285);
const KEY_SPECTRUM_HEADER: u8 = 2;
const KEY_SPECTRUM_DATA: u8 = 3;
const KEY_PEAK_LABELS: u8 = 104;
const SPECTRUM_HEADER_LEN: usize = 140;
const MIN_VALID_OMNIC_TIMESTAMP: u32 = 3_155_760_000;

fn err(at: usize, text: impl Into<Cow<'static, str>>) -> Error {
    bad(Kind::malformed(text)).at(at)
}

fn truncated(data: &[u8], at: usize, need: usize) -> Error {
    bad(Kind::Truncated {
        need,
        have: data.len().saturating_sub(at),
    })
    .at(at)
}

fn word<T>(data: &[u8], at: usize, read: fn(&[u8], usize) -> Option<T>) -> Result<T> {
    read(data, at).ok_or_else(|| truncated(data, at, size_of::<T>()))
}

fn nul_terminated(data: &[u8], start: usize, end: usize) -> usize {
    data[start..end]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(end - start)
}

fn block(data: &[u8], base: usize, dir_end: usize) -> Result<SpaBlock> {
    let key = data[base];
    let offset = word(data, base + 2, read_u32_le)? as usize;
    let length = word(data, base + 6, read_u32_le)? as usize;
    if offset < dir_end || offset.checked_add(length).is_none_or(|e| e > data.len()) {
        return Err(err(
            base + 2,
            format!(
                "OMNIC block key {key} range {offset}..{} is outside valid payload {dir_end}..{}",
                offset.saturating_add(length),
                data.len()
            ),
        ));
    }
    Ok(SpaBlock {
        key,
        offset,
        length,
    })
}

fn peak_positions(data: &[u8], blk: SpaBlock) -> Result<Vec<f32>> {
    let (start, end) = (blk.offset, blk.offset + blk.length);
    if end - start < 4 {
        return Err(err(
            start,
            format!(
                "OMNIC key 104 block of {} bytes has no peak label count",
                end - start
            ),
        ));
    }
    let count = word(data, start, read_u32_le)?;
    let mut pos = start + 4;
    let mut positions = Vec::new();
    for _ in 0..count {
        if pos + 14 > end {
            return Err(err(pos, "OMNIC key 104 peak record runs past its block"));
        }
        positions.push(word(data, pos + 2, read_f32_le)?);
        pos += 14;
        let len = nul_terminated(data, pos, end);
        if pos + len == end {
            return Err(err(pos, "unterminated OMNIC key 104 peak label"));
        }
        pos += len + 1;
    }
    Ok(positions)
}

pub(crate) fn parse_document(data: &[u8]) -> Result<ParsedSpa> {
    if data.len() < HEADER_LEN || !data.starts_with(MAGIC) {
        return Err(err(0, "not an OMNIC Spectral Data File"));
    }

    let title_len = nul_terminated(data, TITLE.0, TITLE.1);
    let title_end = TITLE.0 + title_len;
    let raw = &data[TITLE.0..title_end];
    let title = Encoding::detect(raw).decode(raw).into_owned();

    let entries = usize::from(word(data, 294, read_u16_le)?);
    let acquired_epoch_secs = word(data, 296, read_u32_le)?;
    if acquired_epoch_secs != 0 && acquired_epoch_secs < MIN_VALID_OMNIC_TIMESTAMP {
        return Err(err(
            296,
            format!("out-of-range OMNIC timestamp {acquired_epoch_secs}"),
        ));
    }

    let dir_len = entries * DIR_ENTRY_LEN;
    let dir_end = HEADER_LEN + dir_len;
    if dir_end > data.len() {
        return Err(truncated(data, HEADER_LEN, dir_len));
    }

    let mut header = None;
    let mut spectrum = None;
    let mut peaks = None;
    for base in (HEADER_LEN..dir_end).step_by(DIR_ENTRY_LEN) {
        let slot = match data[base] {
            KEY_SPECTRUM_HEADER => &mut header,
            KEY_SPECTRUM_DATA => &mut spectrum,
            KEY_PEAK_LABELS if peaks.is_none() => {
                peaks = Some(block(data, base, dir_end)?);
                continue;
            }
            _ => continue,
        };
        let blk = block(data, base, dir_end)?;
        if slot.is_some() {
            return Err(err(
                blk.offset,
                format!("duplicate OMNIC key {} block", blk.key),
            ));
        }
        *slot = Some(blk);
    }

    let header = header.ok_or_else(|| err(HEADER_LEN, "OMNIC spectrum without key 2 header"))?;
    let spectrum =
        spectrum.ok_or_else(|| err(HEADER_LEN, "OMNIC spectrum without key 3 data block"))?;
    let mut read: Vec<SpaBlock> = [Some(header), Some(spectrum), peaks]
        .into_iter()
        .flatten()
        .collect();
    read.sort_by_key(|blk| (blk.offset, blk.length));
    for pair in read.windows(2) {
        if pair[1].offset < pair[0].offset + pair[0].length {
            return Err(err(
                pair[1].offset,
                format!("overlapping OMNIC block key {}", pair[1].key),
            ));
        }
    }

    if header.length != SPECTRUM_HEADER_LEN {
        return Err(err(
            header.offset,
            format!(
                "unexpected OMNIC key 2 length {} (expected {SPECTRUM_HEADER_LEN})",
                header.length
            ),
        ));
    }
    let h = header.offset;
    let npts = usize::try_from(word(data, h + 4, read_i32_le)?)
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| err(h + 4, "invalid OMNIC point count"))?;
    let x_word = word(data, h + 8, read_u32_le)?;
    let x_unit = XUnit::from_code(x_word).ok_or_else(|| {
        bad(Kind::unsupported(format!(
            "OMNIC x-axis unit code {x_word}"
        )))
        .at(h + 8)
    })?;
    let unit_word = word(data, h + 12, read_u32_le)?;
    let ordinate = Y_UNITS.iter().find(|e| e.0 == unit_word).map(|e| e.1);
    if ordinate.is_none() && ![Y_SINGLE_BEAM, Y_DETECTOR_VOLTS].contains(&unit_word) {
        return Err(bad(Kind::unsupported(format!(
            "OMNIC y-axis unit code {unit_word}"
        )))
        .at(h + 12));
    }
    let wmax = f64::from(word(data, h + 16, read_f32_le)?);
    let wmin = f64::from(word(data, h + 20, read_f32_le)?);
    if !wmax.is_finite()
        || !wmin.is_finite()
        || !(0.0..=100_000.0).contains(&wmax)
        || !(0.0..=100_000.0).contains(&wmin)
        || (wmax - wmin).abs() < f64::EPSILON
    {
        return Err(err(h + 16, "invalid OMNIC key 2 wavenumber bounds"));
    }

    let expected = npts
        .checked_mul(4)
        .ok_or_else(|| err(spectrum.offset, "spectrum byte length overflow"))?;
    if spectrum.length != expected {
        return Err(err(
            spectrum.offset,
            format!(
                "OMNIC key 3 length {} does not match key 2 npts*4 ({expected})",
                spectrum.length
            ),
        ));
    }

    let peak_positions = peaks.map(|blk| peak_positions(data, blk)).transpose()?;
    Ok(ParsedSpa {
        title,
        ordinate,
        x_unit,
        acquired_epoch_secs,
        npts,
        wmax,
        wmin,
        data: spectrum,
        peak_positions,
    })
}
