#![allow(clippy::unwrap_used)]

use sequency_instruments::bruker::{BrukerFileKind, FieldKind, parse_file};
use sequency_instruments::written;
use sequency_instruments::written::measure::{Shipped, changed};

const MINIMAL_ACQUS: &[u8] =
    b"##TITLE= Parameter file, TopSpin 4.5.0\n##$TD= 65536\n##$NUC1= <1H>\n##END=\n";

fn clean_and_verify(path: &str, data: &[u8], expected_kind: BrukerFileKind) -> Vec<u8> {
    let before = parse_file(path, data).unwrap_or_else(|e| panic!("parse failed for {path}: {e}"));
    assert_eq!(before.kind, expected_kind, "unexpected kind for {path}");

    let files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") || path == "acqus" {
        vec![(path, data)]
    } else {
        vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, data)]
    };

    let cleaned = written::clean(&files).unwrap_or_else(|e| panic!("clean failed for {path}: {e}"));
    let target_idx = files.len() - 1;
    let entry = cleaned
        .iter()
        .find(|c| c.index == target_idx)
        .unwrap_or_else(|| panic!("missing cleaned entry for {path}"));
    let out = entry.changed.as_deref().unwrap_or(data).to_vec();

    assert_eq!(out.len(), data.len(), "length changed for {path}");
    let after = parse_file(path, &out)
        .unwrap_or_else(|e| panic!("re-parse after clean failed for {path}: {e}"));
    assert_eq!(
        after.kind, expected_kind,
        "kind changed after cleaning {path}"
    );

    for span in &after.spans {
        if let FieldKind::String(_, role) = span.kind
            && !role.is_personal()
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
                lab: raw,
                path: p,
                copy,
            }
        })
        .collect();
    let diffs =
        changed(&shipped).unwrap_or_else(|e| panic!("measure::changed failed for {path}: {e}"));
    assert!(diffs.is_empty(), "measures changed for {path}: {diffs:?}");

    let recleaned = written::clean(&if files.len() == 1 {
        vec![(path, out.as_slice())]
    } else {
        vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, out.as_slice())]
    })
    .unwrap_or_else(|e| panic!("second clean pass failed for {path}: {e}"));
    let second_entry = recleaned.iter().find(|c| c.index == target_idx).unwrap();
    assert!(
        second_entry.changed.is_none(),
        "clean not idempotent for {path}"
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
    assert!(clean_str.contains("yes no yes"));
    assert!(clean_str.contains("##OWNER= XXXXXXXX\r\n"));
    assert!(clean_str.contains("##$USERA1= <XXXX>"));
    assert!(!clean_str.contains("NMR-HOST"));
    for kept in [
        "SAMPLE-001",
        "custom_lab_shape",
        "sub_sample_01",
        "line two zhangsan",
    ] {
        assert!(
            clean_str.contains(kept),
            "{kept} is no person field, so it ships as written"
        );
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
    for person in ["##OWNER= zhangsan", "<zhangsan>", "lisi", "wangwu"] {
        assert!(!audit_str.contains(person), "leaked {person}");
    }
    assert!(audit_str.contains("SAMPLE-01"));
    assert!(audit_str.contains("TopSpin 4.5.0"));
    assert!(audit_str.contains("data hash MD5: 64K"));
}

#[test]
fn non_jcamp_text_classes_clean_through_cleaner() {
    let title = b"Sample batch 123\r\nOperator: zhangsan \xe6\xa0\xb7\xe5\x93\x81\r\n";
    clean_and_verify("E-1/1/pdata/1/title", title, BrukerFileKind::Title);

    let auditc = b"TITLE=sample notes by lisi \xe6\xa0\xb7\xe5\x93\x81\nsecond lineTITLE_END\n";
    clean_and_verify("E-1/1/auditc.txt", auditc, BrukerFileKind::AuditComment);

    let edit_par =
        b"EDIT_PAR COMMAND FILE\nDI_MODE LONG\nED_ENTRY ACQU\nORDER FILE\nNAME TD\nTYPE I\nEND\n";
    clean_and_verify("E-1/1/format.temp", edit_par, BrukerFileKind::EditPar);

    let uxnmr_info = b"CONFIGURATION INFORMATION\n=========================\n\
User: zhangsan\nHost: LAB-NMR1\nPath: D:/nmr_data/zhangsan/conf\n\
Configured in: LAB-NMR1:C:/Bruker/TopSpin4.5.0/conf/instr/spect\n\
Date: Thu Jan 15 10:20:30 2026\nSpectrometer: Avance NEO\nSystem: Avance Neo 600 NMR spectrometer\n";
    let clean_info = clean_and_verify("E-1/1/uxnmr.info", uxnmr_info, BrukerFileKind::UxnmrInfo);
    let info_str = std::str::from_utf8(&clean_info).unwrap();
    assert!(info_str.contains("User: XXXXXXXX\n"));
    assert!(info_str.contains("Avance Neo 600 NMR spectrometer"));

    let vtc = b"VTC_REG_PID_SET_CH1=\\\n<pid_settings><standard_pid proportional=\"1.0\" name=\"PA BBO 400S1\"/><bcu_chiller mode=\"off\"/></pid_settings>\n";
    clean_and_verify(
        "E-1/1/vtc_pid_settings",
        vtc,
        BrukerFileKind::VtcPidSettings,
    );

    let shim = b"#$$PROBEIDENTIFIER=Z154705_0169\n# Active Shim Gradients\n# Mon Jan  5 10:20:30 2026\nZ 1024\n(X2-Y2)Z2 -45\nSHIM_SETTING [ 1] 7095.179\n";
    clean_and_verify("E-1/1/shimvalues", shim, BrukerFileKind::ShimValues);

    let topshim = b"New TopShim run:\nD:/nmr_data/zhangsan/SAMPLE-1/1\nShim succeeded\n";
    clean_and_verify(
        "E-1/1/topshimreport",
        topshim,
        BrukerFileKind::TopShimReport,
    );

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
    assert!(xml_str.contains("creator=\"XXXXXXXX\""));
    assert!(xml_str.contains("owner=\"XXXX\""));
    assert!(xml_str.contains("F1=\"7.260\""));

    let portf = b"#!Portfolio 2.0\r\n1 /dummy\r\n\"corbaloc:iiop:127.0.0.1:5505/NMRDataServer##%D:/nmr_data/zhangsan\" \"SAMPLE-01\" 1 1\r\n";
    clean_and_verify("E-1/1/pdata/1/portf", portf, BrukerFileKind::Portfolio);

    let portf_headerless = b"0 \r\n\"D:/nmr_data/zhangsan\" \"SAMPLE-01\" 1 1\r\n";
    clean_and_verify(
        "E-1/1/pdata/1/portfolio.por",
        portf_headerless,
        BrukerFileKind::Portfolio,
    );

    let proj = b"D:/nmr_data/zhangsan/SAMPLE-01/1/pdata/1/1r 14 52 0\r\n";
    clean_and_verify("E-1/1/pdata/1/f2projp", proj, BrukerFileKind::Projection);

    let mult = b"# 2026-01-15 10:20:30.000 +0800  zhangsan@HOST1\r\n# TOPSPIN Multiplet Table\r\n# D:/nmr_data/zhangsan/SAMPLE-01\r\n1  7.26  s\r\n";
    let clean_mult = clean_and_verify(
        "E-1/1/pdata/1/multiplet.txt",
        mult,
        BrukerFileKind::MultipletTable,
    );
    assert!(!clean_mult.windows(14).any(|w| w == b"zhangsan@HOST1"));

    let parm = b"Current Data Parameters\nNAME     SAMPLE-01\nUSER     zhangsan\nDU       D:/nmr_data/zhangsan\nEXPNO    1\nSOLVENT  DMSO\n";
    let clean_parm = clean_and_verify("E-1/1/pdata/1/parm.txt", parm, BrukerFileKind::ParmTable);
    let parm_str = std::str::from_utf8(&clean_parm).unwrap();
    assert!(parm_str.contains("USER     XXXXXXXX\n"));
    assert!(parm_str.contains("NAME     SAMPLE-01\n"));

    let peak_txt = b"DU=D:/nmr_data/zhangsan, USER=zhangsan, NAME=SAMPLE-01, EXPNO=1, PROCNO=1\n1 7.26 100.0\n";
    clean_and_verify(
        "E-1/1/pdata/1/peak.txt",
        peak_txt,
        BrukerFileKind::PeakTable,
    );

    let integrals = b"Current data set:\n   NAME =\tSAMPLE-01\tEXPNO =\t1\n   DU   =\tD:/nmr_data/zhangsan\nNumber   Integrated Region     Integral\n1 1.000\n";
    clean_and_verify(
        "E-1/1/pdata/1/integrals.txt",
        integrals,
        BrukerFileKind::IntegralsTable,
    );

    let simfit =
        b"Dataset :\r\n D:/nmr_data/zhangsan/SAMPLE-01/1/pdata/1\r\nAREA fit :\r\n1 2.0 3.0\r\n";
    clean_and_verify(
        "E-1/1/pdata/1/ct1t2.txt",
        simfit,
        BrukerFileKind::SimfitReport,
    );

    let stc = b"st manipulate \"SAMPLE-01\" offs e s 100000 1 0.0\n";
    clean_and_verify("E-1/1/shape.stc", stc, BrukerFileKind::ShapeToolCmd);

    let prop = b"#Tue Oct 28 09:24:25 CST 2025\nminIntensity=0.05\ncreateSinglets=true\n";
    clean_and_verify(
        "E-1/1/pdata/1/multiplet_options.prop",
        prop,
        BrukerFileKind::Properties,
    );

    let freq = b"O 600.13\n1200.5\n2400.0\n";
    clean_and_verify("E-1/1/fq1list", freq, BrukerFileKind::FreqList);

    let region = b"A 1.0 # regions in PPM\n# 2026-01-15 10:20:30.000 +0800  zhangsan@HOST1\n7.5 7.0 # for region 1\n";
    clean_and_verify("E-1/1/pdata/1/intrng", region, BrukerFileKind::RegionList);

    let nums = b"0.01\n0.05\n0.25\n1.0\n";
    clean_and_verify("E-1/1/difflist", nums, BrukerFileKind::NumericList);

    let precom =
        b"label list:\npulse program: \"D:/nmr_data/zhangsan/lists/pp/zg30\"\ndur0 == line 0\n";
    clean_and_verify("E-1/1/precom.output", precom, BrukerFileKind::PrecomOutput);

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
fn bruker_reader_handles_mnova_embedded_member_paths() {
    let acqus = b"##TITLE= Parameter file, TopSpin 4.5.0\n##OWNER= zhangsan\n##$SOLVENT= <DMSO>\n";
    let vals = written::read("mnova", "doc.mnova!1/acqus", acqus).unwrap();
    assert_eq!(vals.len(), 1);
    assert_eq!(vals[0].value, b"zhangsan");

    let title = b"Sample \xe6\xa0\xb7\xe5\x93\x81 by lisi\n";
    let title_vals = written::read("mnova", "doc.mnova!1/title", title).unwrap();
    assert!(title_vals.is_empty(), "a title is no person field");

    let parm = b"Current Data Parameters\nNAME     SAMPLE-01\nUSER     zhangsan\n";
    let parm_vals = written::read("mnova", "doc.mnova!42/parm.txt", parm).unwrap();
    assert_eq!(parm_vals.len(), 1);
    assert_eq!(parm_vals[0].value, b"zhangsan");

    let t1elim: Vec<u8> = [0u16, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    let bin_vals = written::read("mnova", "doc.mnova!99/pdata/1/t1elim", &t1elim).unwrap();
    assert!(bin_vals.is_empty());

    let unknown = written::read(
        "mnova",
        "doc.mnova!1/acqus",
        b"##TITLE= Parameter file\n##$gaopz= 1\n",
    )
    .unwrap();
    assert!(
        unknown.is_empty(),
        "an unknown key is a parameter, no person field"
    );
}

#[test]
fn text_outside_a_file_s_grammar_is_refused_by_its_reader() {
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
            written::clean(&files).is_err(),
            "expected refusal for {path}"
        );
    }
}

#[test]
fn the_measure_digest_skips_only_the_keys_that_name_a_person() {
    let lab: &[u8] = b"##TITLE= Parameter file, TopSpin 4.5.0\n##OWNER= zhangsan\n##$USERA1= <lisi>\n##$PROBHD= <Z1234_0001>\n##$TD= 65536\n##END=\n";
    let shipped = |copy: &[u8]| {
        changed(&[Shipped {
            path: "E-1/1/acqus",
            lab,
            copy: Some(copy),
        }])
        .unwrap()
    };
    let masked = b"##TITLE= Parameter file, TopSpin 4.5.0\n##OWNER= XXXXXXXX\n##$USERA1= <XXXX>\n##$PROBHD= <Z1234_0001>\n##$TD= 65536\n##END=\n";
    assert!(shipped(masked).is_empty());
    let probe = b"##TITLE= Parameter file, TopSpin 4.5.0\n##OWNER= zhangsan\n##$USERA1= <lisi>\n##$PROBHD= <Z1234_0002>\n##$TD= 65536\n##END=\n";
    assert!(!shipped(probe).is_empty(), "a probe serial is no person");
}

#[test]
fn only_dollar_comments_may_follow_end() {
    let head = "##TITLE= Parameter file, TopSpin 4.5.0\n##$TD= 65536\n##END=\n";
    for tail in ["", "\n", "$$ hash MD5\n", "$$ /opt/topspin/data/1\n"] {
        let data = format!("{head}{tail}");
        parse_file("E-1/1/procs", data.as_bytes())
            .unwrap_or_else(|e| panic!("expected {tail:?} after ##END= to parse, got {e}"));
    }
    for tail in ["##$NS= 16\n", "##END=\n", "##TITLE= again\n", "stray\n"] {
        let data = format!("{head}{tail}");
        let Err(err) = parse_file("E-1/1/procs", data.as_bytes()) else {
            panic!("expected {tail:?} after ##END= to be refused");
        };
        assert!(err.to_string().contains("after ##END="), "{err}");
    }
}

#[test]
fn a_multibyte_character_across_the_sniffing_window_does_not_panic() {
    let head = b"##TITLE= Parameter file, TopSpin 4.5.0\n##$TI= <".to_vec();
    let mut data = head.clone();
    data.resize(511, b'a');
    data.extend_from_slice("\u{6837}>\n##END=\n".as_bytes());
    written::clean(&[("E-1/1/acqus", &data)])
        .unwrap_or_else(|e| panic!("expected the file to clean, got {e:?}"));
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
            let files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") {
                vec![(path, data.as_bytes())]
            } else {
                vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, data.as_bytes())]
            };
            assert!(
                written::clean(&files).is_err(),
                "{path} kept a line with {space:?}"
            );
        }
    }
}

#[test]
fn a_parameter_file_in_an_8bit_encoding_parses() {
    for text in [b"\xd6\xd0\xce\xc4".as_slice(), b"\x93a\x94", b"caf\xe9"] {
        let mut data = b"##TITLE= Parameter file\n##OWNER= ".to_vec();
        data.extend_from_slice(text);
        data.extend_from_slice(b"\n##$PROBHD= <");
        data.extend_from_slice(text);
        data.extend_from_slice(b">\n##$TD= 200\n##END=\n");
        let parsed = parse_file("E-1/1/acqus", &data).unwrap();
        assert!(
            parsed
                .strings
                .iter()
                .all(|s| data[s.start..s.end].is_ascii() || s.role.is_lab_text())
        );
        let values = written::read("mnova", "doc.mnova!1/acqus", &data).unwrap();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].value, text);
    }
}

#[test]
fn a_title_in_an_8bit_encoding_ships_as_written() {
    for text in [
        b"\xd6\xd0\xce\xc4\n".as_slice(),
        b"\x93a\x94\n",
        b"caf\xe9\n",
    ] {
        let parsed = parse_file("E-1/1/pdata/1/title", text).unwrap();
        assert_eq!(parsed.kind, BrukerFileKind::Title);
        let files = [
            ("E-1/1/acqus", MINIMAL_ACQUS),
            ("E-1/1/pdata/1/title", text),
        ];
        let cleaned = written::clean(&files).unwrap();
        let title = cleaned.iter().find(|c| c.index == 1).unwrap();
        assert!(title.changed.is_none());
    }
}

#[test]
fn topshimreport_accepts_topspin_45_status_lines_and_refuses_free_text() {
    let report = b"New TopShim run:\n\
D:/nmr_data/zhangsan/SAMPLE-1/1\n\
Performing tune after shimming\n\
tune lock level increase = 1.0\n\
tune lock level increase = 1.1\n\
TopShim3D::performShimming - MapMeasure::waitForEvent line 335: TopshimWaitForEvent failed\n\
TopShim1D::performShimming - Topshim1D::measureB0Maps2 failed during iteration 1:\n\
aborted\n\
TopshimLock::getLiftStatus - lift is on: please switch off for shimming\n\
Shim succeeded\n";
    let clean = clean_and_verify("E-1/1/topshimreport", report, BrukerFileKind::TopShimReport);
    let clean_str = std::str::from_utf8(&clean).unwrap();
    assert!(clean_str.contains("Performing tune after shimming\n"));
    assert!(clean_str.contains("tune lock level increase = 1.0\n"));
    assert!(clean_str.contains("tune lock level increase = 1.1\n"));
    assert!(clean_str.contains(
        "TopShim3D::performShimming - MapMeasure::waitForEvent line 335: TopshimWaitForEvent failed\n"
    ));
    assert!(clean_str.contains("aborted\n"));
    assert!(
        clean_str
            .contains("TopshimLock::getLiftStatus - lift is on: please switch off for shimming\n")
    );

    let must_refuse = [
        "Performing tune after shimming secret",
        "tune lock level increase = secret",
        "tune lock level increase = 1.0 zhangsan",
        "tune lock level increase =",
        "aborted by zhangsan",
        "TopShim3D::performShimming - MapMeasure::waitForEvent line abc: TopshimWaitForEvent failed",
        "TopShim3D::performShimming - MapMeasure::waitForEvent line 335: secret",
        "TopshimLock::getLiftStatus - lift is on: please switch off for shimming secret",
        "chemist note: sample 42",
    ];
    for line in must_refuse {
        let data = format!("New TopShim run:\n{line}\n");
        let files = [
            ("E-1/1/acqus", MINIMAL_ACQUS),
            ("E-1/1/topshimreport", data.as_bytes()),
        ];
        assert!(
            parse_file("E-1/1/topshimreport", data.as_bytes()).is_err(),
            "expected parse refusal for topshimreport line {line:?}"
        );
        assert!(
            written::clean(&files).is_err(),
            "expected clean refusal for topshimreport line {line:?}"
        );
    }
}
