//! The document's types: the acquisition, the signal, the processings and the parameter files.

use super::*;

/// Text the lab or the instrument wrote: where it is and how it is encoded. Its bytes are in the [`ReviewTexts`]
/// [`read_document`] returns beside the document, and no writer takes them. Any two slots compare equal, since the
/// document compares what it holds, not the lab's text.
#[derive(Debug, Clone, Copy)]
pub struct TextSlot(pub Text);

impl PartialEq for TextSlot {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl TextSlot {
    /// The slot's text, from the review store the reader returned beside the document.
    #[must_use]
    pub fn value<'a>(&self, review: &'a ReviewTexts) -> Option<Cow<'a, str>> {
        review.value(self.0.region())
    }
}

/// A value TopSpin names: the vendor's exact constant when the closed table holds it, else a lab text slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Named {
    /// The vendor's value, taken from the closed table, never from the file.
    Constant(&'static str),
    /// A value outside the closed table, which the lab may have typed.
    Text(TextSlot),
}

impl Named {
    /// The constant, or the lab's text from the review store.
    #[must_use]
    pub fn value<'a>(&self, review: &'a ReviewTexts) -> Option<Cow<'a, str>> {
        match self {
            Self::Constant(s) => Some(Cow::Borrowed(s)),
            Self::Text(t) => t.value(review),
        }
    }

    /// The constant, when the closed table holds the value.
    #[must_use]
    pub const fn constant(&self) -> Option<&'static str> {
        match self {
            Self::Constant(s) => Some(s),
            Self::Text(_) => None,
        }
    }
}

/// How the spectrometer sampled the FID (`AQ_mod`), by [`ACQUISITION_MODES`]. A writer needs it to place the points, so
/// a code outside that table refuses `acqus`, and with it the `fid` or `ser`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcquisitionMode {
    /// `AQ_mod` 0, `qf`: single-channel detection, real points.
    Qf,
    /// `AQ_mod` 1, `qsim`: simultaneous quadrature detection, complex points.
    Qsim,
    /// `AQ_mod` 2, `qseq`: sequential quadrature detection, real points.
    Qseq,
    /// `AQ_mod` 3, `DQD`: digital quadrature detection, complex points.
    Dqd,
}

impl AcquisitionMode {
    pub(super) const fn complex(self) -> bool {
        matches!(self, Self::Qsim | Self::Dqd)
    }

    /// The mode [`ACQUISITION_MODES`] gives `code`, or None when it gives none.
    pub(super) fn from_code(code: i64) -> Option<Self> {
        ACQUISITION_MODES
            .iter()
            .find(|(c, _)| *c == code)
            .map(|&(_, mode)| mode)
    }
}

/// Each `AQ_mod` code and its mode. "Acquisition Commands and Parameters" (H9775SA4_018) p. 41 gives the four values
/// `qf`, `qsim`, `qseq` and `DQD`, and p. 14 stores a list-valued parameter as the position of its value, the first
/// as 0. This table is both the domain of `AQ_mod` and its refusal: a code it lacks refuses `acqus`.
pub const ACQUISITION_MODES: [(i64, AcquisitionMode); 4] = [
    (0, AcquisitionMode::Qf),
    (1, AcquisitionMode::Qsim),
    (2, AcquisitionMode::Qseq),
    (3, AcquisitionMode::Dqd),
];

/// One complex point: its real and imaginary parts, in arbitrary intensity units. It compares by bits.
#[derive(Debug, Clone, Copy)]
pub struct Complex {
    /// The real part.
    pub re: f64,
    /// The imaginary part.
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

/// Why a whole file of the folder is not in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropReason {
    /// The document has no field for this file, such as an audit trail, a pulse program or `acqu`.
    NotDecoded,
    /// The reader refused the file: the reason, with numbers and vendor key names but no text of the file's.
    Refused(String),
}

/// A whole file of the folder the document does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedFile {
    /// The file, by its position in the list the reader was given.
    pub file: FileIndex,
    /// Its size in bytes.
    pub length: usize,
    /// Why it is not in the document.
    pub reason: DropReason,
    /// The [`ALLOWED_DROPPED`] pattern its path matches, when it is not decoded and one does.
    pub allowed: Option<&'static str>,
}

/// The key of a [`Parameter`].
#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    /// A key `jcamp.rs` knows, as TopSpin writes it after `##`: `$P` for a private parameter, `TITLE` for a standard
    /// one, or `$$` for a comment line.
    Vendor(String),
    /// A private key `jcamp.rs` does not know. Its name may be the lab's, so it is a text slot.
    Text(TextSlot),
}

/// One value of a [`Parameter`].
#[derive(Debug, Clone, PartialEq)]
pub enum ParameterValue {
    /// A number written as a whole number, with no unit.
    Whole(Scalar<Whole>),
    /// A number written with a fraction or an exponent, with no unit.
    Real(Scalar<Real>),
    /// A TopSpin flag, `yes` (true) or `no` (false).
    Flag(bool),
    /// A string: a constant when the key has a closed table that holds it, else a text slot.
    Named(Named),
    /// The time stamp of a `$$` line.
    Timestamp(Timestamp),
    /// An empty string, `<>`, such as an unused item of a string array.
    Empty,
}

/// A record of a parameter file that no dedicated field of the document holds, with every value it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    /// The record's key.
    pub key: Key,
    /// `N + 1` for a `(0..N)` array, which a writer needs to write the array's count when its values are empty.
    pub count: Option<usize>,
    /// The values, in file order.
    pub values: Vec<ParameterValue>,
}

/// A parameter file the document read. Each of its values is a dedicated field of the document or one of its
/// `parameters`, and every other byte is structure a writer recomputes.
#[derive(Debug, Clone)]
pub struct ParameterFile {
    /// The file's vendor name: `acqus`, `acqu2s`, `acqu3s`, `procs`, `proc2s` or `proc3s`.
    pub name: &'static str,
    /// The `pdata` folder it is in, for a processing file.
    pub procno: Option<u32>,
    /// Its size in bytes.
    pub length: usize,
    /// The bytes of its values, numbers, flags and strings, whether a dedicated field or `parameters` holds them.
    pub value_bytes: usize,
    /// Every record no dedicated field holds.
    pub parameters: Vec<Parameter>,
    /// How every line of the file ends. A writer ends each line it writes this way.
    pub line_ending: LineEnding,
}

/// How every line of a parameter file ends. The reader refuses a file whose lines end more than one way, so no flip
/// of one byte of a line ending, such as a CR to a tab or a form feed, reads as an equal document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// `\n`, as TopSpin writes on Linux and macOS.
    Lf,
    /// `\r\n`, as TopSpin writes on Windows.
    CrLf,
}

/// Compares what the file holds: its name, folder, parameters and line ending, not its size.
impl PartialEq for ParameterFile {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.procno == other.procno
            && self.parameters == other.parameters
            && self.line_ending == other.line_ending
    }
}

impl ParameterFile {
    /// The parameter keyed `key` (`$P`, `TITLE`), when no dedicated field holds it.
    #[must_use]
    pub fn parameter(&self, key: &str) -> Option<&Parameter> {
        self.parameters
            .iter()
            .find(|p| matches!(&p.key, Key::Vendor(k) if k == key))
    }

    /// The first value of the parameter keyed `key` as a number, when it is one.
    #[must_use]
    pub fn number(&self, key: &str) -> Option<f64> {
        match self.parameter(key)?.values.first()? {
            ParameterValue::Whole(n) => Some(n.as_f64()),
            ParameterValue::Real(n) => Some(n.as_f64()),
            _ => None,
        }
    }
}

/// How a signal file stores its points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Storage {
    /// Byte order (`BYTORDA`, `BYTORDP`).
    pub byte_order: ByteOrder,
    /// Point type (`DTYPA`, `DTYPP`): `i32` or `f64`.
    pub number_type: PdataType,
    /// The scaling exponent (`NC`, `NC_proc`), when the file records one: each value is the stored point times
    /// `2^exponent`, and `2^0` when it records none.
    pub exponent: Option<i32>,
}

impl Storage {
    /// `2^exponent`, the factor from a stored point to its value.
    #[must_use]
    pub fn factor(&self) -> f64 {
        2.0_f64.powi(self.exponent.unwrap_or(0))
    }
}

/// One acquired dimension, from `acqus` (direct), `acqu2s` or `acqu3s` (indirect).
#[derive(Debug, Clone, PartialEq)]
pub struct AcquisitionAxis {
    /// Observed nucleus (`NUC1`).
    pub nucleus: Option<Named>,
    /// Transmitter frequency (`SFO1`), in MHz.
    pub sfo1: Option<Scalar<Frequency>>,
    /// Basic spectrometer frequency (`BF1`), in MHz.
    pub bf1: Option<Scalar<Frequency>>,
    /// Transmitter offset (`O1`), in Hz.
    pub o1: Option<Scalar<OffsetHz>>,
    /// Spectral width (`SW`), in ppm.
    pub sw: Option<Scalar<WidthPpm>>,
    /// Spectral width (`SW_h`), in Hz.
    pub sw_h: Option<Scalar<WidthHz>>,
    /// Count of acquired points, or of rows in an indirect dimension (`TD`).
    pub td: Option<Scalar<Count>>,
    /// Acquisition mode code of an indirect dimension (`FnMODE`).
    pub fn_mode: Option<Scalar<FnMode>>,
}

/// The acquisition parameters of the experiment, from `acqus` and, for each indirect dimension, `acqu2s` and `acqu3s`.
#[derive(Debug, Clone, PartialEq)]
pub struct Acquisition {
    /// The direct dimension first, then each indirect dimension.
    pub axes: Vec<AcquisitionAxis>,
    /// Pulse program (`PULPROG`), from the closed table of vendor pulse programs.
    pub pulse_program: Option<Named>,
    /// Solvent (`SOLVENT`), from the closed table of vendor solvents.
    pub solvent: Option<Named>,
    /// Spectrometer name (`INSTRUM`), as the lab set it.
    pub instrument: Option<TextSlot>,
    /// The dataset's folder and file, from the `$$ <path>/acqus` comment line. It names the sample, so it is lab text:
    /// callers may read it to link the dataset, and no writer writes it.
    pub data_path: Option<TextSlot>,
    /// When TopSpin wrote `acqus`, from the stamp of its first `$$` comment line.
    pub stamped_at: Option<Timestamp>,
    /// Sample temperature (`TE`), in K.
    pub temperature: Option<Scalar<Temperature>>,
    /// Count of scans (`NS`).
    pub scans: Option<Scalar<Count>>,
    /// Count of dummy scans (`DS`).
    pub dummy_scans: Option<Scalar<Count>>,
    /// Receiver gain (`RG`).
    pub receiver_gain: Option<Scalar<ReceiverGain>>,
    /// Every delay (`D`), in seconds; `D[1]` is the relaxation delay.
    pub delays: Option<Vec<Scalar<Delay>>>,
    /// When the acquisition ended (`DATE`), in seconds since 1970.
    pub acquired_at: Option<Scalar<AcquiredAt>>,
    /// The digital filter's group delay (`GRPDLY`), in points; TopSpin writes -1 when it does not record it.
    pub group_delay: Option<Scalar<GroupDelay>>,
    /// Decimation factor of the digital filter (`DECIM`).
    pub decimation: Option<Scalar<Decimation>>,
    /// Firmware version of the digital filter (`DSPFVS`).
    pub dsp_firmware: Option<Scalar<DspFirmware>>,
    /// Digitizer mode code (`DIGMOD`).
    pub digitizer_mode: Option<Scalar<DigitizerMode>>,
    /// How the FID was sampled (`AQ_mod`).
    pub acquisition_mode: Option<AcquisitionMode>,
}

impl Acquisition {
    /// The relaxation delay, `D[1]`, in seconds.
    #[must_use]
    pub fn relaxation_delay(&self) -> Option<f64> {
        self.delays.as_ref()?.get(1).map(Scalar::as_f64)
    }
}

/// Whether an acquired signal file is a single `fid` or the rows of a multidimensional `ser`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FidKind {
    /// A one-dimensional `fid`.
    Fid,
    /// A multidimensional `ser`, one row per increment of the indirect dimensions.
    Ser,
}

/// Which file gave the count of points in each acquired row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TdSource {
    /// `acqus` `TD`, the status parameter TopSpin writes when the acquisition ends.
    Acqus,
    /// `acqu` `TD`, the foreground parameter, taken only when `acqus` `TD` is 0 and `acqu` `TD` fits the file exactly.
    Acqu,
}

/// The acquired points of every row. Points compare by bits.
#[derive(Debug, Clone)]
pub enum Points {
    /// Complex points (`AQ_mod` `qsim` or `DQD`): each pair of stored values, real then imaginary.
    Complex(Vec<Complex>),
    /// Real points (`AQ_mod` `qf` or `qseq`): each stored value.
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
    /// The count of points.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Complex(v) => v.len(),
            Self::Real(v) => v.len(),
        }
    }

    /// Whether there are no points.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The acquired signal, every row at every point.
#[derive(Debug, Clone)]
pub struct Fid {
    /// `fid` or `ser`.
    pub kind: FidKind,
    /// How the file stores its points (`BYTORDA`, `DTYPA`, `NC`).
    pub storage: Storage,
    /// Stored values in each row (`TD`).
    pub td: usize,
    /// Which file gave `td`.
    pub td_source: TdSource,
    /// Count of rows: 1 for a `fid`, the product of the indirect dimensions' `TD` for a `ser`.
    pub rows: usize,
    /// Points in each row: `TD / 2` complex points, or `TD` real points.
    pub points_per_row: usize,
    /// Bytes each row takes in the file, its points and the padding after them.
    pub row_bytes: usize,
    /// Every point, row after row (`rows * points_per_row`).
    pub points: Points,
    /// The file, by its position in the list the reader was given.
    pub file: FileIndex,
}

/// Compares what the signal holds, not how many bytes of padding follow each row or which file holds it.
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

/// One processed dimension, from `procs` (F2, direct), `proc2s` or `proc3s`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessingAxis {
    /// Count of real points (`SI`).
    pub si: usize,
    /// Points along this axis in each stored submatrix (`XDIM`); equal to `si` when the file is not tiled.
    pub submatrix: usize,
    /// `XDIM` as written, or `None` when the file has none. The document holds it on every axis, though a processed
    /// spectrum's untiled points recompute `submatrix`: `0`, `SI` and any count above `SI` all leave an axis untiled, and
    /// a 1D spectrum is one submatrix whatever it says, so the points cannot tell these spellings apart.
    pub xdim: Option<Scalar<Count>>,
    /// Spectrometer reference frequency (`SF`), in MHz.
    pub sf: Option<Scalar<Frequency>>,
    /// Chemical shift of the first point (`OFFSET`), in ppm.
    pub offset: Option<Scalar<ShiftPpm>>,
    /// Spectral width (`SW_p`), in Hz.
    pub sw_p: Option<Scalar<WidthHz>>,
    /// Nucleus of the axis (`AXNUC`), `off` included.
    pub nucleus: Option<Named>,
}

/// Whether a processed spectrum holds the real or imaginary part along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// `r` in the file name.
    Real,
    /// `i` in the file name.
    Imaginary,
}

/// One processed spectrum file, such as `1r` or `2ri`, every point.
#[derive(Debug, Clone)]
pub struct Spectrum {
    /// The part along each axis, in the order of [`Processing::axes`] (F2 first), as the file name gives them.
    pub parts: Vec<Part>,
    /// Points along each axis, slowest first: `[SI]` for 1D, `[SI of proc2s, SI of procs]` for 2D.
    pub shape: Vec<usize>,
    /// Every point in row-major order of `shape`, untiled from the file's submatrices, as stored: the processing's
    /// [`Storage::factor`] scales it to the vendor's intensity.
    pub values: Vec<f64>,
    /// The file, by its position in the list the reader was given.
    pub file: FileIndex,
}

impl PartialEq for Spectrum {
    fn eq(&self, other: &Self) -> bool {
        self.parts == other.parts
            && self.shape == other.shape
            && same_bits(&self.values, &other.values)
    }
}

/// One processing of the experiment: a `pdata/<procno>` directory.
#[derive(Debug, Clone, PartialEq)]
pub struct Processing {
    /// The folder's number.
    pub procno: u32,
    /// The `title` file, as the lab typed it.
    pub title: Option<TextSlot>,
    /// How its spectra store their points (`BYTORDP`, `DTYPP`, `NC_proc`).
    pub storage: Storage,
    /// F2 (`procs`) first, then `proc2s` and `proc3s`.
    pub axes: Vec<ProcessingAxis>,
    /// Each processed spectrum file, in name order.
    pub spectra: Vec<Spectrum>,
}
