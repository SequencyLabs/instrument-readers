use super::*;

#[derive(Debug, Clone, Copy)]
pub struct TextSlot(pub Text);

impl PartialEq for TextSlot {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl TextSlot {
    #[must_use]
    pub fn value<'a>(&self, review: &'a ReviewTexts) -> Option<Cow<'a, str>> {
        review.value(self.0.region())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Named {
    Constant(&'static str),
    Text(TextSlot),
}

impl Named {
    #[must_use]
    pub fn value<'a>(&self, review: &'a ReviewTexts) -> Option<Cow<'a, str>> {
        match self {
            Self::Constant(s) => Some(Cow::Borrowed(s)),
            Self::Text(t) => t.value(review),
        }
    }

    #[must_use]
    pub const fn constant(&self) -> Option<&'static str> {
        match self {
            Self::Constant(s) => Some(s),
            Self::Text(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcquisitionMode {
    Qf,
    Qsim,
    Qseq,
    Dqd,
}

impl AcquisitionMode {
    pub(super) const fn complex(self) -> bool {
        matches!(self, Self::Qsim | Self::Dqd)
    }

    pub(super) fn from_code(code: i64) -> Option<Self> {
        ACQUISITION_MODES
            .iter()
            .find(|(c, _)| *c == code)
            .map(|&(_, mode)| mode)
    }
}

pub const ACQUISITION_MODES: [(i64, AcquisitionMode); 4] = [
    (0, AcquisitionMode::Qf),
    (1, AcquisitionMode::Qsim),
    (2, AcquisitionMode::Qseq),
    (3, AcquisitionMode::Dqd),
];

#[derive(Debug, Clone, Copy)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

impl PartialEq for Complex {
    fn eq(&self, other: &Self) -> bool {
        self.re.to_bits() == other.re.to_bits() && self.im.to_bits() == other.im.to_bits()
    }
}

fn same_bits(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropReason {
    NotDecoded,
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedFile {
    pub file: FileIndex,
    pub length: usize,
    pub reason: DropReason,
    pub allowed: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Vendor(String),
    Text(TextSlot),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParameterValue {
    Whole(Scalar<Whole>),
    Real(Scalar<Real>),
    Flag(bool),
    Named(Named),
    Timestamp(Timestamp),
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub key: Key,
    pub count: Option<usize>,
    pub values: Vec<ParameterValue>,
}

#[derive(Debug, Clone)]
pub struct ParameterFile {
    pub name: &'static str,
    pub procno: Option<u32>,
    pub length: usize,
    pub value_bytes: usize,
    pub parameters: Vec<Parameter>,
    pub line_ending: LineEnding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
}

impl PartialEq for ParameterFile {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.procno == other.procno
            && self.parameters == other.parameters
            && self.line_ending == other.line_ending
    }
}

impl ParameterFile {
    #[must_use]
    pub fn parameter(&self, key: &str) -> Option<&Parameter> {
        self.parameters
            .iter()
            .find(|p| matches!(&p.key, Key::Vendor(k) if k == key))
    }

    #[must_use]
    pub fn number(&self, key: &str) -> Option<f64> {
        match self.parameter(key)?.values.first()? {
            ParameterValue::Whole(n) => Some(n.as_f64()),
            ParameterValue::Real(n) => Some(n.as_f64()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Storage {
    pub byte_order: ByteOrder,
    pub number_type: PdataType,
    pub exponent: Option<i32>,
}

impl Storage {
    #[must_use]
    pub fn factor(&self) -> f64 {
        2.0_f64.powi(self.exponent.unwrap_or(0))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AcquisitionAxis {
    pub nucleus: Option<Named>,
    pub sfo1: Option<Scalar<Frequency>>,
    pub bf1: Option<Scalar<Frequency>>,
    pub o1: Option<Scalar<OffsetHz>>,
    pub sw: Option<Scalar<WidthPpm>>,
    pub sw_h: Option<Scalar<WidthHz>>,
    pub td: Option<Scalar<Count>>,
    pub fn_mode: Option<Scalar<FnMode>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Acquisition {
    pub axes: Vec<AcquisitionAxis>,
    pub pulse_program: Option<Named>,
    pub solvent: Option<Named>,
    pub instrument: Option<TextSlot>,
    pub data_path: Option<TextSlot>,
    pub stamped_at: Option<Timestamp>,
    pub temperature: Option<Scalar<Temperature>>,
    pub scans: Option<Scalar<Count>>,
    pub dummy_scans: Option<Scalar<Count>>,
    pub receiver_gain: Option<Scalar<ReceiverGain>>,
    pub delays: Option<Vec<Scalar<Delay>>>,
    pub acquired_at: Option<Scalar<AcquiredAt>>,
    pub group_delay: Option<Scalar<GroupDelay>>,
    pub decimation: Option<Scalar<Decimation>>,
    pub dsp_firmware: Option<Scalar<DspFirmware>>,
    pub digitizer_mode: Option<Scalar<DigitizerMode>>,
    pub acquisition_mode: Option<AcquisitionMode>,
}

impl Acquisition {
    #[must_use]
    pub fn relaxation_delay(&self) -> Option<f64> {
        self.delays.as_ref()?.get(1).map(Scalar::as_f64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FidKind {
    Fid,
    Ser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TdSource {
    Acqus,
    Acqu,
}

#[derive(Debug, Clone)]
pub enum Points {
    Complex(Vec<Complex>),
    Real(Vec<f64>),
}

impl PartialEq for Points {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Complex(a), Self::Complex(b)) => a == b,
            (Self::Real(a), Self::Real(b)) => same_bits(a, b),
            _ => false,
        }
    }
}

impl Points {
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Complex(v) => v.len(),
            Self::Real(v) => v.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone)]
pub struct Fid {
    pub kind: FidKind,
    pub storage: Storage,
    pub td: usize,
    pub td_source: TdSource,
    pub rows: usize,
    pub points_per_row: usize,
    pub row_bytes: usize,
    pub points: Points,
    pub file: FileIndex,
}

impl PartialEq for Fid {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.storage == other.storage
            && self.td == other.td
            && self.td_source == other.td_source
            && self.rows == other.rows
            && self.points_per_row == other.points_per_row
            && self.points == other.points
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessingAxis {
    pub si: usize,
    pub submatrix: usize,
    pub xdim: Option<Scalar<Count>>,
    pub sf: Option<Scalar<Frequency>>,
    pub offset: Option<Scalar<ShiftPpm>>,
    pub sw_p: Option<Scalar<WidthHz>>,
    pub nucleus: Option<Named>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Real,
    Imaginary,
}

#[derive(Debug, Clone)]
pub struct Spectrum {
    pub parts: Vec<Part>,
    pub shape: Vec<usize>,
    pub values: Vec<f64>,
    pub file: FileIndex,
}

impl PartialEq for Spectrum {
    fn eq(&self, other: &Self) -> bool {
        self.parts == other.parts
            && self.shape == other.shape
            && same_bits(&self.values, &other.values)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Processing {
    pub procno: u32,
    pub title: Option<TextSlot>,
    pub storage: Storage,
    pub axes: Vec<ProcessingAxis>,
    pub spectra: Vec<Spectrum>,
}
