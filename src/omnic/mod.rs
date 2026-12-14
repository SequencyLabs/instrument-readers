mod parser;
mod types;

pub(crate) use parser::MAGIC;
use parser::parse_document;
use types::{ParsedSpa, XUnit};

use crate::binary::format_unix_timestamp;
use crate::document::Points;
use crate::error::{Error, Kind, Result};
use crate::export::Stored;
use crate::export::jcamp_spectrum::{Ordinate, Spectrum1D};
use crate::types::{InstrumentReading, Peak, Raw, Technique, Trace, VendorFormat, prominent_peaks};

const OMNIC_EPOCH_UNIX_SECS: i64 = -2_209_075_200;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OmnicPeak {
    pub(crate) cm1: f64,
    pub(crate) intensity: f64,
}

pub(crate) struct OmnicSpectrum {
    pub(crate) wavenumbers: Vec<f64>,
    pub(crate) intensities: Vec<f64>,
    title: String,
    pub(crate) y_unit: Option<String>,
    pub(crate) acquired_epoch_secs: u32,
}

pub(crate) fn parse_spa(data: &[u8]) -> Result<OmnicSpectrum> {
    spectrum(data).map(|(spectrum, ..)| spectrum)
}

fn points_from_doc(data: &[u8], doc: &ParsedSpa) -> (Vec<f64>, Vec<f64>) {
    let block = doc.data;
    let (words, _) = data[block.offset..block.offset + block.length].as_chunks::<4>();
    let npts = doc.npts;
    let step = if npts > 1 {
        (doc.wmin - doc.wmax) / ((npts - 1) as f64)
    } else {
        0.0
    };
    words
        .iter()
        .take(npts)
        .enumerate()
        .rev()
        .map(|(i, &word)| {
            (
                doc.wmax + (i as f64) * step,
                f64::from(f32::from_le_bytes(word)),
            )
        })
        .unzip()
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

fn y_unit(ordinate: Option<Ordinate>) -> Option<String> {
    let label = match ordinate? {
        Ordinate::Absorbance => "absorbance",
        Ordinate::TransmittancePercent => "transmittance_pct",
        Ordinate::ReflectancePercent => "reflectance_pct",
    };
    Some(label.to_owned())
}

fn absorption_inverted(ordinate: Option<Ordinate>, intensities: &[f64]) -> bool {
    match ordinate {
        Some(Ordinate::Absorbance) => false,
        Some(Ordinate::TransmittancePercent | Ordinate::ReflectancePercent) => true,
        None => {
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

pub(crate) fn extract_peaks(data: &[u8], max_peaks: usize) -> Result<Vec<OmnicPeak>> {
    if max_peaks == 0 {
        return Ok(Vec::new());
    }
    let doc = parse_document(data)?;
    let (wavenumbers, intensities) = points_from_doc(data, &doc);
    let inverted = absorption_inverted(doc.ordinate, &intensities);
    let absorption = |y: f64| if inverted { -y } else { y };

    let mut peaks: Vec<OmnicPeak> = doc
        .peak_positions
        .iter()
        .flatten()
        .map(|&x| f64::from(x))
        .filter(|&cm1| cm1.is_finite() && cm1 > 0.0)
        .filter_map(|cm1| {
            let intensity = nearest_intensity(&wavenumbers, &intensities, cm1)?;
            intensity
                .is_finite()
                .then_some(OmnicPeak { cm1, intensity })
        })
        .collect();
    if peaks.len() > max_peaks {
        peaks.sort_by(|a, b| absorption(b.intensity).total_cmp(&absorption(a.intensity)));
        peaks.truncate(max_peaks);
    }
    if peaks.is_empty() {
        let signal: Vec<f64> = intensities.iter().map(|&y| absorption(y)).collect();
        peaks = prominent_peaks(&wavenumbers, &signal, max_peaks, 15.0, 0.02)
            .into_iter()
            .map(|i| OmnicPeak {
                cm1: wavenumbers[i],
                intensity: intensities[i],
            })
            .collect();
    }
    peaks.sort_by(|a, b| b.cm1.total_cmp(&a.cm1));
    Ok(peaks)
}

fn spectrum(data: &[u8]) -> Result<(OmnicSpectrum, XUnit, Option<Spectrum1D>)> {
    let doc = parse_document(data)?;
    let (wavenumbers, intensities) = points_from_doc(data, &doc);
    let stored = stored(data, &doc);

    Ok((
        OmnicSpectrum {
            wavenumbers,
            intensities,
            title: doc.title,
            y_unit: y_unit(doc.ordinate),
            acquired_epoch_secs: doc.acquired_epoch_secs,
        },
        doc.x_unit,
        stored,
    ))
}

fn stored(data: &[u8], doc: &ParsedSpa) -> Option<Spectrum1D> {
    const UNIX_2000: i64 = 946_684_800;
    const UNIX_2100: i64 = 4_102_444_800;
    let bound = |x: f64| (x.is_finite() && (0.0..=100_000.0).contains(&x)).then_some(x);
    if doc.x_unit != XUnit::Wavenumber {
        return None;
    }
    let acquired_unix = match doc.acquired_epoch_secs {
        0 => None,
        secs => Some(
            Some(OMNIC_EPOCH_UNIX_SECS + i64::from(secs))
                .filter(|t| (UNIX_2000..=UNIX_2100).contains(t))?,
        ),
    };
    let block = doc.data;
    Some(Spectrum1D {
        ordinate: doc.ordinate?,
        first_x: bound(doc.wmax)?,
        last_x: bound(doc.wmin)?,
        y: Points::F32(
            data[block.offset..block.offset + block.length]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&b| f32::from_le_bytes(b))
                .collect(),
        ),
        acquired_unix,
    })
}

pub(crate) fn read_spa(data: &[u8]) -> Result<InstrumentReading> {
    let (spec, x_unit, stored) = spectrum(data)?;
    let acquired_at = format_unix_timestamp(
        OMNIC_EPOCH_UNIX_SECS + i64::from(spec.acquired_epoch_secs),
        0,
        'T',
        "+00:00",
    );
    let y_unit = spec.y_unit.unwrap_or_else(|| "intensity".to_owned());
    let points = spec.wavenumbers.into_iter().zip(spec.intensities).collect();
    let sample_name = (!spec.title.trim().is_empty()).then(|| spec.title.trim().to_owned());
    let peaks = extract_peaks(data, 15)?
        .into_iter()
        .map(|p| Peak {
            x: Some(p.cm1),
            height: Some(p.intensity),
            ..Peak::default()
        })
        .collect();

    Ok(InstrumentReading {
        technique: Technique::Ir,
        vendor_format: VendorFormat::OmnicSpa,
        acquired_at: Some(acquired_at),
        sample_name,
        peaks,
        traces: vec![Trace {
            label: "IR".to_owned(),
            x_unit: x_unit.label().to_owned(),
            y_unit,
            points,
            ..Trace::default()
        }],
        raw: Raw(stored.map(Stored::Spectrum)),
        ..InstrumentReading::default()
    })
}

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::OmnicSpa, kind)
}
