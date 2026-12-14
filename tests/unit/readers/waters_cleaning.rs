#![allow(clippy::unwrap_used, clippy::expect_used)]

use sequency_instruments::written::{self, Content, measure};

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

fn clean_and_verify(bundle: &[(&str, &[u8])]) -> Vec<Vec<u8>> {
    let cleaned = written::clean(bundle).unwrap();
    let shipped: Vec<_> = bundle
        .iter()
        .enumerate()
        .map(|(idx, &(p, orig))| {
            let copy = cleaned
                .iter()
                .find(|c| c.index == idx)
                .and_then(|c| c.changed.as_deref());
            measure::Shipped {
                lab: orig,
                path: p,
                copy,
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
            let values = written::read(written::Format::Waters, p, &bytes).unwrap();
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
    let out = clean_and_verify(&[("run.raw/_HEADER.TXT", &raw)]);
    let want = String::from_utf8(raw)
        .unwrap()
        .replacen("User Name: analyst_alice", "User Name: XXXXXXXXXXXXX", 1)
        .replacen("Submitter: chemist-a", "Submitter: XXXXXXXXX", 1);
    assert_eq!(String::from_utf8(out[0].clone()).unwrap(), want);
}

#[test]
fn header_txt_refuses_only_lines_it_cannot_split() {
    let cases: &[(&str, &[u8])] = &[
        ("empty", b""),
        ("whitespace only", b"   \r\n\t\r\n"),
        ("bare line", b"$$ Version: 01.00\r\ngarbage\r\n"),
        ("bare CR", b"$$ Version: 01.00\r"),
        ("invalid utf8", b"$$ User Name: \xff\xfe\r\n"),
    ];
    for &(label, bytes) in cases {
        assert!(
            written::read(written::Format::Waters, "run.raw/_HEADER.TXT", bytes).is_err(),
            "expected read refusal for {label}"
        );
        assert!(
            written::clean(&[("run.raw/_HEADER.TXT", bytes)]).is_err(),
            "expected cleaner refusal for {label}"
        );
    }
}

#[test]
fn header_txt_reads_unknown_keys_and_values_and_masks_its_person_fields() {
    let raw = "$$ Version: 02.00\r\n$$ Instrument: Unknown Box\r\n$$ Operator Note: hi\0\r\n\
               $$ 合成:  \r\n$$ Solvent Delay: fast\r\n$$ Cal Function 01x: 1,2\r\n\
               $$ User Name: someone\r\n"
        .as_bytes();
    let values = written::read(written::Format::Waters, "run.raw/_HEADER.TXT", raw).unwrap();
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].value, b"someone");
    let out = clean_and_verify(&[("run.raw/_HEADER.TXT", raw)]);
    let text = std::str::from_utf8(&out[0]).unwrap();
    assert!(text.contains("$$ User Name: XXXXXXX\r\n"));
    assert!(text.contains("$$ Operator Note: hi\0\r\n"));
}

#[test]
fn the_extern_inf_is_read_as_gbk_and_the_other_files_ship_unread() {
    let format = written::Format::Waters;
    assert_eq!(format.content("a.raw/_history.inf"), Some(Content::Binary));
    assert_eq!(format.content("a.raw/_header.txt"), Some(Content::Text));
    let hdr = b"$$ Version: 01.00\r\n$$ Instrument: ZQ\r\n";

    let gbk = b"Parameters for D:\\x\\a.EXP\r\n \r\nPrescan Statistics:\r\nBunch Zero Level\t\t0.1959\r\n \r\nInstrument Parameters - Function 1:\r\nParameter File - D:\\x\\a.IPR\r\nPolarity\tES+\r\nCalibration\tDynamic 1\r\nSource Temperature (\xa1\xe3C)\t120\t120\r\nCone Gas Flow (L/Hr)\tOFF\r\n";
    assert!(
        written::read(written::Format::Waters, "run.raw/_extern.inf", gbk)
            .unwrap()
            .is_empty()
    );
    let out = clean_and_verify(&[
        ("run.raw/_HEADER.TXT", &hdr[..]),
        ("run.raw/_extern.inf", gbk),
    ]);
    assert_eq!(out[1], gbk);

    for unread in [
        b"Instrument Parameters\r\nPolarity\tES+\r\n".as_slice(),
        b"Instrument Parameters - Function 1:\r\nCone Voltage\t20\t30\t40\r\n".as_slice(),
        b"Instrument Parameters - Function 1:\r\nSource Temperature (\xc2\xb0C)\t120\r\n"
            .as_slice(),
        b"a note\r\nInstrument Parameters - Function 1:\r\nCalibration\tSomething\r\n".as_slice(),
    ] {
        let out = clean_and_verify(&[
            ("run.raw/_HEADER.TXT", &hdr[..]),
            ("run.raw/_extern.inf", unread),
        ]);
        assert_eq!(out[1], unread);
    }

    for bad in [
        b"Instrument Parameters - Function 1:\r\nPolarity\tUnknown\r\n".as_slice(),
        b"Instrument Parameters - Function one:\r\nPolarity\tES+\r\n".as_slice(),
    ] {
        assert!(written::read(written::Format::Waters, "run.raw/_extern.inf", bad).is_err());
        assert!(
            written::clean(&[
                ("run.raw/_HEADER.TXT", &hdr[..]),
                ("run.raw/_extern.inf", bad)
            ])
            .is_err()
        );
    }

    let cp1252_micro = b"Pre-column Volume (\xb5l)\t0.00\r\nUser Name: someone\r\n".as_slice();
    let mut history = vec![0u8; 2052 + 2 * 123];
    history[0..2].copy_from_slice(&512u16.to_le_bytes());
    history[2060..2079].copy_from_slice(b"D:\\data\\_HISTORY.IN");
    for (path, raw) in [
        ("run.raw/_inlet.inf", cp1252_micro),
        ("run.raw/_HISTORY.INF", &history[..]),
    ] {
        assert!(
            written::read(written::Format::Waters, path, raw)
                .unwrap()
                .is_empty(),
            "{path}"
        );
        let out = clean_and_verify(&[("run.raw/_HEADER.TXT", &hdr[..]), (path, raw)]);
        assert_eq!(out[1], raw, "{path} ships as written");
    }
}
