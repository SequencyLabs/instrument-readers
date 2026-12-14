#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use roxmltree::Document;
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::mzml::{Withheld, check, write};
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
        let expected = serde_json::to_string_pretty(&expected_json(&reading)).unwrap() + "\n";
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

#[test]
fn a_run_without_a_finite_absorbance_chromatogram_is_withheld() {
    let not_absorbance = Trace {
        y_unit: "mAU".to_owned(),
        ..uv(Some(254.0), &[0.0], &[1.0])
    };
    for (traces, reason) in [
        (vec![], Withheld::Empty),
        (vec![not_absorbance], Withheld::Empty),
        (
            vec![uv(Some(f64::NAN), &[0.0], &[1.0])],
            Withheld::NonFinite,
        ),
        (
            vec![uv(Some(f64::INFINITY), &[0.0], &[1.0])],
            Withheld::NonFinite,
        ),
    ] {
        assert_eq!(
            write(&reading(VendorFormat::Unknown, traces), &id()),
            Err(reason)
        );
    }
}

#[test]
fn every_vendor_writes_its_model_and_source_format_terms() {
    let traces = vec![uv(Some(254.0), &[0.0], &[1.0])];
    for (vendor, model, format) in [
        (VendorFormat::ShimadzuLcd, "MS:1000031", None),
        (VendorFormat::ThermoRaw, "MS:1000483", Some("MS:1000563")),
        (VendorFormat::WatersRaw, "MS:1000126", Some("MS:1000526")),
        (
            VendorFormat::AgilentMassHunter,
            "MS:1000490",
            Some("MS:1001509"),
        ),
    ] {
        let xml =
            String::from_utf8(write(&reading(vendor, traces.clone()), &id()).unwrap()).unwrap();
        let doc = Document::parse(&xml).unwrap();
        let terms = |parent: &str| -> Vec<&str> {
            doc.descendants()
                .filter(|n| n.has_tag_name(parent))
                .flat_map(|n| n.children().filter_map(|c| c.attribute("accession")))
                .collect()
        };
        assert_eq!(terms("instrumentConfiguration"), [model], "{vendor:?}");
        let mut source = vec!["MS:1000776"];
        source.extend(format);
        assert_eq!(terms("sourceFile"), source, "{vendor:?}");
        assert!(!xml.contains("ms level") && !xml.contains("m/z"));
    }
}

fn replace_once(doc: &str, from: &str, to: &str) -> Vec<u8> {
    assert!(doc.contains(from), "the document lacks {from:?}");
    doc.replacen(from, to, 1).into_bytes()
}

fn rebinary(doc: &str, f: impl Fn(&mut Vec<u8>)) -> Vec<u8> {
    let start = doc.find("<binaryDataArray encodedLength=\"").unwrap();
    let open = doc[start..].find("<binary>").unwrap() + start + "<binary>".len();
    let close = doc[open..].find("</binary>").unwrap() + open;
    let mut bytes = decode_base64(&doc[open..close]);
    f(&mut bytes);
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for c in bytes.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for k in 0..4 {
            encoded.push(if k <= c.len() {
                A[(n >> (18 - 6 * k) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    let len_start = start + "<binaryDataArray encodedLength=\"".len();
    let len_end = doc[len_start..].find('"').unwrap() + len_start;
    format!(
        "{}{}{}{encoded}{}",
        &doc[..len_start],
        encoded.len(),
        &doc[len_end..open],
        &doc[close..]
    )
    .into_bytes()
}

#[test]
fn the_self_check_refuses_every_foreign_byte_planted_in_the_output() {
    let (_, profile) = fixtures().remove(2);
    let plain = String::from_utf8(write(&profile, &id()).unwrap()).unwrap();
    assert_eq!(check(plain.as_bytes(), &id()), Ok(vec![600, 2, 2]));
    let other = ExportId::release_name(
        NameKind::Product,
        1,
        &[NamePart::Step(1), NamePart::Serial(1)],
    );
    let at_chromatogram = "<chromatogram index=\"0\"";
    let detection = "name=\"detection wavelength\" value=\"254\"";
    let flag = "<cvParam cvRef=\"MS\" accession=\"MS:1000812\" name=\"absorption chromatogram\" value=\"\"/>";
    let array = |kind: &str, name: &str, binary: &str| {
        format!(
            "<binaryDataArray encodedLength=\"{}\"><cvParam cvRef=\"MS\" accession=\"MS:1000523\" name=\"64-bit float\" value=\"\"/><cvParam cvRef=\"MS\" accession=\"MS:1000576\" name=\"no compression\" value=\"\"/><cvParam cvRef=\"MS\" accession=\"{kind}\" name=\"{name}\" value=\"\"/><binary>{binary}</binary></binaryDataArray>",
            binary.len()
        )
    };
    let first_list = plain.find("<chromatogram index=\"1\"").unwrap();
    let with_third = format!(
        "{}{}",
        &plain[..first_list],
        String::from_utf8(replace_once(
            &String::from_utf8(replace_once(
                &plain[first_list..],
                "count=\"2\"",
                "count=\"3\""
            ))
            .unwrap(),
            "</binaryDataArrayList>",
            &format!(
                "{}</binaryDataArrayList>",
                array("MS:1000595", "time array", "AAAAAAAAAAAAAAAAAAAAAA==")
            ),
        ))
        .unwrap()
    );
    let padded = plain.find("==</binary>").unwrap();
    let mut noncanonical = plain.clone().into_bytes();
    noncanonical[padded - 1] += 1;
    let splice = |bytes: &[u8]| {
        let mut doc = plain.clone().into_bytes();
        let at = plain.find(at_chromatogram).unwrap();
        doc.splice(at..at, bytes.iter().copied());
        doc
    };
    let utf16: Vec<u8> = "张三".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "a comment, CDATA section or DTD",
            replace_once(&plain, flag, &format!("{flag}<!-- NB-2401-A -->")),
        ),
        (
            "a cvParam name or cvRef differs from its accession's",
            replace_once(
                &plain,
                "name=\"absorption chromatogram\"",
                "name=\"Zhang Wei\"",
            ),
        ),
        (
            "an element out of place",
            replace_once(
                &plain,
                "<softwareList",
                "<sampleList count=\"1\"><sample id=\"s\" name=\"NB-2401-A\"/></sampleList>\n<softwareList",
            ),
        ),
        (
            "an element out of place",
            replace_once(
                &plain.replacen("<spectrumList count=\"0\"", "<spectrumList count=\"1\"", 1),
                "</spectrumList>",
                "<spectrum index=\"0\" id=\"scan=1\" defaultArrayLength=\"0\"/></spectrumList>",
            ),
        ),
        (
            "a processing instruction or second declaration",
            replace_once(&plain, flag, &format!("{flag}<?pi NB-2401-A?>")),
        ),
        (
            "an entity or character reference",
            replace_once(&plain, "value=\"\"/>", "value=\"&#x5F20;\"/>"),
        ),
        (
            "an attribute value the writer does not write there",
            replace_once(
                &plain,
                "id=\"chromatogram=1\"",
                "id=\"chromatogram=NB-2401-A\"",
            ),
        ),
        (
            "an attribute value the writer does not write there",
            replace_once(&plain, "name=\"source_1\"", "name=\"NB-2401-A.raw\""),
        ),
        (
            "a byte is not printable ASCII",
            replace_once(
                &plain,
                detection,
                "name=\"detection wavelength\" value=\"张三\"",
            ),
        ),
        ("a byte is not printable ASCII", splice(&utf16)),
        (
            "a cvParam value is not what its term takes",
            replace_once(
                &plain,
                detection,
                "name=\"detection wavelength\" value=\"2.54e2\"",
            ),
        ),
        (
            "a cvParam value is not what its term takes",
            replace_once(
                &plain,
                "name=\"absorption chromatogram\" value=\"\"",
                "name=\"absorption chromatogram\" value=\"NB\"",
            ),
        ),
        (
            "an accession not in the writer's table",
            replace_once(
                &plain,
                "accession=\"MS:1000812\"",
                "accession=\"MS:1000579\"",
            ),
        ),
        (
            "an attribute the writer does not write",
            replace_once(
                &plain,
                at_chromatogram,
                "<chromatogram spotID=\"NB-2401-A\" index=\"0\"",
            ),
        ),
        (
            "a namespace declaration but the default mzML one",
            replace_once(&plain, "<mzML xmlns", "<mzML xmlns:x=\"urn:x\" xmlns"),
        ),
        (
            "an attribute in a namespace",
            replace_once(&plain, "<fileContent>", "<fileContent xml:lang=\"zh\">"),
        ),
        (
            "a cv entry the writer does not write",
            replace_once(
                &plain,
                "fullName=\"Unit Ontology\"",
                "fullName=\"Zhang Wei\"",
            ),
        ),
        (
            "a unit not in the writer's table",
            replace_once(&plain, "unitName=\"minute\"", "unitName=\"NB-2401-A\""),
        ),
        (
            "a partial unit",
            replace_once(
                &plain,
                " unitCvRef=\"UO\" unitAccession=\"UO:0000031\" unitName=\"minute\"",
                " unitName=\"minute\"",
            ),
        ),
        (
            "text outside a binary array",
            replace_once(&plain, "<fileContent>\n", "<fileContent>NB-2401-A\n"),
        ),
        (
            "a count differs from the list's length",
            replace_once(
                &plain,
                "<chromatogramList count=\"3\"",
                "<chromatogramList count=\"4\"",
            ),
        ),
        (
            "a chromatogram lacks its pair of arrays",
            with_third.into_bytes(),
        ),
        (
            "a binary array has a term the writer does not write there",
            replace_once(
                &plain,
                "<binary>",
                "<cvParam cvRef=\"MS\" accession=\"MS:1000799\" name=\"custom unreleased software tool\" value=\"\"/><binary>",
            ),
        ),
        (
            "an encodedLength differs from the base64's length",
            replace_once(&plain, "<binary>", "<binary>TkItMjQwMS1B"),
        ),
        ("a binary that is not canonical base64", noncanonical),
        (
            "an array's length differs from defaultArrayLength",
            rebinary(&plain, |b| b.extend_from_slice(b"NB-2401-A")),
        ),
        (
            "a cvParam attribute the writer does not write",
            replace_once(
                &plain,
                "<cvParam cvRef=\"MS\" accession=\"MS:1000812\"",
                "<cvParam type=\"NB-2401-A\" cvRef=\"MS\" accession=\"MS:1000812\"",
            ),
        ),
        (
            "a required attribute is missing",
            replace_once(&plain, " defaultArrayLength=\"600\"", ""),
        ),
        (
            "not well-formed XML",
            format!("{plain}<mzML/>").into_bytes(),
        ),
        (
            "the declaration is not the writer's",
            [b"\xEF\xBB\xBF", plain.as_bytes()].concat(),
        ),
    ];
    for (expected, doc) in cases {
        match check(&doc, &id()) {
            Err(Withheld::SelfCheck { why, .. }) => assert_eq!(why, expected),
            other => panic!("the self-check let through {expected}: {other:?}"),
        }
    }
    assert!(matches!(
        check(plain.as_bytes(), &other),
        Err(Withheld::SelfCheck { .. })
    ));
}
