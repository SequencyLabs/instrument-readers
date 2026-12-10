#![allow(clippy::unwrap_used, clippy::expect_used)]

use sequency_instruments::document::Points;
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::jcamp_spectrum::{self, Ordinate, Spectrum1D, Technique};

fn id() -> ExportId {
    ExportId::release_name(NameKind::Product, 0x5EC7, &[NamePart::Serial(1)])
}

fn cases() -> Vec<(String, Spectrum1D)> {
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
                technique: Technique::Infrared,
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
                technique: Technique::Infrared,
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
        (
            "uv-absorbance-f64.jdx".to_owned(),
            Spectrum1D {
                technique: Technique::UvVis,
                ordinate: Ordinate::Absorbance,
                first_x: 190.0,
                last_x: 800.0,
                y: Points::F64(vec![
                    1.0e-7,
                    1.0 / 3.0,
                    1.0e-30,
                    -0.0,
                    0.5,
                    2.0e-300,
                    -1.25,
                    1.0e22,
                ]),
                acquired_unix: Some(946_684_800),
            },
        ),
    ]
}

fn expected(s: &Spectrum1D) -> serde_json::Value {
    let factor = match s.ordinate {
        Ordinate::TransmittancePercent | Ordinate::ReflectancePercent => 0.01,
        Ordinate::Absorbance | Ordinate::Arbitrary => 1.0,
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
            (
                name,
                jcamp_spectrum::write(&spectrum, &id()).unwrap(),
                expected(&spectrum),
            )
        })
        .collect()
}

#[test]
fn an_f32_near_1e_minus_7_prints_positionally_in_its_own_shortest_form() {
    let (_, spectrum) = cases().remove(0);
    let text = String::from_utf8(jcamp_spectrum::write(&spectrum, &id()).unwrap()).unwrap();
    let data = text.split("##XYDATA= (X++(Y..Y))\n").nth(1).unwrap();
    assert!(data.starts_with("3999.5 0.0000001 0.1 -0 0.5 "), "{data}");
    assert!(!data.contains('e'), "{data}");
}
