use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! spelled {
    ($(#[$tattr:meta])* $ty:ident { $($(#[$attr:meta])* $variant:ident = $spelling:literal,)* }) => {
        $(#[$tattr])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
        #[non_exhaustive]
        pub enum $ty {
            $($(#[$attr])* #[serde(rename = $spelling)] $variant,)*
        }

        impl $ty {
            #[cfg(test)]
            pub(crate) const ALL: &'static [Self] = &[$(Self::$variant),*];

            /// Returns the stable name. Serialized data uses this name.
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

spelled! {
    /// Measurement technique of a reading.
    Technique {
        /// Liquid chromatography with a UV or other non-MS detector.
        Hplc = "hplc",
        /// Liquid chromatography with mass spectrometry.
        LcMs = "lcms",
        /// Nuclear magnetic resonance.
        Nmr = "nmr",
        /// Infrared spectroscopy.
        Ir = "ir",
        /// UV-Vis spectroscopy.
        Uv = "uv",
        /// Gas chromatography.
        Gc = "gc",
        /// Gas chromatography with mass spectrometry.
        GcMs = "gcms",
        /// The file does not state the technique.
        #[default]
        Unknown = "unknown",
    }
}

spelled! {
    /// File format that [`detect`](crate::detect) finds.
    VendorFormat {
        /// Shimadzu LabSolutions LC data, `.lcd`.
        ShimadzuLcd = "shimadzu_lcd",
        /// Shimadzu LabSolutions LC-MS data, `.lcm`.
        ShimadzuLcm = "shimadzu_lcm",
        /// Bruker TopSpin experiment folder.
        BrukerNmr = "bruker_nmr",
        /// Agilent OpenLab CDS result, `.acaml`.
        OpenLabAcaml = "openlab_acaml",
        /// Agilent OpenLab CDS injection archive, `.dx`.
        OpenLabDx = "openlab_dx",
        /// Agilent OpenLab CDS result archive, `.rx`.
        OpenLabRx = "openlab_rx",
        /// OLE2 compound file of an unknown vendor.
        Ole2 = "ole2",
        /// Thermo Finnigan MS data, `.raw`, or sequence, `.sld`.
        ThermoRaw = "thermo_raw",
        /// ANDI chromatography netCDF, `.cdf`.
        AndiCdf = "andi_cdf",
        /// Thermo OMNIC IR spectrum, `.spa`.
        OmnicSpa = "omnic_spa",
        /// Mestrelab MestReNova document, `.mnova`.
        MestReNova = "mestrenova",
        /// Thermo Chromeleon signal or sequence export.
        ChromeleonRaw = "chromeleon_raw",
        /// Waters MassLynx `.raw` folder.
        WatersRaw = "waters_raw",
        /// Agilent MassHunter `.d` folder.
        AgilentMassHunter = "agilent_masshunter",
        /// Agilent ChemStation signal, `.ch` or `.ms`.
        ChemStation = "chemstation",
        /// Newstyle NU3000 export.
        NewstyleNu3000 = "newstyle_nu3000",
        /// UV-Vis spectrophotometer text export.
        UvText = "uv_text",
        /// UV-Vis spectrophotometer binary spectrum, `.spe`.
        UvSpe = "uv_spe",
        /// No reader knows the format.
        #[default]
        Unknown = "unknown",
    }
}

impl VendorFormat {
    /// Returns a display name for people.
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

/// One point of a solvent gradient. Solvent A is the rest to 100 percent.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct GradientStep {
    /// Time from injection, in minutes.
    pub time_min: f64,
    /// Solvent B, in percent.
    pub b_pct: f64,
    /// Solvent C, in percent.
    pub c_pct: f64,
    /// Solvent D, in percent.
    pub d_pct: f64,
}

impl GradientStep {
    #[must_use]
    pub(crate) fn a_pct(&self) -> f64 {
        (100.0 - self.b_pct - self.c_pct - self.d_pct).max(0.0)
    }
}

/// Acquisition method. A field is `None` or empty when the file does not state it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct InstrumentMethod {
    /// Method name.
    pub name: Option<String>,
    /// Column name.
    pub column: Option<String>,
    /// Solvent names, in channel order A, B, C, D.
    pub solvents: Vec<String>,
    /// Solvent gradient, in time order.
    pub gradient: Vec<GradientStep>,
    /// Flow rate, in mL/min.
    pub flow_rate_ml_min: Option<f64>,
    /// Column temperature, in °C.
    pub column_temp_c: Option<f64>,
    /// Injection volume, in µL.
    pub injection_volume_ul: Option<f64>,
    /// Detector wavelength, in nm.
    pub wavelength_nm: Option<f64>,
    /// Observed NMR nucleus, such as `1H`.
    pub nucleus: Option<String>,
    /// Spectrometer frequency, in MHz.
    pub frequency_mhz: Option<f64>,
    /// NMR pulse program name.
    pub pulse_program: Option<String>,
    /// Number of NMR scans.
    pub scans: Option<u32>,
    /// NMR relaxation delay, in seconds.
    pub relaxation_delay_s: Option<f64>,
    /// MS ion polarity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity: Option<Polarity>,
}

/// A peak from the vendor's peak table or from [`pick_peaks`](crate::pick_peaks).
/// A field is `None` when the source does not give it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all, frozen))]
pub struct Peak {
    /// Retention time, in minutes.
    pub rt_min: Option<f64>,
    /// Area, in the units of the trace.
    pub area: Option<f64>,
    /// Area as a percent of the total area.
    pub area_pct: Option<f64>,
    /// Height, in the y unit of the trace.
    pub height: Option<f64>,
    /// Compound name.
    pub compound: Option<String>,
    /// Position on a spectral axis: m/z, nm, cm⁻¹ or ppm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    /// Start of the integration range, in the x unit of the trace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// End of the integration range, in the x unit of the trace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
}

/// A chromatogram or a spectrum.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(frozen))]
pub struct Trace {
    /// Name of the signal, such as a detector channel.
    pub label: String,
    /// Unit of x, such as `min`, `ppm` or `nm`.
    pub x_unit: String,
    /// Unit of y, such as `mAU` or `counts`.
    pub y_unit: String,
    /// Points as `(x, y)`, in x order of the file.
    pub points: Vec<(f64, f64)>,
    /// Detector wavelength of a UV trace, in nm.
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

/// What a reader gets from one instrument file or folder.
///
/// Every reader returns this type. A field is `None` or empty when the file does not state it.
/// [`export::write`](crate::export::write) writes it to an open format.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "python", pyo3::pyclass(frozen))]
pub struct InstrumentReading {
    /// Measurement technique.
    pub technique: Technique,
    /// Format of the file that was read.
    pub vendor_format: VendorFormat,
    /// Acquisition time as ISO 8601 text. It has an offset only when the file gives one.
    pub acquired_at: Option<String>,
    /// Sample name.
    pub sample_name: Option<String>,
    /// Instrument name or model.
    pub instrument: Option<String>,
    /// Acquisition method.
    pub method: InstrumentMethod,
    /// Peaks, from the vendor's peak table or picked from a spectrum.
    pub peaks: Vec<Peak>,
    /// Chromatograms and spectra.
    pub traces: Vec<Trace>,
    /// Run or sequence identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Name of the data file of the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_file: Option<String>,
    /// Sample type, such as sample, blank or standard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_type: Option<String>,
    /// Vial position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vial: Option<String>,
    /// Run status, such as `Completed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Names of the method files and other files that the run uses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// User logins from the audit trail. See [`SYSTEM_LOGINS`](crate::SYSTEM_LOGINS).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logins: Vec<String>,
    /// Runs of a sequence. Each run is one reading.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<InstrumentReading>,
    /// Reader data for [`export::write`](crate::export::write).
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

    #[getter]
    fn id(&self) -> Option<String> {
        self.id.clone()
    }

    #[getter]
    fn data_file(&self) -> Option<String> {
        self.data_file.clone()
    }

    #[getter]
    fn sample_type(&self) -> Option<String> {
        self.sample_type.clone()
    }

    #[getter]
    fn vial(&self) -> Option<String> {
        self.vial.clone()
    }

    #[getter]
    fn status(&self) -> Option<String> {
        self.status.clone()
    }

    #[getter]
    fn files(&self) -> Vec<String> {
        self.files.clone()
    }

    #[getter]
    fn logins(&self) -> Vec<String> {
        self.logins.clone()
    }

    #[getter]
    fn runs(&self) -> Vec<Self> {
        self.runs.clone()
    }
}

/// Reader data for [`export::write`](crate::export::write). Its content is private.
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
            id: _,
            data_file: _,
            sample_type: _,
            vial: _,
            status: _,
            files: _,
            logins: _,
            runs: _,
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

/// Reduces `points` to at most two points for each of `bins` equal bins.
///
/// It keeps the lowest and the highest point of each bin, in x order. Use it to plot a long trace.
/// It returns `points` unchanged when they fit in `bins`.
///
/// ```
/// let points: Vec<(f64, f64)> = (0..1000).map(|i| (f64::from(i), f64::from(i % 7))).collect();
/// assert!(sequency_instruments::minmax_bins(&points, 100).len() <= 200);
/// ```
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

/// MS ion polarity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Polarity {
    /// Positive ions.
    #[serde(rename = "+")]
    Positive,
    /// Negative ions.
    #[serde(rename = "-")]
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
