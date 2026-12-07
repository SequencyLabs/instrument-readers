//! Where each vendor format stands on the contract.

use sequency_instruments::types::VendorFormat;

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
        VendorFormat::OmnicSpa | VendorFormat::AndiCdf => Contract::On,
        VendorFormat::ShimadzuLcd
        | VendorFormat::ShimadzuLcm
        | VendorFormat::BrukerNmr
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
