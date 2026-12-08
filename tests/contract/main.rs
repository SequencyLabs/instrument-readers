//! The `contract` harness: the checks of `WRITERS.md` for every format on the one-reader, two-writers contract.
//!
//! Each format plugs in with a module that implements [`harness::Format`] and calls [`harness::run`]. `toy.rs` proves
//! each check fails on a document built to break it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod andi;
mod andi_cdf;
mod andi_writer;
mod bruker;
mod harness;
mod omnic;
mod toy;

/// Each format `OPEN_WRITER_GAPS` names is one the registry places on the contract, so a format module runs it and no
/// entry outlives its format.
#[test]
fn every_open_writer_gap_names_a_format_on_the_contract() {
    assert_eq!(
        harness::registry::off_contract_gap_formats(),
        Vec::<sequency_instruments::types::VendorFormat>::new()
    );
}
