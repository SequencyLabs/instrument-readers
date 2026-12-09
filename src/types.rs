use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Technique {
    Hplc,
    LcMs,
    Nmr,
    Ir,
    Uv,
    #[default]
    Unknown,
}

impl Technique {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hplc => "hplc",
            Self::LcMs => "lcms",
            Self::Nmr => "nmr",
            Self::Ir => "ir",
            Self::Uv => "uv",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for Technique {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VendorFormat {
    ShimadzuLcd,
    ShimadzuLcm,
    BrukerNmr,
    OpenLabAcaml,
    OpenLabDx,
    OpenLabRx,
    Ole2,
    ThermoRaw,
    AndiCdf,
    OmnicSpa,
    MestReNova,
    ChromeleonRaw,
    WatersRaw,
    AgilentMassHunter,
    ChemStation,
    NewstyleNu3000,
    UvText,
    #[default]
    Unknown,
}

impl VendorFormat {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ShimadzuLcd => "shimadzu_lcd",
            Self::ShimadzuLcm => "shimadzu_lcm",
            Self::BrukerNmr => "bruker_nmr",
            Self::OpenLabAcaml => "openlab_acaml",
            Self::OpenLabDx => "openlab_dx",
            Self::OpenLabRx => "openlab_rx",
            Self::Ole2 => "ole2",
            Self::ThermoRaw => "thermo_raw",
            Self::AndiCdf => "andi_cdf",
            Self::OmnicSpa => "omnic_spa",
            Self::MestReNova => "mestrenova",
            Self::ChromeleonRaw => "chromeleon_raw",
            Self::WatersRaw => "waters_raw",
            Self::AgilentMassHunter => "agilent_masshunter",
            Self::ChemStation => "chemstation",
            Self::NewstyleNu3000 => "newstyle_nu3000",
            Self::UvText => "uv_text",
            Self::Unknown => "unknown",
        }
    }

    #[must_use]
    pub const fn default_technique(self) -> Technique {
        match self {
            Self::ShimadzuLcd
            | Self::ShimadzuLcm
            | Self::OpenLabAcaml
            | Self::OpenLabDx
            | Self::OpenLabRx
            | Self::AndiCdf
            | Self::ChromeleonRaw
            | Self::ChemStation
            | Self::NewstyleNu3000 => Technique::Hplc,
            Self::ThermoRaw | Self::WatersRaw | Self::AgilentMassHunter => Technique::LcMs,
            Self::BrukerNmr | Self::MestReNova => Technique::Nmr,
            Self::OmnicSpa => Technique::Ir,
            Self::UvText => Technique::Uv,
            Self::Ole2 | Self::Unknown => Technique::Unknown,
        }
    }
}

impl fmt::Display for VendorFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct GradientStep {
    pub time_min: f64,
    pub b_pct: f64,
    pub c_pct: f64,
    pub d_pct: f64,
}

#[cfg_attr(feature = "python", pyo3::pymethods)]
impl GradientStep {
    #[must_use]
    pub fn a_pct(&self) -> f64 {
        (100.0 - self.b_pct - self.c_pct - self.d_pct).max(0.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct InstrumentMethod {
    pub name: Option<String>,
    pub column: Option<String>,
    pub solvents: Vec<String>,
    pub gradient: Vec<GradientStep>,
    pub flow_rate_ml_min: Option<f64>,
    pub column_temp_c: Option<f64>,
    pub injection_volume_ul: Option<f64>,
    pub wavelength_nm: Option<f64>,
    pub nucleus: Option<String>,
    pub frequency_mhz: Option<f64>,
    pub pulse_program: Option<String>,
    pub scans: Option<u32>,
    pub relaxation_delay_s: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct Peak {
    pub rt_min: Option<f64>,
    pub area: Option<f64>,
    pub area_pct: Option<f64>,
    pub height: Option<f64>,
    pub compound: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    pub label: String,
    pub x_unit: String,
    pub y_unit: String,
    pub points: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InstrumentReading {
    pub technique: Technique,
    pub vendor_format: VendorFormat,
    pub acquired_at: Option<String>,
    pub sample_name: Option<String>,
    pub instrument: Option<String>,
    pub method: InstrumentMethod,
    pub peaks: Vec<Peak>,
    pub traces: Vec<Trace>,
}

impl InstrumentReading {
    #[must_use]
    pub fn main_peak(&self) -> Option<&Peak> {
        self.peaks
            .iter()
            .filter(|p| p.area.is_some())
            .max_by(|a, b| {
                let lhs = a.area.unwrap_or(f64::NEG_INFINITY);
                let rhs = b.area.unwrap_or(f64::NEG_INFINITY);
                lhs.total_cmp(&rhs)
            })
    }
}

#[must_use]
pub fn minmax_bins(points: &[(f64, f64)], bins: usize) -> Vec<(f64, f64)> {
    let n = points.len();
    if bins == 0 || n == 0 {
        return Vec::new();
    }
    if n <= bins {
        return points.to_vec();
    }

    let mut out = Vec::with_capacity(bins.saturating_mul(2).min(n));
    for bucket in 0..bins {
        let start = (bucket * n) / bins;
        let end = ((bucket + 1) * n) / bins;
        if end <= start {
            continue;
        }

        let mut min_idx = start;
        let mut max_idx = start;
        for idx in (start + 1)..end {
            if points[idx].1.total_cmp(&points[min_idx].1).is_lt() {
                min_idx = idx;
            }
            if points[idx].1.total_cmp(&points[max_idx].1).is_gt() {
                max_idx = idx;
            }
        }

        if min_idx == max_idx {
            out.push(points[min_idx]);
        } else if min_idx < max_idx {
            out.push(points[min_idx]);
            out.push(points[max_idx]);
        } else {
            out.push(points[max_idx]);
            out.push(points[min_idx]);
        }
    }
    out
}

pub(crate) fn prominent_peaks(
    x: &[f64],
    signal: &[f64],
    max_peaks: usize,
    min_spacing: f64,
    min_rel_prominence: f64,
) -> Vec<usize> {
    let n = x.len();
    if max_peaks == 0 || n < 3 || n != signal.len() {
        return Vec::new();
    }
    let (mut sig_min, mut sig_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &v in signal {
        if v.is_finite() {
            sig_min = sig_min.min(v);
            sig_max = sig_max.max(v);
        }
    }
    let span = sig_max - sig_min;
    if !span.is_finite() || span <= 0.0 {
        return Vec::new();
    }
    let min_prom = span * min_rel_prominence;

    let mut candidates: Vec<(usize, f64)> = Vec::new();
    for i in 1..(n - 1) {
        let cur = signal[i];
        if !cur.is_finite() || cur <= signal[i - 1] || cur < signal[i + 1] {
            continue;
        }
        let mut left_min = cur;
        for &v in signal[..i].iter().rev() {
            if v > cur {
                break;
            }
            if v < left_min {
                left_min = v;
            }
        }
        let mut right_min = cur;
        for &v in &signal[(i + 1)..] {
            if v > cur {
                break;
            }
            if v < right_min {
                right_min = v;
            }
        }
        let prom = cur - left_min.max(right_min);
        if prom >= min_prom {
            candidates.push((i, prom));
        }
    }

    candidates.sort_by(|&(ai, ap), &(bi, bp)| {
        bp.total_cmp(&ap)
            .then_with(|| signal[bi].total_cmp(&signal[ai]))
            .then_with(|| ai.cmp(&bi))
    });

    let mut picked: Vec<usize> = Vec::with_capacity(max_peaks.min(candidates.len()));
    for (idx, _) in candidates {
        if picked.len() == max_peaks {
            break;
        }
        if picked
            .iter()
            .all(|&prev| (x[idx] - x[prev]).abs() >= min_spacing)
        {
            picked.push(idx);
        }
    }
    picked
}
