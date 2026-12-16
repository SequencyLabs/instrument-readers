#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use roxmltree::Document;
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::mzml::write;
use sequency_instruments::{InstrumentReading, Trace, VendorFormat};
use serde_json::json;

fn id() -> ExportId {
    ExportId::release_name(
        NameKind::Product,
        0x0188_9c89_df6b_7f1c_a388_9139_6ec3_14bc,
        &[NamePart::Step(1), NamePart::Serial(1)],
    )
}

fn ramp(n: usize, step: f64) -> Vec<f64> {
    (0..n).map(|i| step * i as f64).collect()
}

fn awkward() -> Vec<f64> {
    vec![
        0.0,
        -0.0,
        f64::MIN_POSITIVE,
        5e-324,
        1e-300,
        1e300,
        f64::MAX,
        f64::from(123.456_f32),
        0.1 + 0.2,
        -42.0,
        9_007_199_254_740_993.0,
    ]
}

fn uv(wavelength_nm: Option<f64>, time: &[f64], absorbance: &[f64]) -> Trace {
    Trace {
        label: "Zhang Wei NB-2401-A".to_owned(),
        x_unit: "min".to_owned(),
        y_unit: "AU".to_owned(),
        points: time
            .iter()
            .copied()
            .zip(absorbance.iter().copied())
            .collect(),
        wavelength_nm,
    }
}

fn reading(vendor_format: VendorFormat, traces: Vec<Trace>) -> InstrumentReading {
    InstrumentReading {
        vendor_format,
        sample_name: Some("NB-2401-A".to_owned()),
        instrument: Some("C:\\Data\\张三.raw".to_owned()),
        traces,
        ..InstrumentReading::default()
    }
}

fn fixtures() -> Vec<(&'static str, InstrumentReading)> {
    let awkward_time: Vec<f64> = awkward().iter().map(|v| v.abs()).collect();
    let sine: Vec<f64> = (0..600)
        .map(|k| (f64::from(k) / 50.0).sin() * 0.5)
        .collect();
    let ignored = Trace {
        y_unit: "mAU".to_owned(),
        ..uv(Some(230.0), &[0.0], &[1.0])
    };
    vec![
        (
            "uv_only",
            reading(
                VendorFormat::ShimadzuLcd,
                vec![uv(Some(210.5), &[0.0, 0.25, 0.5], &[0.0, 0.75, 0.0])],
            ),
        ),
        (
            "awkward",
            reading(
                VendorFormat::ThermoRaw,
                vec![
                    uv(Some(254.0), &awkward_time, &awkward()),
                    uv(None, &[], &[]),
                    ignored,
                ],
            ),
        ),
        (
            "profile",
            reading(
                VendorFormat::AgilentMassHunter,
                vec![
                    uv(Some(254.0), &ramp(600, 1.0 / 120.0), &sine),
                    uv(Some(280.0), &[0.0, 0.5], &[-0.001, 0.002]),
                    uv(None, &[0.0, 0.5], &[-0.001, 0.002]),
                ],
            ),
        ),
    ]
}

fn chromatograms(reading: &InstrumentReading) -> Vec<&Trace> {
    reading
        .traces
        .iter()
        .filter(|t| t.y_unit == "AU" && t.x_unit == "min")
        .collect()
}

fn expected_json(reading: &InstrumentReading) -> serde_json::Value {
    json!({
        "absorption": [],
        "chromatograms": chromatograms(reading).iter().map(|c| json!({
            "wavelength_nm": c.wavelength_nm,
            "time": c.points.iter().map(|p| p.0).collect::<Vec<_>>(),
            "absorbance": c.points.iter().map(|p| p.1).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

fn skeleton(xml: &[u8]) -> String {
    let text = std::str::from_utf8(xml).unwrap();
    let text = regex::Regex::new(r#"<software id="sequency_instruments" version="[^"]*">"#)
        .unwrap()
        .replace(text, r#"<software id="sequency_instruments" version="">"#);
    regex::Regex::new(r"<binary>[^<]*</binary>")
        .unwrap()
        .replace_all(&text, "<binary></binary>")
        .into_owned()
}

fn read_back(xml: &[u8]) -> Vec<[Vec<u64>; 2]> {
    let doc = Document::parse(std::str::from_utf8(xml).unwrap()).unwrap();
    doc.descendants()
        .filter(|n| n.has_tag_name("chromatogram"))
        .map(|c| {
            let mut arrays = c
                .descendants()
                .filter(|n| n.has_tag_name("binary"))
                .map(|b| {
                    decode_base64(b.text().unwrap_or(""))
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|&c| u64::from_le_bytes(c))
                        .collect()
                });
            [arrays.next().unwrap(), arrays.next().unwrap()]
        })
        .collect()
}

fn bits(reading: &InstrumentReading) -> Vec<[Vec<u64>; 2]> {
    chromatograms(reading)
        .iter()
        .map(|c| {
            [
                c.points.iter().map(|p| p.0.to_bits()).collect(),
                c.points.iter().map(|p| p.1.to_bits()).collect(),
            ]
        })
        .collect()
}

fn decode_base64(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => panic!("not base64"),
    };
    let digits: Vec<u8> = text.bytes().filter(|&c| c != b'=').map(value).collect();
    let mut out = Vec::new();
    for chunk in digits.chunks(4) {
        let n = chunk.iter().fold(0u32, |n, &d| n << 6 | u32::from(d)) << (6 * (4 - chunk.len()));
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    out
}

#[test]
fn golden_documents_match_and_are_regenerated_on_request() {
    let dir = PathBuf::from("tests/fixtures/mzml");
    let update = std::env::var_os("UPDATE_MZML_FIXTURES").is_some();
    for (name, reading) in fixtures() {
        let xml = write(&reading, &id()).unwrap();
        let expected = serde_json::to_string(&expected_json(&reading)).unwrap() + "\n";
        let (xml_path, json_path) = (
            dir.join(format!("{name}.mzML")),
            dir.join(format!("{name}.json")),
        );
        if update {
            std::fs::write(&xml_path, &xml).unwrap();
            std::fs::write(&json_path, &expected).unwrap();
        }
        let golden = std::fs::read(&xml_path).unwrap();
        assert_eq!(skeleton(&golden), skeleton(&xml), "{name}.mzML is stale");
        assert_eq!(read_back(&golden), bits(&reading), "{name}.mzML is stale");
        assert_eq!(
            std::fs::read_to_string(&json_path).unwrap(),
            expected,
            "{name}.json is stale"
        );
    }
}

#[test]
fn every_point_and_wavelength_is_written_bit_for_bit_and_no_lab_text() {
    let mut values = awkward();
    values.extend([-5e-324, f64::MIN, 1e21, 1e-7]);
    let mut readings: Vec<InstrumentReading> = fixtures().into_iter().map(|(_, r)| r).collect();
    readings.push(reading(
        VendorFormat::Unknown,
        vec![uv(
            None,
            &[0.0, 1.0, 2.0],
            &[f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
        )],
    ));
    readings.extend(
        values
            .iter()
            .map(|&v| reading(VendorFormat::Unknown, vec![uv(Some(v), &[v], &[v])])),
    );
    for reading in readings {
        let xml = write(&reading, &id()).unwrap();
        assert_eq!(read_back(&xml), bits(&reading));
        assert!(
            xml.iter()
                .all(|&b| b == b'\n' || (0x20..=0x7e).contains(&b))
        );
        let text = std::str::from_utf8(&xml).unwrap();
        assert_eq!(text.matches(id().as_str()).count(), 1);
        for lab in ["Zhang", "NB-2401-A", "C:\\"] {
            assert!(!text.contains(lab), "{lab}");
        }
        let doc = Document::parse(text).unwrap();
        let wavelengths: Vec<u64> = doc
            .descendants()
            .filter(|n| n.attribute("accession") == Some("MS:1004058"))
            .map(|n| {
                n.attribute("value")
                    .unwrap()
                    .parse::<f64>()
                    .unwrap()
                    .to_bits()
            })
            .collect();
        let want: Vec<u64> = chromatograms(&reading)
            .iter()
            .filter_map(|c| c.wavelength_nm.map(f64::to_bits))
            .collect();
        assert_eq!(wavelengths, want);
    }
}
