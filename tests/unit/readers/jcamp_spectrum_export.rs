#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tests::common::stored;
use sequency_instruments::document::Points;
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::jcamp_spectrum::{Ordinate, Spectrum1D};
use sequency_instruments::export::{self, Stamp, Stored};

fn stamp() -> Stamp {
    Stamp::new(
        ExportId::release_name(NameKind::Product, 0x5EC7, &[NamePart::Serial(1)]),
        "Sequency Labs",
        "Sequency Labs",
    )
    .unwrap()
}

pub(crate) fn cases() -> Vec<(String, Spectrum1D)> {
    let mut f32_points = vec![
        1.0e-7_f32,
        0.1,
        -0.0,
        0.5,
        1.0e-38,
        1.0e-45,
        3.402_823_5e38,
        0.0625,
    ];
    f32_points.extend((0..24).map(|i| 0.25 + i as f32 / 7.0));
    vec![
        (
            "ir-absorbance-f32.jdx".to_owned(),
            Spectrum1D {
                ordinate: Ordinate::Absorbance,
                first_x: 3999.5,
                last_x: 450.25,
                y: Points::F32(f32_points),
                acquired_unix: Some(1_709_642_096),
            },
        ),
        (
            "ir-transmittance-f32.jdx".to_owned(),
            Spectrum1D {
                ordinate: Ordinate::TransmittancePercent,
                first_x: 4000.0,
                last_x: 400.0,
                y: Points::F32(
                    std::iter::once(1.0e-7)
                        .chain((1..64).map(|i| 100.0 - (i as f32).sqrt() * 3.0))
                        .collect(),
                ),
                acquired_unix: None,
            },
        ),
    ]
}

fn expected(s: &Spectrum1D) -> serde_json::Value {
    let factor = match s.ordinate {
        Ordinate::TransmittancePercent | Ordinate::ReflectancePercent => 0.01,
        Ordinate::Absorbance => 1.0,
    };
    let points = match &s.y {
        Points::F32(v) => {
            serde_json::json!({"f32_bits": v.iter().map(|p| p.to_bits()).collect::<Vec<u32>>()})
        }
        Points::F64(v) => {
            serde_json::json!({"f64_bits": v.iter().map(|p| p.to_bits()).collect::<Vec<u64>>()})
        }
    };
    serde_json::json!({
        "first_x": s.first_x,
        "last_x": s.last_x,
        "npoints": s.y.len(),
        "y_factor": factor,
        "acquired_unix": s.acquired_unix,
        "points": points,
    })
}

pub(crate) fn golden_cases() -> Vec<(String, Vec<u8>, serde_json::Value)> {
    cases()
        .into_iter()
        .map(|(name, spectrum)| {
            let want = expected(&spectrum);
            let reading = stored(Stored::Spectrum(spectrum));
            let [file] = export::write(&reading, &stamp())
                .unwrap()
                .try_into()
                .unwrap();
            assert_eq!(file.name, "spectrum.jdx");
            (name, file.bytes, want)
        })
        .collect()
}
