use crate::bruker::constants::{VENDOR_NUCLEI, VENDOR_PULPROGS, VENDOR_SOLVENTS};
use crate::document::Source;

#[derive(Debug, Clone)]
pub enum Points {
    F32(Vec<f32>),
    F64(Vec<f64>),
}

impl Points {
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::F32(v) => v.len(),
            Self::F64(v) => v.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[must_use]
    pub fn get(&self, i: usize) -> Option<f64> {
        match self {
            Self::F32(v) => v.get(i).map(|&p| f64::from(p)),
            Self::F64(v) => v.get(i).copied(),
        }
    }

    pub(crate) fn all_finite(&self) -> bool {
        match self {
            Self::F32(v) => v.iter().all(|p| p.is_finite()),
            Self::F64(v) => v.iter().all(|p| p.is_finite()),
        }
    }
}

impl PartialEq for Points {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::F32(a), Self::F32(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
            }
            (Self::F64(a), Self::F64(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
            }
            _ => false,
        }
    }
}

fn table_entry(table: &'static [&'static str], value: &str) -> Option<&'static str> {
    table.binary_search(&value).ok().map(|i| table[i])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nucleus(&'static str);

impl Nucleus {
    #[must_use]
    pub fn from_table(value: &str) -> Option<Self> {
        table_entry(VENDOR_NUCLEI, value)
            .filter(|&n| n != "off")
            .map(Self)
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Solvent(&'static str);

impl Solvent {
    #[must_use]
    pub fn from_table(value: &str) -> Option<Self> {
        table_entry(VENDOR_SOLVENTS, value).map(Self)
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PulseProgram(&'static str);

impl PulseProgram {
    #[must_use]
    pub fn from_table(value: &str) -> Option<Self> {
        table_entry(VENDOR_PULPROGS, value).map(Self)
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrequencyAxis {
    pub size: usize,
    pub first_hz: f64,
    pub spectral_width_hz: f64,
    pub reference_mhz: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionMode {
    Single,
    Sequential,
    Simultaneous,
}

impl DetectionMode {
    #[must_use]
    pub const fn jcamp(self) -> &'static str {
        match self {
            Self::Single => "SINGLE",
            Self::Sequential => "SEQUENTIAL",
            Self::Simultaneous => "SIMULTANEOUS",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fid {
    pub real: Points,
    pub imag: Option<Points>,
    pub factor: f64,
    pub dwell_s: f64,
    pub mode: DetectionMode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spectrum {
    pub real: Points,
    pub imag: Option<Points>,
    pub factor: f64,
    pub axis: FrequencyAxis,
    pub phc0_deg: Option<f64>,
    pub phc1_deg: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NmrParams {
    pub nucleus: Option<Nucleus>,
    pub observe_mhz: Option<f64>,
    pub base_mhz: Option<f64>,
    pub spectral_width_hz: Option<f64>,
    pub transmitter_offset_hz: Option<f64>,
    pub solvent: Option<Solvent>,
    pub temperature_k: Option<f64>,
    pub pulse_program: Option<PulseProgram>,
    pub group_delay: Option<f64>,
    pub decim: Option<f64>,
    pub dspfvs: Option<i64>,
    pub scans: Option<u64>,
    pub dummy_scans: Option<u64>,
    pub receiver_gain: Option<f64>,
    pub relaxation_delay_s: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NmrExperiment {
    pub fid: Option<Fid>,
    pub spectra: Vec<Spectrum>,
    pub params: NmrParams,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FnMode {
    #[default]
    Undefined,
    Qf,
    Qseq,
    Tppi,
    States,
    StatesTppi,
    EchoAntiecho,
}

const NMRGLUE_FNMODE: Source = Source::Published(
    "nmrglue f4a2c1f3cbb499e6b9d91d38cb5355776fe0b047 nmrglue/fileio/bruker.py add_axis_to_udic",
);

impl FnMode {
    pub const ALL: [Self; 7] = [
        Self::Undefined,
        Self::Qf,
        Self::Qseq,
        Self::Tppi,
        Self::States,
        Self::StatesTppi,
        Self::EchoAntiecho,
    ];

    #[must_use]
    pub fn from_code(code: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.code() == code)
    }

    #[must_use]
    pub const fn code(self) -> i64 {
        match self {
            Self::Undefined => 0,
            Self::Qf => 1,
            Self::Qseq => 2,
            Self::Tppi => 3,
            Self::States => 4,
            Self::StatesTppi => 5,
            Self::EchoAntiecho => 6,
        }
    }

    #[must_use]
    pub const fn source(self) -> Source {
        NMRGLUE_FNMODE
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IndirectAxis {
    pub nucleus: Option<Nucleus>,
    pub observe_mhz: Option<f64>,
    pub spectral_width_hz: f64,
    pub transmitter_offset_hz: Option<f64>,
    pub fn_mode: FnMode,
    pub size: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ser {
    pub real: Points,
    pub imag: Points,
    pub factor: f64,
    pub dwell_s: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Real,
    Imaginary,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Quadrant {
    pub parts: Vec<Part>,
    pub values: Points,
}

impl Quadrant {
    #[must_use]
    pub fn suffix(&self) -> String {
        self.parts
            .iter()
            .map(|p| match p {
                Part::Real => 'r',
                Part::Imaginary => 'i',
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpectrumNd {
    pub axes: Vec<FrequencyAxis>,
    pub factor: f64,
    pub quadrants: Vec<Quadrant>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NmrNd {
    pub ser: Option<Ser>,
    pub spectra: Vec<SpectrumNd>,
    pub params: NmrParams,
    pub indirect: Vec<IndirectAxis>,
}
