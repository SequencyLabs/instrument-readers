//! The ANDI vocabulary: every dimension, attribute and variable name the reader keeps, what each value may be, the
//! closed tables of constants and unit spellings, and the public source of each entry.

use super::decimal::FINITE;
use crate::document::{Domain, Entry, Source, Unit};
use crate::export::andi::Detector;
use crate::netcdf::NcType;

/// A section of the AIA Chromatography Data Standard template, version 1.0 (1992): its dimensions, then the
/// information classes it declares names in, in order, under the template's own headings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Dimensions,
    Administrative,
    SampleDescription,
    DetectionMethod,
    RawData,
    PeakProcessingResults,
}

impl Section {
    /// Every section, in the template's order.
    pub const ALL: [Self; 6] = [
        Self::Dimensions,
        Self::Administrative,
        Self::SampleDescription,
        Self::DetectionMethod,
        Self::RawData,
        Self::PeakProcessingResults,
    ];

    /// The heading `TEMPLATE` gives the section, as written.
    #[must_use]
    pub const fn heading(self) -> &'static str {
        match self {
            Self::Dimensions => "dimensions:",
            Self::Administrative => "Administrative Information Class - Category 1,2 Data Elements",
            Self::SampleDescription => {
                "SAMPLE-DESCRIPTION Information Class - Category 1 Data Elements"
            }
            Self::DetectionMethod => {
                "DETECTION-METHOD Information Class - Category 1 Data Elements"
            }
            Self::RawData => "RAW-DATA Information Class - Category 1 Data Elements",
            Self::PeakProcessingResults => {
                "PEAK-PROCESSING-RESULTS Information Class - Category 2 Elements"
            }
        }
    }

    /// The source an entry of this section cites: `TEMPLATE`, under the section's heading.
    #[must_use]
    pub const fn source(self) -> Source {
        match self {
            Self::Dimensions => spec!("dimensions:"),
            Self::Administrative => {
                spec!("Administrative Information Class - Category 1,2 Data Elements")
            }
            Self::SampleDescription => {
                spec!("SAMPLE-DESCRIPTION Information Class - Category 1 Data Elements")
            }
            Self::DetectionMethod => {
                spec!("DETECTION-METHOD Information Class - Category 1 Data Elements")
            }
            Self::RawData => spec!("RAW-DATA Information Class - Category 1 Data Elements"),
            Self::PeakProcessingResults => {
                spec!("PEAK-PROCESSING-RESULTS Information Class - Category 2 Elements")
            }
        }
    }
}

/// The AIA Chromatography Data Standard template, version 1.0, that `Source::Specification` cites: its path in
/// `AIA_DISTRIBUTION`, and its SHA-256, which `PUBLIC_FILES` also lists.
pub const TEMPLATE: (&str, &str) = (
    "andichrom/distribution/CHROM12.CDL",
    "89e2e37e341d15a1ab98406f9f6dd5573cc3c2323915f47e20c49c97578e2f70",
);

/// The Unit Ontology release `Source::UnitOntology` cites: `uo.obo` at this commit, tagged `v2026-10-12`
/// (data-version `releases/2026-10-12`), and its SHA-256, which `PUBLIC_FILES` also lists.
pub const UNIT_ONTOLOGY: (&str, &str) = (
    "https://raw.githubusercontent.com/bio-ontology-research-group/unit-ontology/\
     311f3d222444fcf8adf032dfa58f3c1b55bd22af/uo.obo",
    "ade7be5a515551d3d653bda8ad256563df322e83c96b41da4f848e8a470c2846",
);

/// The public archive the AIA standard and its test files come from, and its SHA-256. Its `andichrom/distribution`
/// is the AIA's version 1.0 distribution disk of the Chromatography Data Communications Standard. The disk's only
/// statement of the standard is the template `CHROM12.CDL`, which declares each name under its information class,
/// with an example value. No prose specification is public, and ASTM E1947, built on the template, is not public, so
/// no entry cites either.
pub const AIA_DISTRIBUTION: (&str, &str) = (
    "https://downloads.sourceforge.net/project/andi/andi/AIA%20MS10%20Distribution/AIA_MS10.zip",
    "06eaa8447551f8e462f8689d52a41273249ca596b28d473d8addd971573e734e",
);

/// The public test data of OpenChrom's netCDF chromatogram converter, pinned to a commit.
pub const OPENCHROM_TEST_DATA: &str = "https://github.com/OpenChrom/openchrom/tree/fd4a9354259df3c7c7eab66c0d4d2d42c208d73c/\
     openchrom/tests/net.openchrom.csd.converter.supplier.cdf.fragment.test/testData";

/// The manifest of every public file a `Source` names: its archive, path and SHA-256.
pub const PUBLIC_FILES: &str = include_str!("public_files.tsv");

/// The prefix of a shared `Source::Standard` that cites a section of `TEMPLATE`, followed by the section's heading.
pub const SPECIFICATION: &str = "AIA Chromatography Data Standard 1.0, CHROM12.CDL, section ";
/// The prefix of a shared `Source::VendorExample` that cites a test file the AIA distributed with the standard,
/// followed by its name in `andichrom/testdata` of `AIA_DISTRIBUTION`. Only a file of `VENDOR_FILES` is cited.
pub const AIA_TEST_FILE: &str = "AIA_MS10.zip andichrom/testdata/";
/// The AIA test files a named vendor wrote: each file `andichrom/testdata/andichrom.doc` lists under Dionex,
/// Hewlett-Packard, Perkin Elmer, Shimadzu, Thru-Put Systems, Varian or Waters. The eight it lists under "Unknown
/// Source" (`AAA250PM`, `EXAMPLE`, `EXAMPLE1`, `ICI_21_2`, `PCB`, `PK-SUM01N01`, `SPA` and `STEROIDS`) are not here, and
/// no entry cites them.
pub const VENDOR_FILES: &[&str] = &[
    "DIONEX.CDF",
    "DNX-7AN.CDF",
    "HP-CH.CDF",
    "SOLV001.CDF",
    "ACID.CDF",
    "CLASSVP.CDF",
    "CLASS10.CDF",
    "SHMDZU1.CDF",
    "SHIMADZU.CDF",
    "tgnthplas.cdf",
    "tgnthpgc.cdf",
    "tgntpe41.cdf",
    "CAL_3.CDF",
    "VARIAN1.CDF",
    "VARIAN2.CDF",
    "VARIAN3.CDF",
    "VARIAN4.CDF",
    "WAT_9962.CDF",
    "WAT_MS2D.CDF",
    "WAT_490.CDF",
    "WATERS4.CDF",
];
/// The netCDF Users Guide's attribute conventions
/// (<https://docs.unidata.ucar.edu/netcdf-c/current/attribute_conventions.html>).
pub const NETCDF_CONVENTIONS: Source =
    Source::Standard("netCDF Users Guide, attribute conventions");
/// The netCDF Users Guide's best practices (<https://docs.unidata.ucar.edu/netcdf/NUG/best_practices.html>), which
/// mark an unsigned integer variable with `_Unsigned = "true"`.
pub const NETCDF_BEST_PRACTICES: Source = Source::Standard("netCDF Users Guide, best practices");
/// UDUNITS-2, which the netCDF conventions name for `units`: a unit its XML database lists (`min`), or one its grammar
/// forms from a listed unit, such as the plural `minutes` or the prefixed `mV` (milli and volt) and `pA` (pico and
/// ampere).
pub const UDUNITS: Source = Source::Standard("UDUNITS-2");

/// A section of `TEMPLATE`, by its heading.
macro_rules! spec {
    ($heading:literal) => {
        Source::Standard(concat!(
            "AIA Chromatography Data Standard 1.0, CHROM12.CDL, section ",
            $heading
        ))
    };
}
use spec;

/// A test file a named vendor wrote, by its name in `andichrom/testdata`: a file `andichrom/testdata/andichrom.doc`
/// lists under Dionex, Hewlett-Packard, Perkin Elmer, Shimadzu, Thru-Put Systems, Varian or Waters (`VENDOR_FILES`).
/// A file it lists under "Unknown Source" is no source.
macro_rules! aia {
    ($name:literal) => {
        Source::VendorExample(concat!("AIA_MS10.zip andichrom/testdata/", $name))
    };
}

/// A Unit Ontology term of `UNIT_ONTOLOGY`, by its accession and name, with a prefix term when the unit is prefixed.
macro_rules! uo {
    ($term:literal) => {
        Source::Standard(concat!("Unit Ontology ", $term))
    };
}

pub(super) const DIMS: Source = Section::Dimensions.source();
pub(super) const ADMIN: Source = Section::Administrative.source();
pub(super) const SAMPLE: Source = Section::SampleDescription.source();
pub(super) const DETECTION: Source = Section::DetectionMethod.source();
pub(super) const RAW: Source = Section::RawData.source();
pub(super) const PEAKS: Source = Section::PeakProcessingResults.source();

/// The names of a closed set, such as the dimensions, each with its source.
pub(super) type Names = &'static [Entry<&'static str>];

/// What a spelling of a closed table means.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Meaning {
    /// A constant that means only itself, such as a language or a flag.
    Constant,
    /// A unit.
    Unit(Unit),
    /// What a detector measures.
    Detector(Detector),
}

/// One spelling of a closed table, with what it means and its source.
pub type Closed = Entry<(&'static str, Meaning)>;
/// A closed table.
pub(super) type Table = &'static [Closed];

const fn c(spelling: &'static str, source: Source) -> Closed {
    Entry::new((spelling, Meaning::Constant), source)
}

const fn u(spelling: &'static str, unit: Unit, source: Source) -> Closed {
    Entry::new((spelling, Meaning::Unit(unit)), source)
}

const fn d(spelling: &'static str, detector: Detector, source: Source) -> Closed {
    Entry::new((spelling, Meaning::Detector(detector)), source)
}

/// What a text that misses its closed table is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Miss {
    /// The lab's text: a text slot.
    Lab,
    /// It fails the read, since it changes how the numbers read.
    Refuse,
}

/// What a `CHAR` value may be.
#[derive(Debug, Clone, Copy)]
pub(super) enum Kind {
    /// Text the lab wrote.
    Lab,
    /// One of a closed table's spellings, or else what `on_miss` gives. Text of only spaces that the table does not
    /// hold gives nothing (`CharValue::Blank`).
    Closed { table: Table, on_miss: Miss },
    /// A decimal number within the domain.
    Number(Domain),
    /// An ASTM E1947 timestamp.
    Stamp,
    /// A netCDF library revision.
    Revision,
}

/// The netCDF types a numeric value may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Types {
    /// This one type.
    Only(NcType),
    /// `FLOAT` or `DOUBLE`, as the netCDF conventions give `scale_factor` and `add_offset` for unpacked values.
    Real,
    /// The type of the variable the attribute is on, as the netCDF conventions require of `_FillValue`,
    /// `missing_value` and the `valid_` attributes.
    OfVariable,
}

/// How many values a numeric name holds: a variable's rank, or an attribute's count of values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// A scalar variable, or an attribute of one value.
    One,
    /// An attribute of two values.
    Two,
    /// A variable of one dimension, or an attribute of any count of values.
    Many,
}

impl Shape {
    /// The rank a variable of this shape has, or None for `Two`, which no variable has.
    pub(super) const fn rank(self) -> Option<usize> {
        match self {
            Self::One => Some(0),
            Self::Two => None,
            Self::Many => Some(1),
        }
    }

    /// What a value of this shape holds, for a refusal.
    pub(super) const fn describe(self, variable: bool) -> &'static str {
        match (self, variable) {
            (Self::One, true) => "a scalar",
            (Self::Many, true) => "an array of one dimension",
            (Self::Two, true) => "no variable",
            (Self::One, false) => "one number",
            (Self::Two, false) => "two numbers",
            (Self::Many, false) => "numbers",
        }
    }
}

/// What a numeric value may be: its domain, whether it is a measured value, whether it is a time, the netCDF types
/// its source writes, and its shape.
#[derive(Debug, Clone, Copy)]
pub(super) struct Number {
    pub(super) domain: Domain,
    /// A measured value, such as a signal, a time or an amount. An array of measured values needs no domain; a
    /// measured scalar must lie in `domain` unless it is a fill value. Every element of an array that is not measured
    /// must lie in `domain`.
    pub(super) measured: bool,
    /// A time, in the variable's `units`, else in the global `retention_unit`, else in seconds. Its `units` must be a
    /// time unit of `TIME_UNITS`.
    pub(super) time: bool,
    pub(super) types: Types,
    pub(super) shape: Shape,
}

impl Number {
    /// The same, as a scalar variable or an attribute of one value.
    pub(super) const fn one(self) -> Self {
        Self {
            shape: Shape::One,
            ..self
        }
    }

    /// The same, of netCDF type `nc_type` only.
    pub(super) const fn of(self, nc_type: NcType) -> Self {
        Self {
            types: Types::Only(nc_type),
            ..self
        }
    }
}

/// An entry of the vocabulary: a name, what it may be as numbers (None when it may not be numbers), what it may be
/// as text (None when it may not be text), whether `Variable::values` applies it to the variable's values, and where
/// the name comes from.
#[derive(Clone, Copy)]
pub(super) struct Term {
    pub(super) name: &'static str,
    pub(super) numbers: Option<Number>,
    pub(super) text: Option<Kind>,
    /// An attribute that changes how the variable's values read, such as `scale_factor`. A variable may hold it at
    /// most once.
    pub(super) applies: bool,
    pub(super) source: Source,
}

/// Numbers only.
pub(super) const fn n(name: &'static str, numbers: Number, source: Source) -> Term {
    Term {
        name,
        numbers: Some(numbers),
        text: None,
        applies: false,
        source,
    }
}

/// Text only.
pub(super) const fn t(name: &'static str, text: Kind, source: Source) -> Term {
    Term {
        name,
        numbers: None,
        text: Some(text),
        applies: false,
        source,
    }
}

/// Numbers, or text.
pub(super) const fn nt(name: &'static str, numbers: Number, text: Kind, source: Source) -> Term {
    Term {
        name,
        numbers: Some(numbers),
        text: Some(text),
        applies: false,
        source,
    }
}

/// An attribute `Variable::values` applies.
const fn applied(term: Term) -> Term {
    Term {
        applies: true,
        ..term
    }
}

/// A spelling of `table`, or else the lab's text.
const fn closed(table: Table) -> Kind {
    Kind::Closed {
        table,
        on_miss: Miss::Lab,
    }
}

/// A spelling of `table`, or else the read fails.
const fn required(table: Table) -> Kind {
    Kind::Closed {
        table,
        on_miss: Miss::Refuse,
    }
}

/// A measured array within `domain`, of `FLOAT` as the template declares every measured variable.
pub(super) const fn measured(domain: Domain) -> Number {
    Number {
        domain,
        measured: true,
        time: false,
        types: Types::Only(NcType::Float),
        shape: Shape::Many,
    }
}

/// A setting or flag within `domain`, of the type `types` gives.
pub(super) const fn setting(domain: Domain, types: Types, shape: Shape) -> Number {
    Number {
        domain,
        measured: false,
        time: false,
        types,
        shape,
    }
}

/// A signal, a peak's area or height, or a coefficient: any finite number.
pub(super) const SIGNAL: Number = measured(FINITE);
/// A time, up to about 30 years either way.
pub(super) const TIME: Number = Number {
    domain: Domain::Decimal {
        min: -1e9,
        max: 1e9,
    },
    measured: true,
    time: true,
    types: Types::Only(NcType::Float),
    shape: Shape::Many,
};
/// An amount of sample, in the file's unit.
pub(super) const AMOUNT: Number = measured(Domain::Decimal {
    min: 0.0,
    max: 1e15,
});
/// A scale factor or an offset: one finite `FLOAT` or `DOUBLE`.
pub(super) const COEFFICIENT: Number = setting(FINITE, Types::Real, Shape::One);
/// A fill value or a bound of the valid range, of the variable's own type: one, two or any count of them.
const fn bound(shape: Shape) -> Number {
    setting(FINITE, Types::OfVariable, shape)
}
/// The template's yes-or-no flag, a `SHORT` array: 0 is no, 1 is yes.
pub(super) const YES_NO: Number = setting(
    Domain::Int { min: 0, max: 1 },
    Types::Only(NcType::Short),
    Shape::Many,
);

/// The dimension names ANDI declares.
pub(super) const DIMENSIONS: Names = &[
    Entry::new("_2_byte_string", DIMS),
    Entry::new("_4_byte_string", DIMS),
    Entry::new("_8_byte_string", DIMS),
    Entry::new("_12_byte_string", aia!("CLASS10.CDF")),
    Entry::new("_16_byte_string", DIMS),
    Entry::new("_32_byte_string", DIMS),
    Entry::new("_64_byte_string", DIMS),
    Entry::new("_128_byte_string", DIMS),
    Entry::new("_255_byte_string", DIMS),
    Entry::new("point_number", DIMS),
    Entry::new("peak_number", DIMS),
    Entry::new("error_number", DIMS),
];

pub(super) const FLAG: Table = &[c("Y", RAW), c("N", RAW)];
pub(super) const COMPLETENESS: Table = &[c("C1+C2", ADMIN), c("C1", aia!("tgnthpgc.cdf"))];
pub(super) const TEMPLATE_REVISION: Table = &[c("1.0", ADMIN), c("1.0.1", aia!("CLASS10.CDF"))];
pub(super) const LANGUAGES: Table = &[
    c("English-only for now", ADMIN),
    c("English", aia!("ACID.CDF")),
    c("English-only", aia!("DIONEX.CDF")),
    c("English only", aia!("HP-CH.CDF")),
];
pub(super) const SEPARATION: Table = &[
    c("liquid chromatography", ADMIN),
    c("Normal Phase Liquid Chromatography", aia!("SHMDZU1.CDF")),
    c("Gas Liquid Chromatography", aia!("SHIMADZU.CDF")),
    c("gas_chromatography", aia!("tgnthpgc.cdf")),
    c("Chromatography", aia!("CAL_3.CDF")),
    c("none", aia!("DNX-7AN.CDF")),
];
pub(super) const SAMPLE_TYPE: Table = &[
    c("control", SAMPLE),
    c("test", aia!("ACID.CDF")),
    c("standard", aia!("WATERS4.CDF")),
    c("STANDARD", aia!("WAT_490.CDF")),
    c("Unknown", aia!("CLASS10.CDF")),
    c("UNKNOWN", aia!("WAT_9962.CDF")),
];
/// Units of a detector's signal. UO:0000269 "absorbance unit" lists `AU` as an exact synonym, and UO:0000297
/// "milli" lists the prefix `m`. A signal unit only labels the values, so a spelling not here is the lab's text and
/// names no unit.
pub(super) const SIGNAL_UNITS: Table = &[
    u("Absorbance Unit", Unit::AbsorbanceUnit, DETECTION),
    u(
        "AU",
        Unit::AbsorbanceUnit,
        uo!("UO:0000269 absorbance unit"),
    ),
    u(
        "mAU",
        Unit::MilliAbsorbanceUnit,
        uo!("UO:0000269 absorbance unit with the prefix UO:0000297 milli"),
    ),
    u("Volts", Unit::Volt, aia!("CAL_3.CDF")),
    u("volts", Unit::Volt, aia!("WATERS4.CDF")),
    u("uV", Unit::Microvolt, aia!("ACID.CDF")),
    u("uVolts", Unit::Microvolt, aia!("tgnthpgc.cdf")),
    u("uS", Unit::Microsiemens, aia!("DIONEX.CDF")),
    u("mV", Unit::Millivolt, UDUNITS),
    u("pA", Unit::Picoampere, UDUNITS),
];
/// Detector names the vendors' test files write, each with what it measures. A name the table does not hold is the
/// lab's text, and its detector is unknown. A flame ionization or electron capture detector has no `Detector` kind, so
/// the files' names for them are not here.
pub(super) const DETECTORS: Table = &[
    d("UV-VIS", ABSORBANCE, aia!("CLASSVP.CDF")),
    d("9065 UV-DAD", ABSORBANCE, aia!("VARIAN1.CDF")),
    d("9050 prog. UV-Vis", ABSORBANCE, aia!("VARIAN2.CDF")),
    d(
        "DAD1 B, Sig=305,190 Ref=550,100",
        ABSORBANCE,
        aia!("HP-CH.CDF"),
    ),
];
const ABSORBANCE: Detector = Detector::Absorbance {
    wavelength_nm: None,
};
/// Units of time. Each is seconds or minutes. A time unit scales the numbers, so any other spelling fails the read.
pub(super) const TIME_UNITS: Table = &[
    u("time in seconds", Unit::Second, RAW),
    u("Time-Sec", Unit::Second, aia!("DIONEX.CDF")),
    u("Seconds", Unit::Second, aia!("CLASS10.CDF")),
    u("seconds", Unit::Second, aia!("HP-CH.CDF")),
    u("Minutes", Unit::Minute, aia!("CLASSVP.CDF")),
    u("min", Unit::Minute, UDUNITS),
    u("minutes", Unit::Minute, UDUNITS),
];
/// Units of a peak's amount. An amount unit only labels the values, so a spelling not here is the lab's text.
pub(super) const AMOUNT_UNITS: Table = &[
    u("grams", Unit::Gram, PEAKS),
    u("ng/mL", Unit::NanogramPerMilliliter, aia!("CLASSVP.CDF")),
    u("ppm", Unit::PartsPerMillion, aia!("DIONEX.CDF")),
    u("ml", Unit::Milliliter, aia!("SHIMADZU.CDF")),
];
/// The units a variable's `units` may name: a signal unit or a time unit. A time variable's must be a time unit.
pub(super) const UNITS: Table =
    &concat::<{ SIGNAL_UNITS.len() + TIME_UNITS.len() }>(SIGNAL_UNITS, TIME_UNITS);

/// The spellings of `a`, then those of `b`.
const fn concat<const N: usize>(a: Table, b: Table) -> [Closed; N] {
    let mut out = [a[0]; N];
    let mut i = 0;
    while i < N {
        out[i] = if i < a.len() { a[i] } else { b[i - a.len()] };
        i += 1;
    }
    out
}

/// A peak's start or stop detection code ("baseline type" in the template), as the vendors' test files write them.
/// Any other code is the lab's text.
pub(super) const DETECTION_CODES: Table = &[
    c("B", aia!("CLASSVP.CDF")),
    c("V", aia!("CLASSVP.CDF")),
    c("1", aia!("ACID.CDF")),
    c("B ", aia!("HP-CH.CDF")),
    c("P ", aia!("HP-CH.CDF")),
    c("V ", aia!("HP-CH.CDF")),
    c("   ", aia!("CLASS10.CDF")),
    c(" V ", aia!("CLASS10.CDF")),
    c("SV ", aia!("CLASS10.CDF")),
    c("T  ", aia!("CLASS10.CDF")),
    c("TV ", aia!("CLASS10.CDF")),
];
/// The value that marks an integer variable unsigned.
pub(super) const UNSIGNED: Table = &[c("true", NETCDF_BEST_PRACTICES)];
/// The global attributes.
pub(super) const GLOBALS: &[Term] = &[
    t("dataset_completeness", closed(COMPLETENESS), ADMIN),
    t("aia_template_revision", closed(TEMPLATE_REVISION), ADMIN),
    t("netcdf_revision", Kind::Revision, ADMIN),
    t("languages", closed(LANGUAGES), ADMIN),
    t("administrative_comments", Kind::Lab, ADMIN),
    t("dataset_origin", Kind::Lab, ADMIN),
    t("dataset_owner", Kind::Lab, ADMIN),
    t("dataset_date_time_stamp", Kind::Stamp, ADMIN),
    t("injection_date_time_stamp", Kind::Stamp, ADMIN),
    t("experiment_title", Kind::Lab, ADMIN),
    t("operator_name", Kind::Lab, ADMIN),
    t("separation_experiment_type", closed(SEPARATION), ADMIN),
    t("company_method_name", Kind::Lab, ADMIN),
    t("company_method_id", Kind::Lab, ADMIN),
    t("pre_experiment_program_name", Kind::Lab, ADMIN),
    t("post_experiment_program_name", Kind::Lab, ADMIN),
    t("source_file_reference", Kind::Lab, ADMIN),
    t("sample_id_comments", Kind::Lab, SAMPLE),
    t("sample_id", Kind::Lab, SAMPLE),
    t("sample_name", Kind::Lab, SAMPLE),
    t("sample_type", closed(SAMPLE_TYPE), SAMPLE),
    nt(
        "sample_injection_volume",
        AMOUNT.one(),
        Kind::Number(AMOUNT.domain),
        SAMPLE,
    ),
    nt(
        "sample_amount",
        AMOUNT.one(),
        Kind::Number(AMOUNT.domain),
        SAMPLE,
    ),
    t("detection_method_table_name", Kind::Lab, DETECTION),
    t("detector_method_comments", Kind::Lab, DETECTION),
    t("detection_method_comments", Kind::Lab, aia!("CLASS10.CDF")),
    t("detection_method_name", Kind::Lab, DETECTION),
    t("detector_name", closed(DETECTORS), DETECTION),
    t("detector_unit", closed(SIGNAL_UNITS), DETECTION),
    t("raw_data_table_name", Kind::Lab, RAW),
    t("retention_unit", required(TIME_UNITS), RAW),
    t("peak_processing_results_table_name", Kind::Lab, PEAKS),
    t("peak_processing_results_comments", Kind::Lab, PEAKS),
    t("peak_processing_method_name", Kind::Lab, PEAKS),
    t("peak_processing_date_time_stamp", Kind::Stamp, PEAKS),
    t("peak_amount_unit", closed(AMOUNT_UNITS), PEAKS),
    t("appl_sw_revision", Kind::Lab, aia!("tgnthpgc.cdf")),
    t("date_time_stamp", Kind::Stamp, aia!("CLASSVP.CDF")),
    t("HP_injection_time", Kind::Lab, aia!("HP-CH.CDF")),
    t("experiment_type", closed(SEPARATION), aia!("CLASS10.CDF")),
    t("instrument_method_filename", Kind::Lab, aia!("CAL_3.CDF")),
    t(
        "peak_processing_method_filename",
        Kind::Lab,
        aia!("CAL_3.CDF"),
    ),
    t("ss_int_std", Kind::Lab, aia!("SOLV001.CDF")),
    t("error_log", Kind::Lab, aia!("CLASS10.CDF")),
    t("uniform_sampling_flag", closed(FLAG), aia!("tgnthpgc.cdf")),
];

/// The variables, with what each `CHAR` variable's rows may be.
pub(super) const VARIABLES: &[Term] = &[
    n("detector_maximum_value", SIGNAL.one(), DETECTION),
    n("detector_minimum_value", SIGNAL.one(), DETECTION),
    n("actual_run_time_length", TIME.one(), RAW),
    n("actual_sampling_interval", TIME.one(), RAW),
    n("actual_delay_time", TIME.one(), RAW),
    n("ordinate_values", SIGNAL, RAW),
    n("raw_data_retention", TIME, RAW),
    n("peak_retention_time", TIME, PEAKS),
    n("peak_amount", AMOUNT, PEAKS),
    n("peak_start_time", TIME, PEAKS),
    n("peak_end_time", TIME, PEAKS),
    n("peak_width", TIME, PEAKS),
    n("peak_area", SIGNAL, PEAKS),
    n("peak_area_percent", SIGNAL, PEAKS),
    n("peak_height", SIGNAL, PEAKS),
    n("peak_height_percent", SIGNAL, PEAKS),
    n("baseline_start_time", TIME, PEAKS),
    n("baseline_start_value", SIGNAL, PEAKS),
    n("baseline_stop_time", TIME, PEAKS),
    n("baseline_stop_value", SIGNAL, PEAKS),
    n("retention_index", SIGNAL, PEAKS),
    n("migration_time", TIME, PEAKS),
    n("peak_asymmetry", SIGNAL, PEAKS),
    n("peak_efficiency", SIGNAL, PEAKS),
    n("mass_on_column", AMOUNT, PEAKS),
    t("error_log", Kind::Lab, ADMIN),
    t("peak_name", Kind::Lab, PEAKS),
    t("peak_start_detection_code", closed(DETECTION_CODES), PEAKS),
    t("peak_stop_detection_code", closed(DETECTION_CODES), PEAKS),
    nt("manually_reintegrated_peaks", YES_NO, closed(FLAG), PEAKS),
    n("peak_area_square_root", SIGNAL, aia!("HP-CH.CDF")),
    n("varian_amount_standard", SIGNAL.one(), aia!("CAL_3.CDF")),
    n("varian_divisor", SIGNAL.one(), aia!("CAL_3.CDF")),
    n("varian_multiplier", SIGNAL.one(), aia!("CAL_3.CDF")),
    n(
        "varian_noise",
        SIGNAL.one().of(NcType::Int),
        aia!("CAL_3.CDF"),
    ),
    n(
        "varian_unidentified_peak_factor",
        SIGNAL.one(),
        aia!("CAL_3.CDF"),
    ),
];

/// The attributes any variable may hold. A numeric variable's values read through those `Variable::values` applies.
pub(super) const VARIABLE_ATTRIBUTES: &[Term] = &[
    t("uniform_sampling_flag", closed(FLAG), RAW),
    t("autosampler_position", Kind::Lab, RAW),
    t(
        "non_uniform_sampling_flag",
        closed(FLAG),
        aia!("SHIMADZU.CDF"),
    ),
    t("units", closed(UNITS), NETCDF_CONVENTIONS),
    applied(n("scale_factor", COEFFICIENT, NETCDF_CONVENTIONS)),
    applied(n("add_offset", COEFFICIENT, NETCDF_CONVENTIONS)),
    applied(n("_FillValue", bound(Shape::One), NETCDF_CONVENTIONS)),
    applied(n("missing_value", bound(Shape::Many), NETCDF_CONVENTIONS)),
    applied(n("valid_range", bound(Shape::Two), NETCDF_CONVENTIONS)),
    applied(n("valid_min", bound(Shape::One), NETCDF_CONVENTIONS)),
    applied(n("valid_max", bound(Shape::One), NETCDF_CONVENTIONS)),
    applied(t("_Unsigned", required(UNSIGNED), NETCDF_BEST_PRACTICES)),
];

/// Attributes a standard says change a variable's values, which this reader does not apply. A variable holding one
/// fails the read.
pub(super) const UNAPPLIED_ATTRIBUTES: &[(&str, Source)] = &[("signedness", NETCDF_CONVENTIONS)];

/// Where each name of the vocabulary comes from, by scope: `dimension`, `global`, `variable` or `variable attribute`.
#[must_use]
pub fn vocabulary() -> Vec<(&'static str, &'static str, Source)> {
    let mut out: Vec<_> = DIMENSIONS
        .iter()
        .map(|e| ("dimension", e.value, e.source))
        .collect();
    for (scope, table) in [
        ("global", GLOBALS),
        ("variable", VARIABLES),
        ("variable attribute", VARIABLE_ATTRIBUTES),
    ] {
        out.extend(table.iter().map(|e| (scope, e.name, e.source)));
    }
    out
}

/// Each closed table's spellings, by the name that holds them, with the source of each.
#[must_use]
pub fn constants() -> Vec<(&'static str, &'static str, Source)> {
    let mut out = Vec::new();
    for table in [GLOBALS, VARIABLES, VARIABLE_ATTRIBUTES] {
        for e in table {
            if let Some(Kind::Closed { table, .. }) = e.text {
                out.extend(table.iter().map(|c| (e.name, c.value.0, c.source)));
            }
        }
    }
    out
}

/// The first spelling of `TIME_UNITS` that means `unit`, which reads back as `unit`, or None when the table has none:
/// `time in seconds`, the template's own, for seconds, and `Minutes`, as Shimadzu's `CLASSVP.CDF` writes it, for
/// minutes. The ANDI writer writes `retention_unit` with it.
pub(crate) fn time_unit_spelling(unit: Unit) -> Option<&'static str> {
    TIME_UNITS
        .iter()
        .find(|e| e.value.1 == Meaning::Unit(unit))
        .map(|e| e.value.0)
}

/// The first spelling of `SIGNAL_UNITS` that means `unit`, which reads back as `unit`, or None when the table has none.
/// The ANDI writer writes `detector_unit` with it.
pub(crate) fn signal_unit_spelling(unit: Unit) -> Option<&'static str> {
    SIGNAL_UNITS
        .iter()
        .find(|e| e.value.1 == Meaning::Unit(unit))
        .map(|e| e.value.0)
}

/// The first spelling of `DETECTORS` that means `detector`, which reads back as `detector`, or None when the table has
/// none. The ANDI writer writes `detector_name` with it.
pub(crate) fn detector_spelling(detector: Detector) -> Option<&'static str> {
    DETECTORS
        .iter()
        .find(|e| e.value.1 == Meaning::Detector(detector))
        .map(|e| e.value.0)
}

/// Whether `text` is the spelling the ANDI writer gives some value of `table`: the table's first spelling of what
/// `text` means, so a file the writer wrote reads back to that value.
fn writes(table: Table, text: &[u8]) -> bool {
    lookup(table, text).is_some_and(|e| {
        table
            .iter()
            .find(|f| f.value.1 == e.value.1)
            .is_some_and(|f| f.value.0.as_bytes() == text)
    })
}

/// Whether the ANDI writer spells some detector `text`, by [`detector_spelling`].
pub(crate) fn writes_detector(text: &[u8]) -> bool {
    writes(DETECTORS, text)
}

/// Whether the ANDI writer spells some signal unit `text`, by [`signal_unit_spelling`].
pub(crate) fn writes_signal_unit(text: &[u8]) -> bool {
    writes(SIGNAL_UNITS, text)
}

/// Whether the ANDI writer spells some time unit `text`, by [`time_unit_spelling`].
pub(crate) fn writes_time_unit(text: &[u8]) -> bool {
    writes(TIME_UNITS, text)
}

/// The sample injection volume as a file stores it, a decimal [`AMOUNT`] admits, when `text` is the canonical text of
/// one: what the ANDI writer writes as `sample_injection_volume`.
pub(crate) fn injection_volume(text: &[u8]) -> Option<super::decimal::Decimal> {
    super::decimal::Decimal::parse(text, AMOUNT.domain)
}

/// The entry of `table` spelled `text`.
pub(super) fn lookup(table: Table, text: &[u8]) -> Option<&'static Closed> {
    table.iter().find(|e| e.value.0.as_bytes() == text)
}

pub(super) fn entry(table: &'static [Term], name: &[u8]) -> Option<&'static Term> {
    table.iter().find(|x| x.name.as_bytes() == name)
}
