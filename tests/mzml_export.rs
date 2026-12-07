//! The mzML writer: golden documents, fidelity, and that nothing but its own bytes can reach or survive in its output.
//!
//! The golden documents under `tests/fixtures/mzml/` and their `.json` expectations are what `tests/python/test_mzml.py`
//! reads back with pyteomics and validates against the mzML 1.1.0 XSD. Regenerate them with
//! `UPDATE_MZML_FIXTURES=1 cargo test -p sequency-instruments --test mzml_export`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Read as _;
use std::path::PathBuf;

use roxmltree::Document;
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::mzml::{
    AbsorptionSpectrum, Checked, Chromatogram, ChromatogramKind, Compression, InstrumentModel,
    MsRun, Polarity, Precursor, Representation, Scan, SourceFormat, Withheld, check, write,
};
use serde_json::json;

/// The release name the golden documents' runs carry: the TypeID specification's example UUID, as step 1's first
/// analysis.
const RUN_ID: &str = "prod_01h2e8kqvbfwea724h75qc655w-S1-01";

fn id() -> ExportId {
    ExportId::release_name(
        NameKind::Product,
        0x0188_9c89_df6b_7f1c_a388_9139_6ec3_14bc,
        &[NamePart::Step(1), NamePart::Serial(1)],
    )
}

/// Strings a lab file could hold: names, a notebook code, Chinese as UTF-8 and as GBK and UTF-16 bytes read wrongly,
/// full-width digits, and paths.
fn planted() -> Vec<String> {
    let gbk = [0xD5u8, 0xC5, 0xC8, 0xFD];
    let utf16: Vec<u16> = "张三".encode_utf16().collect();
    let utf16_bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
    vec![
        "Zhang Wei".to_owned(),
        "zhang_1".to_owned(),
        "NB-2401-A".to_owned(),
        "run_NB-2401-A".to_owned(),
        "张三".to_owned(),
        "run_张三".to_owned(),
        String::from_utf8_lossy(&gbk).into_owned(),
        String::from_utf16_lossy(&utf16),
        String::from_utf8_lossy(&utf16_bytes).into_owned(),
        "run_１".to_owned(),
        "source_２".to_owned(),
        "run_1 ".to_owned(),
        "run_1\n".to_owned(),
        "run_".to_owned(),
        "run_1234567890".to_owned(),
        "RUN_1".to_owned(),
        "run_+1".to_owned(),
        "run_٣".to_owned(),
        "source_1\0".to_owned(),
        "run_1\"/><userParam name=\"x".to_owned(),
        "C:\\Data\\NB-2401-A.raw".to_owned(),
    ]
}

fn ramp(n: usize, start: f64, step: f64) -> Vec<f64> {
    (0..n).map(|i| start + step * i as f64).collect()
}

/// Values that exercise every bit of a 64-bit float: extremes, subnormals, signed zero and an f32's widening.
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

fn fixtures() -> Vec<(&'static str, MsRun, Compression)> {
    let centroid = MsRun {
        instrument: InstrumentModel::Thermo,
        source_format: Some(SourceFormat::ThermoRaw),
        scans: vec![
            Scan {
                ms_level: 1,
                rt_minutes: 0.5,
                polarity: Some(Polarity::Positive),
                representation: Representation::Centroid,
                precursor: None,
                mz: vec![50.0, 91.0, 1234.5678],
                intensity: vec![100.0, 500.0, 0.25],
            },
            Scan {
                ms_level: 2,
                rt_minutes: 0.51,
                polarity: Some(Polarity::Positive),
                representation: Representation::Centroid,
                precursor: Some(Precursor {
                    mz: 91.0,
                    isolation_width: Some(1.6),
                    collision_energy_ev: Some(25.0),
                }),
                mz: vec![39.0, 65.0],
                intensity: vec![10.0, 20.0],
            },
            Scan {
                ms_level: 2,
                rt_minutes: 0.52,
                polarity: Some(Polarity::Negative),
                representation: Representation::Centroid,
                precursor: Some(Precursor {
                    mz: 255.2,
                    isolation_width: None,
                    collision_energy_ev: None,
                }),
                mz: Vec::new(),
                intensity: Vec::new(),
            },
            Scan {
                ms_level: 1,
                rt_minutes: 1.5,
                polarity: Some(Polarity::Negative),
                representation: Representation::Centroid,
                precursor: None,
                mz: awkward().iter().map(|v| v.abs()).collect(),
                intensity: awkward(),
            },
        ],
        absorption: Vec::new(),
        chromatograms: vec![
            Chromatogram {
                kind: ChromatogramKind::TotalIonCurrent,
                polarity: Some(Polarity::Positive),
                time_minutes: vec![0.5, 0.51],
                intensity: vec![600.25, 30.0],
            },
            Chromatogram {
                kind: ChromatogramKind::TotalIonCurrent,
                polarity: Some(Polarity::Negative),
                time_minutes: vec![0.52, 1.5],
                intensity: vec![0.0, 1e300],
            },
        ],
    };
    let profile = MsRun {
        instrument: InstrumentModel::Agilent6530A,
        source_format: Some(SourceFormat::AgilentMassHunter),
        scans: (0..3)
            .map(|i| Scan {
                ms_level: 1,
                rt_minutes: 0.1 * f64::from(i),
                polarity: Some(if i % 2 == 0 {
                    Polarity::Positive
                } else {
                    Polarity::Negative
                }),
                representation: Representation::Profile,
                precursor: None,
                mz: ramp(400, 100.0 + f64::from(i), 0.0125),
                intensity: (0..400).map(|k| f64::from((k * 37 + i) % 101)).collect(),
            })
            .collect(),
        absorption: Vec::new(),
        chromatograms: vec![
            Chromatogram {
                kind: ChromatogramKind::TotalIonCurrent,
                polarity: None,
                time_minutes: ramp(3, 0.0, 0.1),
                intensity: vec![1.0, 2.0, 3.0],
            },
            Chromatogram {
                kind: ChromatogramKind::Absorbance {
                    wavelength_nm: Some(254.0),
                },
                polarity: None,
                time_minutes: ramp(600, 0.0, 1.0 / 120.0),
                intensity: (0..600)
                    .map(|k| (f64::from(k) / 50.0).sin() * 0.5)
                    .collect(),
            },
            Chromatogram {
                kind: ChromatogramKind::Absorbance {
                    wavelength_nm: None,
                },
                polarity: None,
                time_minutes: vec![0.0, 0.5],
                intensity: vec![-0.001, 0.002],
            },
        ],
    };
    let waters = MsRun {
        instrument: InstrumentModel::WatersSqDetector2,
        source_format: Some(SourceFormat::WatersRaw),
        scans: vec![Scan {
            ms_level: 1,
            rt_minutes: 2.0,
            polarity: None,
            representation: Representation::Centroid,
            precursor: None,
            mz: vec![150.1, 300.2],
            intensity: vec![1.0, 2.0],
        }],
        absorption: Vec::new(),
        chromatograms: vec![Chromatogram {
            kind: ChromatogramKind::SelectedIon { mz: 301.15 },
            polarity: Some(Polarity::Positive),
            time_minutes: vec![1.0, 2.0, 3.0],
            intensity: vec![5.0, 50.0, 5.0],
        }],
    };
    let uv_only = MsRun {
        instrument: InstrumentModel::Unknown,
        source_format: None,
        scans: Vec::new(),
        absorption: Vec::new(),
        chromatograms: vec![Chromatogram {
            kind: ChromatogramKind::Absorbance {
                wavelength_nm: Some(210.5),
            },
            polarity: None,
            time_minutes: vec![0.0, 0.25, 0.5],
            intensity: vec![0.0, 0.75, 0.0],
        }],
    };
    let cube = |n: usize| -> Vec<AbsorptionSpectrum> {
        (0..n)
            .map(|t| AbsorptionSpectrum {
                rt_minutes: t as f64 / 60.0,
                wavelength_nm: ramp(41, 190.0, 5.0),
                absorbance: (0..41)
                    .map(|k| (f64::from(k as u32) / 7.0 + t as f64).cos() * 0.25)
                    .collect(),
            })
            .collect()
    };
    let mut dad_only = MsRun {
        instrument: InstrumentModel::Unknown,
        source_format: None,
        scans: Vec::new(),
        absorption: cube(3),
        chromatograms: vec![Chromatogram {
            kind: ChromatogramKind::Absorbance {
                wavelength_nm: Some(254.0),
            },
            polarity: None,
            time_minutes: ramp(3, 0.0, 1.0 / 60.0),
            intensity: vec![0.0, 0.5, -0.125],
        }],
    };
    dad_only.absorption.push(AbsorptionSpectrum {
        rt_minutes: 1.0,
        wavelength_nm: awkward().iter().map(|v| v.abs()).collect(),
        absorbance: awkward(),
    });
    dad_only.absorption.push(AbsorptionSpectrum {
        rt_minutes: 1.5,
        wavelength_nm: Vec::new(),
        absorbance: Vec::new(),
    });
    let lcms_dad = MsRun {
        instrument: InstrumentModel::Agilent6530,
        source_format: Some(SourceFormat::AgilentMassHunter),
        scans: vec![Scan {
            ms_level: 1,
            rt_minutes: 0.0,
            polarity: Some(Polarity::Positive),
            representation: Representation::Centroid,
            precursor: None,
            mz: vec![195.0877, 217.0696],
            intensity: vec![1.0e6, 2.5e4],
        }],
        absorption: cube(2),
        chromatograms: Vec::new(),
    };
    let mut every_model = Vec::new();
    for (i, instrument) in [
        InstrumentModel::Waters,
        InstrumentModel::Agilent,
        InstrumentModel::WatersAcquityQda,
        InstrumentModel::Agilent6530,
        InstrumentModel::Agilent6530B,
    ]
    .into_iter()
    .enumerate()
    {
        every_model.push(MsRun {
            instrument,
            source_format: None,
            scans: vec![Scan {
                ms_level: 1,
                rt_minutes: i as f64,
                polarity: None,
                representation: Representation::Profile,
                precursor: None,
                mz: vec![100.0],
                intensity: vec![1.0],
            }],
            absorption: Vec::new(),
            chromatograms: Vec::new(),
        });
    }
    let mut out = vec![
        ("centroid_ms1_ms2", centroid, Compression::None),
        ("profile_uv_zlib", profile, Compression::Zlib),
        ("waters_sir", waters, Compression::None),
        ("uv_only", uv_only, Compression::Zlib),
        ("dad_only", dad_only, Compression::None),
        ("lcms_dad_zlib", lcms_dad, Compression::Zlib),
    ];
    let names = [
        "model_waters",
        "model_agilent",
        "model_qda",
        "model_6530",
        "model_6530b",
    ];
    out.extend(
        names
            .into_iter()
            .zip(every_model)
            .map(|(n, r)| (n, r, Compression::None)),
    );
    out
}

fn expected_json(run: &MsRun) -> serde_json::Value {
    let polarity = |p: Option<Polarity>| match p {
        Some(Polarity::Positive) => json!("positive"),
        Some(Polarity::Negative) => json!("negative"),
        None => json!(null),
    };
    let mut doc = json!({
        "spectra": run.scans.iter().map(|s| json!({
            "ms_level": s.ms_level,
            "rt_minutes": s.rt_minutes,
            "polarity": polarity(s.polarity),
            "centroid": s.representation == Representation::Centroid,
            "precursor_mz": s.precursor.map(|p| p.mz),
            "mz": s.mz,
            "intensity": s.intensity,
        })).collect::<Vec<_>>(),
        "chromatograms": run.chromatograms.iter().map(|c| json!({
            "kind": match c.kind {
                ChromatogramKind::TotalIonCurrent => "tic",
                ChromatogramKind::SelectedIon { .. } => "sic",
                ChromatogramKind::Absorbance { .. } => "absorbance",
            },
            "polarity": polarity(c.polarity),
            "time": c.time_minutes,
            "intensity": c.intensity,
        })).collect::<Vec<_>>(),
    });
    if !run.absorption.is_empty() {
        doc["absorption"] = run
            .absorption
            .iter()
            .map(|a| {
                json!({
                    "rt_minutes": a.rt_minutes,
                    "wavelength_nm": a.wavelength_nm,
                    "absorbance": a.absorbance,
                })
            })
            .collect();
    }
    doc
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mzml")
}

/// A document without what may change while the writer does not: its software version, and its arrays' encoded bytes,
/// which a zlib upgrade can change. Their decoded values are compared on their own.
fn skeleton(xml: &[u8]) -> String {
    let text = std::str::from_utf8(xml).unwrap();
    let text = regex::Regex::new(r#"<software id="sequency_instruments" version="[^"]*">"#)
        .unwrap()
        .replace(text, r#"<software id="sequency_instruments" version="">"#);
    let text = regex::Regex::new(r#"encodedLength="[0-9]+""#)
        .unwrap()
        .replace_all(&text, r#"encodedLength="""#);
    regex::Regex::new(r"<binary>[^<]*</binary>")
        .unwrap()
        .replace_all(&text, "<binary></binary>")
        .into_owned()
}

fn same_arrays(a: &(Vec<Pair>, Vec<Pair>), b: &(Vec<Pair>, Vec<Pair>)) -> bool {
    let same = |x: &[Pair], y: &[Pair]| {
        x.len() == y.len()
            && x.iter()
                .zip(y)
                .all(|(p, q)| same_bits(&p[0], &q[0]) && same_bits(&p[1], &q[1]))
    };
    same(&a.0, &b.0) && same(&a.1, &b.1)
}

#[test]
fn golden_documents_match_and_are_regenerated_on_request() {
    let dir = fixture_dir();
    let update = std::env::var_os("UPDATE_MZML_FIXTURES").is_some();
    if update {
        std::fs::create_dir_all(&dir).unwrap();
    }
    for (name, run, compression) in fixtures() {
        let xml = write(&run, &id(), compression).unwrap();
        let mut expected = serde_json::to_string_pretty(&expected_json(&run)).unwrap();
        expected.push('\n');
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
        assert!(
            same_arrays(&read_back(&golden), &read_back(&xml)),
            "{name}.mzML is stale"
        );
        assert_eq!(
            std::fs::read_to_string(&json_path).unwrap(),
            expected,
            "{name}.json is stale"
        );
    }
}

/// Every spectrum's and chromatogram's arrays, decoded from the document.
/// A spectrum's or chromatogram's two arrays.
type Pair = [Vec<f64>; 2];

fn read_back(xml: &[u8]) -> (Vec<Pair>, Vec<Pair>) {
    let doc = Document::parse(std::str::from_utf8(xml).unwrap()).unwrap();
    let arrays = |node: roxmltree::Node<'_, '_>| -> Pair {
        let mut out = node
            .descendants()
            .filter(|n| n.has_tag_name("binaryDataArray"))
            .map(|a| {
                let zlib = a
                    .children()
                    .any(|p| p.attribute("accession") == Some("MS:1000574"));
                let text = a
                    .children()
                    .find(|n| n.has_tag_name("binary"))
                    .unwrap()
                    .text()
                    .unwrap_or("");
                let mut bytes = decode_base64(text);
                if zlib {
                    let mut inflated = Vec::new();
                    flate2::read::ZlibDecoder::new(&bytes[..])
                        .read_to_end(&mut inflated)
                        .unwrap();
                    bytes = inflated;
                }
                bytes
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&c| f64::from_le_bytes(c))
                    .collect::<Vec<f64>>()
            });
        [out.next().unwrap(), out.next().unwrap()]
    };
    let spectra = doc
        .descendants()
        .filter(|n| n.has_tag_name("spectrum"))
        .map(arrays)
        .collect();
    let chroms = doc
        .descendants()
        .filter(|n| n.has_tag_name("chromatogram"))
        .map(arrays)
        .collect();
    (spectra, chroms)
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

fn same_bits(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

#[test]
fn every_scan_and_point_is_written_bit_for_bit() {
    let mut runs: Vec<(MsRun, Compression)> =
        fixtures().into_iter().map(|(_, r, c)| (r, c)).collect();
    let mut odd = fixtures().remove(0).1;
    odd.scans[0].intensity = vec![f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    runs.push((odd.clone(), Compression::None));
    runs.push((odd, Compression::Zlib));
    for (run, compression) in runs {
        let xml = write(&run, &id(), compression).unwrap();
        let checked = check(&xml, &id()).unwrap();
        assert_eq!(
            checked,
            Checked {
                spectra: run
                    .scans
                    .iter()
                    .map(|s| s.mz.len())
                    .chain(run.absorption.iter().map(|a| a.wavelength_nm.len()))
                    .collect(),
                chromatograms: run
                    .chromatograms
                    .iter()
                    .map(|c| c.time_minutes.len())
                    .collect(),
            }
        );
        let (spectra, chroms) = read_back(&xml);
        assert_eq!(spectra.len(), run.scans.len() + run.absorption.len());
        assert_eq!(chroms.len(), run.chromatograms.len());
        for (got, scan) in spectra.iter().zip(&run.scans) {
            assert!(same_bits(&got[0], &scan.mz) && same_bits(&got[1], &scan.intensity));
        }
        for (got, a) in spectra[run.scans.len()..].iter().zip(&run.absorption) {
            assert!(same_bits(&got[0], &a.wavelength_nm) && same_bits(&got[1], &a.absorbance));
        }
        for (got, c) in chroms.iter().zip(&run.chromatograms) {
            assert!(same_bits(&got[0], &c.time_minutes) && same_bits(&got[1], &c.intensity));
        }
    }
}

/// The values of every `cvParam` with this accession, parsed back as numbers.
fn scalars(xml: &str, accession: &str) -> Vec<f64> {
    let doc = Document::parse(xml).unwrap();
    doc.descendants()
        .filter(|n| n.has_tag_name("cvParam") && n.attribute("accession") == Some(accession))
        .map(|n| n.attribute("value").unwrap().parse().unwrap())
        .collect()
}

/// Every scalar reads back with its exact bits. Each isolation offset is half the width, so the width reads back exactly
/// unless it is the smallest subnormal, whose half rounds to zero.
#[test]
fn every_scalar_is_written_bit_for_bit() {
    let mut values = awkward();
    values.extend([-5e-324, f64::MIN, 1e21, 1e-7]);
    for v in values {
        let precursor = Precursor {
            mz: v,
            isolation_width: Some(v.abs()),
            collision_energy_ev: Some(v),
        };
        let run = MsRun {
            instrument: InstrumentModel::Unknown,
            source_format: None,
            scans: vec![Scan {
                ms_level: u8::MAX,
                rt_minutes: v,
                polarity: None,
                representation: Representation::Profile,
                precursor: Some(precursor),
                mz: vec![v],
                intensity: vec![v],
            }],
            absorption: Vec::new(),
            chromatograms: vec![
                Chromatogram {
                    kind: ChromatogramKind::SelectedIon { mz: v },
                    polarity: None,
                    time_minutes: Vec::new(),
                    intensity: Vec::new(),
                },
                Chromatogram {
                    kind: ChromatogramKind::Absorbance {
                        wavelength_nm: Some(v),
                    },
                    polarity: None,
                    time_minutes: vec![v],
                    intensity: vec![v],
                },
            ],
        };
        let xml = String::from_utf8(write(&run, &id(), Compression::None).unwrap()).unwrap();
        let bits = |accession: &str| -> Vec<u64> {
            scalars(&xml, accession)
                .iter()
                .map(|x| x.to_bits())
                .collect()
        };
        assert_eq!(bits("MS:1000511"), [f64::from(u8::MAX).to_bits()]);
        for (accession, n) in [
            ("MS:1000016", 1),
            ("MS:1000744", 1),
            ("MS:1000045", 1),
            ("MS:1004058", 1),
            ("MS:1000827", 2),
        ] {
            assert_eq!(bits(accession), vec![v.to_bits(); n], "{accession} {v:e}");
        }
        for offset in ["MS:1000828", "MS:1000829"] {
            let half = scalars(&xml, offset)[0];
            if v.abs() != 5e-324 {
                assert_eq!((half * 2.0).to_bits(), v.abs().to_bits(), "{v:e}");
            }
        }
    }
}

#[test]
fn the_output_is_printable_ascii_and_its_only_run_id_is_the_minted_one() {
    let other = ExportId::release_name(NameKind::ResultSet, u128::MAX, &[NamePart::Lot(7)]);
    for (name, run, compression) in fixtures() {
        for id in [id(), other.clone()] {
            let xml = write(&run, &id, compression).unwrap();
            assert!(
                xml.iter()
                    .all(|&b| b == b'\n' || (0x20..=0x7e).contains(&b)),
                "{name}"
            );
            let text = std::str::from_utf8(&xml).unwrap();
            assert!(text.contains(&format!("<run id=\"{}\"", id.as_str())));
            assert_eq!(text.matches(id.as_str()).count(), 1, "{name}");
            for p in planted() {
                assert!(!text.contains(p.as_str()), "{name} holds {p:?}");
            }
        }
    }
}

#[test]
fn a_run_id_that_is_not_the_minted_one_fails_the_check() {
    let (_, run, compression) = fixtures().remove(0);
    let valid = String::from_utf8(write(&run, &id(), compression).unwrap()).unwrap();
    assert!(check(valid.as_bytes(), &id()).is_ok());
    let other = ExportId::release_name(
        NameKind::Product,
        1,
        &[NamePart::Step(1), NamePart::Serial(1)],
    );
    assert!(matches!(
        check(valid.as_bytes(), &other),
        Err(Withheld::SelfCheck { .. })
    ));
    let run_attr = format!("<run id=\"{}\"", id().as_str());
    for p in planted() {
        let doc = replace_once(&valid, &run_attr, &format!("<run id=\"{p}\""));
        assert!(
            matches!(
                check(doc.as_bytes(), &id()),
                Err(Withheld::SelfCheck { .. })
            ),
            "{p:?}"
        );
    }
}

fn replace_once(doc: &str, from: &str, to: &str) -> String {
    assert!(doc.contains(from), "the document lacks {from:?}");
    doc.replacen(from, to, 1)
}

/// Rewrites a binary array's base64, and its encodedLength, with `f` applied to its decoded bytes.
fn rebinary(doc: &str, f: impl Fn(Vec<u8>) -> Vec<u8>) -> String {
    let start = doc.find("<binaryDataArray encodedLength=\"").unwrap();
    let open = doc[start..].find("<binary>").unwrap() + start + "<binary>".len();
    let close = doc[open..].find("</binary>").unwrap() + open;
    let bytes = f(decode_base64(&doc[open..close]));
    let encoded = {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in bytes.chunks(3) {
            let n = c
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
            for k in 0..4 {
                s.push(if k <= c.len() {
                    A[(n >> (18 - 6 * k) & 63) as usize] as char
                } else {
                    '='
                });
            }
        }
        s
    };
    let len_start = start + "<binaryDataArray encodedLength=\"".len();
    let len_end = doc[len_start..].find('"').unwrap() + len_start;
    format!(
        "{}{}{}{}{}",
        &doc[..len_start],
        encoded.len(),
        &doc[len_end..open],
        encoded,
        &doc[close..]
    )
}

/// The reason the self-check gives for each tampering.
const EXPECTED: &[(&str, &str)] = &[
    (
        "a name for a term's name",
        "a cvParam name or cvRef differs from its accession's",
    ),
    ("a userParam", "an element out of place"),
    ("a comment", "a comment, CDATA section or DTD"),
    (
        "a processing instruction",
        "a processing instruction or second declaration",
    ),
    ("a CDATA section", "a comment, CDATA section or DTD"),
    ("a character reference", "an entity or character reference"),
    ("an entity", "an entity or character reference"),
    (
        "a lab spectrum id",
        "an attribute value the writer does not write there",
    ),
    (
        "an out-of-order spectrum id",
        "an attribute value the writer does not write there",
    ),
    (
        "a chromatogram id with text",
        "an attribute value the writer does not write there",
    ),
    ("Chinese in a number", "a byte is not printable ASCII"),
    ("full-width digits", "a byte is not printable ASCII"),
    (
        "a word for a number",
        "a cvParam value is not what its term takes",
    ),
    (
        "an exponent number",
        "a cvParam value is not what its term takes",
    ),
    (
        "a value on a flag",
        "a cvParam value is not what its term takes",
    ),
    (
        "an unknown accession",
        "an accession not in the writer's table",
    ),
    (
        "a lab file name",
        "an attribute value the writer does not write there",
    ),
    (
        "a lab location",
        "an attribute value the writer does not write there",
    ),
    (
        "an extra attribute",
        "an attribute the writer does not write",
    ),
    ("a run timestamp", "an attribute the writer does not write"),
    (
        "a second namespace",
        "a namespace declaration but the default mzML one",
    ),
    (
        "a namespaced attribute",
        "a namespace declaration but the default mzML one",
    ),
    ("a renamed cv", "a cv entry the writer does not write"),
    ("a renamed unit", "a unit not in the writer's table"),
    ("a partial unit", "a partial unit"),
    ("text between elements", "text outside a binary array"),
    ("an element out of place", "an element out of place"),
    ("a sample list", "an element out of place"),
    ("a wrong count", "a count differs from the list's length"),
    (
        "an extra binary array",
        "a count differs from the list's length",
    ),
    (
        "text for base64",
        "an encodedLength differs from the base64's length",
    ),
    (
        "base64 with a newline",
        "an encodedLength differs from the base64's length",
    ),
    (
        "lab bytes after an array",
        "an array's length differs from defaultArrayLength",
    ),
    (
        "lab bytes after a zlib stream",
        "a zlib array that does not inflate exactly",
    ),
    (
        "a short array",
        "an array's length differs from defaultArrayLength",
    ),
    ("a second root", "not well-formed XML"),
    (
        "a foreign cvParam attribute",
        "a cvParam attribute the writer does not write",
    ),
    ("an xml:id", "an attribute in a namespace"),
    ("an xml:lang", "an attribute in a namespace"),
    (
        "a deleted required attribute",
        "a required attribute is missing",
    ),
    (
        "a third array with its count",
        "a spectrum or chromatogram lacks its pair of arrays",
    ),
    (
        "a fourth term in an array",
        "a binary array has a term the writer does not write there",
    ),
    (
        "non-canonical base64 of the right length",
        "a binary that is not canonical base64",
    ),
    ("GBK bytes", "a byte is not printable ASCII"),
    ("UTF-16 bytes", "a byte is not printable ASCII"),
    ("a byte order mark", "the declaration is not the writer's"),
    ("another declaration", "the declaration is not the writer's"),
];

#[test]
fn the_self_check_refuses_every_foreign_byte_planted_in_the_output() {
    let plain =
        String::from_utf8(write(&fixtures().remove(0).1, &id(), Compression::None).unwrap())
            .unwrap();
    let zlib = String::from_utf8(write(&fixtures().remove(1).1, &id(), Compression::Zlib).unwrap())
        .unwrap();
    assert!(check(plain.as_bytes(), &id()).is_ok() && check(zlib.as_bytes(), &id()).is_ok());

    let mut tampered: Vec<(&str, Vec<u8>)> = vec![
        ("a name for a term's name", replace_once(&plain, "name=\"MS1 spectrum\"", "name=\"Zhang Wei\"").into()),
        ("a userParam", replace_once(&plain, "<scan>", "<scan>\n<userParam name=\"sample\" value=\"NB-2401-A\"/>").into()),
        ("a comment", replace_once(&plain, "<scan>", "<scan><!-- NB-2401-A -->").into()),
        ("a processing instruction", replace_once(&plain, "<scan>", "<scan><?pi NB-2401-A?>").into()),
        ("a CDATA section", replace_once(&plain, "<binary>", "<binary><![CDATA[NB]]>").into()),
        ("a character reference", replace_once(&plain, "value=\"\"/>", "value=\"&#x5F20;\"/>").into()),
        ("an entity", replace_once(&plain, "value=\"\"/>", "value=\"&amp;\"/>").into()),
        ("a lab spectrum id", replace_once(&plain, "id=\"scan=1\"", "id=\"scan=NB-2401-A\"").into()),
        ("an out-of-order spectrum id", replace_once(&plain, "id=\"scan=1\"", "id=\"scan=7\"").into()),
        ("a chromatogram id with text", replace_once(&plain, "id=\"chromatogram=1\"", "id=\"tic NB-2401-A\"").into()),
        ("Chinese in a number", replace_once(&plain, "name=\"ms level\" value=\"1\"", "name=\"ms level\" value=\"张三\"").into()),
        ("full-width digits", replace_once(&plain, "index=\"0\"", "index=\"０\"").into()),
        ("a word for a number", replace_once(&plain, "name=\"ms level\" value=\"1\"", "name=\"ms level\" value=\"one\"").into()),
        ("an exponent number", replace_once(&plain, "name=\"ms level\" value=\"1\"", "name=\"ms level\" value=\"1e0\"").into()),
        ("a value on a flag", replace_once(&plain, "name=\"MS1 spectrum\" value=\"\"", "name=\"MS1 spectrum\" value=\"NB\"").into()),
        ("an unknown accession", replace_once(&plain, "accession=\"MS:1000579\"", "accession=\"MS:1000586\"").into()),
        ("a lab file name", replace_once(&plain, "name=\"source_1\"", "name=\"NB-2401-A.raw\"").into()),
        ("a lab location", replace_once(&plain, "location=\"file:///\"", "location=\"file:///C:/Data/\"").into()),
        ("an extra attribute", replace_once(&plain, "<spectrum index=\"0\"", "<spectrum spotID=\"NB-2401-A\" index=\"0\"").into()),
        ("a run timestamp", replace_once(&plain, &format!("<run id=\"{RUN_ID}\""), &format!("<run startTimeStamp=\"2024-01-01T00:00:00\" id=\"{RUN_ID}\"")).into()),
        ("a second namespace", replace_once(&plain, "<mzML xmlns", "<mzML xmlns:x=\"urn:x\" xmlns").into()),
        ("a namespaced attribute", replace_once(&plain, "<mzML xmlns", "<mzML xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"NB\" xmlns").into()),
        ("a renamed cv", replace_once(&plain, "fullName=\"Unit Ontology\"", "fullName=\"Zhang Wei\"").into()),
        ("a renamed unit", replace_once(&plain, "unitName=\"minute\"", "unitName=\"NB-2401-A\"").into()),
        ("a partial unit", replace_once(&plain, " unitCvRef=\"UO\" unitAccession=\"UO:0000031\" unitName=\"minute\"", " unitName=\"minute\"").into()),
        ("text between elements", replace_once(&plain, "<scan>\n", "<scan>NB-2401-A\n").into()),
        ("an element out of place", replace_once(&plain, "<scan>", "<scan><binary>Zm9v</binary>").into()),
        ("a sample list", replace_once(&plain, "<softwareList", "<sampleList count=\"1\"><sample id=\"s\" name=\"NB-2401-A\"/></sampleList>\n<softwareList").into()),
        ("a wrong count", replace_once(&plain, "<spectrumList count=\"4\"", "<spectrumList count=\"5\"").into()),
        ("an extra binary array", replace_once(&plain, "</binaryDataArrayList>", "<binaryDataArray encodedLength=\"0\"><cvParam cvRef=\"MS\" accession=\"MS:1000523\" name=\"64-bit float\" value=\"\"/><cvParam cvRef=\"MS\" accession=\"MS:1000576\" name=\"no compression\" value=\"\"/><cvParam cvRef=\"MS\" accession=\"MS:1000515\" name=\"intensity array\" value=\"\"/><binary></binary></binaryDataArray></binaryDataArrayList>").into()),
        ("text for base64", replace_once(&plain, "<binary>", "<binary>TkItMjQwMS1B").into()),
        ("base64 with a newline", replace_once(&plain, "<binary>", "<binary>\n").into()),
        ("lab bytes after an array", rebinary(&plain, |mut b| { b.extend_from_slice(b"NB-2401-A"); b }).into()),
        ("lab bytes after a zlib stream", rebinary(&zlib, |mut b| { b.extend_from_slice(b"NB-2401-A"); b }).into()),
        ("a short array", rebinary(&plain, |mut b| { b.truncate(8); b }).into()),
        ("a second root", format!("{plain}<mzML/>").into()),
    ];
    tampered.push((
        "a foreign cvParam attribute",
        replace_once(
            &plain,
            "<cvParam cvRef=\"MS\" accession=\"MS:1000579\"",
            "<cvParam type=\"NB-2401-A\" cvRef=\"MS\" accession=\"MS:1000579\"",
        )
        .into(),
    ));
    tampered.push((
        "an xml:id",
        replace_once(&plain, "<scan>", "<scan xml:id=\"NB\">").into(),
    ));
    tampered.push((
        "an xml:lang",
        replace_once(&plain, "<scan>", "<scan xml:lang=\"zh\">").into(),
    ));
    tampered.push((
        "a deleted required attribute",
        replace_once(&plain, " defaultArrayLength=\"3\"", "").into(),
    ));
    let third = "<binaryDataArray encodedLength=\"32\"><cvParam cvRef=\"MS\" accession=\"MS:1000523\" name=\"64-bit float\" value=\"\"/><cvParam cvRef=\"MS\" accession=\"MS:1000576\" name=\"no compression\" value=\"\"/><cvParam cvRef=\"MS\" accession=\"MS:1000595\" name=\"time array\" value=\"\"/><binary>AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA</binary></binaryDataArray></binaryDataArrayList>";
    tampered.push((
        "a third array with its count",
        replace_once(
            &replace_once(
                &plain,
                "<binaryDataArrayList count=\"2\">",
                "<binaryDataArrayList count=\"3\">",
            ),
            "</binaryDataArrayList>",
            third,
        )
        .into(),
    ));
    tampered.push(("a fourth term in an array", replace_once(&plain, "<binary>", "<cvParam cvRef=\"MS\" accession=\"MS:1000795\" name=\"no combination\" value=\"\"/><binary>").into()));
    let padded = plain.find("==</binary>").unwrap();
    let mut noncanonical = plain.clone().into_bytes();
    noncanonical[padded - 1] += 1;
    tampered.push(("non-canonical base64 of the right length", noncanonical));
    let mut gbk = plain.clone().into_bytes();
    let at = gbk.windows(5).position(|w| w == b"<scan").unwrap();
    gbk.splice(at..at, [0xD5, 0xC5, 0xC8, 0xFD]);
    tampered.push(("GBK bytes", gbk));
    let mut utf16 = plain.clone().into_bytes();
    utf16.splice(at..at, "张三".encode_utf16().flat_map(u16::to_le_bytes));
    tampered.push(("UTF-16 bytes", utf16));
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(plain.as_bytes());
    tampered.push(("a byte order mark", bom));
    tampered.push((
        "another declaration",
        plain
            .replacen("encoding=\"utf-8\"", "encoding=\"GBK\"", 1)
            .into(),
    ));

    assert_eq!(tampered.len(), EXPECTED.len());
    for (what, doc) in tampered {
        let expected = EXPECTED
            .iter()
            .find(|(w, _)| *w == what)
            .map(|(_, why)| *why);
        match check(&doc, &id()) {
            Err(Withheld::SelfCheck { why, .. }) => assert_eq!(Some(why), expected, "{what}"),
            other => panic!("the self-check let through {what}: {other:?}"),
        }
    }
}

fn dad(rt_minutes: f64, nm: f64) -> AbsorptionSpectrum {
    AbsorptionSpectrum {
        rt_minutes,
        wavelength_nm: vec![nm],
        absorbance: vec![0.5],
    }
}

#[test]
fn a_diode_array_run_with_no_scans_is_written_and_an_empty_one_is_withheld() {
    let mut run = fixtures().remove(0).1;
    run.scans.clear();
    run.chromatograms.clear();
    run.absorption = vec![dad(0.25, 254.0)];
    let xml = String::from_utf8(write(&run, &id(), Compression::None).unwrap()).unwrap();
    assert!(xml.contains("accession=\"MS:1000804\" name=\"electromagnetic radiation spectrum\""));
    assert!(xml.contains("accession=\"MS:1000617\" name=\"wavelength array\""));
    assert!(!xml.contains("ms level"));
    run.absorption.clear();
    assert_eq!(write(&run, &id(), Compression::None), Err(Withheld::Empty));
}

#[test]
fn a_run_that_cannot_be_written_whole_is_withheld_with_a_closed_reason() {
    let base = fixtures().remove(0).1;
    type Mutation = Box<dyn Fn(&mut MsRun)>;
    let cases: Vec<(Withheld, Mutation)> = vec![
        (
            Withheld::Empty,
            Box::new(|r| {
                r.scans.clear();
                r.chromatograms.clear();
            }),
        ),
        (
            Withheld::NonFinite,
            Box::new(|r| r.scans[0].rt_minutes = f64::NAN),
        ),
        (
            Withheld::NonFinite,
            Box::new(|r| r.scans[1].precursor.as_mut().unwrap().mz = f64::INFINITY),
        ),
        (
            Withheld::NonFinite,
            Box::new(|r| r.scans[1].precursor.as_mut().unwrap().isolation_width = Some(-1.0)),
        ),
        (
            Withheld::NonFinite,
            Box::new(|r| r.chromatograms[0].kind = ChromatogramKind::SelectedIon { mz: f64::NAN }),
        ),
        (
            Withheld::NonFinite,
            Box::new(|r| {
                r.chromatograms[0].kind = ChromatogramKind::Absorbance {
                    wavelength_nm: Some(f64::NAN),
                }
            }),
        ),
        (
            Withheld::InvalidMsLevel,
            Box::new(|r| r.scans[0].ms_level = 0),
        ),
        (
            Withheld::InvalidMsLevel,
            Box::new(|r| r.scans[0].precursor = r.scans[1].precursor),
        ),
        (
            Withheld::ArrayLengthMismatch,
            Box::new(|r| {
                r.scans[0].mz.pop();
            }),
        ),
        (
            Withheld::ArrayLengthMismatch,
            Box::new(|r| {
                r.chromatograms[1].time_minutes.push(9.0);
            }),
        ),
        (
            Withheld::NonFinite,
            Box::new(|r| r.absorption = vec![dad(f64::NAN, 254.0)]),
        ),
        (
            Withheld::NonFinite,
            Box::new(|r| r.absorption = vec![dad(0.5, f64::INFINITY)]),
        ),
        (
            Withheld::ArrayLengthMismatch,
            Box::new(|r| {
                let mut a = dad(0.5, 254.0);
                a.absorbance.push(0.0);
                r.absorption = vec![a];
            }),
        ),
    ];
    for (reason, mutate) in cases {
        let mut run = base.clone();
        mutate(&mut run);
        assert_eq!(write(&run, &id(), Compression::None), Err(reason));
        assert!(!reason.code().is_empty() && reason.to_string().starts_with(reason.code()));
    }
}
