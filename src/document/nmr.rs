//! The neutral NMR measurements: a 1D experiment ([`NmrExperiment`]) and a multidimensional one ([`NmrNd`]), the
//! closed tables their values come from, and the stored arrays ([`Points`]) they share with the 1D spectrum writer.
//! The JCAMP-DX writers in [`crate::export`] take these and nothing else.

use crate::bruker::constants::{VENDOR_NUCLEI, VENDOR_PULPROGS, VENDOR_SOLVENTS};
use crate::document::Source;

/// An array's points as stored, in the type the vendor file stores them in, so a writer prints each in that type's
/// shortest form.
///
/// `PartialEq` compares bits: `-0.0` differs from `0.0`, and a NaN equals the same NaN.
#[derive(Debug, Clone)]
pub enum Points {
    F32(Vec<f32>),
    F64(Vec<f64>),
}

impl Points {
    /// How many points there are.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::F32(v) => v.len(),
            Self::F64(v) => v.len(),
        }
    }

    /// Whether there are no points.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Point `i` widened to `f64`, or `None` past the end.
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

/// An observed nucleus from the closed Bruker nucleus table, such as `1H`. `off` is not a nucleus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nucleus(&'static str);

impl Nucleus {
    /// The table's entry equal to `value`, or `None` when the table lacks it.
    #[must_use]
    pub fn from_table(value: &str) -> Option<Self> {
        table_entry(VENDOR_NUCLEI, value)
            .filter(|&n| n != "off")
            .map(Self)
    }

    /// The nucleus as the table spells it, such as `1H`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

/// A lock solvent from the closed Bruker solvent table, such as `CDCl3`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Solvent(&'static str);

impl Solvent {
    /// The table's entry equal to `value`, or `None` when the table lacks it.
    #[must_use]
    pub fn from_table(value: &str) -> Option<Self> {
        table_entry(VENDOR_SOLVENTS, value).map(Self)
    }

    /// The solvent as the table spells it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

/// A pulse program from the closed Bruker pulse program table, such as `zg30`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PulseProgram(&'static str);

impl PulseProgram {
    /// The table's entry equal to `value`, or `None` when the table lacks it.
    #[must_use]
    pub fn from_table(value: &str) -> Option<Self> {
        table_entry(VENDOR_PULPROGS, value).map(Self)
    }

    /// The pulse program as the table spells it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

/// One frequency axis of a processed spectrum: `procs`, `proc2s` or `proc3s` for Bruker.
#[derive(Debug, Clone, PartialEq)]
pub struct FrequencyAxis {
    /// Points along the axis (`SI`).
    pub size: usize,
    /// Frequency of the first point in Hz relative to the reference, `OFFSET * SF` for Bruker.
    pub first_hz: f64,
    /// Width the points span in Hz, `SW_p` for Bruker. Point `i` is at `first_hz - i * spectral_width_hz / size`.
    pub spectral_width_hz: f64,
    /// Reference frequency of the axis in MHz, `SF` for Bruker: a point at `x` Hz is at `x / reference_mhz` ppm.
    pub reference_mhz: f64,
}

/// How a FID's points were detected, as JCAMP-DX names it in `##.ACQUISITION MODE=` ("JCAMP-DX for NMR", A. N.
/// Davies and P. Lampen, Applied Spectroscopy 47 (1993), section 5.2.6): one channel, two channels in turn, or two
/// channels at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionMode {
    /// `SINGLE`: one channel, real points.
    Single,
    /// `SEQUENTIAL`: two channels sampled in turn, real points.
    Sequential,
    /// `SIMULTANEOUS`: two channels sampled at once, complex points.
    Simultaneous,
}

impl DetectionMode {
    /// The `##.ACQUISITION MODE=` value.
    #[must_use]
    pub const fn jcamp(self) -> &'static str {
        match self {
            Self::Single => "SINGLE",
            Self::Sequential => "SEQUENTIAL",
            Self::Simultaneous => "SIMULTANEOUS",
        }
    }
}

/// A 1D FID: its points as stored, complex or real, and how to scale and time them.
#[derive(Debug, Clone, PartialEq)]
pub struct Fid {
    /// Real part of each complex point, as stored (the even values of a Bruker `fid`); or each point of a FID sampled
    /// as real points.
    pub real: Points,
    /// Imaginary part of each complex point, as stored (the odd values of a Bruker `fid`); `None` for a FID of real
    /// points (Bruker `AQ_mod` `qf` or `qseq`).
    pub imag: Option<Points>,
    /// Factor that scales a stored value to the vendor's intensity, `2^NC` for Bruker.
    pub factor: f64,
    /// Time between points in seconds. For Bruker it is the dwell time `DW` (TopSpin Acquisition Commands and
    /// Parameters 4.2.0, p. 20): `1 / SW_h` between complex points and `1 / (2 SW_h)` between real points.
    pub dwell_s: f64,
    /// How the points were detected (Bruker `AQ_mod`).
    pub mode: DetectionMode,
}

/// A 1D processed spectrum: its points as stored, high frequency first, and its frequency axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Spectrum {
    /// Real points as stored (a Bruker `1r`), as many as the axis has.
    pub real: Points,
    /// Imaginary points as stored (a Bruker `1i`), when present.
    pub imag: Option<Points>,
    /// Factor that scales a stored value to the vendor's intensity, `2^NC_proc` for Bruker.
    pub factor: f64,
    /// The frequency axis.
    pub axis: FrequencyAxis,
    /// Zero-order phase correction in degrees (`PHC0`).
    pub phc0_deg: Option<f64>,
    /// First-order phase correction in degrees (`PHC1`).
    pub phc1_deg: Option<f64>,
}

/// Typed acquisition parameters, written into every file of the experiment. A `None` or non-finite value is left
/// out. Counts and scaling are not here: the writer takes them from the arrays and factors themselves.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NmrParams {
    /// Observed nucleus (`NUC1`).
    pub nucleus: Option<Nucleus>,
    /// Transmitter frequency in MHz (`SFO1`).
    pub observe_mhz: Option<f64>,
    /// Base spectrometer frequency in MHz (`BF1`).
    pub base_mhz: Option<f64>,
    /// Acquired spectral width in Hz (`SW_h`).
    pub spectral_width_hz: Option<f64>,
    /// Transmitter offset in Hz (`O1`).
    pub transmitter_offset_hz: Option<f64>,
    /// Lock solvent (`SOLVENT`).
    pub solvent: Option<Solvent>,
    /// Sample temperature in kelvin (`TE`).
    pub temperature_k: Option<f64>,
    /// Pulse program (`PULPROG`).
    pub pulse_program: Option<PulseProgram>,
    /// Digital filter group delay in points (`GRPDLY`).
    pub group_delay: Option<f64>,
    /// Decimation factor (`DECIM`).
    pub decim: Option<f64>,
    /// Digital signal processor firmware version (`DSPFVS`).
    pub dspfvs: Option<i64>,
    /// Number of scans (`NS`).
    pub scans: Option<u64>,
    /// Number of dummy scans (`DS`).
    pub dummy_scans: Option<u64>,
    /// Receiver gain (`RG`).
    pub receiver_gain: Option<f64>,
    /// Relaxation delay in seconds (`D1`).
    pub relaxation_delay_s: Option<f64>,
}

/// One 1D NMR experiment: its FID, its processed spectra and its parameters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NmrExperiment {
    /// The FID, when the reader decoded one.
    pub fid: Option<Fid>,
    /// Every processed spectrum the reader decoded, such as each of a Bruker experiment's `pdata` folders.
    pub spectra: Vec<Spectrum>,
    /// The typed parameters.
    pub params: NmrParams,
}

/// How an indirect dimension was acquired (`FnMODE` of `acqu2s` or `acqu3s`). A reader that finds no `FnMODE` sets
/// [`FnMode::Undefined`]. The codes and their names are nmrglue's (`add_axis_to_udic` in `nmrglue/fileio/bruker.py`
/// at commit `f4a2c1f3cbb499e6b9d91d38cb5355776fe0b047`).
/// Whether a mode is phase sensitive is Bruker's: Table 5.1 of "Pulse Programming", TopSpin 2.1 version 2.1.1, lists
/// QF under the phase-insensitive `mc` clause `F1QF`, and QSEQ, States, TPPI and States-TPPI under `F1PH`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FnMode {
    /// 0: undefined: the pulse program has no `mc` statement, and processing falls back to `MC2`.
    #[default]
    Undefined,
    /// 1: `QF`, phase insensitive.
    Qf,
    /// 2: `QSEQ`, phase sensitive. nmrglue's comment calls it magnitude; Bruker's Table 5.1 lists it under `F1PH`.
    Qseq,
    /// 3: `TPPI`.
    Tppi,
    /// 4: `States`.
    States,
    /// 5: `States-TPPI`.
    StatesTppi,
    /// 6: `Echo-Antiecho`.
    EchoAntiecho,
}

const NMRGLUE_FNMODE: Source = Source::Published(
    "nmrglue f4a2c1f3cbb499e6b9d91d38cb5355776fe0b047 nmrglue/fileio/bruker.py add_axis_to_udic",
);

impl FnMode {
    /// Every mode, in code order.
    pub const ALL: [Self; 7] = [
        Self::Undefined,
        Self::Qf,
        Self::Qseq,
        Self::Tppi,
        Self::States,
        Self::StatesTppi,
        Self::EchoAntiecho,
    ];

    /// The mode with this `FnMODE` code, or `None` when the table lacks it.
    #[must_use]
    pub fn from_code(code: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.code() == code)
    }

    /// The `FnMODE` code.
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

    /// Where the table's entries come from.
    #[must_use]
    pub const fn source(self) -> Source {
        NMRGLUE_FNMODE
    }
}

/// One indirect dimension of a multidimensional experiment: its acquisition parameters (`acqu2s` or `acqu3s` for
/// Bruker) and its time step. The direct dimension's parameters are the experiment's [`NmrParams`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IndirectAxis {
    /// Nucleus of the dimension.
    pub nucleus: Option<Nucleus>,
    /// Transmitter frequency in MHz (`SFO1` of `acqu2s`).
    pub observe_mhz: Option<f64>,
    /// Acquired spectral width in Hz, `SW_h` of `acqu2s` for Bruker (`SWH = SW * SFO1`). With
    /// [`IndirectAxis::fn_mode`], it sets the time between rows: a writer derives each row's time from these two alone.
    pub spectral_width_hz: f64,
    /// Transmitter offset in Hz (`O1`).
    pub transmitter_offset_hz: Option<f64>,
    /// How the dimension was acquired (`FnMODE`).
    pub fn_mode: FnMode,
    /// Rows acquired along the dimension (`TD`).
    pub size: usize,
}

/// The acquired `ser`: one complex FID per row, each value as stored.
///
/// The rows run over the indirect dimensions in row-major order, the last of [`NmrNd::indirect`] slowest, as nmrglue
/// 0.12's `guess_shape` sizes a Bruker `ser` (`TD` of `acqu3s`, then of `acqu2s`, then of `acqus`). So there are as
/// many rows as the indirect sizes multiply to.
#[derive(Debug, Clone, PartialEq)]
pub struct Ser {
    /// Real part of every complex point, row after row: `TD / 2` points in each row for Bruker.
    pub real: Points,
    /// Imaginary part of every complex point, in the same order.
    pub imag: Points,
    /// Factor that scales a stored value to the vendor's intensity, `2^NC` for Bruker.
    pub factor: f64,
    /// Time between complex points of a row in seconds, `1 / SW_h` of `acqus` for Bruker.
    pub dwell_s: f64,
}

/// Whether a processed spectrum holds the real or the imaginary part along an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Real,
    Imaginary,
}

/// One part of a processed spectrum, such as a Bruker `2ri`, every point as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Quadrant {
    /// The part along each axis, in the order of [`SpectrumNd::axes`]: `2ri` is `[Real, Imaginary]`, real in F2.
    pub parts: Vec<Part>,
    /// Every point in row-major order over the axes, the last of [`SpectrumNd::axes`] slowest, so F2 varies fastest.
    /// A reader untiles the file's `XDIM` submatrices first, as nmrglue 0.12's `reorder_submatrix` does.
    pub values: Points,
}

impl Quadrant {
    /// The letters Bruker names the file with, F2 first: `rr`, `ri`, `ir`, `ii`, or `rrr` and so on for 3D.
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

/// One multidimensional processed spectrum, such as a Bruker `pdata` folder: every part it holds, on shared axes.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectrumNd {
    /// The axes, the direct dimension first: F2 (`procs`) then F1 (`proc2s`) for 2D, then `proc3s` for 3D.
    pub axes: Vec<FrequencyAxis>,
    /// Factor that scales a stored value to the vendor's intensity, `2^NC_proc` for Bruker.
    pub factor: f64,
    /// Every part the spectrum holds, such as `2rr`, `2ri`, `2ir` and `2ii`, whichever exist, each at most once.
    pub quadrants: Vec<Quadrant>,
}

/// One multidimensional NMR experiment, 2D or more: its `ser`, its processed spectra and its parameters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NmrNd {
    /// The acquired `ser`, when the reader decoded one.
    pub ser: Option<Ser>,
    /// Every processed spectrum the reader decoded.
    pub spectra: Vec<SpectrumNd>,
    /// The acquisition parameters of the direct dimension and of the experiment, as a 1D experiment holds them.
    pub params: NmrParams,
    /// Each indirect dimension: `acqu2s`, then `acqu3s` for 3D.
    pub indirect: Vec<IndirectAxis>,
}
