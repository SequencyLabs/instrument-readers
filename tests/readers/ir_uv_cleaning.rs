#![allow(clippy::unwrap_used, clippy::expect_used)]

use sequency_instruments::written::measure::Shipped;
use sequency_instruments::{omnic, uvspe, uvtext, written};

fn gbk(text: &str) -> Vec<u8> {
    let (cow, _, had_errors) = encoding_rs::GBK.encode(text);
    assert!(!had_errors, "GBK encode failed for {text:?}");
    cow.into_owned()
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn assert_person_fields_masked(format: &str, path: &str, raw: &[u8], out: &[u8]) -> usize {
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

fn build_omnic_key_130_0079(
    short_path: &[u8],
    long_path: &[u8],
    exp_name: &[u8],
    desc: &[u8],
    acc: &[u8],
) -> Vec<u8> {
    let mut blk = vec![0u8; 932];
    blk[0..2].copy_from_slice(&0x0079u16.to_le_bytes());
    blk[2..6].copy_from_slice(&925u32.to_le_bytes());
    blk[6..10].copy_from_slice(&1u32.to_le_bytes());
    blk[10..10 + short_path.len()].copy_from_slice(short_path);
    blk[90..90 + exp_name.len()].copy_from_slice(exp_name);
    blk[154..154 + desc.len()].copy_from_slice(desc);
    blk[413..413 + acc.len()].copy_from_slice(acc);
    blk[671..671 + long_path.len()].copy_from_slice(long_path);
    blk
}

fn build_omnic_key_130_009e(rtf: &[u8], plain: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&2u16.to_le_bytes());
    payload.extend_from_slice(&u16::try_from(rtf.len() + 1).unwrap().to_le_bytes());
    payload.extend_from_slice(rtf);
    payload.push(0);
    payload.extend_from_slice(&u16::try_from(plain.len() + 1).unwrap().to_le_bytes());
    payload.extend_from_slice(plain);
    payload.push(0);
    payload.extend_from_slice(&[0u8; 10]);

    let declared_len = u32::try_from(payload.len()).unwrap();
    let total_aligned = (6 + payload.len()).next_multiple_of(4);
    let mut blk = Vec::with_capacity(total_aligned);
    blk.extend_from_slice(&0x009eu16.to_le_bytes());
    blk.extend_from_slice(&declared_len.to_le_bytes());
    blk.extend_from_slice(&payload);
    blk.resize(total_aligned, 0);
    blk
}

fn build_omnic_key_130_00ab(kind: u16, table_name: &[u8], body: &[u8]) -> Vec<u8> {
    let body_len = u32::try_from(4 + body.len() + 1).unwrap();
    let total_aligned = (532 + body_len as usize).next_multiple_of(4);
    let mut blk = vec![0u8; total_aligned];
    blk[0..2].copy_from_slice(&0x00abu16.to_le_bytes());
    blk[2..6].copy_from_slice(&526u32.to_le_bytes());
    blk[6..8].copy_from_slice(&kind.to_le_bytes());
    blk[8..8 + table_name.len()].copy_from_slice(table_name);
    blk[532..536].copy_from_slice(&body_len.to_le_bytes());
    blk[536..536 + body.len()].copy_from_slice(body);
    blk
}

fn build_rich_omnic_spa() -> Vec<u8> {
    let mut key2 = vec![0u8; 140];
    key2[4..8].copy_from_slice(&4i32.to_le_bytes());
    key2[8] = 1;
    key2[12] = 16;
    key2[16..20].copy_from_slice(&4000.0f32.to_le_bytes());
    key2[20..24].copy_from_slice(&400.0f32.to_le_bytes());

    let mut key3 = Vec::new();
    for v in [95.5f32, 82.1, 45.0, 98.2] {
        key3.extend_from_slice(&v.to_le_bytes());
    }

    let mut key4 = [b"Prepared by alice ".as_slice(), &[0x81, 0x40, 0x81, 0x5c]].concat();
    key4.push(0);

    let mut key27 = Vec::new();
    key27.extend_from_slice(b"Collect Sample\r\n");
    key27.extend_from_slice(b"\t Resolution:\t 4.000 from 4000 to 400\r\n");
    key27.extend_from_slice(b"\t Bench Serial Number: SECRET-SN-123\r\n");
    key27.extend_from_slice(b"\t Previous Title: OLD-SAMPLE-99\r\n");
    key27.extend_from_slice(b"\t Background file: C:\\Users\\alice\\bg\\SAMPLE-001.spa\r\n");
    key27.extend_from_slice(b"\t UnknownKey:\r\n");
    key27.extend_from_slice(&gbk("采集时间: 2025-01-01\r\n"));
    key27.push(0);

    let mut key100 = vec![0u8; 24];
    key100[0..4].copy_from_slice(&2u32.to_le_bytes());
    let mut key101 = vec![0u8; 24];
    key101[0..4].copy_from_slice(&2u32.to_le_bytes());
    let mut key102 = Vec::new();
    let mut key103 = Vec::new();
    for v in [0.1f32, 0.2] {
        key102.extend_from_slice(&v.to_le_bytes());
        key103.extend_from_slice(&(-v).to_le_bytes());
    }

    let mut key104 = Vec::new();
    key104.extend_from_slice(&2u32.to_le_bytes());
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

    let mut key105 = vec![0u8; 12];
    key105[0] = 2;
    key105[2] = 4;
    key105[4..8].copy_from_slice(&0x0080_1000u32.to_le_bytes());
    let key106 = vec![0u8; 56];
    let key128 = vec![0u8; 128];

    let sub_0079 = build_omnic_key_130_0079(
        b"C:\\Users\\alice\\exp.exp",
        b"C:\\Users\\alice\\Documents\\OMNIC\\experiments\\method.exp",
        b"Transmission",
        b"This is the default experiment file.",
        b"Smart iTX",
    );
    let sub_009e = build_omnic_key_130_009e(
        &[
            b"{\\rtf1\\ansi ".as_slice(),
            &gbk("状态:"),
            &[0x81, 0x40, 0x81, 0x5c],
            b"\\line OK\\tab Pass}".as_slice(),
        ]
        .concat(),
        &[
            b"SYSTEM STATUS\r\n".as_slice(),
            b"Scheduled Maintenance \tDisabled\r\n".as_slice(),
            &gbk("系统状态:"),
            b" OK\r\n".as_slice(),
        ]
        .concat(),
    );
    let sub_peak_txt = build_omnic_key_130_00ab(
        1,
        b"PEAKTABLE",
        &[
            &gbk("标峰:\r\n谱图:\tSAMPLE-001\r\n范围:\t4000 - 400\r\n"),
            b"1715.5\t82.1\r\n".as_slice(),
        ]
        .concat(),
    );
    let sub_peak_rtf = build_omnic_key_130_00ab(
        2,
        b"PEAKTABLE",
        b"{\\rtf1\\ansi\\uc0\\u20013\\u25991\\u-1000\\line FIND PEAKS:\\line   Spectrum: SAMPLE-001\\line 1715.5\\tab 82.1}",
    );
    let sub_search_txt = build_omnic_key_130_00ab(
        1,
        b"SEARCHTABLE",
        concat!(
            "SEARCH:\r\n",
            "Spectrum:\tSAMPLE-001\r\n",
            "\t\tIndex\tMatch\tCompound Name\tLibrary Name\r\n",
            "\t\t1\t94.10\tACETONE\tAldrich Condensed Phase Sample Library\r\n",
            "\t\t2\t88.50\tSECRET-REF-007\tUser\r\n",
        )
        .as_bytes(),
    );
    let sub_search_rtf = build_omnic_key_130_00ab(
        2,
        b"SEARCHTABLE",
        concat!(
            "{\\rtf1\\ansi\\line SEARCH:\\line   Spectrum: SAMPLE-001\\line ",
            "\\pard\\intbl {1}\\cell\\pard\\intbl {94.10}\\cell",
            "\\pard\\intbl {ACETONE}\\cell\\pard\\intbl {Aldrich Condensed Phase Sample Library}\\cell\\row",
            "\\pard\\intbl {2}\\cell\\pard\\intbl {88.50}\\cell",
            "\\pard\\intbl {SECRET-REF-007}\\cell\\pard\\intbl {User}\\cell\\row}",
        )
        .as_bytes(),
    );

    let blocks: Vec<(u8, u8, u16, Vec<u8>)> = vec![
        (2, 0, 0, key2),
        (3, 0, 0, key3),
        (4, 0, 0, key4),
        (27, 0, 0, key27),
        (100, 0, 0, key100),
        (101, 0, 0, key101),
        (102, 0, 0, key102),
        (103, 0, 0, key103),
        (104, 0, 0, key104),
        (105, 0, 0, key105),
        (106, 0, 0, key106),
        (128, 1, 0, key128),
        (130, 0, 1, sub_0079),
        (130, 0, 2, sub_009e),
        (130, 0, 3, sub_peak_txt),
        (130, 0, 4, sub_peak_rtf),
        (130, 0, 5, sub_search_txt),
        (130, 0, 6, sub_search_rtf),
    ];

    let mut out = vec![0u8; 304 + blocks.len() * 16];
    out[0..20].copy_from_slice(b"Spectral Data File\r\n");
    let title = b"SAMPLE-001";
    out[30..30 + title.len()].copy_from_slice(title);
    out[286..292].copy_from_slice(b"\x1a\x00\x01\x00\xca\x03");
    out[292..294].copy_from_slice(&1u16.to_le_bytes());
    out[294..296].copy_from_slice(&u16::try_from(blocks.len()).unwrap().to_le_bytes());
    out[296..300].copy_from_slice(&3_950_000_000u32.to_le_bytes());
    out[300..304].copy_from_slice(&10u32.to_le_bytes());

    let mut cursor = out.len();
    for (i, (key, sub, seq, payload)) in blocks.into_iter().enumerate() {
        let base = 304 + i * 16;
        out[base] = key;
        out[base + 1] = sub;
        out[base + 2..base + 6].copy_from_slice(&u32::try_from(cursor).unwrap().to_le_bytes());
        out[base + 6..base + 10]
            .copy_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        if key == 130 {
            out[base + 10..base + 12].copy_from_slice(&seq.to_le_bytes());
        }
        out.extend_from_slice(&payload);
        cursor = out.len();
    }
    out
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
fn omnic_spa_has_no_person_field_and_keeps_its_measurements() {
    let raw = build_rich_omnic_spa();
    let doc = omnic::parse_document(&raw).expect("synthetic SPA must parse");
    doc.verify_full_coverage().expect("100% byte coverage");
    assert_eq!(doc.npts, 4);
    assert_eq!(doc.y_unit.as_deref(), Some("transmittance_pct"));

    assert!(written::read("omnic", "ir.spa", &raw).unwrap().is_empty());
    let cleaned = written::clean(&[("ir.spa", raw.as_slice())]).expect("omnic must clean cleanly");
    assert!(
        cleaned[0].changed.is_none(),
        "the cleaner masks nothing in a .spa"
    );
    let out_bytes = cleaned[0].changed.as_deref().unwrap_or(&raw);
    assert_eq!(out_bytes.len(), raw.len());
    omnic::parse_document(out_bytes).expect("masked SPA must re-parse");
    assert_person_fields_masked("omnic", "ir.spa", &raw, out_bytes);
    assert!(contains_bytes(out_bytes, b"Collect Sample"));
    let orig_spec = omnic::parse_spa(&raw).unwrap();
    let masked_spec = omnic::parse_spa(out_bytes).unwrap();
    assert_eq!(orig_spec.intensities, masked_spec.intensities);
    assert_eq!(orig_spec.wavenumbers, masked_spec.wavenumbers);

    let second = written::clean(&[("ir.spa", out_bytes)]).unwrap();
    assert!(second[0].changed.is_none());

    let shipped = [Shipped {
        lab: &raw,
        path: "ir.spa",
        copy: cleaned[0].changed.as_deref(),
    }];
    assert!(written::measure::changed(&shipped).unwrap().is_empty());
}

#[test]
fn omnic_pdf_saved_as_spa_is_not_recognized_and_a_corrupt_spa_ships_as_it_is() {
    let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n";
    assert_eq!(
        sequency_instruments::detect(Some("report.SPA"), pdf),
        sequency_instruments::VendorFormat::Unknown
    );
    assert!(written::format_of(&[("report.SPA", Some(pdf.as_slice()))]).is_none());

    let err = match written::clean(&[("report.SPA", pdf.as_slice())]) {
        Ok(_) => panic!("PDF saved as .SPA should return NO_READER"),
        Err(e) => e,
    };
    assert_eq!(err.to_string(), written::NO_READER);

    let corrupt_spa = b"Spectral Data File\r\nnot-a-valid-spa";
    let cleaned = written::clean(&[("corrupt.spa", corrupt_spa.as_slice())]).unwrap();
    assert!(cleaned[0].changed.is_none());
}

#[test]
fn omnic_spa_fails_closed_on_malformed_bytes() {
    let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n";
    let err = omnic::parse_document(pdf).unwrap_err().to_string();
    assert!(err.contains("byte 0"), "expected byte 0 error, got: {err}");

    let base = build_rich_omnic_spa();

    let mut with_tail = base.clone();
    with_tail.push(0x00);
    assert!(omnic::parse_document(&with_tail).is_err());

    let mut bad_hdr_const = base.clone();
    bad_hdr_const[286] = b'A';
    assert!(omnic::parse_document(&bad_hdr_const).is_err());

    let mut bad_timestamp = base.clone();
    bad_timestamp[296..300].copy_from_slice(b"alic");
    assert!(omnic::parse_document(&bad_timestamp).is_err());

    let mut bad_edit_count = base.clone();
    bad_edit_count[300..304].copy_from_slice(b"ALIC");
    assert!(omnic::parse_document(&bad_edit_count).is_err());

    let refusal = |needle: &[u8], replacement: &[u8]| {
        let at = base
            .windows(needle.len())
            .position(|w| w == needle)
            .unwrap();
        let mut bytes = base.clone();
        bytes[at..at + replacement.len()].copy_from_slice(replacement);
        omnic::parse_document(&bytes).unwrap_err().to_string()
    };
    let nul = refusal(b"ACETONE", b"ACE\0ONE");
    assert!(nul.contains("interior NUL"), "{nul}");
    let table = refusal(b"SEARCHTABLE", b"SECRETTABLE");
    assert!(table.contains("unknown OMNIC 0x00ab table"), "{table}");
}

#[test]
fn uv_spe_masks_its_operators_and_keeps_its_measurements() {
    let raw = build_rich_uv_spe();
    let doc = uvspe::parse_document(&raw).expect("synthetic SPE must parse");
    doc.verify_full_coverage().expect("100% byte coverage");
    assert_eq!(doc.record_count, 3);

    let cleaned = written::clean(&[("quant.spe", raw.as_slice())]).expect("uv must clean");
    let out_bytes = cleaned[0].changed.as_deref().unwrap();
    assert_eq!(out_bytes.len(), raw.len());
    assert!(assert_person_fields_masked("uv", "quant.spe", &raw, out_bytes) > 0);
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

    uvtext::parse_document(uvtext::UvTextKind::All, &all_bytes)
        .unwrap()
        .verify_full_coverage()
        .unwrap();
    uvtext::parse_document(uvtext::UvTextKind::Sca, sca_utf8.as_bytes())
        .unwrap()
        .verify_full_coverage()
        .unwrap();
    uvtext::parse_document(uvtext::UvTextKind::Xls, xls_utf8.as_bytes())
        .unwrap()
        .verify_full_coverage()
        .unwrap();
    assert!(uvtext::parse_document(uvtext::UvTextKind::Sca, &sca_gbk).is_err());
    assert!(uvtext::parse_document(uvtext::UvTextKind::Xls, &xls_gbk).is_err());
    uvtext::parse_document(uvtext::UvTextKind::Txt, &txt_bytes)
        .unwrap()
        .verify_full_coverage()
        .unwrap();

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
fn uv_text_fails_closed_on_malformed_inputs() {
    let bad_sca = gbk("波长\t吸光度\r\n200\t0.5\r\n");
    assert!(uvtext::parse_document(uvtext::UvTextKind::Sca, &bad_sca).is_err());

    let bad_all = b"No.\tWL(nm)\t1\t\r\n1\t200.0\tabc\t\r\n";
    assert!(uvtext::parse_document(uvtext::UvTextKind::All, bad_all).is_err());

    let bad_txt = b"SPECTRUM,A\r\n5,  S1\r\n200,400,50,1,#2025-01-01 10:00:00#\r\n0.1,0.2\r\n";
    assert!(uvtext::parse_document(uvtext::UvTextKind::Txt, bad_txt).is_err());

    let bad_txt_mode =
        b"SPECTRUM,ALICE\r\n2,  S1\r\n200,400,50,1,#2025-01-01 10:00:00#\r\n0.1,0.2\r\n";
    assert!(uvtext::parse_document(uvtext::UvTextKind::Txt, bad_txt_mode).is_err());

    let bad_xls = b"A\tB\tC\tD\tE\tF\r\nS1\t200\t0.1\t0.2\t0.3\t0.4\0\r\n";
    assert!(uvtext::parse_document(uvtext::UvTextKind::Xls, bad_xls).is_err());

    let valid_spe = build_rich_uv_spe();
    let cleaned = written::clean(&[
        ("run.spe", valid_spe.as_slice()),
        ("run.sca", bad_sca.as_slice()),
    ])
    .unwrap_or_else(|e| panic!("a UV text export holds no person field, so it ships: {e}"));
    let sca = cleaned.iter().find(|f| f.index == 1);
    assert!(sca.is_none_or(|f| f.changed.is_none() && f.taken.is_empty()));
}

fn build_minimal_spa_points(y_unit_code: u32, wmax: f32, wmin: f32, points: &[f32]) -> Vec<u8> {
    let mut key2 = vec![0u8; 140];
    key2[4..8].copy_from_slice(&(points.len() as i32).to_le_bytes());
    key2[8..12].copy_from_slice(&1u32.to_le_bytes());
    key2[12..16].copy_from_slice(&y_unit_code.to_le_bytes());
    key2[16..20].copy_from_slice(&wmax.to_le_bytes());
    key2[20..24].copy_from_slice(&wmin.to_le_bytes());

    let mut key3 = Vec::with_capacity(points.len() * 4);
    for &v in points {
        key3.extend_from_slice(&v.to_le_bytes());
    }

    let blocks = [(2u8, key2), (3u8, key3)];
    let mut out = vec![0u8; 304 + blocks.len() * 16];
    out[0..20].copy_from_slice(b"Spectral Data File\r\n");
    out[30..34].copy_from_slice(b"TEST");
    out[286..292].copy_from_slice(b"\x1a\x00\x01\x00\xca\x03");
    out[292..294].copy_from_slice(&1u16.to_le_bytes());
    out[294..296].copy_from_slice(&2u16.to_le_bytes());
    out[296..300].copy_from_slice(&3_950_000_000u32.to_le_bytes());
    let mut cursor = out.len();
    for (i, (key, payload)) in blocks.into_iter().enumerate() {
        let base = 304 + i * 16;
        out[base] = key;
        out[base + 2..base + 6].copy_from_slice(&(cursor as u32).to_le_bytes());
        out[base + 6..base + 10].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
        cursor = out.len();
    }
    out
}

#[test]
fn omnic_peaks_prefer_key_104_and_fall_back_to_key_3_absorption_bands() {
    let rich = build_rich_omnic_spa();
    let peaks = omnic::extract_peaks(&rich, 15).expect("key 104 peaks");
    assert_eq!(peaks.len(), 2);
    assert!((peaks[0].cm1 - 3300.0).abs() < 1e-3);
    assert!((peaks[1].cm1 - 1715.5).abs() < 1e-3);

    let mut trans = vec![98.0f32; 201];
    trans[40] = 20.0;
    trans[120] = 35.0;
    let spa_no_104 = build_minimal_spa_points(16, 4000.0, 400.0, &trans);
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
    assert_eq!(txt_hdr.mode, "A");
    assert_eq!(txt_hdr.acquired_at, "2025-01-01 10:00:00");

    let all = b"No.\tWL(nm)\t1\t\r\n1\t200\t0.1\t\r\n2\t250\t0.8\t\r\n3\t300\t0.2\t\r\n";
    let all_peaks = uvtext::extract_peaks(all, 10).expect("all peaks");
    assert_eq!(all_peaks.len(), 1);
    assert!((all_peaks[0].nm - 250.0).abs() < 1e-6);
}

#[test]
fn omnic_y_units_come_from_the_sourced_tables() {
    let y_unit = |code: u32| {
        omnic::parse_document(&build_minimal_spa_points(code, 4000.0, 400.0, &[1.0, 2.0]))
            .map(|d| d.y_unit)
    };
    assert_eq!(y_unit(0x0B).unwrap().as_deref(), Some("reflectance_pct"));
    assert_eq!(y_unit(0x10).unwrap().as_deref(), Some("transmittance_pct"));
    assert_eq!(y_unit(0x11).unwrap().as_deref(), Some("absorbance"));
    assert_eq!(y_unit(0x0F).unwrap(), None, "single beam");
    assert_eq!(y_unit(0x16).unwrap(), None, "detector volts");
    assert!(y_unit(0x0C).is_err());
}
