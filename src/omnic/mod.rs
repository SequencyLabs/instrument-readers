//! Pure-Rust reader and byte-complete masker for Thermo Nicolet OMNIC `.spa` infrared spectra.
//!
//! Reads the 16-byte block directory at offset 304 (key 2 = spectrum header, key 3 = float32
//! points, key 27 = history text, keys 100–103 = interferograms, key 104 = peak labels,
//! keys 105–106 = bench/collection parameters, key 128 = reserved, key 130 = typed sub-blocks),
//! the title at offset 30, y-axis unit code, and acquisition timestamp at offset 296 (seconds
//! since 1899-12-31T00:00:00Z).

pub mod document;
pub mod mask;
pub mod parser;
pub mod types;

pub use mask::{MaskedField, select_fields_to_mask};
pub use parser::parse_document;
pub use types::{
    ByteSpan, FieldKind, Number, NumberRole, NumberType, ParsedSpa, SpaBlock, StringEncoding,
    StringField, StringRole, XUnit,
};

use crate::binary::format_unix_timestamp;
use crate::error::{InstrumentError, Result};
use crate::types::{InstrumentReading, Technique, Trace, VendorFormat};

const OMNIC_EPOCH_UNIX_SECS: i64 = -2_209_075_200;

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

/// The spectrum of an OMNIC `.spa` buffer, and the unit of its x axis.
fn spectrum(data: &[u8]) -> Result<(OmnicSpectrum, XUnit)> {
    let doc = parse_document(data)?;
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
