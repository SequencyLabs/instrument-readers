//! Pure-Rust reader for Thermo Nicolet OMNIC `.spa` infrared spectra.
//!
//! Reads the 16-byte block directory at offset 304 (key 2 = spectrum header, key 3 = float32
//! points, key 27 = history text, keys 100–103 = interferograms, key 104 = peak labels,
//! keys 105–106 = bench/collection parameters, key 128 = reserved, key 130 = typed sub-blocks),
//! the title at offset 30, y-axis unit code, and acquisition timestamp at offset 296 (seconds
//! since 1899-12-31T00:00:00Z).

pub mod document;
pub mod parser;
pub mod types;

pub use parser::parse_document;
pub use types::{
    ByteSpan, FieldKind, Number, NumberRole, NumberType, ParsedSpa, SpaBlock, StringEncoding,
    StringField, StringRole, XUnit,
};

use crate::binary::{format_unix_timestamp, read_f32_le, read_u32_le};
use crate::error::{InstrumentError, Result};
use crate::types::{InstrumentReading, Technique, Trace, VendorFormat, prominent_peaks};

const OMNIC_EPOCH_UNIX_SECS: i64 = -2_209_075_200;
const KEY_PEAK_LABELS: u8 = 104;

/// One infrared absorption peak position and intensity (strictly numeric, no text labels).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct OmnicPeak {
    pub cm1: f64,
    pub intensity: f64,
}

/// Lightweight header metadata parsed from an OMNIC `.spa` file.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct OmnicHeader {
    /// Spectrum title stored at offset 30.
    pub title: String,
    /// Canonical y-axis unit (`"reflectance_pct"`, `"transmittance_pct"`, or `"absorbance"`).
    pub y_unit: Option<String>,
    /// Acquisition timestamp as seconds since 1899-12-31T00:00:00Z.
    pub acquired_epoch_secs: u32,
}

/// Parsed OMNIC `.spa` spectrum with wavenumber axis, intensity values, metadata, and timestamp.
#[derive(Debug, Clone, PartialEq)]
pub struct OmnicSpectrum {
    /// Ascending wavenumbers in cm^-1.
    pub wavenumbers: Vec<f64>,
    /// Intensity values matching `wavenumbers`.
    pub intensities: Vec<f64>,
    /// Spectrum title stored at offset 30.
    pub title: String,
    /// Canonical y-axis unit (`"reflectance_pct"`, `"transmittance_pct"`, or `"absorbance"`).
    pub y_unit: Option<String>,
    /// Acquisition timestamp as seconds since 1899-12-31T00:00:00Z.
    pub acquired_epoch_secs: u32,
}

/// Parses header metadata (title, y-axis unit, timestamp) of an OMNIC `.spa` buffer via [`parse_document`].
pub fn parse_header(data: &[u8]) -> Result<OmnicHeader> {
    let doc = parse_document(data)?;
    Ok(OmnicHeader {
        title: doc.title,
        y_unit: doc.y_unit,
        acquired_epoch_secs: doc.acquired_epoch_secs,
    })
}

/// Parses an OMNIC `.spa` buffer into an [`OmnicSpectrum`] via [`parse_document`].
pub fn parse_spa(data: &[u8]) -> Result<OmnicSpectrum> {
    spectrum(data).map(|(spectrum, _)| spectrum)
}

fn points_from_doc(data: &[u8], doc: &ParsedSpa) -> Result<(Vec<f64>, Vec<f64>)> {
    let pts_blk =
        doc.blocks.iter().find(|b| b.key == 3).ok_or_else(|| {
            InstrumentError::InvalidOmnic("OMNIC spectrum without key 3".to_owned())
        })?;
    let raw_pts = &data[pts_blk.offset..pts_blk.offset + pts_blk.length];
    let npts = doc.npts;

    let mut wavenumbers = Vec::with_capacity(npts);
    let mut intensities = Vec::with_capacity(npts);
    let step = if npts > 1 {
        (doc.wmin - doc.wmax) / ((npts - 1) as f64)
    } else {
        0.0
    };

    for rev_idx in (0..npts).rev() {
        let wn = doc.wmax + (rev_idx as f64) * step;
        let off = rev_idx * 4;
        let val = f64::from(f32::from_le_bytes([
            raw_pts[off],
            raw_pts[off + 1],
            raw_pts[off + 2],
            raw_pts[off + 3],
        ]));
        wavenumbers.push(wn);
        intensities.push(val);
    }
    Ok((wavenumbers, intensities))
}

fn nearest_intensity(wavenumbers: &[f64], intensities: &[f64], cm1: f64) -> Option<f64> {
    if wavenumbers.is_empty() {
        return None;
    }
    let idx = wavenumbers.partition_point(|&w| w < cm1);
    let chosen = if idx == 0 {
        0
    } else if idx >= wavenumbers.len() {
        wavenumbers.len() - 1
    } else if (wavenumbers[idx] - cm1).abs() < (cm1 - wavenumbers[idx - 1]).abs() {
        idx
    } else {
        idx - 1
    };
    Some(intensities[chosen])
}

fn absorption_inverted(y_unit: Option<&str>, intensities: &[f64]) -> bool {
    match y_unit {
        Some("absorbance") => false,
        Some("transmittance_pct" | "reflectance_pct") => true,
        _ => {
            let mut finite: Vec<f64> = intensities
                .iter()
                .copied()
                .filter(|v| v.is_finite())
                .collect();
            if finite.is_empty() {
                return false;
            }
            finite.sort_by(f64::total_cmp);
            let median = finite[finite.len() / 2];
            let mid = 0.5 * (finite[0] + finite[finite.len() - 1]);
            median >= mid
        }
    }
}

/// Extracts compact numeric infrared absorption peaks from an OMNIC `.spa` file.
///
/// Prefers key 104 vendor-picked peak positions (numeric cm^-1 only, dropping all text labels)
/// paired with the spectrum's intensity at each wavenumber. Falls back to up to `max_peaks`
/// prominent absorption bands from key 3 when key 104 is absent or empty.
pub fn extract_peaks(data: &[u8], max_peaks: usize) -> Result<Vec<OmnicPeak>> {
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let doc = parse_document(data)?;
    let (wavenumbers, intensities) = points_from_doc(data, &doc)?;
    let inverted = absorption_inverted(doc.y_unit.as_deref(), &intensities);

    if let Some(blk) = doc.blocks.iter().find(|b| b.key == KEY_PEAK_LABELS) {
        let start = blk.offset;
        let end = blk.offset + blk.length;
        let count = read_u32_le(data, start).unwrap_or(0) as usize;
        let mut pos = start + 4;
        let mut peaks = Vec::with_capacity(count);
        for _ in 0..count {
            if pos + 14 > end {
                break;
            }
            if let Some(x) = read_f32_le(data, pos + 2) {
                let cm1 = f64::from(x);
                if cm1.is_finite()
                    && cm1 > 0.0
                    && let Some(intensity) = nearest_intensity(&wavenumbers, &intensities, cm1)
                    && intensity.is_finite()
                {
                    peaks.push(OmnicPeak { cm1, intensity });
                }
            }
            pos += 14;
            if let Some(rel_nul) = data[pos..end].iter().position(|&b| b == 0) {
                pos += rel_nul + 1;
            } else {
                break;
            }
        }
        if !peaks.is_empty() {
            if peaks.len() > max_peaks {
                peaks.sort_by(|a, b| {
                    let sa = if inverted { -a.intensity } else { a.intensity };
                    let sb = if inverted { -b.intensity } else { b.intensity };
                    sb.total_cmp(&sa)
                });
                peaks.truncate(max_peaks);
            }
            peaks.sort_by(|a, b| b.cm1.total_cmp(&a.cm1));
            return Ok(peaks);
        }
    }

    let signal: Vec<f64> = intensities
        .iter()
        .map(|&y| if inverted { -y } else { y })
        .collect();
    let indices = prominent_peaks(&wavenumbers, &signal, max_peaks, 15.0, 0.02);
    let mut peaks: Vec<OmnicPeak> = indices
        .into_iter()
        .map(|i| OmnicPeak {
            cm1: wavenumbers[i],
            intensity: intensities[i],
        })
        .collect();
    peaks.sort_by(|a, b| b.cm1.total_cmp(&a.cm1));
    Ok(peaks)
}

/// The spectrum of an OMNIC `.spa` buffer, and the unit of its x axis.
fn spectrum(data: &[u8]) -> Result<(OmnicSpectrum, XUnit)> {
    let doc = parse_document(data)?;
    let (wavenumbers, intensities) = points_from_doc(data, &doc)?;

    Ok((
        OmnicSpectrum {
            wavenumbers,
            intensities,
            title: doc.title,
            y_unit: doc.y_unit,
            acquired_epoch_secs: doc.acquired_epoch_secs,
        },
        doc.x_unit,
    ))
}

/// Parses an OMNIC `.spa` buffer into a unified [`InstrumentReading`].
pub fn read_spa(data: &[u8]) -> Result<InstrumentReading> {
    let (spec, x_unit) = spectrum(data)?;
    let acquired_at = format_unix_timestamp(
        OMNIC_EPOCH_UNIX_SECS + i64::from(spec.acquired_epoch_secs),
        0,
        'T',
        "+00:00",
    );
    let y_unit = spec
        .y_unit
        .clone()
        .unwrap_or_else(|| "intensity".to_owned());
    let points = spec.wavenumbers.into_iter().zip(spec.intensities).collect();
    let sample_name = (!spec.title.trim().is_empty()).then(|| spec.title.trim().to_owned());

    Ok(InstrumentReading {
        technique: Technique::Ir,
        vendor_format: VendorFormat::OmnicSpa,
        acquired_at: Some(acquired_at),
        sample_name,
        traces: vec![Trace {
            label: "IR".to_owned(),
            x_unit: x_unit.label().to_owned(),
            y_unit,
            points,
        }],
        ..InstrumentReading::default()
    })
}
