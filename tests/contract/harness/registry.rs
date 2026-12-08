//! Where each vendor format stands on the contract.

use sequency_instruments::export::{NotWritten, andi, jcamp_nmr};
use sequency_instruments::types::VendorFormat;

use super::Tally;

/// Where a vendor format stands on the contract.
#[derive(Debug, PartialEq, Eq)]
pub enum Contract {
    /// A module in the `contract` test runs the harness on it.
    On,
    /// No module runs the harness on it yet. [`super::run`] fails a module whose format [`contract`] still places
    /// here.
    NotYet,
    /// Not a format: [`VendorFormat::Unknown`], which only the toy names.
    NotAFormat,
}

/// Where each vendor format stands on the contract: the only list of them. The match is exhaustive, so a new
/// [`VendorFormat`] fails to compile until it is placed here, and [`super::run`] fails a format module while this
/// match does not place its [`super::Format::VENDOR`] on the contract.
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

/// Why an open writer withholds a measurement by its own design, a gap the writer names rather than a failure, with
/// each format whose reader builds such measurements. [`super::open_files`] and [`super::fidelity`] skip these as they
/// skip [`super::NO_OPEN_WRITER_YET`], and [`super::check_fixture`] and [`super::injection`] count each skip in
/// [`Tally::writer_gaps`], by format and gap. [`super::run`] fails when a read hits a gap not listed for its format,
/// and when no fixture or probe of a format hits a gap listed for it, so the list names exactly the gaps reads reach.
/// A fixture as read may hit a listed gap; a format can also reach its gap only through injected probes, as Bruker
/// TopSpin does, whose fixtures each write every measurement.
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

/// Each format [`OPEN_WRITER_GAPS`] names that [`contract`] does not place on the contract, so no `Format` runs it.
pub fn off_contract_gap_formats() -> Vec<VendorFormat> {
    OPEN_WRITER_GAPS
        .iter()
        .map(|&(f, _)| f)
        .filter(|&f| contract(f) != Contract::On)
        .collect()
}

/// Each gap [`OPEN_WRITER_GAPS`] lists for `format` that `tally` never counted.
pub fn unhit_writer_gaps(format: VendorFormat, tally: &Tally) -> Vec<String> {
    let name = format!("{format:?}");
    OPEN_WRITER_GAPS
        .iter()
        .filter(|(f, _)| *f == format)
        .map(|(_, gap)| gap.to_string())
        .filter(|gap| !tally.writer_gaps.contains_key(&(name.clone(), gap.clone())))
        .collect()
}
