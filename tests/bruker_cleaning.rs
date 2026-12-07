//! Synthetic integration tests for the byte-complete Bruker TopSpin non-signal reader and
//! by-field masking through the single production `written::Cleaner` and `measure::changed` path.
//! Every fixture is synthetic and holds zero lab bytes.

#![allow(clippy::unwrap_used)]

use sequency_instruments::bruker::{BrukerFileKind, FieldKind, parse_file};
use sequency_instruments::document::contains_han;
use sequency_instruments::written::measure::{Shipped, changed};
use sequency_instruments::written::{self, Cleaner, Words};
use std::collections::HashMap;

const MINIMAL_ACQUS: &[u8] =
    b"##TITLE= Parameter file, TopSpin 4.5.0\n##$TD= 65536\n##$NUC1= <1H>\n##END=\n";

fn clean_and_verify(path: &str, data: &[u8], expected_kind: BrukerFileKind) -> Vec<u8> {
    let before = parse_file(path, data).unwrap_or_else(|e| panic!("parse failed for {path}: {e}"));
    assert_eq!(before.kind, expected_kind, "unexpected kind for {path}");

    let mut words = HashMap::new();
    words.insert(
        "utf-8",
        Words::new(vec![(b"zhangsan".to_vec(), true), (b"lisi".to_vec(), true)]),
    );
    words.insert("utf-16-le", Words::new(vec![]));
    let cleaner = Cleaner(words);

    let files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") || path == "acqus" {
        vec![(path, data)]
    } else {
        vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, data)]
    };

    let cleaned = cleaner
        .files(&files)
        .unwrap_or_else(|e| panic!("Cleaner failed for {path}: {e}"));
    let target_idx = files.len() - 1;
    let entry = cleaned
        .iter()
        .find(|c| c.index == target_idx)
        .unwrap_or_else(|| panic!("missing cleaned entry for {path}"));
    let out = entry.changed.as_deref().unwrap_or(data).to_vec();

    assert_eq!(out.len(), data.len(), "length changed for {path}");
    let after = parse_file(path, &out)
        .unwrap_or_else(|e| panic!("re-parse after Cleaner failed for {path}: {e}"));
    assert_eq!(
        after.kind, expected_kind,
        "kind changed after cleaning {path}"
    );

    if let Ok(text) = std::str::from_utf8(&out) {
        assert!(!contains_han(text), "Han leaked after Cleaner for {path}");
    }
    for span in &after.spans {
        if let FieldKind::String(_, role) = span.kind
            && !role.is_masked()
        {
            assert_eq!(
                &out[span.start..span.end],
                &data[span.start..span.end],
                "kept span {}..{} changed for {path}",
                span.start,
                span.end
            );
        }
    }

    let shipped: Vec<Shipped<'_>> = files
        .iter()
        .enumerate()
        .map(|(i, &(p, raw))| {
            let copy = cleaned
                .iter()
                .find(|c| c.index == i)
                .and_then(|c| c.changed.as_deref());
            Shipped {
                lab_path: p,
                lab: raw,
                path: p,
                input: raw,
                copy,
                translated: Vec::new(),
            }
        })
        .collect();
    let diffs =
        changed(&shipped).unwrap_or_else(|e| panic!("measure::changed failed for {path}: {e}"));
    assert!(diffs.is_empty(), "measures changed for {path}: {diffs:?}");

    let recleaned = cleaner
        .files(&if files.len() == 1 {
            vec![(path, out.as_slice())]
        } else {
            vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, out.as_slice())]
        })
        .unwrap_or_else(|e| panic!("second Cleaner pass failed for {path}: {e}"));
    let second_entry = recleaned.iter().find(|c| c.index == target_idx).unwrap();
    assert!(
        second_entry.changed.is_none(),
        "Cleaner not idempotent for {path}"
    );
    out
}

#[test]
fn jcamp_parameter_file_cleans_through_cleaner_and_preserves_vendor_and_measures() {
    let acqus = b"##TITLE= Parameter file, TopSpin 4.5.0\r\n\
##JCAMPDX= 5.0\r\n\
##DATATYPE= Parameter Values\r\n\
##NPOINTS= 3\t$$ modification sequence number\r\n\
##ORIGIN= Bruker BioSpin GmbH & Co. KG\r\n\
##OWNER= zhangsan\r\n\
$$ 2026-01-15 10:20:30.123 +0800  zhangsan@NMR-HOST\r\n\
$$ D:/nmr_data/zhangsan/SAMPLE-001/1/acqus\r\n\
$$ process C:\\Bruker\\TopSpin4.5.0\\prog\\mod\\edparproc.exe\r\n\
##$INSTRUM= <Avance NEO 600>\r\n\
##$SOLVENT= <DMSO>\r\n\
##$PULPROG= <zg30>\r\n\
##$TD= 65536\r\n\
##$SFO1= 600.133706\r\n\
##$USERA1= <lisi>\r\n\
##$TI= <line one \xe6\xa0\xb7\xe5\x93\x81\r\n\
line two zhangsan>\r\n\
##$NAME1= <SAMPLE-001>\r\n\
##$DATPATH1= <D:/nmr_data/zhangsan>\r\n\
##$SPNAM= (0..2)\r\n\
<Squa100.1000> <custom_lab_shape> <>\r\n\
##$SUBNAM= (0..1)\r\n\
<\"\"> <sub_sample_01>\r\n\
##$SHL_CALCBW= (0..2)\r\n\
yes no yes\r\n\
##$D= (0..3)\r\n\
0 1.5 0.002 1e-05\r\n\
##$TI=\r\n\
##$USERA2= <>\r\n\
##END=\r\n";

    let clean = clean_and_verify("E-1/1/acqus", acqus, BrukerFileKind::Jcamp);
    let clean_str = std::str::from_utf8(&clean).unwrap();

    assert!(clean_str.contains("Avance NEO 600"));
    assert!(clean_str.contains("DMSO"));
    assert!(clean_str.contains("zg30"));
    assert!(clean_str.contains("65536"));
    assert!(clean_str.contains("600.133706"));
    assert!(clean_str.contains("Squa100.1000"));
    assert!(!clean_str.contains("C:\\Bruker\\TopSpin4.5.0\\prog\\mod\\edparproc.exe"));
    assert!(clean_str.contains("yes no yes"));
    for secret in [
        "zhangsan",
        "NMR-HOST",
        "lisi",
        "SAMPLE-001",
        "custom_lab_shape",
        "sub_sample_01",
    ] {
        assert!(!clean_str.contains(secret), "leaked {secret}");
    }
}

#[test]
fn jcamp_xypoints_and_audit_trail_including_embedded_title_comments_clean_through_cleaner() {
    let shape = b"##TITLE= /opt/topspin/exp/stan/nmr/lists/wave/Squa100.1000\n\
##JCAMP-DX= 5.00 Bruker JCAMP library\n\
##DATA TYPE= Shape Data\n\
##ORIGIN= Bruker BioSpin GmbH\n\
##OWNER= <root>\n\
##DATE= 2026/01/15\n\
##TIME= 10:20:30\n\
##MINX= 0.0\n\
##MAXX= 100.0\n\
##NPOINTS= 2\n\
##XYPOINTS= (XY..XY)\n\
100.0, 0.0\n\
100.0, 180.0\n\
##END=\n";
    let clean_shape = clean_and_verify("E-1/1/lists/wave/shape1", shape, BrukerFileKind::Jcamp);
    assert!(!std::str::from_utf8(&clean_shape).unwrap().contains("root"));

    let audit = b"##TITLE= Audit trail, TOPSPIN\t\tVersion 4.5.0\n\
##JCAMPDX= 5.01\n\
##DATATYPE= Audit trail\n\
##ORIGIN= Bruker BioSpin GmbH & Co. KG\n\
##OWNER= zhangsan\n\
$$ 2026-01-15 10:20:30.000 +0800  zhangsan@HOST1\n\
$$ D:/nmr_data/zhangsan/SAMPLE-01/1/audita.txt\n\
##AUDIT TRAIL=  $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n\
(   1,<2026-01-15T10:20:30.000+0800>,<zhangsan>,<HOST1>,<go4>,<TopSpin 4.5.0>,\n\
      <ICON-NMR User ID: lisi\n\
       SAMPLE-01 1 1 D:/nmr_data/zhangsan\n\
       1 1 \"SAMPLE-01\" \"D:/nmr_data/zhangsan\"\n\
       wrp from 1 3 \"SAMPLE-01\" \"D:/nmr_data/zhangsan\"\n\
       wra from 1 \"SAMPLE-01\" \"D:/nmr_data/zhangsan\"\n\
       created 'x' (HOST2) by user 'wangwu' on host 'HOST1'\n\
       user comment:\n\
       TITLE=lab sample \xe6\xa0\xb7\xe5\x93\x81\n\
       second zhangsan lineTITLE_END\n\
       data hash MD5: 64K>)\n\
##END=\n";
    let clean_audit = clean_and_verify("E-1/1/audita.txt", audit, BrukerFileKind::AuditTrail);
    let audit_str = std::str::from_utf8(&clean_audit).unwrap();
    for secret in [
        "zhangsan",
        "lisi",
        "wangwu",
        "HOST1",
        "HOST2",
        "SAMPLE-01",
        "D:/nmr_data",
        "lab sample",
    ] {
        assert!(!audit_str.contains(secret), "leaked {secret}");
    }
    assert!(audit_str.contains("TopSpin 4.5.0"));
    assert!(audit_str.contains("data hash MD5: 64K"));
}

#[test]
fn non_jcamp_text_classes_clean_through_cleaner() {
    let title = b"Sample batch 123\r\nOperator: zhangsan \xe6\xa0\xb7\xe5\x93\x81\r\n";
    let clean_title = clean_and_verify("E-1/1/pdata/1/title", title, BrukerFileKind::Title);
    assert!(
        !std::str::from_utf8(&clean_title)
            .unwrap()
            .contains("zhangsan")
    );

    let auditc = b"TITLE=sample notes by lisi \xe6\xa0\xb7\xe5\x93\x81\nsecond lineTITLE_END\n";
    let clean_auditc = clean_and_verify("E-1/1/auditc.txt", auditc, BrukerFileKind::AuditComment);
    assert!(!std::str::from_utf8(&clean_auditc).unwrap().contains("lisi"));

    let edit_par =
        b"EDIT_PAR COMMAND FILE\nDI_MODE LONG\nED_ENTRY ACQU\nORDER FILE\nNAME TD\nTYPE I\nEND\n";
    clean_and_verify("E-1/1/format.temp", edit_par, BrukerFileKind::EditPar);

    let uxnmr_info = b"CONFIGURATION INFORMATION\n=========================\n\
User: zhangsan\nHost: LAB-NMR1\nPath: D:/nmr_data/zhangsan/conf\n\
Configured in: LAB-NMR1:C:/Bruker/TopSpin4.5.0/conf/instr/spect\n\
Date: Thu Jan 15 10:20:30 2026\nSpectrometer: Avance NEO\nSystem: Avance Neo 600 NMR spectrometer\n";
    let clean_info = clean_and_verify("E-1/1/uxnmr.info", uxnmr_info, BrukerFileKind::UxnmrInfo);
    let info_str = std::str::from_utf8(&clean_info).unwrap();
    assert!(!info_str.contains("zhangsan"));
    assert!(!info_str.contains("LAB-NMR1"));
    assert!(!info_str.contains("D:/nmr_data"));
    assert!(!info_str.contains("C:/Bruker/TopSpin4.5.0"));
    assert!(!info_str.contains("Spectrometer: Avance NEO"));
    assert!(info_str.contains("Avance Neo 600 NMR spectrometer"));

    let vtc = b"VTC_REG_PID_SET_CH1=\\\n<pid_settings><standard_pid proportional=\"1.0\" name=\"PA BBO 400S1\"/><bcu_chiller mode=\"off\"/></pid_settings>\n";
    let clean_vtc = clean_and_verify(
        "E-1/1/vtc_pid_settings",
        vtc,
        BrukerFileKind::VtcPidSettings,
    );
    assert!(
        !std::str::from_utf8(&clean_vtc)
            .unwrap()
            .contains("PA BBO 400S1")
    );

    let shim = b"#$$PROBEIDENTIFIER=Z154705_0169\n# Active Shim Gradients\n# Mon Jan  5 10:20:30 2026\nZ 1024\n(X2-Y2)Z2 -45\nSHIM_SETTING [ 1] 7095.179\n";
    let clean_shim = clean_and_verify("E-1/1/shimvalues", shim, BrukerFileKind::ShimValues);
    assert!(
        !std::str::from_utf8(&clean_shim)
            .unwrap()
            .contains("Z154705_0169")
    );

    let topshim = b"New TopShim run:\nD:/nmr_data/zhangsan/SAMPLE-1/1\nShim succeeded\n";
    let clean_ts = clean_and_verify(
        "E-1/1/topshimreport",
        topshim,
        BrukerFileKind::TopShimReport,
    );
    assert!(!std::str::from_utf8(&clean_ts).unwrap().contains("zhangsan"));

    let adc = b"<TRX channel=\"1\"><summary>Optimal performance achieved</summary><adcOverflow>no</adcOverflow></TRX>\n";
    clean_and_verify("E-1/1/adcInfo_TRX1.xml", adc, BrukerFileKind::AdcInfoXml);

    let peak_xml = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<PeakList modified=\"2026-01-15T10:20:30\">\n\
  <PeakList1D>\n\
    <PeakList1DHeader creator=\"zhangsan\" date=\"2026-01-15\" expNo=\"1\" name=\"SAMPLE-\xe6\xa0\xb7\xe5\x93\x81\" owner=\"lisi\" procNo=\"1\" source=\"D:/nmr_data/zhangsan/SAMPLE-01\">\n\
      <PeakPickDetails>F1=16.0ppm, F2=-3.0ppm, MI=0.10cm, MAXI=10000.00cm</PeakPickDetails>\n\
    </PeakList1DHeader>\n\
    <Peak1D F1=\"7.260\" intensity=\"10.5\" type=\"0\"/>\n\
  </PeakList1D>\n\
</PeakList>\n";
    let clean_xml = clean_and_verify(
        "E-1/1/pdata/1/peaklist.xml",
        peak_xml,
        BrukerFileKind::PeakListXml,
    );
    let xml_str = std::str::from_utf8(&clean_xml).unwrap();
    for secret in ["zhangsan", "lisi", "SAMPLE-", "D:/nmr_data"] {
        assert!(!xml_str.contains(secret), "leaked {secret}");
    }
    assert!(xml_str.contains("F1=\"7.260\""));

    let portf = b"#!Portfolio 2.0\r\n1 /dummy\r\n\"corbaloc:iiop:127.0.0.1:5505/NMRDataServer##%D:/nmr_data/zhangsan\" \"SAMPLE-01\" 1 1\r\n";
    let clean_portf = clean_and_verify("E-1/1/pdata/1/portf", portf, BrukerFileKind::Portfolio);
    assert!(
        !std::str::from_utf8(&clean_portf)
            .unwrap()
            .contains("zhangsan")
    );
    assert!(
        !std::str::from_utf8(&clean_portf)
            .unwrap()
            .contains("SAMPLE-01")
    );

    let portf_headerless = b"0 \r\n\"D:/nmr_data/zhangsan\" \"SAMPLE-01\" 1 1\r\n";
    clean_and_verify(
        "E-1/1/pdata/1/portfolio.por",
        portf_headerless,
        BrukerFileKind::Portfolio,
    );

    let proj = b"D:/nmr_data/zhangsan/SAMPLE-01/1/pdata/1/1r 14 52 0\r\n";
    let clean_proj = clean_and_verify("E-1/1/pdata/1/f2projp", proj, BrukerFileKind::Projection);
    assert!(
        !std::str::from_utf8(&clean_proj)
            .unwrap()
            .contains("zhangsan")
    );

    let mult = b"# 2026-01-15 10:20:30.000 +0800  zhangsan@HOST1\r\n# TOPSPIN Multiplet Table\r\n# D:/nmr_data/zhangsan/SAMPLE-01\r\n1  7.26  s\r\n";
    let clean_mult = clean_and_verify(
        "E-1/1/pdata/1/multiplet.txt",
        mult,
        BrukerFileKind::MultipletTable,
    );
    assert!(
        !std::str::from_utf8(&clean_mult)
            .unwrap()
            .contains("zhangsan")
    );

    let parm = b"Current Data Parameters\nNAME     SAMPLE-01\nUSER     zhangsan\nDU       D:/nmr_data/zhangsan\nEXPNO    1\nSOLVENT  DMSO\n";
    let clean_parm = clean_and_verify("E-1/1/pdata/1/parm.txt", parm, BrukerFileKind::ParmTable);
    assert!(
        !std::str::from_utf8(&clean_parm)
            .unwrap()
            .contains("zhangsan")
    );
    assert!(
        !std::str::from_utf8(&clean_parm)
            .unwrap()
            .contains("SAMPLE-01")
    );

    let peak_txt = b"DU=D:/nmr_data/zhangsan, USER=zhangsan, NAME=SAMPLE-01, EXPNO=1, PROCNO=1\n1 7.26 100.0\n";
    let clean_pt = clean_and_verify(
        "E-1/1/pdata/1/peak.txt",
        peak_txt,
        BrukerFileKind::PeakTable,
    );
    assert!(!std::str::from_utf8(&clean_pt).unwrap().contains("zhangsan"));

    let integrals = b"Current data set:\n   NAME =\tSAMPLE-01\tEXPNO =\t1\n   DU   =\tD:/nmr_data/zhangsan\nNumber   Integrated Region     Integral\n1 1.000\n";
    let clean_int = clean_and_verify(
        "E-1/1/pdata/1/integrals.txt",
        integrals,
        BrukerFileKind::IntegralsTable,
    );
    assert!(
        !std::str::from_utf8(&clean_int)
            .unwrap()
            .contains("zhangsan")
    );

    let simfit =
        b"Dataset :\r\n D:/nmr_data/zhangsan/SAMPLE-01/1/pdata/1\r\nAREA fit :\r\n1 2.0 3.0\r\n";
    let clean_sf = clean_and_verify(
        "E-1/1/pdata/1/ct1t2.txt",
        simfit,
        BrukerFileKind::SimfitReport,
    );
    assert!(!std::str::from_utf8(&clean_sf).unwrap().contains("zhangsan"));

    let stc = b"st manipulate \"SAMPLE-01\" offs e s 100000 1 0.0\n";
    let clean_stc = clean_and_verify("E-1/1/shape.stc", stc, BrukerFileKind::ShapeToolCmd);
    assert!(
        !std::str::from_utf8(&clean_stc)
            .unwrap()
            .contains("SAMPLE-01")
    );

    let prop = b"#Tue Oct 28 09:24:25 CST 2025\nminIntensity=0.05\ncreateSinglets=true\n";
    clean_and_verify(
        "E-1/1/pdata/1/multiplet_options.prop",
        prop,
        BrukerFileKind::Properties,
    );

    let freq = b"O 600.13\n1200.5\n2400.0\n";
    clean_and_verify("E-1/1/fq1list", freq, BrukerFileKind::FreqList);

    let region = b"A 1.0 # regions in PPM\n# 2026-01-15 10:20:30.000 +0800  zhangsan@HOST1\n7.5 7.0 # for region 1\n";
    let clean_reg = clean_and_verify("E-1/1/pdata/1/intrng", region, BrukerFileKind::RegionList);
    assert!(
        !std::str::from_utf8(&clean_reg)
            .unwrap()
            .contains("zhangsan")
    );

    let nums = b"0.01\n0.05\n0.25\n1.0\n";
    clean_and_verify("E-1/1/difflist", nums, BrukerFileKind::NumericList);

    let precom =
        b"label list:\npulse program: \"D:/nmr_data/zhangsan/lists/pp/zg30\"\ndur0 == line 0\n";
    let clean_pc = clean_and_verify("E-1/1/precom.output", precom, BrukerFileKind::PrecomOutput);
    assert!(!std::str::from_utf8(&clean_pc).unwrap().contains("zhangsan"));

    let water = b"Water Content: 0.12 %\nVol. percentage calculation is based on empirically derived formula\n";
    clean_and_verify(
        "E-1/1/pdata/1/watercontent.txt",
        water,
        BrukerFileKind::WaterContent,
    );

    clean_and_verify("E-1/1/pdata/1/empty", b"", BrukerFileKind::Empty);
}

#[test]
fn all_six_binary_processed_files_clean_and_refuse_malformed_or_out_of_range_bytes() {
    let mut t1_disp = Vec::new();
    for v in [1.0f32, 2.0, 0.1, 10.0, 0.2, 20.0, 0.0, 0.0] {
        t1_disp.extend_from_slice(&v.to_le_bytes());
    }
    clean_and_verify(
        "E-1/1/pdata/1/t1_disp",
        &t1_disp,
        BrukerFileKind::BinaryT1Disp,
    );
    assert!(parse_file("E-1/1/pdata/1/t1_disp", &t1_disp[..t1_disp.len() - 4]).is_err());
    let mut zero_disp = Vec::new();
    for v in [1.0f32, 0.0, 0.0, 0.0] {
        zero_disp.extend_from_slice(&v.to_le_bytes());
    }
    assert!(parse_file("E-1/1/pdata/1/t1_disp", &zero_disp).is_err());
    let mut nan_disp = Vec::new();
    for v in [1.0f32, 1.0, f32::NAN, 1.0, 0.0, 0.0] {
        nan_disp.extend_from_slice(&v.to_le_bytes());
    }
    assert!(parse_file("E-1/1/pdata/1/t1_disp", &nan_disp).is_err());

    let t1elim: Vec<u8> = [0u16, 1, 0, 1]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    clean_and_verify(
        "E-1/1/pdata/1/t1elim",
        &t1elim,
        BrukerFileKind::BinaryT1Elim,
    );
    assert!(parse_file("E-1/1/pdata/1/t1elim", &2u16.to_le_bytes()).is_err());
    assert!(parse_file("E-1/1/pdata/1/t1elim", &[0u8, 1, 0]).is_err());

    let mut t1peaks = Vec::new();
    let push_rec = |buf: &mut Vec<u8>, a: i32, b: f32, c: f32, d: i32| {
        buf.extend_from_slice(&a.to_le_bytes());
        buf.extend_from_slice(&b.to_le_bytes());
        buf.extend_from_slice(&c.to_le_bytes());
        buf.extend_from_slice(&d.to_le_bytes());
    };
    push_rec(&mut t1peaks, 0, 0.5, 0.0, 0);
    push_rec(&mut t1peaks, 0, 0.0, 0.0, 1);
    push_rec(&mut t1peaks, 100, 7.26, 42.5, 120);
    push_rec(&mut t1peaks, 0, -1.0, 0.0, 0);
    clean_and_verify(
        "E-1/1/pdata/1/t1peaks",
        &t1peaks,
        BrukerFileKind::BinaryT1Peaks,
    );
    clean_and_verify(
        "E-1/1/pdata/1/t1ints",
        &t1peaks,
        BrukerFileKind::BinaryT1Ints,
    );

    let mut reversed_t1 = Vec::new();
    push_rec(&mut reversed_t1, 0, 0.5, 0.0, 0);
    push_rec(&mut reversed_t1, 0, 0.0, 0.0, 1);
    push_rec(&mut reversed_t1, 200, 7.26, 42.5, 120);
    push_rec(&mut reversed_t1, 0, -1.0, 0.0, 0);
    assert!(parse_file("E-1/1/pdata/1/t1peaks", &reversed_t1).is_err());

    let mut intgap = Vec::new();
    for v in [2i32, 10, 20, 50, 65] {
        intgap.extend_from_slice(&v.to_le_bytes());
    }
    clean_and_verify(
        "E-1/1/pdata/1/intgap",
        &intgap,
        BrukerFileKind::BinaryIntGap,
    );
    let mut bad_gap = Vec::new();
    for v in [1i32, 30, 20] {
        bad_gap.extend_from_slice(&v.to_le_bytes());
    }
    assert!(parse_file("E-1/1/pdata/1/intgap", &bad_gap).is_err());

    let int_bin: Vec<u8> = [0.0f32, 1.5, 3.25]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    clean_and_verify("E-1/1/pdata/1/int", &int_bin, BrukerFileKind::BinaryInt);
    assert!(parse_file("E-1/1/pdata/1/int", &f32::INFINITY.to_le_bytes()).is_err());
    assert!(parse_file("E-1/1/pdata/1/int", &[0u8; 3]).is_err());
}

#[test]
fn adversarial_name_probes_are_either_refused_or_masked_by_cleaner() {
    let mut words = HashMap::new();
    words.insert("utf-8", Words::new(vec![]));
    words.insert("utf-16-le", Words::new(vec![]));
    let cleaner = Cleaner(words);
    let probes: &[(&str, &[u8])] = &[
        ("E-1/1/acqus", b"##TITLE= Parameter file, TopSpin 4.5.0\n##ORIGIN= zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file, TopSpin 4.5.0\n##DATATYPE= zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file, TopSpin 4.5.0\n##JCAMPDX= zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file, TopSpin 4.5.0\n##DATE= zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file, TopSpin 4.5.0\n##TIME= zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file, TopSpin 4.5.0\n##XUNITS= zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file, TopSpin 4.5.0\n##YUNITS= zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= zhangsan\n##$TD= 65536\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file, TOPSPIN zhangsan TopSpin 4.5.0\n##$TD= 65536\n"),
        ("E-1/1/acqus", b"##TITLE= Audit trail, TOPSPIN zhangsan TopSpin 4.5.0\n##$TD= 65536\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##END= $$ zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n$$ (NUMBER zhangsan)\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n$$ zhangsan\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$UNKNOWN_LAB_KEY=\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$UNKNOWN_LAB_KEY= <>\n"),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$UNKNOWN_LAB_KEY= <zhangsan>\n"),
        ("E-1/1/acqus", "##TITLE= Parameter file\n##$INSTRUM= <\u{6837}\u{54c1}>\n".as_bytes()),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<zhangsan note>)\n##END=\n",
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<zhangsan>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<apk>)\n##END=\n",
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<zhangsan>,<apk>)\n##END=\n",
        ),
        ("E-1/1/format.temp", b"EDIT_PAR COMMAND FILE\n# zhangsan\nEND\n"),
        ("E-1/1/uxnmr.info", b"CONFIGURATION INFORMATION\nCustomKey: zhangsan\n"),
        ("E-1/1/vtc_pid_settings", b"VTC_REG_PID_SET_CH1=\\\n<pid_settings><standard_pid proportional=\"zhangsan\"/></pid_settings>\n"),
        ("E-1/1/shimvalues", b"# Active Shim Gradients\n# zhangsan\nZ1 10\n"),
        ("E-1/1/topshimreport", b"New TopShim run:\nzhangsan note\n"),
        ("E-1/1/adcInfo_TRX1.xml", b"<TRX channel=\"1\"><summary>zhangsan</summary></TRX>\n"),
        ("E-1/1/pdata/1/peaklist.xml", b"<PeakList modified=\"zhangsan\"><PeakList1D/></PeakList>\n"),
        ("E-1/1/pdata/1/peaklist.xml", b"<PeakList><PeakList1D><Peak1D F1=\"zhangsan\"/></PeakList1D></PeakList>\n"),
        ("E-1/1/pdata/1/intrng", b"A 1.0 # zhangsan\n7.5 7.0\n"),
        ("E-1/1/pdata/1/integrals.txt", b"Current data set:\nNumber zhangsan\n1 1.0\n"),
        ("E-1/1/pdata/1/parm.txt", b"Current Data Parameters\nSOLVENT zhangsan\n"),
        ("E-1/1/pdata/1/multiplet.txt", b"# TOPSPIN Multiplet Table\nzhangsan\n"),
        ("E-1/1/pdata/1/portf", b"#!Portfolio zhangsan\r\n0\r\n"),
        ("E-1/1/pdata/1/ct1t2.txt", b"SIMFIT RESULTS\nzhangsan\n"),
        ("E-1/1/shape.stc", b"st manipulate \"S1\" zhangsan\n"),
        ("E-1/1/pdata/1/multiplet_options.prop", b"# zhangsan\nminIntensity=0.5\n"),
        ("E-1/1/precom.output", b"label list:\nzhangsan\n"),
        ("E-1/1/pdata/1/watercontent.txt", b"Water Content: 1 %\nVol. percentage calculation zhangsan\n"),
        ("E-1/1/pulseprogram.precomp", b"# 1 \"/opt/lab/custom\"\n1 ze\n; zhangsan\nexit\n"),
        ("E-1/1/unknown_bin", b"\x00\x01zhangsan"),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##TIME= 10:20:30.zhangsan\n"),
        ("E-1/1/topshimreport", b"New TopShim run:\ntime = 10:20:30.zhangsan\n"),
        ("E-1/1/pdata/1/peaklist.xml", b"<PeakList xmlns=\"urn:zhangsan\"><PeakList1D/></PeakList>\n"),
        ("E-1/1/pdata/1/peaklist.xml", b"<PeakList><PeakList1D><Peak1D F1=\"7.26\" xml:label=\"zhangsan\"/></PeakList1D></PeakList>\n"),
        ("E-1/1/adcInfo_TRX1.xml", b"<TRX xmlns:zhangsan=\"urn:x\" channel=\"1\"><summary>Optimal performance achieved</summary></TRX>\n"),
        ("E-1/1/vtc_pid_settings", b"VTC_REG_PID_SET_CH1=\\\n<pid_settings><standard_pid proportional=\"1.0\" xml:name=\"zhangsan\"/></pid_settings>\n"),
    ];

    for &(path, data) in probes {
        let files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") {
            vec![(path, data)]
        } else {
            vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, data)]
        };
        if let Ok(cleaned) = cleaner.files(&files) {
            let target_idx = files.len() - 1;
            let out = cleaned
                .iter()
                .find(|c| c.index == target_idx)
                .and_then(|c| c.changed.as_deref())
                .unwrap_or(data);
            assert!(
                !out.windows(b"zhangsan".len()).any(|w| w == b"zhangsan"),
                "probe leaked 'zhangsan' unmasked in {path}: {:?}",
                String::from_utf8_lossy(out)
            );
            if let Ok(s) = std::str::from_utf8(out) {
                assert!(!contains_han(s), "probe leaked Han in {path}");
            }
        }
    }
}

#[test]
fn cleaner_skips_residual_name_scan_for_byte_complete_bruker_only() {
    let mut words = HashMap::new();
    words.insert("utf-8", Words::new(vec![(b"DMSO".to_vec(), true)]));
    let cleaner = Cleaner(words);

    let bruker_files = [(
        "E-1/1/acqus",
        &b"##TITLE= Parameter file\n##$SOLVENT= <DMSO>\n##OWNER= zhangsan\n"[..],
    )];
    let cleaned = cleaner.files(&bruker_files).unwrap();
    assert_eq!(cleaned.len(), 1);
    let out = cleaned[0].changed.as_deref().unwrap();
    assert!(std::str::from_utf8(out).unwrap().contains("DMSO"));
    assert!(!std::str::from_utf8(out).unwrap().contains("zhangsan"));

    let chromeleon_files = [
        ("header.xml", &b"<Header></Header>"[..]),
        ("seq/run.cmd", &b"note about DMSO\n"[..]),
    ];
    let err = cleaner.files(&chromeleon_files).err().unwrap();
    assert_eq!(err.to_string(), written::UNLOCATED);
}

#[test]
fn bruker_reader_handles_mnova_embedded_member_paths() {
    let acqus = b"##TITLE= Parameter file, TopSpin 4.5.0\n##OWNER= zhangsan\n##$SOLVENT= <DMSO>\n";
    let vals = written::read("mnova", "doc.mnova!1/acqus", acqus).unwrap();
    assert_eq!(vals.len(), 1);
    assert_eq!(vals[0].value, b"zhangsan");

    let title = b"Sample \xe6\xa0\xb7\xe5\x93\x81 by lisi\n";
    let title_vals = written::read("mnova", "doc.mnova!1/title", title).unwrap();
    assert_eq!(title_vals.len(), 1);
    assert_eq!(
        title_vals[0].value,
        b"Sample \xe6\xa0\xb7\xe5\x93\x81 by lisi"
    );

    let parm = b"Current Data Parameters\nNAME     SAMPLE-01\nUSER     zhangsan\n";
    let parm_vals = written::read("mnova", "doc.mnova!42/parm.txt", parm).unwrap();
    assert_eq!(parm_vals.len(), 2);

    let t1elim: Vec<u8> = [0u16, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    let bin_vals = written::read("mnova", "doc.mnova!99/pdata/1/t1elim", &t1elim).unwrap();
    assert!(bin_vals.is_empty());

    assert!(
        written::read(
            "mnova",
            "doc.mnova!1/acqus",
            b"##TITLE= Parameter file\n##$gaopz= 1\n"
        )
        .is_err()
    );
}

#[test]
fn every_review_probe_is_refused_or_masked_through_cleaner() {
    let mut words = HashMap::new();
    words.insert(
        "utf-8",
        Words::new(vec![
            (b"gaopz".to_vec(), true),
            (b"Gao Peizhen".to_vec(), true),
        ]),
    );
    words.insert(
        "utf-16-le",
        Words::new(vec![
            (
                "gaopz".encode_utf16().flat_map(u16::to_le_bytes).collect(),
                true,
            ),
            (
                "Gao Peizhen"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
                true,
            ),
        ]),
    );
    let cleaner = Cleaner(words);

    let mut t1_disp_probe = Vec::new();
    t1_disp_probe.extend_from_slice(&1.0f32.to_le_bytes());
    t1_disp_probe.extend_from_slice(&1.0f32.to_le_bytes());
    t1_disp_probe.extend_from_slice(b"gaopz\0\0\0");
    t1_disp_probe.extend_from_slice(&[0u8; 8]);

    let int_probe = b"Gao Peizhen ".to_vec();

    let probes: Vec<(&str, Vec<u8>)> = vec![
        ("E-1/1/pdata/1/peaks", b"\x00\x01\x02gaopz".to_vec()),
        ("E-1/1/fid", b"\x00\x01\x02\x03gaopz\x00\x00\x00".to_vec()),
        ("E-1/1/pdata/1/2rr", b"\x00\x01\x02\x03gaopz\x00\x00\x00".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$INSTRUM= <Avance gaopz 400>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$SOLVENT= <gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$PULPROG= <zg30_gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$PROBHD= <gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$EXP= <gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$Description= <Gao Peizhen>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$CHEMSTR= <Gao Peizhen>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$OrderNo= <gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$LAYOUT= <~/Desktop/gaopz/null>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$DETAILS= <Gao Peizhen>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$SPNAM= (0..0)\n<Squa100_gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$GPNAM= (0..0)\n<gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$CPDPRG= (0..0)\n<gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$BlaNam= (0..0)\n<gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$BlaSN= (0..0)\n<gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$PreampModSN= (0..0)\n<gaopz>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= /u/exp/gaopz/acqus\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= C:\\Bruker\\gaopz\\acqus\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n$$ process C:\\Bruker\\gaopz\\edpar.exe\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$gaopz= 1\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$gaopz= yes\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$gaopz= (0..1)\n1 2\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$gaopz= <>\n".to_vec()),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##$gaopz=\n".to_vec()),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<gaopz>,<TopSpin 4.5.0>,<apk>)\n##END=\n".to_vec(),
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<user Gao Peizhen>)\n##END=\n".to_vec(),
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<created by Gao Peizhen>)\n##END=\n".to_vec(),
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<ft Gao Peizhen>)\n##END=\n".to_vec(),
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<Start Gao Peizhen>)\n##END=\n".to_vec(),
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<prefix Gao Peizhen by user 'alice' suffix Gao Peizhen>)\n##END=\n".to_vec(),
        ),
        (
            "E-1/1/vtc_pid_settings",
            b"VTC_REG_PID_SET_CH1=\\\n<pid_settings><!-- Gao Peizhen --><standard_pid proportional=\"1.0\"/></pid_settings>\n".to_vec(),
        ),
        (
            "E-1/1/vtc_pid_settings",
            b"VTC_REG_PID_SET_CH1=\\\n<pid_settings><standard_pid proportional=\"1.0\" name=\"PA Gao Peizhen\"/></pid_settings>\n".to_vec(),
        ),
        (
            "E-1/1/adcInfo_TRX1.xml",
            b"<TRX channel=\"1\"><!-- Gao Peizhen --><summary>Optimal performance achieved</summary></TRX>\n".to_vec(),
        ),
        (
            "E-1/1/pdata/1/peaklist.xml",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><!-- Gao Peizhen --><PeakList><PeakList1D/></PeakList>\n".to_vec(),
        ),
        (
            "E-1/1/pdata/1/peaklist.xml",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><?pi Gao Peizhen?><PeakList><PeakList1D/></PeakList>\n".to_vec(),
        ),
        ("E-1/1/shimvalues", b"#$$PROBENAME=PA Gao Peizhen\nZ 10\n".to_vec()),
        ("E-1/1/shimvalues", b"# Active Shim Gradients\ngaopz 10\n".to_vec()),
        ("E-1/1/topshimreport", b"New TopShim run:\n1D Gao Peizhen\n".to_vec()),
        ("E-1/1/topshimreport", b"New TopShim run:\ngaopz 1\n".to_vec()),
        ("E-1/1/topshimreport", b"New TopShim run:\nprobe = gaopz\n".to_vec()),
        ("E-1/1/uxnmr.info", b"CONFIGURATION INFORMATION\nDescription: Avance Gao Peizhen\n".to_vec()),
        ("E-1/1/uxnmr.info", b"CONFIGURATION INFORMATION\nDate: Gao Peizhen\n".to_vec()),
        ("E-1/1/uxnmr.info", b"CONFIGURATION INFORMATION\n    Sample Gao Peizhen\n".to_vec()),
        ("E-1/1/uxnmr.info", b"CONFIGURATION INFORMATION\nPath: C:/Bruker/gaopz/uxnmr.info\n".to_vec()),
        ("E-1/1/uxnmr.info", b"CONFIGURATION INFORMATION\nInstalled in: /opt/topspin/gaopz\n".to_vec()),
        ("E-1/1/pdata/1/parm.txt", b"Current Data Parameters\nPROBHD Z_gaopz\n".to_vec()),
        ("E-1/1/pdata/1/parm.txt", b"Current Data Parameters\nPULPROG gaopz\n".to_vec()),
        ("E-1/1/pdata/1/parm.txt", b"Current Data Parameters\nINSTRUM Avance gaopz\n".to_vec()),
        ("E-1/1/pdata/1/ct1t2.txt", b"SIMFIT RESULTS\nAREA Gao Peizhen\n".to_vec()),
        ("E-1/1/precom.output", b"label list:\nlabel Gao Peizhen\n".to_vec()),
        ("E-1/1/precom.output", b"label list:\nduration Gao Peizhen\n".to_vec()),
        ("E-1/1/format.temp", b"EDIT_PAR COMMAND FILE\nTEXT \"Gao Peizhen\"\nEND\n".to_vec()),
        ("E-1/1/pdata/1/int", int_probe),
        ("E-1/1/acqus", b"##TITLE= Parameter file\n##TIME= 10:20:30.gaopz\n".to_vec()),
        (
            "E-1/1/acqus",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= gaopz $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n##END=\n".to_vec(),
        ),
        ("E-1/1/pdata/1/procs", b"EDIT_PAR COMMAND FILE\nNAME gaopz\nEND\n".to_vec()),
        ("E-1/1/acqus", b"<PeakList xmlns=\"urn:gaopz\"><PeakList1D/></PeakList>\n".to_vec()),
        ("E-1/1/pdata/1/t1_disp", t1_disp_probe),
    ];

    for (path, data) in &probes {
        let files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") {
            vec![(path, data.as_slice())]
        } else {
            vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, data.as_slice())]
        };
        if let Ok(cleaned) = cleaner.files(&files) {
            let target_idx = files.len() - 1;
            let out = cleaned
                .iter()
                .find(|c| c.index == target_idx)
                .and_then(|c| c.changed.as_deref())
                .unwrap_or(data.as_slice());
            assert!(
                !out.windows(b"gaopz".len()).any(|w| w == b"gaopz"),
                "probe leaked 'gaopz' in {path}: {:?}",
                String::from_utf8_lossy(out)
            );
            assert!(
                !out.windows(b"Gao Peizhen".len())
                    .any(|w| w == b"Gao Peizhen"),
                "probe leaked 'Gao Peizhen' in {path}: {:?}",
                String::from_utf8_lossy(out)
            );
        }
    }
}

#[test]
fn empty_roster_refuses_fixed_span_smuggling_and_masks_lab_typed_fields() {
    let mut empty_words = HashMap::new();
    empty_words.insert("utf-8", Words::new(vec![]));
    empty_words.insert("utf-16-le", Words::new(vec![]));
    let empty_cleaner = Cleaner(empty_words);

    let must_refuse: &[(&str, &[u8])] = &[
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= secret $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n##END=\n",
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<TITLE=abcTITLE_END secret>)\n##END=\n",
        ),
        (
            "E-1/1/audita.txt",
            b"##TITLE= Audit trail, TopSpin 4.5.0\n##AUDIT TRAIL= $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n( 1,<2026-01-15T10:00:00.000+0800>,<u>,<h>,<go4>,<TopSpin 4.5.0>,<wrp from 1 1 \"ds\" \"/u/data\" secret>)\n##END=\n",
        ),
        ("E-1/1/shimvalues", b"SHIM_SETTING secret [ 1] 10\n"),
        (
            "E-1/1/pdata/1/portfolio.por",
            b"#!Portfolio 0.6\n1 /dummy secret\n\"/u/data\" \"ds\" 1 1\n",
        ),
        (
            "E-1/1/pdata/1/portfolio.por",
            b"#!Portfolio 0.6\n1 /dummy\n\"corbaloc:iiop:127.0.0.1:5505secret/NMRDataServer##%/u/data\" \"ds\" 1 1\n",
        ),
        ("E-1/1/shape.stc", b"st secret \"S1\" 1\n"),
        (
            "E-1/1/precom.output",
            b"pulse program: \"/opt/pp\" secret\n",
        ),
        (
            "E-1/1/pdata/1/multiplet_options.prop",
            b"#Tue Oct 28 09:24:25 ZHANG 2025\nminIntensity=0.05\n",
        ),
        (
            "E-1/1/uxnmr.info",
            b"CONFIGURATION INFORMATION\nCPU          : Intel(R) Core(TM) i5-secret CPU @ 2.50GHz (8 cores at 3905 MHz with Hyperthreading)\n",
        ),
    ];

    for &(path, data) in must_refuse {
        let files = [("E-1/1/acqus", MINIMAL_ACQUS), (path, data)];
        assert!(
            empty_cleaner.files(&files).is_err(),
            "expected refusal for {path} with empty roster"
        );
    }

    let must_mask: &[(&str, &[u8], &[u8])] = &[
        (
            "E-1/1/format.temp",
            b"EDIT_PAR COMMAND FILE\nNAME secret\nT_NAME secret2\nREL \"secret=1\"\nINV_REL \"secret=2\"\nTEXT \"DELTA secret=1\"\nEND\n",
            b"secret",
        ),
        (
            "E-1/1/acqus",
            b"##TITLE= for Q=3\n##$AUNM= <au_getlinv llim=0.25 ulim=0.6 usepp=1>\n##$AUNMP= <proc_std relax>\n##END=\n",
            b"llim",
        ),
        (
            "E-1/1/acqus",
            b"##TITLE= sm. Chirp, 60kHz, 500us\n##$AUNMP= <cmc_proc1h_ssup h2o>\n##END=\n",
            b"Chirp",
        ),
    ];

    for &(path, data, needle) in must_mask {
        let files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") {
            vec![(path, data)]
        } else {
            vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, data)]
        };
        let cleaned = empty_cleaner
            .files(&files)
            .unwrap_or_else(|e| panic!("expected masked clean for {path}, got {e:?}"));
        let target_idx = files.len() - 1;
        let Some(out) = cleaned
            .iter()
            .find(|c| c.index == target_idx)
            .and_then(|c| c.changed.as_deref())
        else {
            panic!("expected masked bytes for {path}");
        };
        assert!(
            !out.windows(needle.len()).any(|w| w == needle),
            "expected {:?} to be masked in {path}: {:?}",
            String::from_utf8_lossy(needle),
            String::from_utf8_lossy(out)
        );
        let pass2_files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") {
            vec![(path, out)]
        } else {
            vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, out)]
        };
        let pass2 = empty_cleaner
            .files(&pass2_files)
            .unwrap_or_else(|e| panic!("expected idempotent re-parse for {path}, got {e:?}"));
        let out2 = pass2
            .iter()
            .find(|c| c.index == target_idx)
            .and_then(|c| c.changed.as_deref())
            .unwrap_or(out);
        assert_eq!(out2, out, "masking must be idempotent for {path}");
    }
}

#[test]
fn a_multibyte_character_across_the_sniffing_window_does_not_panic() {
    let head = b"##TITLE= Parameter file, TopSpin 4.5.0\n##$TI= <".to_vec();
    let mut data = head.clone();
    data.resize(511, b'a');
    data.extend_from_slice("\u{6837}>\n##END=\n".as_bytes());
    let mut words = HashMap::new();
    words.insert("utf-8", Words::new(vec![]));
    let cleaned = Cleaner(words)
        .files(&[("E-1/1/acqus", &data)])
        .unwrap_or_else(|e| panic!("expected the title to be masked, got {e:?}"));
    let out = cleaned[0].changed.as_deref().unwrap_or(&data);
    assert!(!contains_han(&String::from_utf8_lossy(out)));
}

#[test]
fn unicode_whitespace_in_a_kept_line_is_refused() {
    for space in ["\u{3000}", "\u{a0}", "\u{2028}"] {
        for (path, data) in [
            ("E-1/1/difflist", format!("0.01\n0.05{space}0.25\n")),
            (
                "E-1/1/acqus",
                format!(
                    "##TITLE= Parameter file, TopSpin 4.5.0\n##$D= (0..1)\n0{space}1.5\n##END=\n"
                ),
            ),
            (
                "E-1/1/topshimreport",
                format!("New TopShim run:\nShim{space}succeeded\n"),
            ),
        ] {
            let mut words = HashMap::new();
            words.insert("utf-8", Words::new(vec![]));
            let files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") {
                vec![(path, data.as_bytes())]
            } else {
                vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, data.as_bytes())]
            };
            assert!(
                Cleaner(words).files(&files).is_err(),
                "{path} kept a line with {space:?}"
            );
        }
    }
}
