//! One closed table of units for every format.
//!
//! Each unit records its source. A Unit Ontology (UO) accession is from `uo.obo` in
//! `bio-ontology-research-group/unit-ontology` at commit 311f3d222444fcf8adf032dfa58f3c1b55bd22af (data-version
//! `releases/2026-10-12`), and a PSI-MS accession from `psi-ms.obo` at the commit `tests/python/vendor_psi_ms.py`
//! pins. A unit with no term of its own is an SI prefix on a term (SI Brochure, 9th edition, 2019), or from NIST
//! Special Publication 811 (2008 edition).
//!
//! A format whose unit is not here adds it here, with its source, rather than keeping a unit table of its own.

use super::Source;

/// A unit of a number in a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    Minute,
    Second,
    Millisecond,
    Microsecond,
    /// Mass-to-charge ratio.
    MassToCharge,
    /// Detector counts.
    Count,
    Nanometer,
    /// Wavenumber, cm⁻¹.
    ReciprocalCentimeter,
    AbsorbanceUnit,
    MilliAbsorbanceUnit,
    Percent,
    Volt,
    Millivolt,
    Microvolt,
    Picoampere,
    Nanoampere,
    /// Conductance, as a conductivity detector reports it.
    Microsiemens,
    Pascal,
    Kilopascal,
    Megapascal,
    Bar,
    PoundPerSquareInch,
    Gram,
    NanogramPerMilliliter,
    Microliter,
    Milliliter,
    MicroliterPerMinute,
    MilliliterPerMinute,
    Hertz,
    Megahertz,
    PartsPerMillion,
    Kelvin,
    DegreeCelsius,
    /// Angle, such as an NMR phase correction.
    Degree,
    Electronvolt,
    /// A ratio or a scale factor.
    Dimensionless,
}

impl Unit {
    /// Every unit, in declaration order.
    pub const ALL: &'static [Self] = &[
        Self::Minute,
        Self::Second,
        Self::Millisecond,
        Self::Microsecond,
        Self::MassToCharge,
        Self::Count,
        Self::Nanometer,
        Self::ReciprocalCentimeter,
        Self::AbsorbanceUnit,
        Self::MilliAbsorbanceUnit,
        Self::Percent,
        Self::Volt,
        Self::Millivolt,
        Self::Microvolt,
        Self::Picoampere,
        Self::Nanoampere,
        Self::Microsiemens,
        Self::Pascal,
        Self::Kilopascal,
        Self::Megapascal,
        Self::Bar,
        Self::PoundPerSquareInch,
        Self::Gram,
        Self::NanogramPerMilliliter,
        Self::Microliter,
        Self::Milliliter,
        Self::MicroliterPerMinute,
        Self::MilliliterPerMinute,
        Self::Hertz,
        Self::Megahertz,
        Self::PartsPerMillion,
        Self::Kelvin,
        Self::DegreeCelsius,
        Self::Degree,
        Self::Electronvolt,
        Self::Dimensionless,
    ];

    /// Where the unit is defined.
    #[must_use]
    pub const fn source(self) -> Source {
        use Source::Standard;
        match self {
            Self::Minute => Standard("UO:0000031 minute"),
            Self::Second => Standard("UO:0000010 second"),
            Self::Millisecond => Standard("UO:0000028 millisecond"),
            Self::Microsecond => Standard("UO:0000029 microsecond"),
            Self::MassToCharge => Standard("MS:1000040 m/z"),
            Self::Count => Standard("MS:1000131 number of detector counts"),
            Self::Nanometer => Standard("UO:0000018 nanometer"),
            Self::ReciprocalCentimeter => {
                Standard("SI Brochure: reciprocal metre with the prefix centi")
            }
            Self::AbsorbanceUnit => Standard("UO:0000269 absorbance unit"),
            Self::MilliAbsorbanceUnit => {
                Standard("UO:0000269 absorbance unit with the prefix milli")
            }
            Self::Percent => Standard("UO:0000187 percent"),
            Self::Volt => Standard("UO:0000218 volt"),
            Self::Millivolt => Standard("UO:0000247 millivolt"),
            Self::Microvolt => Standard("UO:0000249 microvolt"),
            Self::Picoampere => Standard("UO:0010054 picoampere"),
            Self::Nanoampere => Standard("UO:0000011 ampere with the prefix nano"),
            Self::Microsiemens => Standard("UO:0000264 siemens with the prefix UO:0000299 micro"),
            Self::Pascal => Standard("UO:0000110 pascal"),
            Self::Kilopascal => Standard("UO:0000110 pascal with the prefix kilo"),
            Self::Megapascal => Standard("UO:0000110 pascal with the prefix mega"),
            Self::Bar => Standard("UO:0010069 bar"),
            Self::PoundPerSquareInch => Standard("NIST SP 811: pound-force per square inch"),
            Self::Gram => Standard("UO:0000021 gram"),
            Self::NanogramPerMilliliter => Standard("UO:0000275 nanogram per milliliter"),
            Self::Microliter => Standard("UO:0000101 microliter"),
            Self::Milliliter => Standard("UO:0000098 milliliter"),
            Self::MicroliterPerMinute => Standard("UO:0000271 microliters per minute"),
            Self::MilliliterPerMinute => Standard("UO:0000098 milliliter per UO:0000031 minute"),
            Self::Hertz => Standard("UO:0000106 hertz"),
            Self::Megahertz => Standard("UO:0000106 hertz with the prefix mega"),
            Self::PartsPerMillion => Standard("UO:0000169 parts per million"),
            Self::Kelvin => Standard("UO:0000012 kelvin"),
            Self::DegreeCelsius => Standard("UO:0000027 degree Celsius"),
            Self::Degree => Standard("UO:0000185 degree"),
            Self::Electronvolt => Standard("UO:0000266 electronvolt"),
            Self::Dimensionless => Standard("UO:0000186 dimensionless unit"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_unit_is_listed_once_and_names_a_standard() {
        for (i, unit) in Unit::ALL.iter().enumerate() {
            assert!(!Unit::ALL[..i].contains(unit), "{unit:?}");
            let Source::Standard(text) = unit.source() else {
                panic!("{unit:?} has no standard source");
            };
            assert!(!text.is_empty());
        }
    }
}
