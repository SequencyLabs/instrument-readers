//! JCAMP-DX NMR export: fidelity of every point, the self-check, planted strings and an independent parser.
//!
//! Every fixture here is synthetic: a decaying complex sinusoid and a Lorentzian line, with made-up parameters.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use sequency_instruments::document::{
    DetectionMode, Fid, FrequencyAxis, NmrExperiment, NmrParams, Nucleus, Points, PulseProgram,
    Solvent, Spectrum,
};
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::jcamp;
use sequency_instruments::export::jcamp_nmr::{self, FID_NAME, Withheld};

/// The release name of the TypeID specification's example UUID, as an analysis of step 1's first experiment.
const ID: &str = "prod_01h2e8kqvbfwea724h75qc655w-S1-01-03";
const UUID: u128 = 0x0188_9c89_df6b_7f1c_a388_9139_6ec3_14bc;

/// The `f64` values of points the fixtures build as `f64`.
fn v(p: &Points) -> &[f64] {
    match p {
        Points::F64(v) => v,
        Points::F32(_) => panic!("the 1D fixtures are f64"),
    }
}

fn vm(p: &mut Points) -> &mut Vec<f64> {
    match p {
        Points::F64(v) => v,
        Points::F32(_) => panic!("the 1D fixtures are f64"),
    }
}

fn id() -> ExportId {
    ExportId::release_name(
        NameKind::Product,
        UUID,
        &[NamePart::Step(1), NamePart::Serial(1), NamePart::Serial(3)],
    )
}

/// A decaying complex sinusoid stored as `i32` values, with the extremes of `i32` at its first points.
fn int_fid(n: usize) -> Fid {
    let mut real = Vec::with_capacity(n);
    let mut imag = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / 5000.0;
        let decay = (-t * 3.0).exp() * 2.0e9;
        real.push((decay * (t * 6283.0).cos()).round());
        imag.push((decay * (t * 6283.0).sin()).round());
    }
    real[0] = f64::from(i32::MAX);
    imag[0] = f64::from(i32::MIN);
    Fid {
        real: Points::F64(real),
        imag: Some(Points::F64(imag)),
        factor: 2.0_f64.powi(-3),
        dwell_s: 1.0 / 5000.0,
        mode: DetectionMode::Simultaneous,
    }
}

/// A FID stored as `f64` values that are not integers, including tiny and huge magnitudes.
fn float_fid(n: usize) -> Fid {
    let mut fid = int_fid(n);
    for (i, v) in vm(&mut fid.real).iter_mut().enumerate() {
        *v = *v / 7.0 + 1.0e-300 * i as f64;
    }
    for v in vm(fid.imag.as_mut().unwrap()) {
        *v = -*v * std::f64::consts::PI;
    }
    vm(&mut fid.real)[1] = 1.0e300;
    vm(fid.imag.as_mut().unwrap())[1] = -5.0e-324;
    fid.factor = 1.0;
    fid
}

/// A Lorentzian line stored as `i32` values, high frequency first.
fn spectrum(n: usize, with_imag: bool) -> Spectrum {
    let line = |i: usize| {
        let d = (i as f64 - n as f64 / 3.0) / 4.0;
        1.0e8 / (1.0 + d * d) - 1.0e3
    };
    let real = Points::F64((0..n).map(|i| line(i).round()).collect());
    let imag = with_imag
        .then(|| (0..n).map(|i| (-line(i) / 2.0).round()).collect())
        .map(Points::F64);
    Spectrum {
        real,
        imag,
        factor: 2.0_f64.powi(5),
        axis: FrequencyAxis {
            size: n,
            first_hz: 12.5 * 400.13,
            spectral_width_hz: 16.0 * 400.13,
            reference_mhz: 400.130_012,
        },
        phc0_deg: Some(-87.25),
        phc1_deg: Some(12.0),
    }
}

fn params() -> NmrParams {
    NmrParams {
        nucleus: Nucleus::from_table("1H"),
        observe_mhz: Some(400.132_470_9),
        base_mhz: Some(400.13),
        spectral_width_hz: Some(8_012.820_512_820_51),
        transmitter_offset_hz: Some(2470.97),
        solvent: Solvent::from_table("CDCl3"),
        temperature_k: Some(298.1),
        pulse_program: PulseProgram::from_table("zg30"),
        group_delay: Some(76.0),
        decim: Some(1664.0),
        dspfvs: Some(23),
        scans: Some(16),
        dummy_scans: Some(2),
        receiver_gain: Some(101.0),
        relaxation_delay_s: Some(1.0),
    }
}

fn experiment() -> NmrExperiment {
    NmrExperiment {
        fid: Some(int_fid(4096)),
        spectra: vec![spectrum(2048, true), spectrum(512, false)],
        params: params(),
    }
}

/// The pages of a written file: each `##NPOINTS` and the values of the data block after it, X values dropped.
fn read_pages(bytes: &[u8]) -> Vec<(usize, Vec<f64>)> {
    let text = std::str::from_utf8(bytes).unwrap();
    let mut out: Vec<(usize, Vec<f64>)> = Vec::new();
    let mut npoints = 0;
    let mut in_data = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("##") {
            let (label, value) = rest.split_once('=').unwrap();
            in_data = matches!(label, "XYDATA" | "DATA TABLE");
            if label == "NPOINTS" {
                npoints = value.trim().parse().unwrap();
            }
            if in_data {
                out.push((npoints, Vec::new()));
            }
        } else if in_data {
            let page = &mut out.last_mut().unwrap().1;
            page.extend(line.split(' ').skip(1).map(|v| v.parse::<f64>().unwrap()));
        }
    }
    out
}

fn label<'a>(bytes: &'a [u8], name: &str) -> Option<&'a str> {
    let text = std::str::from_utf8(bytes).unwrap();
    let prefix = format!("##{name}=");
    text.lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .map(str::trim)
}

fn same_bits(written: &[f64], stored: &[f64]) {
    assert_eq!(written.len(), stored.len());
    for (i, (w, s)) in written.iter().zip(stored).enumerate() {
        assert_eq!(
            w.to_bits(),
            s.to_bits(),
            "point {i}: wrote {w}, struct holds {s}"
        );
    }
}

/// A FID of real points, as Bruker `AQ_mod` `qf` or `qseq` samples it, is one `XYDATA` page of its stored values, in
/// seconds, with `$TD` equal to its point count.
#[test]
fn a_fid_of_real_points_is_one_xydata_page() {
    let mut fid = float_fid(33);
    fid.imag = None;
    fid.dwell_s = 1.0 / 10_000.0;
    let bytes = jcamp_nmr::write_fid(&fid, &params(), &id()).unwrap();
    let pages = read_pages(&bytes);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].0, 33);
    same_bits(&pages[0].1, v(&fid.real));
    assert_eq!(label(&bytes, "DATA TYPE"), Some("NMR FID"));
    assert_eq!(label(&bytes, "$TD"), Some("33"));
    assert_eq!(label(&bytes, "XUNITS"), Some("SECONDS"));
    assert_eq!(label(&bytes, "NTUPLES"), None);
}

/// `##.ACQUISITION MODE=` names how the points were detected, for a complex and a real FID alike.
#[test]
fn a_fid_names_its_acquisition_mode() {
    for (mode, imag, name) in [
        (DetectionMode::Simultaneous, true, "SIMULTANEOUS"),
        (DetectionMode::Sequential, false, "SEQUENTIAL"),
        (DetectionMode::Single, false, "SINGLE"),
    ] {
        let mut fid = int_fid(16);
        fid.mode = mode;
        if !imag {
            fid.imag = None;
        }
        let bytes = jcamp_nmr::write_fid(&fid, &params(), &id()).unwrap();
        assert_eq!(label(&bytes, ".ACQUISITION MODE"), Some(name));
    }
}

/// Every FID point the writer emits equals the struct's stored value, page by page, and the counts match.
#[test]
fn fid_values_and_counts_equal_the_struct() {
    for fid in [int_fid(4096), int_fid(1), float_fid(777)] {
        let bytes = jcamp_nmr::write_fid(&fid, &params(), &id()).unwrap();
        let pages = read_pages(&bytes);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].0, fid.real.len());
        assert_eq!(pages[1].0, fid.imag.as_ref().unwrap().len());
        same_bits(&pages[0].1, v(&fid.real));
        same_bits(&pages[1].1, v(fid.imag.as_ref().unwrap()));
        let n = fid.real.len();
        assert_eq!(
            label(&bytes, "VAR_DIM"),
            Some(format!("{n}, {n}, {n}, 2").as_str())
        );
        let factor = label(&bytes, "FACTOR").unwrap();
        let factors: Vec<f64> = factor.split(", ").map(|v| v.parse().unwrap()).collect();
        assert_eq!(factors, [fid.dwell_s, fid.factor, fid.factor, 1.0]);
    }
}

/// Every spectrum point equals the struct's, unscaled and undownsampled, in both layouts.
#[test]
fn spectrum_values_and_counts_equal_the_struct() {
    let only_real = spectrum(32768, false);
    let bytes = jcamp_nmr::write_spectrum(&only_real, &params(), &id()).unwrap();
    assert_eq!(label(&bytes, "DATA CLASS"), Some("XYDATA"));
    assert_eq!(label(&bytes, "YFACTOR"), Some("32"));
    let pages = read_pages(&bytes);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].0, 32768);
    same_bits(&pages[0].1, v(&only_real.real));

    let complex = spectrum(2049, true);
    let bytes = jcamp_nmr::write_spectrum(&complex, &params(), &id()).unwrap();
    assert_eq!(label(&bytes, "NTUPLES"), Some("NMR SPECTRUM"));
    let pages = read_pages(&bytes);
    assert_eq!(pages.len(), 2);
    same_bits(&pages[0].1, v(&complex.real));
    same_bits(&pages[1].1, v(complex.imag.as_ref().unwrap()));
}

/// `write` gives the FID and the spectrum under this module's names, with only our constants as text.
#[test]
fn an_experiment_writes_both_files_with_our_constants() {
    let files = jcamp_nmr::write(&experiment(), &id()).unwrap();
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, [FID_NAME, "spectrum-1.jdx", "spectrum-2.jdx"]);
    for f in &files {
        assert_eq!(label(&f.bytes, "TITLE"), Some(ID));
        assert_eq!(label(&f.bytes, "ORIGIN"), Some(jcamp_nmr::ORIGIN));
        assert_eq!(label(&f.bytes, "OWNER"), Some(jcamp_nmr::OWNER));
        assert_eq!(label(&f.bytes, ".OBSERVE NUCLEUS"), Some("^1H"));
        assert_eq!(label(&f.bytes, ".SOLVENT NAME"), Some("CDCl3"));
        assert_eq!(label(&f.bytes, ".PULSE SEQUENCE"), Some("zg30"));
        assert_eq!(label(&f.bytes, "$GRPDLY"), Some("76"));
        assert_eq!(label(&f.bytes, "$SFO1"), Some("400.1324709"));
        assert!(f.bytes.iter().all(|b| b.is_ascii()));
    }
}

/// A parameter that is absent or not finite is left out, never written as text.
#[test]
fn an_untyped_parameter_is_left_out() {
    let mut p = NmrParams {
        observe_mhz: Some(f64::NAN),
        temperature_k: Some(f64::INFINITY),
        ..NmrParams::default()
    };
    p.scans = Some(8);
    let bytes = jcamp_nmr::write_fid(&int_fid(16), &p, &id()).unwrap();
    assert_eq!(label(&bytes, "$NS"), Some("8"));
    for absent in [
        ".OBSERVE FREQUENCY",
        "TEMPERATURE",
        "$TE",
        ".SOLVENT NAME",
        ".PULSE SEQUENCE",
    ] {
        assert_eq!(label(&bytes, absent), None, "{absent}");
    }
}

/// The ID is the release's name, spelled from the UUID and numbers alone, as `TypeID.from_uuid` and the release spell it.
#[test]
fn the_id_is_the_release_name() {
    assert_eq!(id().as_str(), ID);
    let lot = ExportId::release_name(
        NameKind::ResultSet,
        u128::MAX,
        &[NamePart::Lot(7), NamePart::Serial(12)],
    );
    assert_eq!(lot.as_str(), "rset_7zzzzzzzzzzzzzzzzzzzzzzzzz-7-12");
    assert_eq!(
        ExportId::release_name(NameKind::Product, 0, &[]).as_str(),
        "prod_00000000000000000000000000"
    );
}

/// Strings a lab types: a name, a notebook code, Chinese, full-width digits, a path, a comment and a forged label.
const PLANTED: &[&str] = &[
    "Zhang Wei",
    "NB-2401-A",
    "张伟",
    "１２３",
    "/opt/data/NB-2401-A/10",
    "$$ Zhang Wei",
    "CDCl3 NB-2401-A",
    "zg30\n##OWNER= Zhang Wei",
    "1H 张伟",
    "CDCl3\u{FF10}",
    "",
    " zg30",
    "off",
];

/// Every string slot rejects every planted string, so none can reach the output.
#[test]
fn planted_strings_reach_no_slot() {
    for s in PLANTED {
        assert_eq!(Nucleus::from_table(s), None, "{s:?}");
        assert_eq!(Solvent::from_table(s), None, "{s:?}");
        assert_eq!(PulseProgram::from_table(s), None, "{s:?}");
    }
    let mut p = params();
    for s in PLANTED {
        p.nucleus = Nucleus::from_table(s);
        p.solvent = Solvent::from_table(s);
        p.pulse_program = PulseProgram::from_table(s);
        let exp = NmrExperiment {
            params: p.clone(),
            ..experiment()
        };
        for f in jcamp_nmr::write(&exp, &id()).unwrap() {
            let text = String::from_utf8(f.bytes).unwrap();
            for planted in PLANTED.iter().filter(|s| !s.is_empty() && **s != "off") {
                assert!(!text.contains(planted), "{planted:?} in {}", f.name);
            }
            for word in ["Zhang", "NB-", "张", "１", "/opt", "$$"] {
                assert!(!text.contains(word), "{word:?} in {}", f.name);
            }
        }
    }
}

/// The self-check refuses a file with any text that is not a number, one of our constants or the ID.
#[test]
fn the_self_check_refuses_planted_text() {
    let good = jcamp_nmr::write_fid(&int_fid(64), &params(), &id()).unwrap();
    jcamp_nmr::self_check(&good, &id()).unwrap();
    let text = String::from_utf8(good).unwrap();
    let edits: Vec<String> = vec![
        text.replacen("##ORIGIN= Sequency Labs", "##ORIGIN= Zhang Wei", 1),
        text.replacen("##OWNER= Sequency Labs", "##OWNER= NB-2401-A", 1),
        text.replacen(&format!("##TITLE= {ID}"), "##TITLE= NB-2401-A", 1),
        text.replacen("##$NS= 16", "##$NS= 16 Zhang", 1),
        text.replacen("##$NS= 16", "##$NS= １６", 1),
        text.replacen("##$NS= 16", "##$NS= inf", 1),
        text.replacen("##$NS= 16", "##$NAME= Zhang", 1),
        text.replacen("##.SOLVENT NAME= CDCl3", "##.SOLVENT NAME= 张伟", 1),
        text.replacen("##.PULSE SEQUENCE= zg30", "##.PULSE SEQUENCE= NB-2401-A", 1),
        text.replacen("##.OBSERVE NUCLEUS= ^1H", "##.OBSERVE NUCLEUS= ^off", 1),
        text.replacen("##$NS= 16", "##$NS= 16$$ Zhang", 1),
        text.replacen("##$NS= 16\n", "##$NS= 16\nZhang Wei\n", 1),
        text.replacen("##PAGE= N=2", "##PAGE= N=2\n0 1", 1),
        text.replacen("##END=\n", "##END=\n##TITLE= x\n", 1),
        text.replacen("##END=\n", "", 1),
        text.replacen("##END=\n", "##END=", 1),
    ];
    for edited in &edits {
        assert_ne!(edited, &text, "an edit did not apply");
        assert!(
            matches!(
                jcamp_nmr::self_check(edited.as_bytes(), &id()),
                Err(Withheld::SelfCheck(_))
            ),
            "accepted:\n{}",
            &edited[..edited.len().min(600)]
        );
    }
    let mut lines: Vec<&str> = text.lines().collect();
    let last_data = lines.iter().rposition(|l| !l.starts_with("##")).unwrap();
    let dropped = lines[last_data].rsplit_once(' ').unwrap().0.to_owned();
    lines[last_data] = &dropped;
    let short = lines.join("\n") + "\n";
    assert_eq!(
        jcamp_nmr::self_check(short.as_bytes(), &id()),
        Err(Withheld::SelfCheck(
            "a data block's count differs from NPOINTS"
        ))
    );
}

/// An experiment that cannot be written whole is withheld, with a reason of this module's own.
#[test]
fn a_broken_experiment_is_withheld() {
    let p = params();
    let mut fid = int_fid(8);
    vm(fid.imag.as_mut().unwrap()).pop();
    assert_eq!(
        jcamp_nmr::write_fid(&fid, &p, &id()),
        Err(Withheld::LengthMismatch)
    );
    let mut fid = int_fid(8);
    vm(&mut fid.real)[3] = f64::NAN;
    assert_eq!(
        jcamp_nmr::write_fid(&fid, &p, &id()),
        Err(Withheld::NotFinite)
    );
    let mut fid = int_fid(8);
    fid.factor = 0.0;
    assert_eq!(
        jcamp_nmr::write_fid(&fid, &p, &id()),
        Err(Withheld::NotFinite)
    );
    let mut fid = int_fid(8);
    fid.dwell_s = 0.0;
    assert_eq!(
        jcamp_nmr::write_fid(&fid, &p, &id()),
        Err(Withheld::InvalidAxis)
    );
    let empty = Fid {
        real: Points::F64(vec![]),
        imag: Some(Points::F64(vec![])),
        factor: 1.0,
        dwell_s: 1.0,
        mode: DetectionMode::Simultaneous,
    };
    assert_eq!(
        jcamp_nmr::write_fid(&empty, &p, &id()),
        Err(Withheld::EmptyArray)
    );
    let mut s = spectrum(8, true);
    s.axis.spectral_width_hz = -1.0;
    assert_eq!(
        jcamp_nmr::write_spectrum(&s, &p, &id()),
        Err(Withheld::InvalidAxis)
    );
    let mut s = spectrum(8, true);
    s.axis.size = 9;
    assert_eq!(
        jcamp_nmr::write_spectrum(&s, &p, &id()),
        Err(Withheld::LengthMismatch)
    );
    let mut s = spectrum(8, true);
    s.axis.first_hz = f64::INFINITY;
    assert_eq!(
        jcamp_nmr::write_spectrum(&s, &p, &id()),
        Err(Withheld::NotFinite)
    );
    let mut s = spectrum(8, false);
    vm(&mut s.real)[0] = 1.0e308;
    s.factor = 1.0e10;
    assert_eq!(
        jcamp_nmr::write_spectrum(&s, &p, &id()),
        Err(Withheld::NotFinite)
    );
    assert_eq!(
        jcamp_nmr::write(&NmrExperiment::default(), &id()),
        Err(Withheld::NoData)
    );
}

/// Every number prints as a positional decimal, with no exponent, so that parsing it gives back the same `f64`.
#[test]
fn numbers_round_trip_exactly() {
    for v in [
        0.0,
        -0.5,
        1.0e-300,
        1.0e-7,
        5.0e-324,
        f64::MAX,
        -f64::MAX,
        9_007_199_254_740_991.0,
        9_007_199_254_740_993.0,
        0.1,
        1.0 / 3.0,
        -2_147_483_648.0,
        -0.0,
    ] {
        let text = jcamp::format_f64(v);
        assert!(
            text.bytes()
                .all(|b| b.is_ascii_digit() || b"-.".contains(&b)),
            "{text}"
        );
        assert_eq!(
            text.parse::<f64>().unwrap().to_bits(),
            v.to_bits(),
            "{text}"
        );
    }
}

/// Each file states the counts and axis of its own arrays: `$TD` and `$SI` equal its `NPOINTS`, and its spectrum
/// parameters are those of the spectrum it holds.
#[test]
fn each_file_states_its_own_counts_and_axis() {
    let mut second = spectrum(512, false);
    second.axis.reference_mhz = 400.2;
    second.axis.first_hz = 10.0 * 400.2;
    second.phc0_deg = None;
    let exp = NmrExperiment {
        fid: Some(int_fid(4096)),
        spectra: vec![spectrum(2048, true), second],
        params: params(),
    };
    let files = jcamp_nmr::write(&exp, &id()).unwrap();
    assert_eq!(label(&files[0].bytes, "$TD"), Some("8192"));
    assert_eq!(label(&files[0].bytes, "$SI"), None);
    assert_eq!(
        label(&files[0].bytes, ".OBSERVE FREQUENCY"),
        Some("400.1324709")
    );
    for (file, s) in files[1..].iter().zip(&exp.spectra) {
        let n = s.real.len();
        assert_eq!(label(&file.bytes, "$SI"), Some(n.to_string().as_str()));
        assert_eq!(label(&file.bytes, "NPOINTS"), Some(n.to_string().as_str()));
        assert_eq!(label(&file.bytes, "$TD"), None);
        let number = |name: &str| label(&file.bytes, name).map(|v| v.parse::<f64>().unwrap());
        assert_eq!(number(".OBSERVE FREQUENCY"), Some(s.axis.reference_mhz));
        assert_eq!(number("$SF"), Some(s.axis.reference_mhz));
        assert_eq!(
            number("$OFFSET"),
            Some(s.axis.first_hz / s.axis.reference_mhz)
        );
        assert_eq!(number("$PHC0"), s.phc0_deg);
    }
    let real_only = &files[2].bytes;
    let delta = -16.0 * 400.13 / 512.0;
    let number = |name: &str| label(real_only, name).unwrap().parse::<f64>().unwrap();
    assert_eq!(number("FIRSTX"), 10.0 * 400.2);
    assert_eq!(number("DELTAX"), delta);
    assert_eq!(number("LASTX"), 10.0 * 400.2 + 511.0 * delta);
    assert_x_column(real_only, |i| 10.0 * 400.2 + i as f64 * delta);

    let complex = &files[1].bytes;
    let s = &exp.spectra[0];
    let delta = -s.axis.spectral_width_hz / 2048.0;
    let list = |name: &str| -> Vec<f64> {
        label(complex, name)
            .unwrap()
            .split(", ")
            .map(|v| v.parse().unwrap())
            .collect()
    };
    assert_eq!(list("FIRST")[0], s.axis.first_hz);
    assert_eq!(list("LAST")[0], s.axis.first_hz + 2047.0 * delta);
    assert_eq!(list("FIRST")[1], v(&s.real)[0] * s.factor);
    assert_eq!(
        list("LAST")[2],
        v(s.imag.as_ref().unwrap())[2047] * s.factor
    );
    assert_x_column(complex, |i| s.axis.first_hz + i as f64 * delta);

    let fid = exp.fid.as_ref().unwrap();
    let factors = list_of(&files[0].bytes, "FACTOR");
    assert_eq!(list_of(&files[0].bytes, "LAST")[0], 4095.0 * fid.dwell_s);
    assert_x_column(&files[0].bytes, |i| i as f64);
    assert_eq!(factors[0], fid.dwell_s);
}

fn list_of(bytes: &[u8], name: &str) -> Vec<f64> {
    label(bytes, name)
        .unwrap()
        .split(", ")
        .map(|v| v.parse().unwrap())
        .collect()
}

/// Each data line starts with the X of its first value, in units of the X factor: `x(i)` for the line's first point.
fn assert_x_column(bytes: &[u8], x: impl Fn(usize) -> f64) {
    let text = std::str::from_utf8(bytes).unwrap();
    let mut in_data = false;
    let mut i = 0;
    let mut lines = 0;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("##") {
            in_data = rest.starts_with("XYDATA=") || rest.starts_with("DATA TABLE=");
            i = 0;
        } else if in_data {
            let mut items = line.split(' ');
            let written: f64 = items.next().unwrap().parse().unwrap();
            assert_eq!(written, x(i), "line {lines}");
            i += items.count();
            lines += 1;
        }
    }
    assert!(lines > 1);
}

/// Integers in `i32`, from arithmetic alone so that every platform writes the same file.
fn ints(n: usize, seed: i64) -> Vec<f64> {
    (0..n as i64)
        .map(|i| ((i * 7919 + seed) % 20011 - 10005) as f64 * 101.0)
        .collect()
}

/// The files `tests/jcamp_nmr/test_nmrglue.py` reads with nmrglue, and what it should find in each: the axis
/// (observe frequency, nmrglue's width, first X and size) and the arrays scaled by their factors.
fn nmrglue_cases() -> Vec<(String, Vec<u8>, serde_json::Value)> {
    let p = params();
    let scaled = |v: &[f64], f: f64| v.iter().map(|x| x * f).collect::<Vec<f64>>();
    let mut out = Vec::new();
    let mut fids = vec![
        Fid {
            real: Points::F64(ints(256, 3)),
            imag: Some(Points::F64(ints(256, 11))),
            factor: 2.0_f64.powi(-3),
            dwell_s: 1.0 / 5000.0,
            mode: DetectionMode::Simultaneous,
        },
        Fid {
            real: Points::F64(vec![f64::from(i32::MAX)]),
            imag: Some(Points::F64(vec![f64::from(i32::MIN)])),
            factor: 4.0,
            dwell_s: 1.0 / 5000.0,
            mode: DetectionMode::Simultaneous,
        },
    ];
    let mut floats = fids[0].clone();
    vm(&mut floats.real).truncate(33);
    vm(floats.imag.as_mut().unwrap()).truncate(33);
    for (i, v) in vm(&mut floats.real).iter_mut().enumerate() {
        *v = *v / 7.0 + 1.0e-300 * i as f64;
    }
    vm(&mut floats.real)[1] = 1.0e300;
    vm(floats.imag.as_mut().unwrap())[1] = -5.0e-324;
    vm(floats.imag.as_mut().unwrap())[2] = -0.0;
    vm(&mut floats.real)[3] = 1.0e-7;
    floats.factor = 1.0;
    fids.push(floats);
    for (i, fid) in fids.iter().enumerate() {
        let n = fid.real.len() as f64;
        out.push((
            format!("fid-{i}.jdx"),
            jcamp_nmr::write_fid(fid, &p, &id()).unwrap(),
            serde_json::json!({
                "axis": [p.observe_mhz.unwrap(), (n - 1.0) * fid.dwell_s, 0.0, n],
                "arrays": [scaled(v(&fid.real), fid.factor), scaled(v(fid.imag.as_ref().unwrap()), fid.factor)],
            }),
        ));
    }
    let made_up = |n: usize, with_imag: bool| Spectrum {
        real: Points::F64(ints(n, 5)),
        imag: with_imag.then(|| Points::F64(ints(n, 17))),
        ..spectrum(n, false)
    };
    for (i, s) in [made_up(1024, false), made_up(129, true)]
        .iter()
        .enumerate()
    {
        let mut arrays = vec![scaled(v(&s.real), s.factor)];
        if let Some(imag) = &s.imag {
            arrays.push(scaled(v(imag), s.factor));
        }
        let n = s.real.len() as f64;
        let last = s.axis.first_hz + (n - 1.0) * (-s.axis.spectral_width_hz / n);
        out.push((
            format!("spectrum-{i}.jdx"),
            jcamp_nmr::write_spectrum(s, &p, &id()).unwrap(),
            serde_json::json!({
                "axis": [s.axis.reference_mhz, (last - s.axis.first_hz).abs(), s.axis.first_hz, n],
                "arrays": arrays,
            }),
        ));
    }
    out
}

/// `tests/jcamp_nmr` holds what the writer writes now, and what nmrglue should read from it, for
/// `tests/jcamp_nmr/test_nmrglue.py`. This writes them, then fails when that changed them: check the change and commit
/// it.
#[test]
fn nmrglue_cases_are_current() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/jcamp_nmr");
    let mut expected = serde_json::Map::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, bytes, want) in nmrglue_cases() {
        expected.insert(name.clone(), want);
        files.push((name, bytes));
    }
    let json = serde_json::to_string_pretty(&expected).unwrap() + "\n";
    files.push(("expected.json".to_owned(), json.into_bytes()));
    let mut stale = Vec::new();
    for (name, bytes) in files {
        let path = dir.join(&name);
        if std::fs::read(&path).ok().as_deref() != Some(bytes.as_slice()) {
            std::fs::write(&path, bytes).unwrap();
            stale.push(name);
        }
    }
    assert!(
        stale.is_empty(),
        "{stale:?} in tests/jcamp_nmr were stale, so this test rewrote them: check the change and commit it"
    );
}
