use sequency_instruments::export::{NotWritten, andi, jcamp_nmr};
use sequency_instruments::types::VendorFormat;

use super::Tally;

#[derive(Debug, PartialEq, Eq)]
pub enum Contract {
    On,
    NotYet,
    NotAFormat,
}

pub const fn contract(f: VendorFormat) -> Contract {
    match f {
        VendorFormat::OmnicSpa | VendorFormat::AndiCdf | VendorFormat::BrukerNmr => Contract::On,
        VendorFormat::ShimadzuLcd
        | VendorFormat::ShimadzuLcm
        | VendorFormat::OpenLabAcaml
        | VendorFormat::OpenLabDx
        | VendorFormat::OpenLabRx
        | VendorFormat::Ole2
        | VendorFormat::ThermoRaw
        | VendorFormat::MestReNova
        | VendorFormat::ChromeleonRaw
        | VendorFormat::WatersRaw
        | VendorFormat::AgilentMassHunter
        | VendorFormat::ChemStation
        | VendorFormat::NewstyleNu3000
        | VendorFormat::UvText => Contract::NotYet,
        VendorFormat::Unknown => Contract::NotAFormat,
    }
}

pub const OPEN_WRITER_GAPS: &[(VendorFormat, NotWritten)] = &[
    (
        VendorFormat::AndiCdf,
        NotWritten::Channel(andi::Withheld::PointAtFill),
    ),
    (
        VendorFormat::AndiCdf,
        NotWritten::Channel(andi::Withheld::NotF32Exact),
    ),
    (
        VendorFormat::AndiCdf,
        NotWritten::Channel(andi::Withheld::TimesNotIncreasing),
    ),
    (
        VendorFormat::AndiCdf,
        NotWritten::Channel(andi::Withheld::TimeAbsent),
    ),
    (
        VendorFormat::AndiCdf,
        NotWritten::Channel(andi::Withheld::NoTemplateSlot),
    ),
    (
        VendorFormat::BrukerNmr,
        NotWritten::Nmr(jcamp_nmr::Withheld::UnsourcedTiming),
    ),
];

pub fn off_contract_gap_formats() -> Vec<VendorFormat> {
    OPEN_WRITER_GAPS
        .iter()
        .map(|&(f, _)| f)
        .filter(|&f| contract(f) != Contract::On)
        .collect()
}

pub fn unhit_writer_gaps(format: VendorFormat, tally: &Tally) -> Vec<String> {
    let name = format!("{format:?}");
    OPEN_WRITER_GAPS
        .iter()
        .filter(|(f, _)| *f == format)
        .map(|(_, gap)| gap.to_string())
        .filter(|gap| !tally.writer_gaps.contains_key(&(name.clone(), gap.clone())))
        .collect()
}
