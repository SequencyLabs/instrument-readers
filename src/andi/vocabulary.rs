use super::decimal::FINITE;
use crate::document::{Domain, Unit};
use crate::export::andi::Detector;
use crate::netcdf::NcType;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Meaning {
    Unit(Unit),
    Detector(Detector),
}

pub(crate) type Closed = (&'static str, Meaning);
pub(crate) type Table = &'static [Closed];

const fn u(spelling: &'static str, unit: Unit) -> Closed {
    (spelling, Meaning::Unit(unit))
}

const fn d(spelling: &'static str, detector: Detector) -> Closed {
    (spelling, Meaning::Detector(detector))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Miss {
    Lab,
    Refuse,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Kind {
    Lab,
    Closed { table: Table, on_miss: Miss },
    Number(Domain),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Types {
    Only(NcType),
    Real,
    OfVariable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    One,
    Two,
    Many,
}

impl Shape {
    pub(super) const fn rank(self) -> Option<usize> {
        match self {
            Self::One => Some(0),
            Self::Two => None,
            Self::Many => Some(1),
        }
    }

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

#[derive(Debug, Clone, Copy)]
pub(super) struct Number {
    pub(super) domain: Domain,
    pub(super) measured: bool,
    pub(super) time: bool,
    pub(super) types: Types,
    pub(super) shape: Shape,
}

impl Number {
    pub(super) const fn one(self) -> Self {
        Self {
            shape: Shape::One,
            ..self
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Term {
    pub(super) name: &'static str,
    pub(super) numbers: Option<Number>,
    pub(super) text: Option<Kind>,
    pub(super) applies: bool,
}

const fn n(name: &'static str, numbers: Number) -> Term {
    Term {
        name,
        numbers: Some(numbers),
        text: None,
        applies: false,
    }
}

const fn t(name: &'static str, text: Kind) -> Term {
    Term {
        name,
        numbers: None,
        text: Some(text),
        applies: false,
    }
}

const fn nt(name: &'static str, numbers: Number, text: Kind) -> Term {
    Term {
        name,
        numbers: Some(numbers),
        text: Some(text),
        applies: false,
    }
}

const fn applied(term: Term) -> Term {
    Term {
        applies: true,
        ..term
    }
}

const fn closed(table: Table) -> Kind {
    Kind::Closed {
        table,
        on_miss: Miss::Lab,
    }
}

const fn required(table: Table) -> Kind {
    Kind::Closed {
        table,
        on_miss: Miss::Refuse,
    }
}

pub(super) const fn measured(domain: Domain) -> Number {
    Number {
        domain,
        measured: true,
        time: false,
        types: Types::Only(NcType::Float),
        shape: Shape::Many,
    }
}

pub(super) const fn setting(domain: Domain, types: Types, shape: Shape) -> Number {
    Number {
        domain,
        measured: false,
        time: false,
        types,
        shape,
    }
}

pub(super) const SIGNAL: Number = measured(FINITE);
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
pub(super) const AMOUNT: Number = measured(Domain::Decimal {
    min: 0.0,
    max: 1e15,
});
pub(super) const COEFFICIENT: Number = setting(FINITE, Types::Real, Shape::One);
const fn bound(shape: Shape) -> Number {
    setting(FINITE, Types::OfVariable, shape)
}

pub(crate) const SIGNAL_UNITS: Table = &[
    u("Absorbance Unit", Unit::Absorbance),
    u("AU", Unit::Absorbance),
    u("mAU", Unit::MilliAbsorbance),
    u("Volts", Unit::Volt),
    u("volts", Unit::Volt),
    u("uV", Unit::Microvolt),
    u("uVolts", Unit::Microvolt),
    u("uS", Unit::Microsiemens),
    u("mV", Unit::Millivolt),
    u("pA", Unit::Picoampere),
];
pub(crate) const DETECTORS: Table = &[
    d("UV-VIS", ABSORBANCE),
    d("9065 UV-DAD", ABSORBANCE),
    d("9050 prog. UV-Vis", ABSORBANCE),
    d("DAD1 B, Sig=305,190 Ref=550,100", ABSORBANCE),
];
const ABSORBANCE: Detector = Detector::Absorbance {
    wavelength_nm: None,
};
pub(crate) const TIME_UNITS: Table = &[
    u("time in seconds", Unit::Second),
    u("Time-Sec", Unit::Second),
    u("Seconds", Unit::Second),
    u("seconds", Unit::Second),
    u("Minutes", Unit::Minute),
    u("min", Unit::Minute),
    u("minutes", Unit::Minute),
];
pub(super) const UNITS: Table =
    &concat::<{ SIGNAL_UNITS.len() + TIME_UNITS.len() }>(SIGNAL_UNITS, TIME_UNITS);

const fn concat<const N: usize>(a: Table, b: Table) -> [Closed; N] {
    let mut out = [a[0]; N];
    let mut i = 0;
    while i < N {
        out[i] = if i < a.len() { a[i] } else { b[i - a.len()] };
        i += 1;
    }
    out
}

pub(super) const GLOBALS: &[Term] = &[
    t("dataset_date_time_stamp", Kind::Lab),
    t("injection_date_time_stamp", Kind::Lab),
    t("experiment_title", Kind::Lab),
    t("operator_name", Kind::Lab),
    t("source_file_reference", Kind::Lab),
    t("sample_name", Kind::Lab),
    nt(
        "sample_injection_volume",
        AMOUNT.one(),
        Kind::Number(AMOUNT.domain),
    ),
    t("detection_method_name", Kind::Lab),
    t("detector_name", closed(DETECTORS)),
    t("detector_unit", closed(SIGNAL_UNITS)),
    t("retention_unit", required(TIME_UNITS)),
];

pub(super) const VARIABLES: &[Term] = &[
    n("actual_run_time_length", TIME.one()),
    n("actual_sampling_interval", TIME.one()),
    n("actual_delay_time", TIME.one()),
    n("ordinate_values", SIGNAL),
    n("raw_data_retention", TIME),
    n("peak_retention_time", TIME),
    n("peak_start_time", TIME),
    n("peak_end_time", TIME),
    n("peak_width", TIME),
    n("peak_area", SIGNAL),
    n("peak_area_percent", SIGNAL),
    n("peak_height", SIGNAL),
    t("peak_name", Kind::Lab),
];

pub(super) const VARIABLE_ATTRIBUTES: &[Term] = &[
    t("units", closed(UNITS)),
    t("uniform_sampling_flag", Kind::Lab),
    applied(n("scale_factor", COEFFICIENT)),
    applied(n("add_offset", COEFFICIENT)),
    applied(n("_FillValue", bound(Shape::One))),
    applied(n("missing_value", bound(Shape::Many))),
    applied(n("valid_range", bound(Shape::Two))),
    applied(n("valid_min", bound(Shape::One))),
    applied(n("valid_max", bound(Shape::One))),
];

pub(super) const UNAPPLIED_ATTRIBUTES: &[&str] = &["signedness"];

pub(crate) fn spelling(table: Table, meaning: Meaning) -> Option<&'static str> {
    table.iter().find(|e| e.1 == meaning).map(|e| e.0)
}

pub(crate) fn writes(table: Table, text: &[u8]) -> bool {
    lookup(table, text)
        .and_then(|e| spelling(table, e.1))
        .is_some_and(|first| first.as_bytes() == text)
}

pub(crate) fn injection_volume(text: &[u8]) -> Option<super::decimal::Decimal> {
    super::decimal::Decimal::parse(text, AMOUNT.domain)
}

pub(super) fn lookup(table: Table, text: &[u8]) -> Option<&'static Closed> {
    table.iter().find(|e| e.0.as_bytes() == text)
}

pub(super) fn entry(table: &'static [Term], name: &[u8]) -> Option<&'static Term> {
    table.iter().find(|x| x.name.as_bytes() == name)
}
