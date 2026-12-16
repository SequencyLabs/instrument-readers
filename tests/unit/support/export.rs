#![allow(clippy::unwrap_used)]

use sequency_instruments::document::{NmrParams, Nucleus, PulseProgram, Solvent};
use sequency_instruments::export::Stamp;
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};

pub(crate) const NMR_UUID: u128 = 0x0188_9c89_df6b_7f1c_a388_9139_6ec3_14bc;

pub(crate) fn nmr_stamp() -> Stamp {
    Stamp::new(
        ExportId::release_name(
            NameKind::Product,
            NMR_UUID,
            &[NamePart::Step(1), NamePart::Serial(1), NamePart::Serial(3)],
        ),
        "Sequency Labs",
        "Sequency Labs",
    )
    .unwrap()
}

pub(crate) fn nmr_params() -> NmrParams {
    NmrParams {
        nucleus: Nucleus::from_table("1H"),
        observe_mhz: Some(400.132_470_9),
        base_mhz: Some(400.13),
        spectral_width_hz: Some(8_012.820_512_820_51),
        transmitter_offset_hz: Some(2470.97),
        solvent: Solvent::from_table("CDCl3"),
        temperature_k: Some(298.1),
        pulse_program: PulseProgram::from_table("zg30"),
        group_delay: Some(76.0),
        decim: Some(1664.0),
        dspfvs: Some(23),
        scans: Some(16),
        dummy_scans: Some(2),
        receiver_gain: Some(101.0),
        relaxation_delay_s: Some(1.0),
    }
}

pub(crate) fn ints(n: usize, seed: i64) -> Vec<f64> {
    (0..n as i64)
        .map(|i| ((i * 7919 + seed) % 20011 - 10005) as f64 * 101.0)
        .collect()
}
