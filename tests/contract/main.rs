#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod andi;
mod andi_cdf;
mod andi_writer;
mod bruker;
mod harness;
mod omnic;
mod toy;

#[test]
fn every_open_writer_gap_names_a_format_on_the_contract() {
    assert_eq!(
        harness::registry::off_contract_gap_formats(),
        Vec::<sequency_instruments::types::VendorFormat>::new()
    );
}
