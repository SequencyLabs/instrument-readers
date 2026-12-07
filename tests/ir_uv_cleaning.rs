//! End-to-end synthetic tests for byte-complete OMNIC `.spa`, UV quantitation `.spe`/`.sp2`/`.sp3`/`.sp4`,
//! and UV text export (`.all`, `.sca`, `.xls`, `.txt`) readers through the single real cleaning path
//! (`written::Cleaner`, `written::texts`, and `written::measure::changed`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;

use sequency_instruments::written::measure::{Shipped, Translated};
use sequency_instruments::{omnic, uvspe, uvtext, written};

fn gbk(text: &str) -> Vec<u8> {
    let (cow, _, had_errors) = encoding_rs::GBK.encode(text);
    assert!(!had_errors, "GBK encode failed for {text:?}");
    cow.into_owned()
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn build_cleaner(words: &[&[u8]]) -> written::Cleaner {
    let mut map = HashMap::new();
    for enc in ["utf-8", "utf-16-le", "utf-16-be", "gbk"] {
        let entries = words.iter().map(|w| (w.to_vec(), true)).collect();
        map.insert(enc, written::Words::new(entries));
    }
    written::Cleaner(map)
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
fn omnic_spa_cleans_through_written_cleaner_and_measure_changed() {
    let raw = build_rich_omnic_spa();
    let doc = omnic::parse_document(&raw).expect("synthetic SPA must parse");
    doc.verify_full_coverage().expect("100% byte coverage");
    assert_eq!(doc.npts, 4);
    assert_eq!(doc.y_unit.as_deref(), Some("transmittance_pct"));

    let cleaner = build_cleaner(&[b"alice"]);
    let cleaned = cleaner
        .files(&[("ir.spa", raw.as_slice())])
        .expect("omnic must clean cleanly");
    let out_bytes = cleaned[0].changed.as_deref().unwrap();
    assert_eq!(out_bytes.len(), raw.len());

    let reparsed = omnic::parse_document(out_bytes).expect("masked SPA must re-parse");
    for sf in &reparsed.strings {
        assert!(
            out_bytes[sf.start..sf.end].iter().all(|&b| b < 0x80),
            "non-ASCII byte survived in OMNIC string {:?} at {}..{}",
            sf.role,
            sf.start,
            sf.end
        );
    }
    assert!(!contains_bytes(out_bytes, b"X@"));
    assert!(!contains_bytes(out_bytes, b"X\\\\line"));
    assert!(contains_bytes(out_bytes, b"XXXX\\line"));

    for secret in [
        b"SAMPLE-001".as_slice(),
        b"OLD-SAMPLE-99",
        b"SECRET-SN-123",
        b"alice",
        b"UnknownKey",
        b"ACETONE",
        b"SECRET-REF-007",
        b"note-alice",
        b"method.exp",
        b"\\u20013",
        b"20013",
        b"25991",
        b"-1000",
    ] {
        assert!(
            !contains_bytes(out_bytes, secret),
            "secret {} survived Cleaner",
            String::from_utf8_lossy(secret)
        );
    }

    assert!(contains_bytes(out_bytes, b"Bench Serial Number:"));
    assert!(contains_bytes(
        out_bytes,
        b"Aldrich Condensed Phase Sample Library"
    ));
    assert!(contains_bytes(out_bytes, b"Smart iTX"));
    assert!(contains_bytes(out_bytes, b"1715.5"));
    assert!(contains_bytes(out_bytes, b"Collect Sample"));
    assert!(contains_bytes(out_bytes, b"Scheduled Maintenance"));
    let orig_spec = omnic::parse_spa(&raw).unwrap();
    let masked_spec = omnic::parse_spa(out_bytes).unwrap();
    assert_eq!(orig_spec.intensities, masked_spec.intensities);
    assert_eq!(orig_spec.wavenumbers, masked_spec.wavenumbers);

    let second = cleaner.files(&[("ir.spa", out_bytes)]).unwrap();
    assert!(second[0].changed.is_none());

    let shipped = [Shipped {
        lab_path: "ir.spa",
        lab: &raw,
        path: "ir.spa",
        input: &raw,
        copy: Some(out_bytes),
        translated: Vec::new(),
    }];
    assert!(written::measure::changed(&shipped).unwrap().is_empty());
}

#[test]
fn omnic_keeps_roster_scan_active_on_kept_searchtable_cells() {
    let raw = build_rich_omnic_spa();
    let cleaner = build_cleaner(&[b"Aldrich"]);
    let err = match cleaner.files(&[("ir.spa", raw.as_slice())]) {
        Ok(_) => panic!("roster name in kept SEARCHTABLE library cell must be refused"),
        Err(e) => e,
    };
    assert!(
        err.to_string().contains("name"),
        "expected unlocated-name hold, got: {err}"
    );
}

#[test]
fn omnic_masks_non_roster_code_in_commercial_searchtable_compound_cell() {
    let replace_last_block = |base: &[u8], table: &[u8]| {
        let mut raw = base.to_vec();
        let doc = omnic::parse_document(&raw).unwrap();
        let last = doc.blocks.iter().max_by_key(|b| b.offset).unwrap();
        assert_eq!(last.offset + last.length, raw.len());
        let dir = 304
            + doc
                .blocks
                .iter()
                .position(|b| b.offset == last.offset)
                .unwrap()
                * 16;
        raw.truncate(last.offset);
        raw[dir + 6..dir + 10].copy_from_slice(&u32::try_from(table.len()).unwrap().to_le_bytes());
        raw.extend_from_slice(table);
        raw
    };

    let base = build_rich_omnic_spa();
    let empty_cleaner = build_cleaner(&[]);
    for code in ["NB-250401-A", "250401-01"] {
        let text_body = format!(
            "SEARCH:\r\nSpectrum:\tSAMPLE-001\r\n\t\tIndex\tMatch\tCompound Name\tLibrary Name\r\n\t\t1\t94.10\t{code}\tHR Aldrich Solvents\r\n"
        );
        let text_spa = replace_last_block(
            &base,
            &build_omnic_key_130_00ab(1, b"SEARCHTABLE", text_body.as_bytes()),
        );
        let text_cleaned = empty_cleaner
            .files(&[("ir.spa", text_spa.as_slice())])
            .expect("plain SEARCHTABLE must clean");
        let text_out = text_cleaned[0].changed.as_deref().unwrap();
        assert!(
            !contains_bytes(text_out, code.as_bytes()),
            "non-roster code {code} survived plain-text commercial SEARCHTABLE hit"
        );
        assert!(contains_bytes(text_out, b"HR Aldrich Solvents"));
        assert!(
            empty_cleaner.files(&[("ir.spa", text_out)]).unwrap()[0]
                .changed
                .is_none()
        );

        let rtf_body = format!(
            "{{\\rtf1\\ansi\\line SEARCH:\\line \\pard\\intbl {{1}}\\cell\\pard\\intbl {{94.10}}\\cell\\pard\\intbl {{{code}}}\\cell\\pard\\intbl {{HR Aldrich Solvents}}\\cell\\row}}"
        );
        let rtf_spa = replace_last_block(
            &base,
            &build_omnic_key_130_00ab(2, b"SEARCHTABLE", rtf_body.as_bytes()),
        );
        let rtf_cleaned = empty_cleaner
            .files(&[("ir.spa", rtf_spa.as_slice())])
            .expect("RTF SEARCHTABLE must clean");
        let rtf_out = rtf_cleaned[0].changed.as_deref().unwrap();
        assert!(
            !contains_bytes(rtf_out, code.as_bytes()),
            "non-roster code {code} survived RTF commercial SEARCHTABLE hit"
        );
        assert!(contains_bytes(rtf_out, b"HR Aldrich Solvents"));
        assert!(
            empty_cleaner.files(&[("ir.spa", rtf_out)]).unwrap()[0]
                .changed
                .is_none()
        );
    }
}

#[test]
fn omnic_masks_rtf_escapes_in_a_commercial_searchtable_hit_cell() {
    let escaped = gbk("张三")
        .iter()
        .map(|b| format!("\\'{b:02x}"))
        .collect::<String>();
    for compound in [escaped.as_str(), "\\uc0\\u24352\\u19977"] {
        let body = format!(
            "{{\\rtf1\\ansi\\line SEARCH:\\line \\pard\\intbl {{1}}\\cell\\pard\\intbl {{94.10}}\\cell\\pard\\intbl {{{compound}}}\\cell\\pard\\intbl {{HR Aldrich Solvents}}\\cell\\row}}"
        );
        let mut raw = build_rich_omnic_spa();
        let table = build_omnic_key_130_00ab(2, b"SEARCHTABLE", body.as_bytes());
        let doc = omnic::parse_document(&raw).unwrap();
        let last = doc.blocks.iter().max_by_key(|b| b.offset).unwrap();
        assert_eq!(last.offset + last.length, raw.len());
        let dir = 304
            + doc
                .blocks
                .iter()
                .position(|b| b.offset == last.offset)
                .unwrap()
                * 16;
        raw.truncate(last.offset);
        raw[dir + 6..dir + 10].copy_from_slice(&u32::try_from(table.len()).unwrap().to_le_bytes());
        raw.extend_from_slice(&table);
        let cleaned = build_cleaner(&[])
            .files(&[("ir.spa", raw.as_slice())])
            .expect("omnic must clean");
        let out = cleaned[0].changed.as_deref().unwrap();
        for kept in ["\\'", "24352", "19977"] {
            assert!(
                !contains_bytes(out, kept.as_bytes()),
                "escaped text {kept} survived in a kept SEARCHTABLE cell"
            );
        }
    }
}

#[test]
fn omnic_pdf_saved_as_spa_is_not_recognized_as_omnic() {
    let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n";
    assert_eq!(
        sequency_instruments::detect(Some("report.SPA"), pdf),
        sequency_instruments::VendorFormat::Unknown
    );
    assert!(written::format_of(&[("report.SPA", Some(pdf.as_slice()))]).is_none());

    let cleaner = build_cleaner(&[b"alice"]);
    let err = match cleaner.files(&[("report.SPA", pdf.as_slice())]) {
        Ok(_) => panic!("PDF saved as .SPA should return NO_READER"),
        Err(e) => e,
    };
    assert_eq!(err.to_string(), written::NO_READER);

    let corrupt_spa = b"Spectral Data File\r\nnot-a-valid-spa";
    let err = match cleaner.files(&[("corrupt.spa", corrupt_spa.as_slice())]) {
        Ok(_) => panic!("corrupt OMNIC .spa must be refused as unreadable"),
        Err(e) => e,
    };
    assert_eq!(err.to_string(), written::UNREADABLE);
}

#[test]
fn omnic_spa_fails_closed_and_name_probe_cannot_survive() {
    let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n";
    let err = omnic::parse_document(pdf).unwrap_err().to_string();
    assert!(err.contains("byte 0"), "expected byte 0 error, got: {err}");

    let base = build_rich_omnic_spa();
    let doc = omnic::parse_document(&base).unwrap();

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

    let probe = b"zhangsan";
    let roster_cleaner = build_cleaner(&[probe]);
    for pos in 0..=base.len() - probe.len() {
        let mut mutated = base.clone();
        mutated[pos..pos + probe.len()].copy_from_slice(probe);
        if let Ok(cleaned) = roster_cleaner.files(&[("ir.spa", mutated.as_slice())]) {
            let shipped = cleaned[0].changed.as_deref().unwrap_or(mutated.as_slice());
            assert!(
                !contains_bytes(shipped, probe),
                "roster name probe survived unmasked at OMNIC offset {pos}"
            );
        }
    }

    let empty_cleaner = build_cleaner(&[]);
    let skipped_ranges: Vec<(usize, usize)> = doc
        .spans
        .iter()
        .filter(|s| matches!(s.kind, omnic::FieldKind::NumericArray))
        .map(|s| (s.start, s.end))
        .collect();
    for pos in 0..=base.len() - probe.len() {
        if skipped_ranges
            .iter()
            .any(|&(a, b)| pos < b && pos + probe.len() > a)
        {
            continue;
        }
        let mut mutated = base.clone();
        mutated[pos..pos + probe.len()].copy_from_slice(probe);
        if let Ok(cleaned) = empty_cleaner.files(&[("ir.spa", mutated.as_slice())]) {
            let shipped = cleaned[0].changed.as_deref().unwrap_or(mutated.as_slice());
            assert!(
                !contains_bytes(shipped, probe),
                "unlisted name probe survived unmasked at OMNIC offset {pos}"
            );
        }
    }
}

#[test]
fn uv_spe_cleans_through_written_cleaner_and_name_probe_cannot_survive() {
    let raw = build_rich_uv_spe();
    let doc = uvspe::parse_document(&raw).expect("synthetic SPE must parse");
    doc.verify_full_coverage().expect("100% byte coverage");
    assert_eq!(doc.record_count, 3);

    let cleaner = build_cleaner(&[b"2025-01-01", b"ug/l"]);
    let cleaned = cleaner
        .files(&[("quant.spe", raw.as_slice())])
        .expect("byte-complete uv must clean");
    let out_bytes = cleaned[0].changed.as_deref().unwrap();
    assert_eq!(out_bytes.len(), raw.len());

    assert!(out_bytes.iter().all(|&b| b < 0x80));
    for secret in [
        b"SAMPLE-001".as_slice(),
        b"STALE-01",
        b"PROJ-99",
        b"PROJ9",
        b"alice",
        b"NOTE-1",
        b"lab-note",
        b"LEFTOVER-ID",
        b"B-ACN-SECRET",
        b"bob",
    ] {
        assert!(!contains_bytes(out_bytes, secret));
    }
    assert!(contains_bytes(out_bytes, b"0.4309"));
    assert!(contains_bytes(out_bytes, b"1.2500"));
    assert!(contains_bytes(out_bytes, b"-0.0012"));
    assert!(contains_bytes(out_bytes, b"0.43,0.44"));

    assert!(
        cleaner.files(&[("quant.spe", out_bytes)]).unwrap()[0]
            .changed
            .is_none()
    );
    let shipped = [Shipped {
        lab_path: "quant.spe",
        lab: &raw,
        path: "quant.spe",
        input: &raw,
        copy: Some(out_bytes),
        translated: Vec::new(),
    }];
    assert!(written::measure::changed(&shipped).unwrap().is_empty());

    let probe = b"PROBENAM";
    let empty_cleaner = build_cleaner(&[]);
    for pos in 0..=raw.len() - probe.len() {
        let mut mutated = raw.clone();
        mutated[pos..pos + probe.len()].copy_from_slice(probe);
        if let Ok(res) = empty_cleaner.files(&[("quant.spe", mutated.as_slice())]) {
            let final_bytes = res[0].changed.as_deref().unwrap_or(mutated.as_slice());
            assert!(
                !contains_bytes(final_bytes, probe),
                "name probe survived unmasked at UV .spe offset {pos}"
            );
        }
    }
}

#[test]
fn uv_text_cleans_through_cleaner_and_routes_kept_chinese_headers_through_written_texts() {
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

    let cleaner = build_cleaner(&[b"Apex", b"WL", b"SPECTRUM"]);
    let files = [
        ("run.spe", spe_bytes.as_slice()),
        ("run.all", all_bytes.as_slice()),
        ("run.sca", sca_gbk.as_slice()),
        ("run.xls", xls_gbk.as_slice()),
        ("run.txt", txt_bytes.as_slice()),
    ];
    let cleaned = cleaner.files(&files).expect("UV artifact must clean");

    let sca_clean = cleaned[2].changed.as_deref().unwrap();
    let sca_fields: Vec<&str> = written::texts("uv", "run.sca", sca_clean)
        .unwrap()
        .into_iter()
        .map(|(a, b, _)| std::str::from_utf8(&sca_clean[a..b]).unwrap())
        .collect();
    assert_eq!(sca_fields, ["序 号", "点号", "数 值", "波 长", "峰谷类型"]);

    let xls_clean = cleaned[3].changed.as_deref().unwrap();
    let xls_clean_str = std::str::from_utf8(xls_clean).unwrap();
    assert!(!xls_clean_str.contains("样品-001"));
    assert!(xls_clean_str.contains("\tXXXXXXXXXX\t0.812\t"));
    let xls_spans = written::texts("uv", "run.xls", xls_clean).unwrap();
    let xls_fields: Vec<&str> = xls_spans
        .iter()
        .map(|&(a, b, _)| std::str::from_utf8(&xls_clean[a..b]).unwrap())
        .collect();
    assert_eq!(
        xls_fields,
        ["序 号", "样品编号", "数 值", "波 长", "类 型", "时    间"]
    );

    let eng_map = [
        ("序 号", "No."),
        ("样品编号", "Sample ID"),
        ("数 值", "Value"),
        ("波 长", "Wavelength"),
        ("类 型", "Type"),
        ("时    间", "Time"),
    ];
    let mut xls_translated_bytes = Vec::new();
    let mut xls_translated_meta = Vec::new();
    let mut prev = 0;
    for (&(a, b, _), &(_, en)) in xls_spans.iter().zip(&eng_map) {
        xls_translated_bytes.extend_from_slice(&xls_clean[prev..a]);
        xls_translated_bytes.extend_from_slice(en.as_bytes());
        xls_translated_meta.push(Translated {
            at: a,
            was: &xls_clean[a..b],
            english: en.as_bytes(),
        });
        prev = b;
    }
    xls_translated_bytes.extend_from_slice(&xls_clean[prev..]);
    assert!(xls_translated_bytes.is_ascii());

    let shipped = vec![
        Shipped {
            lab_path: "run.spe",
            lab: &spe_bytes,
            path: "run.spe",
            input: &spe_bytes,
            copy: cleaned[0].changed.as_deref(),
            translated: Vec::new(),
        },
        Shipped {
            lab_path: "run.all",
            lab: &all_bytes,
            path: "run.all",
            input: &all_bytes,
            copy: cleaned[1].changed.as_deref(),
            translated: Vec::new(),
        },
        Shipped {
            lab_path: "run.xls",
            lab: &xls_gbk,
            path: "run.xls",
            input: &xls_gbk,
            copy: Some(&xls_translated_bytes),
            translated: xls_translated_meta,
        },
        Shipped {
            lab_path: "run.txt",
            lab: &txt_bytes,
            path: "run.txt",
            input: &txt_bytes,
            copy: cleaned[4].changed.as_deref(),
            translated: Vec::new(),
        },
    ];
    assert!(written::measure::changed(&shipped).unwrap().is_empty());

    let probe = b"PROBENAM";
    let empty_cleaner = build_cleaner(&[]);
    for (name, bytes) in [
        ("run.all", &all_bytes),
        ("run.sca", &sca_gbk),
        ("run.xls", &xls_gbk),
        ("run.txt", &txt_bytes),
    ] {
        for pos in 0..=bytes.len() - probe.len() {
            let mut mutated = bytes.clone();
            mutated[pos..pos + probe.len()].copy_from_slice(probe);
            if let Ok(res) = empty_cleaner.files(&[
                ("run.spe", spe_bytes.as_slice()),
                (name, mutated.as_slice()),
            ]) {
                let out = res[1].changed.as_deref().unwrap_or(mutated.as_slice());
                assert!(
                    !contains_bytes(out, probe),
                    "name probe survived unmasked at {name} offset {pos}"
                );
            }
        }
    }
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
    let cleaner = build_cleaner(&[b"alice"]);
    let err = match cleaner.files(&[
        ("run.spe", valid_spe.as_slice()),
        ("run.sca", bad_sca.as_slice()),
    ]) {
        Ok(_) => panic!("malformed .sca must be refused"),
        Err(e) => e,
    };
    assert_eq!(err.to_string(), "its reader cannot read it");
}

#[test]
fn uv_readers_type_every_string_they_keep() {
    let spe = build_rich_uv_spe();
    let sca = "  序 号\t点号\t  数 值 \t  波 长\t峰谷类型\t\r\n1\t10\t0.812\t254.0\tApex\t\r\n";
    let xls = "  序 号\t  样品编号\t  数 值 \t  波 长\t  类 型\t  时    间\t\r\n1\t样品-001\t0.812\t254.0\tA\t10:00:00:000\t\r\n";
    let txt = b"SPECTRUM,A\r\n4,      SAMPLE-001\r\n200,400,50,1,#2025-01-01 10:00:00#\r\n0.1,0.2\r\n0.3,0.4\r\n";
    let fmt = written::format_named("uv").unwrap();
    for (path, data) in [
        ("run.spe", spe.as_slice()),
        ("run.sca", sca.as_bytes()),
        ("run.xls", xls.as_bytes()),
        ("run.txt", txt.as_slice()),
    ] {
        assert!(fmt.classify(path).is_some(), "{path}");
        let kept = written::kept("uv", path, data).unwrap();
        assert!(!kept.is_empty(), "{path}");
        assert!(kept.iter().all(|k| k.kind != written::Kind::Text), "{path}");
    }
    let kept = written::kept("uv", "run.spe", &spe).unwrap();
    for (start, end) in [(16 * 21 + 1, 16 * 21 + 6), (9 * 21 + 1, 9 * 21 + 9)] {
        let k = kept.iter().find(|k| k.pieces == [(start, end)]).unwrap();
        assert_eq!(k.kind, written::Kind::Masked, "{}", k.field);
    }
    let kept = written::kept("uv", "run.xls", xls.as_bytes()).unwrap();
    let sample = xls.find("样品-001").unwrap();
    let k = kept
        .iter()
        .find(|k| k.pieces == [(sample, sample + "样品-001".len())])
        .unwrap();
    assert_eq!(k.kind, written::Kind::Masked);
}
