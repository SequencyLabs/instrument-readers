//! JCAMP-DX 2D NMR export of a multidimensional experiment ([`NmrNd`]): every point of every row, the self-check, planted strings, and the goldens that nmrglue,
//! `jcamp` and jcampconverter read.
//!
//! Every fixture here is synthetic: integers and decimals from arithmetic alone, with made-up parameters.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use sequency_instruments::document::{
    FnMode, FrequencyAxis, IndirectAxis, Measurement, NmrNd, NmrParams, Nucleus, Part, Points,
    PulseProgram, Quadrant, Ser, Solvent, SpectrumNd,
};
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::jcamp_nmr::Withheld;
use sequency_instruments::export::jcamp_nmr_2d::{self, SER_NAME};
use sequency_instruments::export::{self, NotWritten};

const ID: &str = "prod_01h2e8kqvbfwea724h75qc655w-S1-01-03";
const UUID: u128 = 0x0188_9c89_df6b_7f1c_a388_9139_6ec3_14bc;

fn id() -> ExportId {
    ExportId::release_name(
        NameKind::Product,
        UUID,
        &[NamePart::Step(1), NamePart::Serial(1), NamePart::Serial(3)],
    )
}

/// Integers in `i32`, from arithmetic alone so that every platform writes the same file.
fn ints(n: usize, seed: i64) -> Vec<f64> {
    (0..n as i64)
        .map(|i| ((i * 7919 + seed) % 20011 - 10005) as f64 * 101.0)
        .collect()
}

/// The parts of `2rr`, `2ri`, `2ir` and `2ii`, F2 first.
const QUADRANTS: [[Part; 2]; 4] = [
    [Part::Real, Part::Real],
    [Part::Real, Part::Imaginary],
    [Part::Imaginary, Part::Real],
    [Part::Imaginary, Part::Imaginary],
];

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

/// The indirect axis of a `ser` of `size` rows acquired in `fn_mode`.
fn indirect(size: usize, fn_mode: FnMode, spectral_width_hz: f64) -> IndirectAxis {
    IndirectAxis {
        nucleus: Nucleus::from_table("13C"),
        observe_mhz: Some(100.622_830_6),
        spectral_width_hz,
        transmitter_offset_hz: Some(7_545.0),
        fn_mode,
        size,
    }
}

/// The States axis of the integer fixtures.
fn states(size: usize) -> IndirectAxis {
    indirect(size, FnMode::States, 16_666.666_666_666_7)
}

/// The `FnMODE` codes with a sourced row timing: QF, QSEQ, TPPI, States and States-TPPI. Undefined (0) and
/// echo-antiecho (6) have none.
const SOURCED: std::ops::RangeInclusive<i64> = 1..=5;

/// The draft's `n` for each `FnMODE` code 1 to 5, written out here rather than taken from the writer: 2 where the
/// acquisition takes two rows for each `1 / SW_h`.
const SW1_N: [f64; 5] = [1.0, 2.0, 2.0, 2.0, 2.0];

/// The draft's `##.ACQUISITION SCHEME` for each `FnMODE` code 0 to 6.
const SCHEMES: [Option<&str>; 7] = [
    None,
    Some("NOT PHASE SENSITIVE"),
    None,
    Some("TPPI"),
    Some("STATES"),
    Some("TPPI-STATES"),
    None,
];

/// How Bruker steps `d0` in each `FnMODE` code 1 to 5, from "Pulse Programming", TopSpin 2.1 version 2.1.1, section
/// 5.1: what `mc` divides `IN0` by at run time, and how many FIDs it acquires between `id0` statements. QSEQ and TPPI
/// halve it and step after every FID; States and States-TPPI step after every second FID; QF steps after every FID.
const MC: [(f64, usize); 5] = [(1.0, 1), (2.0, 1), (2.0, 1), (1.0, 2), (1.0, 2)];

/// The draft's `n` for a sourced mode, from [`SW1_N`].
fn n_of(mode: FnMode) -> f64 {
    SW1_N[(mode.code() - 1) as usize]
}

/// The `T1` of row `k` along `axis`: an even step of `1 / (n * SW_h)`.
fn t1(axis: &IndirectAxis, k: usize) -> f64 {
    k as f64 / (n_of(axis.fn_mode) * axis.spectral_width_hz)
}

/// An experiment of `ser` on `axis`, with the integer spectrum.
fn with_ser(ser: Ser, axis: IndirectAxis) -> NmrNd {
    NmrNd {
        ser: Some(ser),
        indirect: vec![axis],
        ..experiment()
    }
}

/// A `ser` of `rows` increments of `n` integer points, the extremes of `i32` at the start of the first row.
fn int_ser(rows: usize, n: usize) -> Ser {
    let mut real = ints(rows * n, 3);
    let mut imag = ints(rows * n, 11);
    real[0] = f64::from(i32::MAX);
    imag[0] = f64::from(i32::MIN);
    Ser {
        real: Points::F64(real),
        imag: Points::F64(imag),
        factor: 2.0_f64.powi(-3),
        dwell_s: 1.0 / 8_012.820_512_820_51,
    }
}

/// A `ser` of `f32` decimals, as a vendor that stores floats writes it, with tiny, signed-zero and long values.
fn float_ser() -> Ser {
    let decimals = |seed: i64| -> Vec<f32> {
        ints(2 * 9, seed)
            .into_iter()
            .map(|v| (v / 7.0) as f32)
            .collect()
    };
    let mut real = decimals(5);
    let mut imag = decimals(13);
    real[1] = 1.0e-7;
    real[2] = f32::MIN_POSITIVE;
    imag[1] = -0.0;
    imag[2] = 0.1;
    Ser {
        real: Points::F32(real),
        imag: Points::F32(imag),
        factor: 1.0,
        dwell_s: 0.000_05,
    }
}

fn axis(size: usize, first_ppm: f64, width_ppm: f64, reference_mhz: f64) -> FrequencyAxis {
    FrequencyAxis {
        size,
        first_hz: first_ppm * reference_mhz,
        spectral_width_hz: width_ppm * reference_mhz,
        reference_mhz,
    }
}

/// A processed spectrum of `rows` by `columns` integer points in every quadrant.
fn int_spectrum(rows: usize, columns: usize) -> SpectrumNd {
    SpectrumNd {
        axes: vec![
            axis(columns, 10.5, 10.0, 400.130_012),
            axis(rows, 165.0, 160.0, 100.612_769_3),
        ],
        factor: 32.0,
        quadrants: QUADRANTS
            .iter()
            .enumerate()
            .map(|(i, parts)| Quadrant {
                parts: parts.to_vec(),
                values: Points::F64(ints(rows * columns, 17 + i as i64 * 6)),
            })
            .collect(),
    }
}

/// A processed `2rr` of `f64` decimals, with huge, tiny and signed-zero values.
fn float_spectrum() -> SpectrumNd {
    let mut values: Vec<f64> = ints(3 * 7, 29).into_iter().map(|v| v / 3.0 + 0.5).collect();
    values[1] = 1.0e300;
    values[2] = -5.0e-324;
    values[3] = -0.0;
    values[4] = 1.0e-7;
    SpectrumNd {
        axes: vec![
            axis(7, 8.0, 6.0, 400.130_012),
            axis(3, 120.0, 100.0, 100.612_769_3),
        ],
        factor: 1.0,
        quadrants: vec![Quadrant {
            parts: QUADRANTS[0].to_vec(),
            values: Points::F64(values),
        }],
    }
}

fn experiment() -> NmrNd {
    NmrNd {
        ser: Some(int_ser(4, 48)),
        spectra: vec![int_spectrum(4, 40)],
        params: params(),
        indirect: vec![states(4)],
    }
}

fn float_experiment() -> NmrNd {
    NmrNd {
        ser: Some(float_ser()),
        spectra: vec![float_spectrum()],
        params: params(),
        indirect: vec![indirect(2, FnMode::Qf, 10_000.0)],
    }
}

/// The rows (F1) and columns (F2) of a 2D spectrum.
fn shape(s: &SpectrumNd) -> (usize, usize) {
    (s.axes[1].size, s.axes[0].size)
}

fn label<'a>(bytes: &'a [u8], name: &str) -> Option<&'a str> {
    let text = std::str::from_utf8(bytes).unwrap();
    let prefix = format!("##{name}=");
    text.lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .map(str::trim)
}

fn labels<'a>(bytes: &'a [u8], name: &str) -> Vec<&'a str> {
    let text = std::str::from_utf8(bytes).unwrap();
    let prefix = format!("##{name}=");
    text.lines()
        .filter_map(|l| l.strip_prefix(&prefix))
        .map(str::trim)
        .collect()
}

/// Each data block's values as printed, the X value of each line dropped.
fn blocks(bytes: &[u8]) -> Vec<Vec<String>> {
    let text = std::str::from_utf8(bytes).unwrap();
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut in_data = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("##") {
            in_data = rest.starts_with("DATA TABLE=");
            if in_data {
                out.push(Vec::new());
            }
        } else if in_data {
            let block = out.last_mut().unwrap();
            block.extend(line.split(' ').skip(1).map(str::to_owned));
        }
    }
    out
}

/// Row `k` of `points`, rows of `n`, each value as its stored type parses it back from `printed`.
fn same_row(printed: &[String], points: &Points, k: usize, n: usize) {
    assert_eq!(printed.len(), n);
    for (i, text) in printed.iter().enumerate() {
        match points {
            Points::F64(v) => assert_eq!(
                text.parse::<f64>().unwrap().to_bits(),
                v[k * n + i].to_bits(),
                "row {k} point {i}: {text}"
            ),
            Points::F32(v) => assert_eq!(
                text.parse::<f32>().unwrap().to_bits(),
                v[k * n + i].to_bits(),
                "row {k} point {i}: {text}"
            ),
        }
    }
}

/// Every `ser` point is written as stored, row by row, real page then imaginary page, and the counts match.
#[test]
fn ser_rows_equal_the_struct() {
    for (ser, axis) in [
        (int_ser(4, 48), states(4)),
        (int_ser(2, 1), states(2)),
        (int_ser(6, 200), states(6)),
        (int_ser(3, 5), indirect(3, FnMode::Qf, 1_000.0)),
        (int_ser(5, 3), indirect(5, FnMode::Tppi, 1_000.0)),
        (float_ser(), indirect(2, FnMode::Qf, 10_000.0)),
    ] {
        let e = with_ser(ser.clone(), axis.clone());
        let bytes = jcamp_nmr_2d::write_ser(&ser, &e, &id()).unwrap();
        let rows = axis.size;
        let n = ser.real.len() / rows;
        let pages = blocks(&bytes);
        assert_eq!(pages.len(), 2 * rows);
        for k in 0..rows {
            same_row(&pages[2 * k], &ser.real, k, n);
            same_row(&pages[2 * k + 1], &ser.imag, k, n);
        }
        assert_eq!(
            label(&bytes, "VAR_DIM"),
            Some(format!("{rows}, {n}, {n}, {n}").as_str())
        );
        assert_eq!(labels(&bytes, "NPOINTS").len(), 2 * rows);
        let page_values: Vec<f64> = labels(&bytes, "PAGE")
            .iter()
            .map(|p| p.strip_prefix("T1=").unwrap().parse().unwrap())
            .collect();
        let want: Vec<f64> = (0..rows).flat_map(|k| [t1(&axis, k); 2]).collect();
        assert_eq!(page_values, want);
        assert_eq!(
            label(&bytes, "FACTOR"),
            Some(format!("1, {}, {}, {}", ser.dwell_s, ser.factor, ser.factor).as_str())
        );
        assert_eq!(label(&bytes, "FIRST"), Some("0, 0, ,"));
        assert_eq!(
            label(&bytes, "LAST"),
            Some(
                format!(
                    "{}, {}, ,",
                    t1(&axis, rows - 1),
                    (n - 1) as f64 * ser.dwell_s
                )
                .as_str()
            )
        );
        assert_eq!(label(&bytes, "$TD"), Some((2 * n).to_string().as_str()));
        assert_eq!(label(&bytes, "$F1 TD"), Some(rows.to_string().as_str()));
    }
}

/// Every point of every quadrant is written as stored, one page per F1 row, on the spectrum's axes.
#[test]
fn quadrant_rows_equal_the_struct() {
    let e = experiment();
    let files = jcamp_nmr_2d::write(&e, &id()).unwrap();
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            SER_NAME,
            "spectrum-1-rr.jdx",
            "spectrum-1-ri.jdx",
            "spectrum-1-ir.jdx",
            "spectrum-1-ii.jdx"
        ]
    );
    let s = &e.spectra[0];
    let (rows, columns) = shape(s);
    let (f2, f1) = (&s.axes[0], &s.axes[1]);
    for (file, q) in files[1..].iter().zip(&s.quadrants) {
        let pages = blocks(&file.bytes);
        assert_eq!(pages.len(), rows);
        for (k, page) in pages.iter().enumerate() {
            same_row(page, &q.values, k, columns);
        }
        assert_eq!(
            label(&file.bytes, "$QUADRANT"),
            Some(q.suffix().to_uppercase().as_str())
        );
        let step = -f1.spectral_width_hz / rows as f64;
        let pages_hz: Vec<f64> = labels(&file.bytes, "PAGE")
            .iter()
            .map(|p| p.strip_prefix("F1=").unwrap().parse().unwrap())
            .collect();
        let want: Vec<f64> = (0..rows).map(|k| f1.first_hz + k as f64 * step).collect();
        assert_eq!(pages_hz, want);
        let number = |name: &str| label(&file.bytes, name).unwrap().parse::<f64>().unwrap();
        assert_eq!(number("$SF"), f2.reference_mhz);
        assert_eq!(number("$F1 SF"), f1.reference_mhz);
        assert_eq!(number("$OFFSET"), f2.first_hz / f2.reference_mhz);
        assert_eq!(number("$F1 OFFSET"), f1.first_hz / f1.reference_mhz);
        assert_eq!(number("$SW_p"), f2.spectral_width_hz);
        assert_eq!(number("$F1 SW_p"), f1.spectral_width_hz);
        assert_eq!(number("$SI"), columns as f64);
        assert_eq!(number("$F1 SI"), rows as f64);
        assert_eq!(label(&file.bytes, ".NUCLEUS"), Some("13C, 1H"));
        assert_eq!(label(&file.bytes, "$F1 FnMODE"), Some("4"));
        assert_eq!(label(&file.bytes, ".ACQUISITION SCHEME"), Some("STATES"));
        assert_eq!(
            label(&file.bytes, "FIRST"),
            Some(format!("{}, {},", f1.first_hz, f2.first_hz).as_str())
        );
        assert_eq!(
            label(&file.bytes, "LAST"),
            Some(
                format!(
                    "{}, {},",
                    want[rows - 1],
                    f2.first_hz + (columns - 1) as f64 * (-f2.spectral_width_hz / columns as f64)
                )
                .as_str()
            )
        );
    }
}

/// For every `FnMODE`, the draft's `SW1 = (VAR_DIM_T1 - 1) / (n * (LAST_T1 - FIRST_T1))`, computed from the written
/// attribute table, gives the written `$F1 SW_h`, and `##.ACQUISITION SCHEME` is the draft's term for the mode.
#[test]
fn sw1_from_the_attribute_table_equals_sw_h_for_every_fn_mode() {
    for code in SOURCED {
        let mode = FnMode::from_code(code).unwrap();
        for (rows, sw) in [(4, 16_666.666_666_666_7), (7, 5_032.2), (2, 250.0)] {
            let e = with_ser(int_ser(rows, 8), indirect(rows, mode, sw));
            let bytes = jcamp_nmr_2d::write_ser(e.ser.as_ref().unwrap(), &e, &id()).unwrap();
            let first_column = |name: &str| -> f64 {
                label(&bytes, name)
                    .unwrap()
                    .split(',')
                    .next()
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap()
            };
            let sw1 = (first_column("VAR_DIM") - 1.0)
                / (n_of(mode) * (first_column("LAST") - first_column("FIRST")));
            let sw_h: f64 = label(&bytes, "$F1 SW_h").unwrap().parse().unwrap();
            assert!(
                ((sw1 - sw_h) / sw_h).abs() < 1e-12,
                "FnMODE {code}, {rows} rows: SW1 {sw1}, SW_h {sw_h}"
            );
            assert_eq!(
                jcamp_nmr_2d::sw1_n(mode).map(|n| f64::from(n.value)),
                Some(n_of(mode))
            );
            let (divisor, fids_per_step) = MC[(code - 1) as usize];
            if rows % 2 == 0 {
                for nd0 in [1.0, 2.0] {
                    let in0 = 1.0 / (nd0 * sw);
                    let evolved = nd0 * (rows / fids_per_step) as f64 * in0 / divisor;
                    let written = rows as f64 * first_column("LAST") / (rows - 1) as f64;
                    assert!(
                        ((written - evolved) / evolved).abs() < 1e-12,
                        "FnMODE {code}, ND0 {nd0}: {rows} rows evolve {evolved} s under mc, the file spaces them {written} s"
                    );
                }
            }
            assert_eq!(label(&bytes, "$F1 FnMODE"), Some(code.to_string().as_str()));
            assert_eq!(label(&bytes, ".ACQUISITION SCHEME"), SCHEMES[code as usize]);
            assert_eq!(
                jcamp_nmr_2d::acquisition_scheme(mode).map(|e| e.value),
                SCHEMES[code as usize]
            );
        }
    }
}

/// An echo-antiecho or undefined experiment is withheld whole, its `ser` and its quadrants, since no cited source
/// gives how its evolution time steps.
#[test]
fn echo_antiecho_and_undefined_experiments_are_withheld_as_unsourced() {
    for code in [0, 6] {
        let mode = FnMode::from_code(code).unwrap();
        assert!(!SOURCED.contains(&code));
        assert_eq!(jcamp_nmr_2d::sw1_n(mode), None);
        assert_eq!(jcamp_nmr_2d::acquisition_scheme(mode), None);
        assert_eq!(SCHEMES[code as usize], None);
        let e = with_ser(int_ser(4, 8), indirect(4, mode, 16_666.666_666_666_7));
        assert_eq!(
            jcamp_nmr_2d::write_ser(e.ser.as_ref().unwrap(), &e, &id()),
            Err(Withheld::UnsourcedTiming)
        );
        let s = &e.spectra[0];
        assert_eq!(
            jcamp_nmr_2d::write_quadrant(s, &s.quadrants[0], &e, &id()),
            Err(Withheld::UnsourcedTiming)
        );
        assert_eq!(
            jcamp_nmr_2d::write(&e, &id()),
            Err(Withheld::UnsourcedTiming)
        );
        let spectra_only = NmrNd { ser: None, ..e };
        assert_eq!(
            export::write(&Measurement::NmrNd(Box::new(spectra_only)), &id()),
            Err(NotWritten::Nmr(Withheld::UnsourcedTiming))
        );
    }
    assert_eq!(FnMode::default(), FnMode::Undefined);
}

/// Two quadrants of one spectrum with the same parts would share a file name, so the writer refuses them.
#[test]
fn a_spectrum_with_a_part_twice_is_withheld() {
    let mut e = experiment();
    let rr = e.spectra[0].quadrants[0].clone();
    e.spectra[0].quadrants.push(rr);
    assert_eq!(jcamp_nmr_2d::write(&e, &id()), Err(Withheld::DuplicatePart));
    let s = &e.spectra[0];
    assert_eq!(
        jcamp_nmr_2d::write_quadrant(s, &s.quadrants[0], &e, &id()),
        Err(Withheld::DuplicatePart)
    );
    assert!(jcamp_nmr_2d::write_quadrant(s, &s.quadrants[1], &e, &id()).is_ok());
}

/// `Measurement::NmrNd` writes through `export::write`, and counts each `ser` point once and each quadrant as a
/// spectrum.
#[test]
fn the_measurement_writes_and_counts_its_files() {
    let m = Measurement::NmrNd(Box::new(experiment()));
    let files = export::write(&m, &id()).unwrap();
    assert_eq!(files.len(), 5);
    let c = m.counts();
    assert_eq!((c.fids, c.spectra), (1, 4));
    assert_eq!(c.points, 4 * 48 + 4 * 4 * 40);
    let no_data = NmrNd {
        indirect: vec![states(4)],
        ..NmrNd::default()
    };
    assert_eq!(
        export::write(&Measurement::NmrNd(Box::new(no_data)), &id()),
        Err(NotWritten::Nmr(Withheld::NoData))
    );
    assert_eq!(
        export::write(&Measurement::NmrNd(Box::default()), &id()),
        Err(NotWritten::Nmr(Withheld::Dimensions))
    );
}

/// Each file holds only our constants, the ID, numbers and closed-table entries, whatever the struct holds.
#[test]
fn only_our_constants_reach_the_files() {
    for e in [experiment(), float_experiment()] {
        for f in jcamp_nmr_2d::write(&e, &id()).unwrap() {
            assert_eq!(label(&f.bytes, "TITLE"), Some(ID));
            assert_eq!(label(&f.bytes, "ORIGIN"), Some("Sequency Labs"));
            assert_eq!(label(&f.bytes, "OWNER"), Some("Sequency Labs"));
            assert_eq!(label(&f.bytes, "NUM DIM"), Some("2"));
            assert!(f.bytes.iter().all(|b| b.is_ascii()));
            assert!(!f.bytes.windows(2).any(|w| w == b"$$"));
            let text = std::str::from_utf8(&f.bytes).unwrap();
            for line in text.lines().filter(|l| !l.starts_with("##")) {
                assert!(
                    line.bytes()
                        .all(|b| b.is_ascii_digit() || b"-. ".contains(&b)),
                    "{line}"
                );
            }
        }
    }
    let unknown = NmrNd {
        indirect: vec![IndirectAxis {
            nucleus: Nucleus::from_table("Zhang Wei"),
            ..states(4)
        }],
        ..experiment()
    };
    assert_eq!(FnMode::from_code(7), None);
    for f in jcamp_nmr_2d::write(&unknown, &id()).unwrap() {
        assert_eq!(label(&f.bytes, ".NUCLEUS"), None);
        assert_eq!(label(&f.bytes, "$F1 FnMODE"), Some("4"));
    }
}

/// The self-check refuses a file whose rows, points or labels differ from what the writer writes.
#[test]
fn the_self_check_refuses_an_edited_file() {
    let e = experiment();
    let files = jcamp_nmr_2d::write(&e, &id()).unwrap();
    for f in &files {
        jcamp_nmr_2d::self_check(&f.bytes, &id()).unwrap();
    }
    let ser = String::from_utf8(files[0].bytes.clone()).unwrap();
    let rr = String::from_utf8(files[1].bytes.clone()).unwrap();
    let last_page = |text: &str| {
        let at = text.rfind("##PAGE=").unwrap();
        let end = text.find("##END NTUPLES=").unwrap();
        format!("{}{}", &text[..at], &text[end..])
    };
    let edits: Vec<String> = vec![
        last_page(&ser),
        last_page(&rr),
        ser.replacen("##VAR_DIM= 4, 48, 48, 48", "##VAR_DIM= 5, 48, 48, 48", 1),
        ser.replacen("##VAR_DIM= 4, 48, 48, 48", "##VAR_DIM= 4, 48, 48", 1),
        rr.replacen("##VAR_DIM= 4, 40, 40", "##VAR_DIM= 4, 41, 41", 1),
        rr.replacen("##PAGE= F1=", "##PAGE= F1=Zhang", 1),
        rr.replacen("##PAGE= F1=", "##PAGE= N=", 1),
        ser.replacen("##.NUCLEUS= 13C, 1H", "##.NUCLEUS= 13C, 张伟", 1),
        ser.replacen("##$F1 FnMODE= 4", "##$F1 FnMODE= 9", 1),
        ser.replacen("##$F1 FnMODE= 4", "##$F1 FnMODE= 6", 1),
        ser.replacen("##$F1 FnMODE= 4", "##$F1 FnMODE= 0", 1),
        ser.replacen(
            "##.ACQUISITION SCHEME= STATES",
            "##.ACQUISITION SCHEME= Zhang",
            1,
        ),
        ser.replacen("##FIRST= 0, 0, ,", "##FIRST= 0, 0, Zhang,", 1),
        ser.replacen("##FIRST= 0, 0, ,", "##FIRST= 0, 0, , ,", 1),
        rr.replacen("##LAST= ", "##LAST= Zhang, ", 1),
        rr.replacen("##$QUADRANT= RR", "##$QUADRANT= NB-2401-A", 1),
        rr.replacen("##NUM DIM= 2", "##NUM DIM= 3", 1),
        rr.replacen("(F2++(Y..Y)), PROFILE", "(F2++(Y..Y)), Zhang", 1),
        ser.replacen("##$NS= 16\n", "##$NS= 16\nZhang Wei\n", 1),
    ];
    for edited in &edits {
        assert_ne!(edited, &ser, "an edit did not apply");
        assert_ne!(edited, &rr, "an edit did not apply");
        assert!(
            matches!(
                jcamp_nmr_2d::self_check(edited.as_bytes(), &id()),
                Err(Withheld::SelfCheck(_))
            ),
            "accepted:\n{}",
            &edited[..edited.len().min(900)]
        );
    }
}

/// An experiment that cannot be written whole is withheld, with a reason of the NMR writer's own.
#[test]
fn a_broken_experiment_is_withheld() {
    let e = experiment();
    let ser_with = |ser: Ser, axis: IndirectAxis| {
        let e = with_ser(ser, axis);
        jcamp_nmr_2d::write_ser(e.ser.as_ref().unwrap(), &e, &id())
    };
    assert_eq!(
        ser_with(int_ser(4, 8), states(6)),
        Err(Withheld::LengthMismatch)
    );
    let mut ser = int_ser(4, 8);
    ser.imag = Points::F64(vec![0.0; 31]);
    assert_eq!(ser_with(ser, states(4)), Err(Withheld::LengthMismatch));
    let mut ser = int_ser(4, 8);
    ser.real = Points::F32(vec![f32::NAN; 32]);
    assert_eq!(ser_with(ser, states(4)), Err(Withheld::NotFinite));
    let mut no_width = states(4);
    no_width.spectral_width_hz = 0.0;
    assert_eq!(
        ser_with(int_ser(4, 8), no_width.clone()),
        Err(Withheld::InvalidAxis)
    );
    let no_width = NmrNd {
        indirect: vec![no_width],
        ..experiment()
    };
    assert_eq!(
        jcamp_nmr_2d::write(&no_width, &id()),
        Err(Withheld::InvalidAxis)
    );
    assert_eq!(
        ser_with(int_ser(4, 8), states(0)),
        Err(Withheld::EmptyArray)
    );
    let three_d = NmrNd {
        indirect: vec![states(2), states(2)],
        ..experiment()
    };
    assert_eq!(
        jcamp_nmr_2d::write(&three_d, &id()),
        Err(Withheld::Dimensions)
    );
    let empty_three_d = NmrNd {
        indirect: vec![states(2), states(2)],
        ..NmrNd::default()
    };
    assert_eq!(
        jcamp_nmr_2d::write(&empty_three_d, &id()),
        Err(Withheld::Dimensions)
    );
    let mut s = int_spectrum(4, 8);
    s.axes[0].size = 16;
    assert_eq!(
        jcamp_nmr_2d::write_quadrant(&s, &s.quadrants[0], &e, &id()),
        Err(Withheld::LengthMismatch)
    );
    let mut s = int_spectrum(4, 8);
    s.axes[1].spectral_width_hz = -1.0;
    assert_eq!(
        jcamp_nmr_2d::write_quadrant(&s, &s.quadrants[0], &e, &id()),
        Err(Withheld::InvalidAxis)
    );
    let mut s = int_spectrum(4, 8);
    s.factor = 0.0;
    assert_eq!(
        jcamp_nmr_2d::write_quadrant(&s, &s.quadrants[0], &e, &id()),
        Err(Withheld::NotFinite)
    );
    let mut s = int_spectrum(2, 2);
    s.axes.push(axis(2, 50.0, 10.0, 40.0));
    s.quadrants[0].parts.push(Part::Real);
    assert_eq!(
        jcamp_nmr_2d::write_quadrant(&s, &s.quadrants[0], &e, &id()),
        Err(Withheld::Dimensions)
    );
}

/// A value's bits as hex: an `f64`'s 16 digits or an `f32`'s 8, which JSON readers in Python and JavaScript read
/// back exactly.
fn hex_rows(points: &Points, rows: usize) -> serde_json::Value {
    let n = points.len() / rows;
    let row = |k: usize| -> Vec<String> {
        match points {
            Points::F64(v) => v[k * n..(k + 1) * n]
                .iter()
                .map(|x| format!("{:016x}", x.to_bits()))
                .collect(),
            Points::F32(v) => v[k * n..(k + 1) * n]
                .iter()
                .map(|x| format!("{:08x}", x.to_bits()))
                .collect(),
        }
    };
    serde_json::json!((0..rows).map(row).collect::<Vec<_>>())
}

const fn stored_type(points: &Points) -> &'static str {
    match points {
        Points::F64(_) => "f64",
        Points::F32(_) => "f32",
    }
}

/// The goldens and what a reader should find in each: the stored type, the rows' axis values, the factor that
/// scales the stored values, and each data block's stored values in the file's order.
fn golden_cases() -> Vec<(String, Vec<u8>, serde_json::Value)> {
    let mut out = Vec::new();
    for (prefix, e) in [("int", experiment()), ("float", float_experiment())] {
        let files = jcamp_nmr_2d::write(&e, &id()).unwrap();
        let mut files = files.into_iter();
        if let Some(ser) = &e.ser {
            let f = files.next().unwrap();
            let axis = &e.indirect[0];
            let rows = axis.size;
            let blocks: Vec<serde_json::Value> = hex_rows(&ser.real, rows)
                .as_array()
                .unwrap()
                .iter()
                .zip(hex_rows(&ser.imag, rows).as_array().unwrap())
                .flat_map(|(r, i)| [r.clone(), i.clone()])
                .collect();
            out.push((
                format!("{prefix}-{}", f.name),
                f.bytes,
                serde_json::json!({
                    "data_type": "nD NMR FID",
                    "type": stored_type(&ser.real),
                    "rows": (0..rows).map(|k| t1(axis, k)).collect::<Vec<_>>(),
                    "columns": ser.real.len() / rows,
                    "x": [0.0, (ser.real.len() / rows - 1) as f64 * ser.dwell_s],
                    "x_reference_mhz": null,
                    "rows_reference_mhz": null,
                    "factor": ser.factor,
                    "blocks": blocks,
                }),
            ));
        }
        for s in &e.spectra {
            for q in &s.quadrants {
                let f = files.next().unwrap();
                let (rows, columns) = shape(s);
                let (f2, f1) = (&s.axes[0], &s.axes[1]);
                let step = -f1.spectral_width_hz / rows as f64;
                let last_x =
                    f2.first_hz + (columns - 1) as f64 * (-f2.spectral_width_hz / columns as f64);
                out.push((
                    format!("{prefix}-{}", f.name),
                    f.bytes,
                    serde_json::json!({
                        "data_type": "nD NMR SPECTRUM",
                        "type": stored_type(&q.values),
                        "rows": (0..rows).map(|k| f1.first_hz + k as f64 * step).collect::<Vec<_>>(),
                        "columns": columns,
                        "x": [f2.first_hz, last_x],
                        "x_reference_mhz": f2.reference_mhz,
                        "rows_reference_mhz": f1.reference_mhz,
                        "factor": s.factor,
                        "blocks": hex_rows(&q.values, rows),
                    }),
                ));
            }
        }
    }
    out
}

/// `tests/jcamp_nmr_2d` holds what the writer writes now, and what a reader should find in it, for
/// `tests/jcamp_nmr_2d/test_nmrglue_2d.py`, `tests/python/test_jcamp_reader.py` and
/// `tests/jcamp_nmr_2d/jcampconverter.test.mjs`. This writes them, then fails when that changed them: check the change
/// and commit it.
#[test]
fn goldens_are_current() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/jcamp_nmr_2d");
    let mut expected = serde_json::Map::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, bytes, want) in golden_cases() {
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
        "{stale:?} in tests/jcamp_nmr_2d were stale, so this test rewrote them: check the change and commit it"
    );
}
