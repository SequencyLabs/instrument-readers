#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;

use sequency_instruments::written::{
    self, BINARY, Cleaner, Error as WrittenError, TEXT, Words, measure,
};

const HISTORY_HEADER_LEN: usize = 2052;
const HISTORY_RECORD_LEN: usize = 123;
const HISTORY_SLACK_START: usize = HISTORY_HEADER_LEN;
const HISTORY_SLACK_END: usize = HISTORY_HEADER_LEN + HISTORY_RECORD_LEN;

fn build_full_header(sample: &str, user: &str, method_dir: &str) -> Vec<u8> {
    format!(
        "$$ Version: 01.00\r\n\
         $$ Acquired Name: {sample}\r\n\
         $$ Acquired Date: 16-Apr-2025\r\n\
         $$ Acquired Time: 11:10:56\r\n\
         $$ Job Code: JOB-001\r\n\
         $$ Task Code: TASK-2\r\n\
         $$ User Name: {user}\r\n\
         $$ Instrument: SQ Detector 2\r\n\
         $$ Conditions: ambient\r\n\
         $$ Laboratory Name: Synthetic Lab\r\n\
         $$ Sample Description: 合成样品 note\r\n\
         $$ Solvent Delay: 0.0000\r\n\
         $$ Submitter: chemist-a\r\n\
         $$ SampleID: SID-9\r\n\
         $$ Bottle Number: 39\r\n\
         $$ Plate Desc: Plate-1\r\n\
         $$ Cal MS1 Static: 3.801357684374833e-1,9.998779127692007e-1,T0\r\n\
         $$ Cal MS2 Static: 0.000000000000000e0,1.000000000000000e0,T0\r\n\
         $$ Associated Datafile: {method_dir}\\assoc.raw\r\n\
         $$ Cal MS1 Static Params: 130,1974,0.00,5.00,25.0,14.7,0.5,Naics2,STAT\r\n\
         $$ Cal MS1 Dynamic Params: 100,2000,8.0000,0.10,25.0,14.7,0.5,NaFormatePosES,SCN\r\n\
         $$ Cal MS1 Fast Params: 100,2000,1.0000,0.10,25.0,14.7,0.5,Naics2,FAST\r\n\
         $$ Cal MS2 Static Params: 0,0,0.00,0.00,0.0,0.0,0.0,,\r\n\
         $$ Cal MS2 Dynamic Params: 0,0,0.0000,0.00,0.0,0.0,0.0,,\r\n\
         $$ Cal MS2 Fast Params: 0,0,0.0000,0.00,0.0,0.0,0.0,,\r\n\
         $$ Cal Time: 18:31\r\n\
         $$ Cal Date: 11/15/24\r\n\
         $$ Analog Channel 1 Offset: 0.000\r\n\
         $$ Analog Channel 2 Offset: 0.000\r\n\
         $$ Analog Channel 3 Offset: 0.000\r\n\
         $$ Analog Channel 4 Offset: 0.000\r\n\
         $$ Mux Stream: 0\r\n\
         $$ Cal Temperature: 0.0000000\r\n\
         $$ Inlet Method: {method_dir}\\inlet.inlet\r\n\
         $$ Inlet Prerun Method: \r\n\
         $$ Inlet Postrun Method: \r\n\
         $$ Inlet Switch Method: \r\n\
         $$ HPLC Method: \r\n\
         $$ MS Method: {method_dir}\\ms.exp\r\n\
         $$ Tune Method: {method_dir}\\tune.ipr\r\n\
         $$ FractionLynx Method: \r\n\
         $$ Spare1: \r\n\
         $$ Spare2: \r\n\
         $$ Spare3: \r\n\
         $$ Spare4: \r\n\
         $$ Spare5: extra-note\r\n\
         $$ Reinjections: 0\r\n\
         $$ PIC MRM Function:  \r\n\
         $$ PIC Scan Function: 0,0\r\n\
         $$ ScanWave Func List: \r\n\
         $$ Calibration File: {method_dir}\\cal.cal\r\n\
         $$ Cal Function 1: 3.134199723796110e-1,9.988401521584496e-1,T0\r\n\
         $$ Cal Function 2: 3.134199723796110e-1,9.988401521584496e-1,T0\r\n\
         $$ Cal StdDev Function 1: 1.932246407306977e-2\r\n\
         $$ Cal StdDev Function 2: -1.#IND00000000000e0\r\n\
         $$ Cal CoVar 1: 0.000000000000000e0,0.000000000000000e0\r\n\
         $$ Cal CoVar 2: 0.000000000000000e0,0.000000000000000e0\r\n"
    )
    .into_bytes()
}

fn build_extern_gbk(method_dir: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(format!("Parameters for {method_dir}\\LCMS-MS-4min.EXP\r\n").as_bytes());
    out.extend_from_slice(b" \r\n \r\nPrescan Statistics:\r\n");
    out.extend_from_slice(b"Initial Average Intensity\t0.8687\r\n");
    out.extend_from_slice(b"Initial Average Std Dev\t\t2.6084\r\n");
    out.extend_from_slice(b"Bunch Zero Level\t\t0.1959\r\n");
    out.extend_from_slice(b"Bunch Std Dev\t\t\t0.0692\r\n");
    out.extend_from_slice(b"Bunch Threshold\t\t\t0.5533\r\n");
    out.extend_from_slice(b"Spike Removal Std Dev\t\t1.1591\r\n");
    out.extend_from_slice(b" \r\nInstrument Parameters - Function 1:\r\n");
    out.extend_from_slice(format!("Parameter File - {method_dir}\\20241115.IPR\r\n").as_bytes());
    out.extend_from_slice(b"Polarity\tES+\r\n");
    out.extend_from_slice(b"Calibration\tDynamic 1\r\n");
    out.extend_from_slice(b"Capillary (kV)\t3.40\t3.40\r\n");
    out.extend_from_slice(b"Cone (V)\t32.00\t-62.64\r\n");
    out.extend_from_slice(b"Extractor (V)\t3.00\t-3.05\r\n");
    out.extend_from_slice(b"RF Lens (V)\t0.1\t-0.1\r\n");
    out.extend_from_slice(b"Source Temperature (\xa1\xe3C)\t120\t120\r\n");
    out.extend_from_slice(b"Desolvation Temperature (\xa1\xe3C)\t350\t348\r\n");
    out.extend_from_slice(b"Cone Gas Flow (L/Hr)\tOFF\r\n");
    out.extend_from_slice(b"Desolvation Gas Flow (L/Hr)\t700\t584\r\n");
    out.extend_from_slice(b"LM 1 Resolution\t25.0\r\n");
    out.extend_from_slice(b"HM 1 Resolution\t14.7\r\n");
    out.extend_from_slice(b"Ion Energy 1\t0.5\r\n");
    out.extend_from_slice(b"Multiplier (V)\t650\t-661\r\n \r\n");
    out
}

fn build_inlet_cp1252(method_path: &str, degasser: &str, with_postrun: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\r\nACE Experimental Record\r\n\r\n\r\n");
    out.extend_from_slice(format!("Inlet Method File: {method_path}\r\n\r\n").as_bytes());
    out.extend_from_slice(
        b"---------------------   Run method parameters   ----------------\r\n\r\n",
    );
    out.extend_from_slice(b"-- PUMP --\r\n\r\n");
    out.extend_from_slice(b"Waters Alliance 2695 HPLC Pump Initial Conditions\r\n\r\nSolvents\r\n");
    out.extend_from_slice(format!("Degasser\t{degasser}Stroke Volume\t130.0 ").as_bytes());
    out.push(0xb5);
    out.extend_from_slice(
        b"lFinal Flow Settings not being held at End of Run\t A%\t\t\t\t\t\t50.0 Solvent A\r\n",
    );
    out.extend_from_slice(b"B%\t\t\t\t\t\t50.0 Solvent B\r\n");
    out.extend_from_slice(b"C%\t\t\t\t\t\t0.0 Solvent C\r\n");
    out.extend_from_slice(b"D%\t\t\t\t\t\t0.0 Solvent D\r\n");
    out.extend_from_slice(b"Flow (ml/min)\t\t\t\t\t0.400\r\n");
    out.extend_from_slice(b"Flow Ramp\t\t\t\t\t2.00\r\n");
    out.extend_from_slice(b"Stop Time (mins)\t\t\t\t8.0\r\n");
    out.extend_from_slice(b"Column Temperature (\xb0C)\t\t\t\t35.0\r\n");
    out.extend_from_slice(b"Column Temperature Limit (\xb0C)\t\t\t20.0\r\n");
    out.extend_from_slice(b"Min Pressure (Bar)\t\t\t\t0.0\r\n");
    out.extend_from_slice(b"Max Pressure (Bar)\t\t\t\t300.0\r\n");
    out.extend_from_slice(b"Pre-column Volume (\xb5l)\t\t\t\t0.00\r\n");
    out.extend_from_slice(
        b"Column Position\t\tColumn 1Pre-column Volume (\xb5l)\t\t\t\t0.00\r\n\r\n",
    );
    out.extend_from_slice(b"Waters Alliance 2695 HPLC Pump Gradient Timetable\r\n\r\n");
    out.extend_from_slice(b"The gradient Timetable contains 2 entries which are :\r\n\r\n");
    out.extend_from_slice(b"\t\tTime\t   A%\t   B%\t   C%\t   D%\tFlow\tCurve\r\n");
    out.extend_from_slice(b"0.00\t50.0\t50.0\t0.0\t0.0\t0.400\t  1\r\n");
    out.extend_from_slice(b"8.00\t50.0\t50.0\t0.0\t0.0\t0.400\t  6\r\n\r\n");
    out.extend_from_slice(b"Waters Alliance 2695 HPLC Pump External Event Timetable\r\n\r\n");
    out.extend_from_slice(
        b"No Entries in the Pump External Event Timetable.-- END PUMP --\r\n\r\n",
    );
    out.extend_from_slice(b"-- DETECTOR -- \r\n\r\nWaters 2487 UV\r\n\r\n");
    out.extend_from_slice(b"Channel 1,  Wavelength=254 nm,  SampleRate=1 points per second\r\n");
    out.extend_from_slice(
        b"Channel 2,  Wavelength=210 nm,  SampleRate=1 points per second\r\n\r\n\r\n",
    );
    out.extend_from_slice(b"-- END DETECTOR -- \r\n\r\n-- AUTOSAMPLER --\r\n\r\n");
    out.extend_from_slice(b"Waters Alliance 2695 Autosampler Initial Conditions\r\n\r\n");
    out.extend_from_slice(b"Needle Depth (mm)\t\t\t\t0.00\r\n");
    out.extend_from_slice(b"Sample Temperature (\xb0C)\t\t\t\t20.0\r\n");
    out.extend_from_slice(b"Sample Temperature Limit (\xb0C)\t\t\t20.0\r\n\r\n");
    out.extend_from_slice(b"Purge Loop Volumes\t\t\t\t0.00\r\n\r\n\r\n");
    out.extend_from_slice(b"Sample Run Injection Parameter\r\n\r\n");
    out.extend_from_slice(b"Injection Volume (ul)   -   50.00\r\n");
    out.extend_from_slice(b"-- END AUTOSAMPLER --\r\n\r\n");
    out.extend_from_slice(
        b"----------------------------  oOo  -----------------------------\r\n\r\n\r\n",
    );
    if with_postrun {
        out.extend_from_slice(
            b"End of experimental record.------------------- Generic Instrument Postrun Report  ---------------\r\n\r\n\r\n\r\n----------------------------  oOo  -----------------------------\r\n\r\n",
        );
    } else {
        out.extend_from_slice(b"End of experimental record.");
    }
    out
}

fn build_history(record_count: u16, slack_payload: &[u8], with_populated_record: bool) -> Vec<u8> {
    let total_len = HISTORY_HEADER_LEN + (usize::from(record_count) + 1) * HISTORY_RECORD_LEN;
    let mut buf = vec![0u8; total_len];
    buf[0..2].copy_from_slice(&512u16.to_le_bytes());
    buf[2..4].copy_from_slice(&record_count.to_le_bytes());

    buf[HISTORY_SLACK_START..HISTORY_SLACK_START + 4]
        .copy_from_slice(&0x0fbb_f518u32.to_le_bytes());
    buf[HISTORY_SLACK_START + 4..HISTORY_SLACK_START + 8]
        .copy_from_slice(&0x1044_3c28u32.to_le_bytes());
    let copy_len = slack_payload.len().min(HISTORY_RECORD_LEN - 20);
    buf[HISTORY_SLACK_START + 20..HISTORY_SLACK_START + 20 + copy_len]
        .copy_from_slice(&slack_payload[..copy_len]);

    if with_populated_record {
        buf[6..8].copy_from_slice(&1u16.to_le_bytes());
        buf[1030..1032].copy_from_slice(&1u16.to_le_bytes());
        let rec = &mut buf[HISTORY_SLACK_END..HISTORY_SLACK_END + HISTORY_RECORD_LEN];
        rec[0..2].copy_from_slice(&1u16.to_le_bytes());
        rec[10..12].copy_from_slice(&2u16.to_le_bytes());
        rec[12..14].copy_from_slice(&13u16.to_le_bytes());
        rec[20..22].copy_from_slice(&21u16.to_le_bytes());
        rec[55..59].copy_from_slice(&1_714_363_070u32.to_le_bytes());
        rec[59..61].copy_from_slice(&26u16.to_le_bytes());
        rec[63..65].copy_from_slice(&23u16.to_le_bytes());
        rec[87..89].copy_from_slice(&8u16.to_le_bytes());
        rec[99..101].copy_from_slice(&1u16.to_le_bytes());
        rec[101..103].copy_from_slice(&1u16.to_le_bytes());
        rec[109..111].copy_from_slice(&1u16.to_le_bytes());
        rec[117..121].copy_from_slice(&1.0_f32.to_le_bytes());
    }
    buf
}

fn cleaner_with_words(words: &[&str]) -> Cleaner {
    let utf8_pats: Vec<_> = words
        .iter()
        .map(|w| (w.as_bytes().to_vec(), w.is_ascii()))
        .collect();
    let utf16_pats: Vec<_> = words
        .iter()
        .map(|w| {
            let bytes: Vec<u8> = w.encode_utf16().flat_map(u16::to_le_bytes).collect();
            (bytes, w.is_ascii())
        })
        .collect();
    let mut map = HashMap::new();
    map.insert("utf-8", Words::new(utf8_pats));
    map.insert("utf-16-le", Words::new(utf16_pats));
    Cleaner(map)
}

fn clean_and_verify(cleaner: &Cleaner, bundle: &[(&str, &[u8])]) -> Vec<Vec<u8>> {
    let cleaned = cleaner.files(bundle).unwrap();
    let shipped: Vec<_> = bundle
        .iter()
        .enumerate()
        .map(|(idx, &(p, orig))| {
            let copy = cleaned
                .iter()
                .find(|c| c.index == idx)
                .and_then(|c| c.changed.as_deref());
            measure::Shipped {
                lab_path: p,
                lab: orig,
                path: p,
                input: orig,
                copy,
                translated: Vec::new(),
            }
        })
        .collect();
    assert!(measure::changed(&shipped).unwrap().is_empty());

    let out: Vec<Vec<u8>> = bundle
        .iter()
        .enumerate()
        .map(|(idx, &(p, orig))| {
            let bytes = cleaned
                .iter()
                .find(|c| c.index == idx)
                .and_then(|c| c.changed.clone())
                .unwrap_or_else(|| orig.to_vec());
            let values = written::read("waters", p, &bytes).unwrap();
            assert!(
                values
                    .iter()
                    .all(|v| v.value.iter().all(|c| b"X\0 ".contains(c))),
                "unmasked value remained in {p}"
            );
            bytes
        })
        .collect();
    out
}

#[test]
fn header_txt_cleans_by_role_preserves_measurements_and_round_trips() {
    let raw = build_full_header(
        "20250416-SYN-01",
        "analyst_alice",
        "D:\\data\\alice.PRO\\ACQUDB",
    );
    let values = written::read("waters", "run.raw/_HEADER.TXT", &raw).unwrap();
    assert_eq!(values.iter().filter(|v| v.personal).count(), 2);

    let cleaner = cleaner_with_words(&["analyst_alice", "chemist-a", "alice"]);
    let out = clean_and_verify(&cleaner, &[("run.raw/_HEADER.TXT", &raw)]);
    let text = std::str::from_utf8(&out[0]).unwrap();
    assert_eq!(out[0].len(), raw.len());
    assert!(text.contains("$$ Version: 01.00\r\n"));
    assert!(text.contains("$$ Instrument: SQ Detector 2\r\n"));
    assert!(text.contains("$$ Acquired Date: 16-Apr-2025\r\n"));
    assert!(text.contains("$$ Acquired Time: 11:10:56\r\n"));
    assert!(text.contains("$$ Cal StdDev Function 2: -1.#IND00000000000e0\r\n"));
    for secret in [
        "20250416-SYN-01",
        "analyst_alice",
        "JOB-001",
        "TASK-2",
        "Synthetic Lab",
        "合成样品",
        "chemist-a",
        "SID-9",
        "Plate-1",
        "extra-note",
        "alice.PRO",
        "cal.cal",
    ] {
        assert!(!text.contains(secret), "leaked {secret:?} in masked header");
    }
}

#[test]
fn header_txt_refuses_unknown_keys_versions_instruments_and_malformed_lines() {
    let cleaner = cleaner_with_words(&[]);
    let cases: &[(&str, &[u8])] = &[
        ("empty", b""),
        ("whitespace only", b"   \r\n\t\r\n"),
        ("unknown version", b"$$ Version: 02.00\r\n"),
        (
            "unknown key",
            b"$$ Version: 01.00\r\n$$ Operator Note: hi\r\n",
        ),
        (
            "unknown key, empty value",
            b"$$ Version: 01.00\r\n$$ Operator Note:\r\n",
        ),
        (
            "unknown Chinese key, blank value",
            "$$ Version: 01.00\r\n$$ 合成:  \r\n".as_bytes(),
        ),
        ("unknown instrument", b"$$ Instrument: Unknown Box\r\n"),
        ("invalid date", b"$$ Acquired Date: 2025/04/16\r\n"),
        ("invalid number", b"$$ Solvent Delay: fast\r\n"),
        (
            "unknown cal ref",
            b"$$ Cal MS1 Static Params: 1,2,3,4,5,6,7,CustomRef,STAT\r\n",
        ),
        ("bare line", b"$$ Version: 01.00\r\ngarbage\r\n"),
        ("bare CR", b"$$ Version: 01.00\r"),
        ("nul byte", b"$$ Version: 01.00\0\r\n"),
        ("invalid utf8", b"$$ User Name: \xff\xfe\r\n"),
    ];
    for &(label, bytes) in cases {
        assert!(
            written::read("waters", "run.raw/_HEADER.TXT", bytes).is_err(),
            "expected read refusal for {label}"
        );
        assert!(
            cleaner.files(&[("run.raw/_HEADER.TXT", bytes)]).is_err(),
            "expected cleaner refusal for {label}"
        );
    }
}

#[test]
fn extern_inf_cleans_gbk_via_cleaner_and_refuses_unknown_keys_or_raw_non_utf8() {
    let raw = build_extern_gbk("D:\\data\\chemist.PRO\\ACQUDB");
    assert!(written::read("waters", "run.raw/_extern.inf", &raw).is_err());

    let hdr = b"$$ Version: 01.00\r\n$$ Instrument: ZQ\r\n";
    let cleaner = cleaner_with_words(&["chemist", "Polarity", "Dynamic"]);
    let out = clean_and_verify(
        &cleaner,
        &[
            ("run.raw/_HEADER.TXT", &hdr[..]),
            ("run.raw/_extern.inf", &raw[..]),
        ],
    );
    let ext_text = std::str::from_utf8(&out[1]).unwrap();
    assert!(ext_text.contains("Source Temperature (°C)\t120\t120"));
    assert!(ext_text.contains("Polarity\tES+\r\n"));
    assert!(ext_text.contains("Cone Gas Flow (L/Hr)\tOFF\r\n"));
    assert!(!ext_text.contains("chemist"));

    for bad in [
        b"Unknown Key\t123\r\n".as_slice(),
        b"Polarity\tCUSTOM+\r\n".as_slice(),
        b"Capillary (kV)\tabc\r\n".as_slice(),
        b"Source Temperature (\xa1\xe3C)\t120\xff\r\n".as_slice(),
    ] {
        assert!(
            cleaner
                .files(&[
                    ("run.raw/_HEADER.TXT", &hdr[..]),
                    ("run.raw/_extern.inf", bad),
                ])
                .is_err()
        );
    }
}

#[test]
fn inlet_inf_cleans_cp1252_via_cleaner_and_refuses_unknown_lines_or_raw_non_utf8() {
    let hdr = b"$$ Version: 01.00\r\n$$ Instrument: ZQ\r\n";
    let cleaner = cleaner_with_words(&["chemist", "Solvent", "Normal", "Waters"]);
    for (degasser, postrun) in [("Normal", true), ("Off", false)] {
        let raw = build_inlet_cp1252("d:\\data\\chemist.pro\\acqudb\\lc50-98", degasser, postrun);
        assert!(written::read("waters", "run.raw/_inlet.inf", &raw).is_err());

        let out = clean_and_verify(
            &cleaner,
            &[
                ("run.raw/_HEADER.TXT", &hdr[..]),
                ("run.raw/_inlet.inf", &raw[..]),
            ],
        );
        let inlet_text = std::str::from_utf8(&out[1]).unwrap();
        assert!(inlet_text.contains("Column Temperature (°C)"));
        assert!(inlet_text.contains("Pre-column Volume (µl)"));
        assert!(inlet_text.contains("Waters 2487 UV"));
        assert!(!inlet_text.contains("chemist"));
        assert!(!inlet_text.contains("lc50-98"));
    }

    for bad in [
        b"Free text typed by chemist\r\n".as_slice(),
        b"Flow (\x81l/min)\t0.4\r\n".as_slice(),
        b"Flow (ml/min)\tfast\r\n".as_slice(),
    ] {
        assert!(
            cleaner
                .files(&[
                    ("run.raw/_HEADER.TXT", &hdr[..]),
                    ("run.raw/_inlet.inf", bad),
                ])
                .is_err()
        );
    }
}

#[test]
fn history_inf_is_binary_masks_heap_slack_and_keeps_bounded_records() {
    let format = written::format_named("waters").unwrap();
    assert_eq!(format.content("a.raw/_history.inf"), Some(BINARY));
    assert_eq!(format.content("a.raw/_header.txt"), Some(TEXT));
    assert!(format.classify("run.raw/_history.inf").is_some());

    let raw = build_history(
        2,
        b"D:\\data\\chemist.PRO\\Data\\RUN-1.RAW\\_HISTORY.INF",
        true,
    );
    let hdr = b"$$ Version: 01.00\r\n$$ Instrument: ZQ\r\n";
    let cleaner = cleaner_with_words(&["chemist"]);
    let out = clean_and_verify(
        &cleaner,
        &[
            ("run.raw/_HEADER.TXT", &hdr[..]),
            ("run.raw/_HISTORY.INF", &raw[..]),
        ],
    );
    let hist_clean = &out[1];
    assert_eq!(hist_clean.len(), raw.len());
    assert_eq!(
        &hist_clean[..HISTORY_SLACK_START],
        &raw[..HISTORY_SLACK_START]
    );
    assert_eq!(&hist_clean[HISTORY_SLACK_END..], &raw[HISTORY_SLACK_END..]);
    assert!(
        hist_clean[HISTORY_SLACK_START..HISTORY_SLACK_END]
            .iter()
            .all(|&b| b == 0 || b == b'X')
    );
    assert!(!hist_clean.windows(7).any(|w| w == b"chemist"));
}

#[test]
fn history_inf_refuses_corrupt_headers_trailing_bytes_and_out_of_range_record_fields() {
    let valid = build_history(1, b"\\SAMPLE.RAW\\_FUNC003.DAT", true);
    let hdr = b"$$ Version: 01.00\r\n$$ Instrument: ZQ\r\n";
    let cleaner = cleaner_with_words(&[]);

    let mut bad_cap = valid.clone();
    bad_cap[0..2].copy_from_slice(&256u16.to_le_bytes());

    let mut zero_cnt = valid.clone();
    zero_cnt[2..4].copy_from_slice(&0u16.to_le_bytes());

    let mut huge_cnt = build_history(65, b"", false);
    huge_cnt[2..4].copy_from_slice(&65u16.to_le_bytes());

    let mut trailing = valid.clone();
    trailing.push(0);

    let truncated = valid[..valid.len() - 1].to_vec();

    let mut bad_table = valid.clone();
    bad_table[10..12].copy_from_slice(&9u16.to_le_bytes());
    bad_table[1034..1036].copy_from_slice(&9u16.to_le_bytes());

    let mut bad_reserved = valid.clone();
    bad_reserved[HISTORY_SLACK_END + 30] = b'A';

    let mut wang_at_10 = valid.clone();
    wang_at_10[HISTORY_SLACK_END + 10..HISTORY_SLACK_END + 14].copy_from_slice(b"Wang");

    let mut bad_rec_type = valid.clone();
    bad_rec_type[HISTORY_SLACK_END..HISTORY_SLACK_END + 2].copy_from_slice(&0u16.to_le_bytes());

    let mut bad_param_20 = valid.clone();
    bad_param_20[HISTORY_SLACK_END + 20..HISTORY_SLACK_END + 22].copy_from_slice(b"Li");

    let mut bad_timestamp = valid.clone();
    bad_timestamp[HISTORY_SLACK_END + 55..HISTORY_SLACK_END + 59]
        .copy_from_slice(&1_000u32.to_le_bytes());

    let mut bad_sub_59 = valid.clone();
    bad_sub_59[HISTORY_SLACK_END + 59..HISTORY_SLACK_END + 61].copy_from_slice(b"Wu");

    let mut bad_flag_99 = valid.clone();
    bad_flag_99[HISTORY_SLACK_END + 99..HISTORY_SLACK_END + 101].copy_from_slice(b"Hi");

    let mut bad_f32_nan = valid.clone();
    bad_f32_nan[HISTORY_SLACK_END + 117..HISTORY_SLACK_END + 121]
        .copy_from_slice(&f32::NAN.to_le_bytes());

    let mut bad_f32_wang = valid.clone();
    bad_f32_wang[HISTORY_SLACK_END + 117..HISTORY_SLACK_END + 121].copy_from_slice(b"Wang");

    let mut bad_f32_range = valid;
    bad_f32_range[HISTORY_SLACK_END + 117..HISTORY_SLACK_END + 121]
        .copy_from_slice(&2.5_f32.to_le_bytes());

    for (label, case) in [
        ("bad capacity", bad_cap),
        ("zero count", zero_cnt),
        ("count > 64", huge_cnt),
        ("trailing byte", trailing),
        ("truncated", truncated),
        ("bad table index", bad_table),
        ("non-zero reserved byte", bad_reserved),
        ("Wang at 10..14", wang_at_10),
        ("zero record type", bad_rec_type),
        ("ASCII at 20..22", bad_param_20),
        ("out-of-range timestamp", bad_timestamp),
        ("ASCII at 59..61", bad_sub_59),
        ("ASCII at 99..101", bad_flag_99),
        ("NaN f32", bad_f32_nan),
        ("Wang at 117..121", bad_f32_wang),
        ("out-of-range f32", bad_f32_range),
    ] {
        assert!(
            written::read("waters", "run.raw/_HISTORY.INF", &case).is_err(),
            "expected read refusal for {label}"
        );
        assert!(
            matches!(
                cleaner.files(&[
                    ("run.raw/_HEADER.TXT", &hdr[..]),
                    ("run.raw/_HISTORY.INF", &case),
                ]),
                Err(WrittenError::Refused(written::UNREADABLE))
            ),
            "expected cleaner UNREADABLE refusal for {label}"
        );
    }
}

#[test]
fn waters_skips_roster_name_scan_because_format_is_byte_complete() {
    let waters = written::format_named("waters").unwrap();
    for name in ["_header.txt", "_extern.inf", "_inlet.inf", "_history.inf"] {
        assert!(
            waters.classify(&format!("run.raw/{name}")).is_some(),
            "{name}"
        );
    }
    assert!(waters.classify("run.raw/_chroms.inf").is_none());

    let hdr = b"$$ Version: 01.00\r\n   \r\n$$ Instrument: ACQUITY QDa\r\n";
    let cleaner = cleaner_with_words(&["ACQUITY", "QDa"]);
    let cleaned = cleaner.files(&[("run.raw/_HEADER.TXT", hdr)]).unwrap();
    assert_eq!(cleaned.len(), 1);
    assert!(cleaned[0].changed.is_none());

    let hdr = b"$$ Version: 01.00\r\n$$ Instrument: SQ Detector 2\r\n";
    let cleaner = cleaner_with_words(&["Detector"]);
    let cleaned = cleaner.files(&[("run.raw/_HEADER.TXT", hdr)]).unwrap();
    assert_eq!(cleaned.len(), 1);
    assert!(cleaned[0].changed.is_none());

    let bad = b"$$ Version: 01.00\r\n$$ Surprise Field: hello\r\n";
    assert!(matches!(
        cleaner.files(&[("run.raw/_HEADER.TXT", bad)]),
        Err(WrittenError::Refused(written::UNREADABLE))
    ));
}
