use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! spelled {
    ($ty:ident { $($(#[$attr:meta])* $variant:ident = $spelling:literal,)* }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
        #[non_exhaustive]
        pub enum $ty {
            $($(#[$attr])* #[serde(rename = $spelling)] $variant,)*
        }

        impl $ty {
            #[cfg(test)]
            pub(crate) const ALL: &'static [Self] = &[$(Self::$variant),*];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $spelling,)*
                }
            }
        }

        impl fmt::Display for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

spelled!(Technique {
    Hplc = "hplc",
    LcMs = "lcms",
    Nmr = "nmr",
    Ir = "ir",
    Uv = "uv",
    #[default]
    Unknown = "unknown",
});

spelled!(VendorFormat {
    ShimadzuLcd = "shimadzu_lcd",
    ShimadzuLcm = "shimadzu_lcm",
    BrukerNmr = "bruker_nmr",
    OpenLabAcaml = "openlab_acaml",
    OpenLabDx = "openlab_dx",
    OpenLabRx = "openlab_rx",
    Ole2 = "ole2",
    ThermoRaw = "thermo_raw",
    AndiCdf = "andi_cdf",
    OmnicSpa = "omnic_spa",
    MestReNova = "mestrenova",
    ChromeleonRaw = "chromeleon_raw",
    WatersRaw = "waters_raw",
    AgilentMassHunter = "agilent_masshunter",
    ChemStation = "chemstation",
    NewstyleNu3000 = "newstyle_nu3000",
    UvText = "uv_text",
    UvSpe = "uv_spe",
    #[default]
    Unknown = "unknown",
});

impl VendorFormat {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ShimadzuLcd => "Shimadzu .lcd",
            Self::ShimadzuLcm => "Shimadzu .lcm",
            Self::BrukerNmr => "Bruker NMR",
            Self::OpenLabAcaml => "OpenLab .acaml",
            Self::OpenLabDx => "OpenLab .dx",
            Self::OpenLabRx => "OpenLab .rx",
            Self::Ole2 => "OLE2 compound file",
            Self::ThermoRaw => "Thermo Finnigan",
            Self::AndiCdf => "ANDI netCDF",
            Self::OmnicSpa => "OMNIC .spa",
            Self::MestReNova => "MestReNova",
            Self::ChromeleonRaw => "Chromeleon signal",
            Self::WatersRaw => "Waters MassLynx",
            Self::AgilentMassHunter => "Agilent MassHunter",
            Self::ChemStation => "ChemStation",
            Self::NewstyleNu3000 => "Newstyle NU3000",
            Self::UvText => "UV text",
            Self::UvSpe => "UV .spe",
            Self::Unknown => "instrument",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct GradientStep {
    pub time_min: f64,
    pub b_pct: f64,
    pub c_pct: f64,
    pub d_pct: f64,
}

impl GradientStep {
    #[must_use]
    pub(crate) fn a_pct(&self) -> f64 {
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct Peak {
    pub rt_min: Option<f64>,
    pub area: Option<f64>,
    pub area_pct: Option<f64>,
    pub height: Option<f64>,
    pub compound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(frozen))]
pub struct Trace {
    pub label: String,
    pub x_unit: String,
    pub y_unit: String,
    pub points: Vec<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wavelength_nm: Option<f64>,
}

#[cfg(feature = "python")]
#[pyo3::pymethods]
impl Trace {
    #[getter]
    fn label(&self) -> &str {
        &self.label
    }

    #[getter]
    fn x_unit(&self) -> &str {
        &self.x_unit
    }

    #[getter]
    fn y_unit(&self) -> &str {
        &self.y_unit
    }

    #[getter]
    fn points(&self) -> Vec<(f64, f64)> {
        self.points.clone()
    }

    #[getter]
    fn points_bytes<'py>(
        &self,
        py: pyo3::Python<'py>,
    ) -> pyo3::PyResult<pyo3::Bound<'py, pyo3::types::PyBytes>> {
        pyo3::types::PyBytes::new_with(py, self.points.len() * 16, |buf| {
            py.detach(|| {
                for (pair, &(x, y)) in buf.as_chunks_mut::<16>().0.iter_mut().zip(&self.points) {
                    pair[..8].copy_from_slice(&x.to_le_bytes());
                    pair[8..].copy_from_slice(&y.to_le_bytes());
                }
            });
            Ok(())
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(frozen))]
pub struct InstrumentReading {
    pub technique: Technique,
    pub vendor_format: VendorFormat,
    pub acquired_at: Option<String>,
    pub sample_name: Option<String>,
    pub instrument: Option<String>,
    pub method: InstrumentMethod,
    pub peaks: Vec<Peak>,
    pub traces: Vec<Trace>,
    #[serde(skip)]
    pub raw: Raw,
}

#[cfg(feature = "python")]
#[pyo3::pymethods]
impl InstrumentReading {
    #[getter]
    const fn technique(&self) -> Technique {
        self.technique
    }

    #[getter]
    const fn vendor_format(&self) -> VendorFormat {
        self.vendor_format
    }

    #[getter]
    fn acquired_at(&self) -> Option<String> {
        self.acquired_at.clone()
    }

    #[getter]
    fn sample_name(&self) -> Option<String> {
        self.sample_name.clone()
    }

    #[getter]
    fn instrument(&self) -> Option<String> {
        self.instrument.clone()
    }

    #[getter]
    fn method(&self) -> InstrumentMethod {
        self.method.clone()
    }

    #[getter]
    fn peaks(&self) -> Vec<Peak> {
        self.peaks.clone()
    }

    #[getter]
    fn traces(&self) -> Vec<Trace> {
        self.traces.clone()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Raw(pub(crate) Option<crate::export::Stored>);

impl InstrumentReading {
    pub(crate) fn fill_from(&mut self, other: Self) {
        let Self {
            technique: _,
            vendor_format: _,
            acquired_at,
            sample_name,
            instrument,
            method,
            peaks: _,
            traces,
            raw: _,
        } = other;
        self.acquired_at = self.acquired_at.take().or(acquired_at);
        self.sample_name = self.sample_name.take().or(sample_name);
        self.instrument = self.instrument.take().or(instrument);
        self.method.name = self.method.name.take().or(method.name);
        self.method.wavelength_nm = self.method.wavelength_nm.or(method.wavelength_nm);
        self.traces.extend(traces);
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

    let by_y = |a: &(usize, &(f64, f64)), b: &(usize, &(f64, f64))| a.1.1.total_cmp(&b.1.1);
    let mut out = Vec::with_capacity(bins.saturating_mul(2).min(n));
    for bucket in 0..bins {
        let chunk = &points[(bucket * n) / bins..((bucket + 1) * n) / bins];
        let (Some((lo, &low)), Some((hi, &high))) = (
            chunk.iter().enumerate().min_by(by_y),
            chunk.iter().enumerate().rev().max_by(by_y),
        ) else {
            continue;
        };
        match lo.cmp(&hi) {
            std::cmp::Ordering::Equal => out.push(low),
            std::cmp::Ordering::Less => out.extend([low, high]),
            std::cmp::Ordering::Greater => out.extend([high, low]),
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

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde::de::IntoDeserializer;
    use serde::de::value::{Error, StrDeserializer};

    use super::{Technique, VendorFormat};

    fn from_str<'de, T: Deserialize<'de>>(name: &'de str) -> T {
        let de: StrDeserializer<'de, Error> = name.into_deserializer();
        T::deserialize(de).unwrap()
    }

    #[test]
    fn all_lists_every_variant_in_order_and_serde_spells_each_as_as_str_does() {
        assert_eq!(VendorFormat::ALL.len(), VendorFormat::Unknown as usize + 1);
        assert_eq!(Technique::ALL.len(), Technique::Unknown as usize + 1);
        for (i, &format) in VendorFormat::ALL.iter().enumerate() {
            assert_eq!(format as usize, i, "{format:?}");
            assert_eq!(from_str::<VendorFormat>(format.as_str()), format);
        }
        for &technique in Technique::ALL {
            assert_eq!(from_str::<Technique>(technique.as_str()), technique);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Polarity {
    Positive,
    Negative,
}

impl Polarity {
    #[must_use]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Positive => "+",
            Self::Negative => "-",
        }
    }
}

macro_rules! python_str {
    ($($ty:ty),*) => {$(
        #[cfg(feature = "python")]
        impl<'py> pyo3::IntoPyObject<'py> for $ty {
            type Target = pyo3::types::PyString;
            type Output = pyo3::Bound<'py, Self::Target>;
            type Error = std::convert::Infallible;

            fn into_pyobject(
                self,
                py: pyo3::Python<'py>,
            ) -> std::result::Result<Self::Output, Self::Error> {
                Ok(pyo3::types::PyString::new(py, self.as_str()))
            }
        }
    )*};
}

python_str!(Polarity, Technique, VendorFormat);
