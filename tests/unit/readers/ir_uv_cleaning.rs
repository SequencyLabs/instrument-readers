#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tests::support::omnic::{key2, spa as omnic_spa};
use sequency_instruments::written::measure::Shipped;
use sequency_instruments::{Error, Kind, VendorFormat, omnic, uvspe, uvtext, written};

fn gbk(text: &str) -> Vec<u8> {
    let (cow, _, had_errors) = encoding_rs::GBK.encode(text);
    assert!(!had_errors, "GBK encode failed for {text:?}");
    cow.into_owned()
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn assert_person_fields_masked(
    format: written::Format,
    path: &str,
    raw: &[u8],
    out: &[u8],
) -> usize {
    let fields = written::read(format, path, raw).unwrap();
    for v in &fields {
        let at = v.at.unwrap();
        assert!(
            out[at..at + v.value.len()]
                .iter()
                .all(|&b| b == b'X' || b == 0),
            "person field at {at} survived in {path}"
        );
    }
    fields.len()
}

fn omnic_spa_with_peak_labels() -> Vec<u8> {
    let key2 = key2(4, 16, 4000.0, 400.0);
    let key3: Vec<u8> = [95.5f32, 82.1, 45.0, 98.2]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut key4 = [b"Prepared by alice ".as_slice(), &[0x81, 0x40, 0x81, 0x5c]].concat();
    key4.push(0);
    let mut key104 = 2u32.to_le_bytes().to_vec();
    for (x, y, label) in [
        (1715.5f32, 0.85f32, b"1715.5".as_slice()),
        (3300.0, 0.4, b"note-alice"),
    ] {
        key104.extend_from_slice(&0x1008u16.to_le_bytes());
        key104.extend_from_slice(&x.to_le_bytes());
        key104.extend_from_slice(&y.to_le_bytes());
        key104.extend_from_slice(&0.0f32.to_le_bytes());
        key104.extend_from_slice(label);
        key104.push(0);
    }
    key104.extend_from_slice(&[0u8; 4]);
    omnic_spa(
        b"SAMPLE-001",
        &[
            (2, 0, &key2),
            (3, 0, &key3),
            (4, 0, &key4),
            (104, 0, &key104),
        ],
    )
}

fn write_pascal_slot(buf: &mut [u8], slot_idx: usize, text: &[u8], stale_tail: &[u8]) {
    let off = slot_idx * 21;
    assert!(text.len() <= 20);
    buf[off] = u8::try_from(text.len()).unwrap();
    buf[off + 1..off + 1 + text.len()].copy_from_slice(text);
    let tail_start = off + 1 + text.len();
    let tail_len = stale_tail.len().min(20 - text.len());
    buf[tail_start..tail_start + tail_len].copy_from_slice(&stale_tail[..tail_len]);
}

fn build_rich_uv_spe() -> Vec<u8> {
    let mut header = vec![0u8; 1050];
    write_pascal_slot(&mut header, 0, b"2025-01-01", b"");
    write_pascal_slot(&mut header, 5, b"ug/l", b"");
    write_pascal_slot(&mut header, 8, b"PROJ-99", b"");
    write_pascal_slot(&mut header, 9, &gbk("紫外测试"), b"");
    write_pascal_slot(&mut header, 16, b"alice", b"");
    write_pascal_slot(&mut header, 17, b"lab-note", b"");
    write_pascal_slot(&mut header, 18, b"\xa2_tail", b"");

    let mut rec0 = vec![0u8; 525];
    write_pascal_slot(&mut rec0, 0, b"1", b"");
    write_pascal_slot(&mut rec0, 1, b"SAMPLE-001", b"STALE-01");
    write_pascal_slot(&mut rec0, 2, b"0.4309", b"");
    write_pascal_slot(&mut rec0, 3, b"0.0000", b"");
    write_pascal_slot(&mut rec0, 4, b"0.4309", b"");
    write_pascal_slot(&mut rec0, 5, b"10:00:00:000", b"");
    write_pascal_slot(&mut rec0, 6, b"1.2500", b"");
    write_pascal_slot(&mut rec0, 7, b"0.5%", b"");
    write_pascal_slot(&mut rec0, 8, b"250101 10:00:00", b"PROJ9");
    write_pascal_slot(&mut rec0, 9, b"NOTE-1", &gbk("紫外测试"));
    write_pascal_slot(&mut rec0, 10, b"0.43,0.44", b"");
    write_pascal_slot(&mut rec0, 16, b"", b"alice");
    write_pascal_slot(&mut rec0, 17, b"", b"lab-note");
    write_pascal_slot(&mut rec0, 18, b"", b"\xa2_tail");

    let mut rec1 = vec![0u8; 525];
    write_pascal_slot(&mut rec1, 0, b"2", b"");
    write_pascal_slot(&mut rec1, 1, b"", b"LEFTOVER-ID");
    write_pascal_slot(&mut rec1, 2, b"0.1234", b"");
    write_pascal_slot(&mut rec1, 5, b"0", b"g/l");

    let mut rec2 = vec![0u8; 525];
    write_pascal_slot(&mut rec2, 0, b"3", b"");
    write_pascal_slot(&mut rec2, 1, b" ", b"B-ACN-SECRET");
    write_pascal_slot(&mut rec2, 2, b"-0.0012", b"");
    write_pascal_slot(&mut rec2, 5, b"10:10:00:000", b"");
    write_pascal_slot(&mut rec2, 16, b"bob", b"");

    [header, rec0, rec1, rec2].concat()
}

#[test]
fn a_uv_spe_naming_acaml_in_its_text_is_still_read_as_uv_spe() {
    let mut spe = build_rich_uv_spe();
    spe.truncate(1575);
    write_pascal_slot(&mut spe[..1050], 17, b"<ACAML note", b"");
    let reading = sequency_instruments::read(Some("run.spe"), &spe).expect("a valid .spe");
    assert_eq!(reading.vendor_format, VendorFormat::UvSpe);
}

#[test]
fn an_omnic_spa_ships_unchanged_and_a_pdf_named_spa_is_refused() {
    let raw = omnic_spa_with_peak_labels();
    let corrupt = b"Spectral Data File\r\nnot-a-valid-spa".as_slice();
    for (path, bytes) in [("ir.spa", raw.as_slice()), ("corrupt.spa", corrupt)] {
        assert!(
            written::clean(&[(path, bytes)]).unwrap()[0]
                .changed
                .is_none()
        );
    }
    let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n";
    assert_eq!(
        sequency_instruments::detect(Some("report.SPA"), pdf),
        VendorFormat::Unknown
    );
    let err = written::clean(&[("report.SPA", pdf.as_slice())]).unwrap_err();
    assert_eq!(err.to_string(), written::Refusal::NoReader.to_string());
    assert!(
        omnic::read_spa(pdf)
            .unwrap_err()
            .to_string()
            .contains("byte 0")
    );
}

#[test]
fn omnic_spa_reads_past_unread_bytes_and_refuses_what_it_cannot_decode() {
    let base = omnic_spa_with_peak_labels();

    let mut unread = base.clone();
    unread.push(0x41);
    unread[286] = b'A';
    unread[300..304].copy_from_slice(b"ALIC");
    let at = unread.windows(5).position(|w| w == b"alice").unwrap();
    unread[at..at + 5].copy_from_slice(b"AL\0CE");
    assert_eq!(
        omnic::read_spa(&unread).unwrap(),
        omnic::read_spa(&base).unwrap()
    );

    let mut bad_timestamp = base.clone();
    bad_timestamp[296..300].copy_from_slice(b"alic");
    assert!(omnic::read_spa(&bad_timestamp).is_err());

    let mut long_directory = base.clone();
    long_directory[294..296].copy_from_slice(&u16::MAX.to_le_bytes());
    let err = omnic::read_spa(&long_directory).unwrap_err();
    assert!(
        matches!(
            err,
            Error::Invalid {
                format: VendorFormat::OmnicSpa,
                at: Some(_),
                kind: Kind::Truncated { need, .. },
                ..
            } if need == usize::from(u16::MAX) * 16
        ),
        "{err:?}"
    );
}

#[test]
fn uv_spe_masks_its_operators_and_keeps_its_measurements() {
    let raw = build_rich_uv_spe();
    let doc = uvspe::parse_document(&raw).expect("synthetic SPE must parse");
    assert_eq!(doc.record_count, 3);

    let cleaned = written::clean(&[("quant.spe", raw.as_slice())]).expect("uv must clean");
    let out_bytes = cleaned[0].changed.as_deref().unwrap();
    assert_eq!(out_bytes.len(), raw.len());
    assert!(assert_person_fields_masked(written::Format::Uv, "quant.spe", &raw, out_bytes) > 0);
    assert!(contains_bytes(out_bytes, b"0.4309"));
    assert!(contains_bytes(out_bytes, b"1.2500"));
    assert!(contains_bytes(out_bytes, b"-0.0012"));
    assert!(contains_bytes(out_bytes, b"0.43,0.44"));

    assert!(
        written::clean(&[("quant.spe", out_bytes)]).unwrap()[0]
            .changed
            .is_none()
    );
    let shipped = [Shipped {
        lab: &raw,
        path: "quant.spe",
        copy: Some(out_bytes),
    }];
    assert!(written::measure::changed(&shipped).unwrap().is_empty());
}

#[test]
fn uv_spreadsheets_are_binary_alongside_text_exports() {
    assert_eq!(
        written::contents(&["run.spe", "run.XLS", "run.txt"]),
        [
            Some(written::Content::Binary),
            Some(written::Content::Binary),
            Some(written::Content::Text)
        ]
    );
}

#[test]
fn uv_text_cleans_and_keeps_its_measurements() {
    let spe_bytes = build_rich_uv_spe();
    let all_bytes = b"No.\tWL(nm)\t1\t2\t\r\n1\t200.0\t0.100\t0.200\t\r\n2\t \t \t \t\r\n".to_vec();
    let sca_utf8 = concat!(
        "  序 号\t点号\t  数 值 \t  波 长\t峰谷类型\t\r\n",
        "1\t10\t0.812\t254.0\tApex\t\r\n",
        "2\t_\t0.105\t280.5\tVale\t\r\n",
        "3\t15\t0.050\t300.0\tLabel\t\r\n",
        " \t \t \t \t \t\r\n",
    );
    let sca_gbk = gbk(sca_utf8);
    let xls_utf8 = concat!(
        "  序 号\t  样品编号\t  数 值 \t  波 长\t  类 型\t  时    间\t\r\n",
        "1\t样品-001\t0.812\t254.0\tA\t10:00:00:000\t\r\n",
    );
    let xls_gbk = gbk(xls_utf8);
    let txt_bytes =
        b"SPECTRUM,A\r\n4,      SAMPLE-001\r\n200,400,50,1,#2025-01-01 10:00:00#\r\n0.1,0.2\r\n0.3,0.4\r\n"
            .to_vec();

    assert_eq!(
        uvtext::parse_sca_peaks(sca_utf8.as_bytes(), 10)
            .unwrap()
            .len(),
        1
    );

    let files = [
        ("run.spe", spe_bytes.as_slice()),
        ("run.all", all_bytes.as_slice()),
        ("run.sca", sca_gbk.as_slice()),
        ("run.xls", xls_gbk.as_slice()),
        ("run.txt", txt_bytes.as_slice()),
    ];
    let cleaned = written::clean(&files).expect("UV artifact must clean");
    let shipped: Vec<Shipped<'_>> = files
        .iter()
        .zip(&cleaned)
        .map(|(&(path, lab), c)| Shipped {
            lab,
            path,
            copy: c.changed.as_deref(),
        })
        .collect();
    assert!(written::measure::changed(&shipped).unwrap().is_empty());
}

#[test]
fn uv_text_refuses_only_what_it_cannot_read() {
    let bad_sca = gbk("波长\t吸光度\r\n200\t0.5\r\n");
    assert!(uvtext::parse_sca_peaks(&bad_sca, 10).is_err());
    let sca = "  序 号\t点号\t  数 值 \t  波 长\t峰谷类型\t\r\n";
    for row in [
        "1\t10\t0.8\t254.0\tApex\r\n",
        "1\t10\t0.8\0\t254.0\tApex\t\r\n",
    ] {
        assert!(
            uvtext::parse_sca_peaks(format!("{sca}{row}").as_bytes(), 10).is_err(),
            "{row:?}"
        );
    }
    for row in [
        "x\t10\t0.8\t254.0\tApex\t\r\n",
        "1\t10\tn/a\t254.0\tTop\t\r\n",
    ] {
        assert!(
            uvtext::parse_sca_peaks(format!("other header\r\n{row}").as_bytes(), 10).is_ok(),
            "{row:?}"
        );
    }

    let bad_all = b"No.\tWL(nm)\t1\t\r\n1\t200.0\tabc\t\r\n";
    assert!(uvtext::parse_table(bad_all).is_err());

    for bad_txt in [
        &b"SPECTRUM,ALICE\r\n2,  S1\r\n200,400,50,1,#2025-01-01 10:00:00#\r\n0.1,0.2\r\n"[..],
        b"SPECTRUM,A\r\n2,  S1\r\n200,400,50,#2025-01-01 10:00:00#\r\n0.1,0.2\r\n",
        b"SPECTRUM,A\r\n2,  S1\r\n200,400,50,1,2025-01-01 10:00:00\r\n0.1,0.2\r\n",
        b"SPECTRUM,A\r\n2,  S1\r\n",
    ] {
        assert!(uvtext::parse_txt_header(bad_txt).is_err());
    }
    let unread = b"SPECTRUM,A\r\n2  S1\r\nx,400,50,1,#2025-01-01 10:00:00#\r\n0.1,x\r\n";
    assert_eq!(
        uvtext::parse_txt_header(unread).unwrap().acquired_at,
        "2025-01-01 10:00:00"
    );

    let valid_spe = build_rich_uv_spe();
    let cleaned = written::clean(&[
        ("run.spe", valid_spe.as_slice()),
        ("run.sca", bad_sca.as_slice()),
    ])
    .unwrap_or_else(|e| panic!("a UV text export holds no person field, so it ships: {e}"));
    let sca = cleaned.iter().find(|f| f.index == 1);
    assert!(sca.is_none_or(|f| f.changed.is_none() && f.taken.is_empty()));
}

fn spa(x_code: u32, y_code: u32, points: &[f32]) -> Vec<u8> {
    let mut key2 = key2(points.len() as u32, 0, 4000.0, 400.0);
    key2[8..12].copy_from_slice(&x_code.to_le_bytes());
    key2[12..16].copy_from_slice(&y_code.to_le_bytes());
    let key3: Vec<u8> = points.iter().flat_map(|v| v.to_le_bytes()).collect();
    omnic_spa(b"TEST", &[(2, 0, &key2), (3, 0, &key3)])
}

const SPECTRUM: [f32; 5] = [0.5, -1.25, 3.0e-3, 7.75, 100.0];

#[test]
fn omnic_axis_units_come_from_closed_tables_and_any_other_code_is_refused() {
    for (code, label) in [
        (1, "cm-1"),
        (2, "data points"),
        (3, "nm"),
        (4, "um"),
        (32, "cm-1"),
    ] {
        let data = spa(code, 0x11, &SPECTRUM);
        let reading = omnic::read_spa(&data).unwrap();
        assert_eq!(reading.traces[0].x_unit, label);
        let y: Vec<u32> = reading.traces[0]
            .points
            .iter()
            .rev()
            .map(|p| (p.1 as f32).to_bits())
            .collect();
        assert_eq!(y, SPECTRUM.map(f32::to_bits));
        assert_eq!(
            omnic::read_spa(&data).unwrap().raw.0.is_some(),
            code == 1,
            "only wavenumbers place on the open writer's axis"
        );
    }
    for code in [0, 5, 31, 33] {
        let why = omnic::read_spa(&spa(code, 0x11, &SPECTRUM))
            .unwrap_err()
            .to_string();
        assert!(why.contains("x-axis unit code"), "{why}");
    }
    assert!(omnic::read_spa(&spa(0x101, 0x11, &SPECTRUM)).is_err());
    let y_unit =
        |code: u32| omnic::read_spa(&spa(1, code, &[1.0, 2.0])).map(|r| r.traces[0].y_unit.clone());
    for (code, unit) in [
        (0x0B, "reflectance_pct"),
        (0x10, "transmittance_pct"),
        (0x11, "absorbance"),
        (0x0F, "intensity"),
        (0x16, "intensity"),
    ] {
        assert_eq!(y_unit(code).unwrap(), unit);
    }
    assert!(y_unit(0x0C).is_err());
}

#[test]
fn omnic_peaks_prefer_key_104_and_fall_back_to_key_3_absorption_bands() {
    let rich = omnic_spa_with_peak_labels();
    let peaks = omnic::extract_peaks(&rich, 15).expect("key 104 peaks");
    assert_eq!(peaks.len(), 2);
    assert!((peaks[0].cm1 - 3300.0).abs() < 1e-3);
    assert!((peaks[1].cm1 - 1715.5).abs() < 1e-3);

    let mut trans = vec![98.0f32; 201];
    trans[40] = 20.0;
    trans[120] = 35.0;
    let spa_no_104 = spa(1, 16, &trans);
    let fallback = omnic::extract_peaks(&spa_no_104, 10).expect("fallback transmittance peaks");
    assert_eq!(fallback.len(), 2);
    assert!((fallback[0].cm1 - 3280.0).abs() < 1.0);
    assert!((fallback[0].intensity - 20.0).abs() < 1e-3);
    assert!((fallback[1].cm1 - 1840.0).abs() < 1.0);
    assert!((fallback[1].intensity - 35.0).abs() < 1e-3);
}

#[test]
fn uv_headers_and_peaks_extract_numeric_summaries() {
    let spe = build_rich_uv_spe();
    let hdr = uvspe::parse_header(&spe).expect("spe header");
    assert_eq!(hdr.date.as_deref(), Some("2025-01-01"));
    assert_eq!(hdr.clock_time.as_deref(), Some("10:00:00"));

    let mut header = vec![0u8; 1050];
    write_pascal_slot(&mut header, 0, b"2026-01-13", b"");
    let mut scan = header;
    for (idx, &(wl, abs)) in [
        (200.0, 0.1),
        (220.0, 0.3),
        (240.0, 0.9),
        (260.0, 0.2),
        (280.0, 0.6),
        (300.0, 0.1),
    ]
    .iter()
    .enumerate()
    {
        let mut rec = vec![0u8; 525];
        write_pascal_slot(&mut rec, 0, (idx + 1).to_string().as_bytes(), b"");
        write_pascal_slot(&mut rec, 2, format!("{abs:.4}").as_bytes(), b"");
        write_pascal_slot(&mut rec, 3, format!("{wl:.1}").as_bytes(), b"");
        write_pascal_slot(&mut rec, 4, b"A", b"");
        write_pascal_slot(&mut rec, 5, b"10:33:47:219", b"");
        scan.extend_from_slice(&rec);
    }
    let reading = sequency_instruments::read(Some("scan.sp3"), &scan).expect("spe reading");
    assert_eq!(reading.vendor_format, VendorFormat::UvSpe);
    assert_eq!(reading.acquired_at.as_deref(), Some("2026-01-13T10:33:47"));
    assert_eq!(reading.traces.len(), 1);
    assert_eq!(reading.traces[0].points.len(), 6);
    assert_eq!(reading.traces[0].points[2], (240.0, 0.9));

    let spe_peaks = uvspe::extract_peaks(&scan, 10).expect("spe peaks");
    assert_eq!(spe_peaks.len(), 2);
    assert!((spe_peaks[0].nm - 240.0).abs() < 1e-6);
    assert!((spe_peaks[0].absorbance - 0.9).abs() < 1e-6);
    assert!((spe_peaks[1].nm - 280.0).abs() < 1e-6);
    assert!((spe_peaks[1].absorbance - 0.6).abs() < 1e-6);

    let sca_gbk = gbk(concat!(
        "  序 号\t点号\t  数 值 \t  波 长\t峰谷类型\t\r\n",
        "1\t10\t0.812\t254.0\tApex\t\r\n",
        "2\t_\t0.105\t280.5\tVale\t\r\n",
        "3\t15\t0.420\t310.0\tApex\t\r\n",
    ));
    let sca_peaks = uvtext::parse_sca_peaks(&sca_gbk, 10).expect("sca peaks");
    assert_eq!(sca_peaks.len(), 2);
    assert!((sca_peaks[0].nm - 254.0).abs() < 1e-6);
    assert!((sca_peaks[0].absorbance - 0.812).abs() < 1e-6);
    assert!((sca_peaks[1].nm - 310.0).abs() < 1e-6);

    let txt = b"SPECTRUM,A\r\n4,  ALICE-SAMPLE\r\n200,400,50,1,#2025-01-01 10:00:00#\r\n0.1,0.2\r\n0.3,0.4\r\n";
    let txt_hdr = uvtext::parse_txt_header(txt).expect("txt header");
    assert_eq!(txt_hdr.mode, uvtext::UvMode::Absorbance);
    assert_eq!(txt_hdr.acquired_at, "2025-01-01 10:00:00");

    let all = b"No.\tWL(nm)\t1\t\r\n1\t200\t0.1\t\r\n2\t250\t0.8\t\r\n3\t300\t0.2\t\r\n";
    let all_peaks = uvtext::extract_peaks(all, 10).expect("all peaks");
    assert_eq!(all_peaks.len(), 1);
    assert!((all_peaks[0].nm - 250.0).abs() < 1e-6);
}
