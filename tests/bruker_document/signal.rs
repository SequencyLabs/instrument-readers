//! The `fid`, `ser` and processed spectra decode at the sizes, storage and positions their headers declare, and a file that disagrees is refused.

use super::*;

/// `acqus` `TD` 200 declares one row of 100 complex points, padded to 1024 bytes, and `NC` 2 scales each by 4. Each
/// `procs` `SI` declares its spectrum's points, and `NC_proc` -1 halves them; spectra come in name order.
#[test]
fn one_d_fid_and_every_procno_decode_at_the_counts_their_headers_declare() {
    let Decoded {
        document: doc,
        review,
    } = decoded(&one_d()).unwrap();

    let acq = doc.acquisition.as_ref().unwrap();
    assert_eq!(acq.axes.len(), 1);
    let axis = &acq.axes[0];
    assert_eq!(axis.nucleus, Some(Named::Constant("1H")));
    assert_eq!(axis.td.map(|q| q.value()), Some(Value::Int(200)));
    assert_eq!(axis.sfo1.unwrap().as_f64(), 600.1337005);
    assert_eq!(axis.sw_h.unwrap().as_f64(), 12335.5);
    assert_eq!(axis.o1.unwrap().as_f64(), 3700.5);
    assert_eq!(acq.pulse_program, Some(Named::Constant("zg30")));
    assert_eq!(acq.solvent, Some(Named::Constant("CDCl3")));
    assert_eq!(
        slot(&review, acq.instrument.as_ref()).as_deref(),
        Some("spect")
    );
    assert_eq!(acq.temperature.unwrap().as_f64(), 298.1);
    assert_eq!(acq.relaxation_delay(), Some(1.5));
    let delays: Vec<f64> = acq.delays.iter().flatten().map(|d| d.as_f64()).collect();
    assert_eq!(delays, [0.0, 1.5, 0.002, 0.0]);
    assert_eq!(acq.group_delay.unwrap().as_f64(), 67.98);
    assert_eq!(acq.scans.map(|q| q.value()), Some(Value::Int(16)));
    assert_eq!(acq.acquisition_mode, Some(AcquisitionMode::Dqd));
    assert_eq!(<Temperature as Quantity>::UNIT, Some(Unit::Kelvin));
    assert!(Scalar::<Temperature>::decimal(1000.5).is_err());

    let fid = doc.fid.as_ref().unwrap();
    assert_eq!(fid.kind, FidKind::Fid);
    assert_eq!(fid.rows, 1);
    assert_eq!(fid.points_per_row, 100);
    assert_eq!(fid.points.len(), 100);
    assert_eq!(fid.row_bytes, 1024);
    assert_eq!(fid.storage.number_type, PdataType::Int32);
    assert_eq!(fid.storage.exponent, Some(2));
    assert!(doc.dropped().iter().all(|d| d.region.file != FileIndex(1)));
    assert_eq!(fid.td_source, TdSource::Acqus);
    assert_eq!(fid.storage.factor(), 4.0);
    assert_eq!(complex(fid)[0], Complex { re: 0.0, im: 1.0 });
    assert_eq!(
        complex(fid)[99],
        Complex {
            re: 198.0,
            im: 199.0
        }
    );

    assert_eq!(doc.processings.len(), 2);
    let p1 = &doc.processings[0];
    assert_eq!(p1.procno, 1);
    assert_eq!(
        slot(&review, p1.title.as_ref()).as_deref(),
        Some("a title\n")
    );
    assert_eq!(p1.spectra.len(), 2);
    assert_eq!(p1.spectra[0].parts, vec![Part::Imaginary]);
    assert_eq!(p1.spectra[0].shape, vec![8]);
    assert_eq!(p1.storage.factor(), 0.5);
    assert_eq!(p1.spectra[0].values[7], -16.0);
    assert_eq!(p1.spectra[1].parts, vec![Part::Real]);
    assert_eq!(
        p1.spectra[1].values,
        vec![2.0, 4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0]
    );
    assert_eq!(p1.axes[0].nucleus, Some(Named::Constant("1H")));
    assert_eq!(p1.axes[0].offset.unwrap().as_f64(), 12.5);

    let p2 = &doc.processings[1];
    assert_eq!(p2.procno, 2);
    assert_eq!(p2.storage.byte_order, ByteOrder::BigEndian);
    assert_eq!(p2.storage.number_type, PdataType::Float64);
    assert_eq!(p2.spectra.len(), 1);
    assert_eq!(p2.spectra[0].values, vec![0.5, -1.25, 3.0, 1e9]);

    let dropped: Vec<(FileIndex, &DropReason, Option<&str>)> = doc
        .dropped_files
        .iter()
        .map(|f| (f.file, &f.reason, f.allowed))
        .collect();
    assert_eq!(
        dropped,
        [
            (
                FileIndex(8),
                &DropReason::NotDecoded,
                Some("pdata/<n>/auditp.txt")
            ),
            (FileIndex(9), &DropReason::NotDecoded, Some("audita.txt")),
        ]
    );
}

/// 2D: a `ser` of big-endian `f64` rows padded to 1024 bytes, `TD` 6 in F2 and 3 rows from `acqu2s`, and a `2rr`,
/// `2ri`, `2ir` and `2ii` of 4 by 8 points tiled in 2 by 4 submatrices.
fn two_d() -> Vec<(&'static str, Vec<u8>)> {
    let acqus = "##$BYTORDA= 1\n##$DTYPA= 2\n##$NC= 0\n##$NUC1= <13C>\n##$PULPROG= <hsqcedetgp>\n\
##$SOLVENT= <a lab mix>\n##$AQ_mod= 3\n##$TD= 6\n##$SFO1= 150.9\n##$GRPDLY= 76\n##END=\n";
    let acqu2s = "##$NUC1= <1H>\n##$TD= 3\n##$FnMODE= 6\n##$SFO1= 600.1\n##END=\n";
    let mut ser = Vec::new();
    for row in 0..3 {
        let mut r = f64_be((0..6).map(|k| f64::from(row * 100 + k)));
        r.resize(1024, 0);
        ser.extend(r);
    }
    let procs = "##$BYTORDP= 0\n##$DTYPP= 0\n##$NC_proc= 0\n##$SI= 8\n##$XDIM= 4\n##END=\n";
    let proc2s = "##$SI= 4\n##$XDIM= 2\n##END=\n";
    let (rows, cols, xr, xc): (i32, i32, i32, i32) = (4, 8, 2, 4);
    let mut tiled = Vec::new();
    for br in 0..rows / xr {
        for bc in 0..cols / xc {
            for r in 0..xr {
                for c in 0..xc {
                    tiled.push((br * xr + r) * cols + bc * xc + c);
                }
            }
        }
    }
    vec![
        ("acqus", acqus.as_bytes().to_vec()),
        ("acqu2s", acqu2s.as_bytes().to_vec()),
        ("ser", ser),
        ("pdata/1/procs", procs.as_bytes().to_vec()),
        ("pdata/1/proc2s", proc2s.as_bytes().to_vec()),
        ("pdata/1/2rr", i32_le(tiled.iter().copied())),
        ("pdata/1/2ri", i32_le(tiled.iter().map(|v| -v))),
        ("pdata/1/2ir", i32_le(tiled.iter().copied())),
        ("pdata/1/2ii", i32_le(tiled.iter().copied())),
    ]
}

/// `acqu2s` `TD` 3 declares 3 rows and `acqus` `TD` 6 declares 3 complex points in each. `proc2s` `SI` 4 and `procs`
/// `SI` 8 declare 4 rows of 8 points, stored in submatrices in row-major order of the grid, each row-major within.
#[test]
fn two_d_ser_rows_and_tiled_spectra_decode_in_position() {
    let Decoded {
        document: doc,
        review,
    } = decoded(&two_d()).unwrap();
    let acq = doc.acquisition.as_ref().unwrap();
    assert_eq!(acq.axes.len(), 2);
    assert_eq!(acq.axes[1].td.map(|q| q.as_f64()), Some(3.0));
    assert_eq!(acq.axes[1].fn_mode.map(|q| q.as_f64()), Some(6.0));
    assert_eq!(acq.pulse_program, Some(Named::Constant("hsqcedetgp")));
    let solvent = acq.solvent.unwrap();
    assert!(solvent.constant().is_none());
    assert_eq!(solvent.value(&review).as_deref(), Some("a lab mix"));
    assert!(doc.measurements().is_empty());

    let fid = doc.fid.as_ref().unwrap();
    assert_eq!(fid.kind, FidKind::Ser);
    assert_eq!(fid.rows, 3);
    assert_eq!(fid.points_per_row, 3);
    assert_eq!(fid.points.len(), 9);
    assert_eq!(
        complex(fid)[3 + 2],
        Complex {
            re: 104.0,
            im: 105.0
        }
    );
    assert_eq!(
        complex(fid)[2 * 3],
        Complex {
            re: 200.0,
            im: 201.0
        }
    );

    let p = &doc.processings[0];
    assert_eq!(p.axes.len(), 2);
    assert_eq!(p.spectra.len(), 4);
    let names: Vec<Vec<Part>> = p.spectra.iter().map(|s| s.parts.clone()).collect();
    assert_eq!(
        names,
        vec![
            vec![Part::Imaginary, Part::Imaginary],
            vec![Part::Imaginary, Part::Real],
            vec![Part::Real, Part::Imaginary],
            vec![Part::Real, Part::Real],
        ]
    );
    for s in &p.spectra {
        assert_eq!(s.shape, vec![4, 8]);
        assert_eq!(s.values.len(), 32);
    }
    let rr = &p.spectra[3];
    assert_eq!(rr.values, (0..32).map(f64::from).collect::<Vec<_>>());
    let ri = &p.spectra[2];
    assert_eq!(
        ri.values,
        (0..32).map(|v| -f64::from(v)).collect::<Vec<_>>()
    );
}

/// A `fid` of `TD` 100 `i32` values padded to one 1,024-byte block, with 256 values other than zero: the 156 after
/// the row's `TD` values are not points of it, so the reader refuses the file rather than drop or carry them.
#[test]
fn bytes_other_than_zero_after_a_rows_values_are_refused() {
    let mut files = one_d();
    files[0].1 = ACQUS_1D.replace("##$TD= 200", "##$TD= 100").into_bytes();
    files[1].1 = i32_le(1..=256);
    assert_eq!(files[1].1.len(), 1024);
    let why = refusal(&files);
    assert!(
        why.contains("bytes other than zero after a row's TD values in fid"),
        "{why}"
    );
    files[1].1 = i32_le(1..=100);
    files[1].1.resize(1024, 0);
    assert!(read(&files).unwrap().fid.is_some());
}

#[test]
fn sizes_and_storage_other_than_the_headers_declare_are_refused() {
    let refused = |files: &[(&str, Vec<u8>)], reason: &str| {
        let why = refusal(files);
        assert!(why.contains(reason), "{why}");
    };
    let mut short = one_d();
    short[1].1.truncate(800);
    short[1].1.pop();
    refused(
        &short,
        "a size other than the rows and points acqus declares",
    );

    let mut long = one_d();
    long[3].1.extend([0; 4]);
    refused(
        &long,
        "a size other than the SI points its proc files declare",
    );

    let mut odd = one_d();
    odd[0].1 = ACQUS_1D.replace("TD= 200", "TD= 201").into_bytes();
    refused(&odd, "an odd TD for complex points (AQ_mod 1 or 3)");

    let mut float32 = one_d();
    float32[0].1 = ACQUS_1D.replace("DTYPA= 0", "DTYPA= 1").into_bytes();
    refused(&float32, "a point type other than 0 or 2");

    let mut no_type = one_d();
    no_type[0].1 = ACQUS_1D.replace("##$DTYPA= 0\n", "").into_bytes();
    refused(&no_type, "a missing parameter in acqus: DTYPA");

    let mut no_procs = one_d();
    no_procs.retain(|(p, _)| *p != "pdata/2/procs");
    refused(&no_procs, "a processed spectrum with no procs");

    let mut ser_alone = two_d();
    ser_alone.retain(|(p, _)| *p != "acqu2s");
    refused(&ser_alone, "a ser with no acqu2s");

    let mut untileable = two_d();
    untileable[4].1 = b"##$SI= 4\n##$XDIM= 3\n##END=\n".to_vec();
    refused(&untileable, "an XDIM that does not divide SI");

    let mut no_td = one_d();
    no_td[0].1 = ACQUS_1D.replace("TD= 200", "TD= 0").into_bytes();
    refused(&no_td, "a TD of 0, and no acqu TD that fits the file");

    let mut no_mode = one_d();
    no_mode[0].1 = ACQUS_1D.replace("##$AQ_mod= 3\n", "").into_bytes();
    refused(&no_mode, "a missing parameter in acqus: AQ_mod");

    let mut hot = one_d();
    hot[0].1 = ACQUS_1D.replace("TE= 298.1", "TE= 5000").into_bytes();
    refused(&hot, "a parameter outside its domain in acqus: TE");
}

/// `2^NC` must keep every point exactly: a product that overflows to infinity or rounds below the smallest `f64` is
/// refused, as is a stored point that is not a finite number. Nothing is clamped or rounded.
#[test]
fn a_point_the_scaling_does_not_keep_exactly_is_refused() {
    let acqus = |nc: i32| {
        format!(
            "##$AQ_mod= 3\n##$BYTORDA= 0\n##$DTYPA= 2\n##$NC= {nc}\n##$SW_h= 100\n##$TD= 2\n##END=\n"
        )
            .into_bytes()
    };
    let fid = |re: f64| [re.to_le_bytes(), 1.0_f64.to_le_bytes()].concat();
    for (nc, re) in [
        (1, f64::MAX),
        (-1, f64::from_bits(1)),
        (0, f64::NAN),
        (0, f64::INFINITY),
    ] {
        let files = vec![("acqus", acqus(nc)), ("fid", fid(re))];
        let err = refusal(&files);
        assert!(
            err.contains("a point its scaling exponent does not keep exactly in fid"),
            "{nc} {re}: {err}"
        );
    }
    let kept = read(&[("acqus", acqus(-1)), ("fid", fid(f64::from_bits(2)))]).unwrap();
    let kept = kept.fid.unwrap();
    assert_eq!(complex(&kept)[0].re, f64::from_bits(2));
    assert_eq!(
        complex(&kept)[0].re * kept.storage.factor(),
        f64::from_bits(1)
    );
}

/// A `2rr` of 4 rows of 9 points (`proc2s` and `procs` `SI`) in submatrices of 2 by 3 holds `0..36` in file order. The
/// expected array is nmrglue 0.12's `bruker.reorder_submatrix(arange(36), (4, 9), (2, 3))`: the 2 by 3 grid of
/// submatrices in row-major order, F1 slowest. Its grid and blocks are not square, so reading the grid column-major, or
/// swapping the axes of a block, gives a different array.
#[test]
fn submatrices_untile_as_nmrglue_reorders_them() {
    let files = vec![
        (
            "pdata/1/procs",
            b"##$BYTORDP= 0\n##$DTYPP= 0\n##$SI= 9\n##$XDIM= 3\n##END=\n".to_vec(),
        ),
        ("pdata/1/proc2s", b"##$SI= 4\n##$XDIM= 2\n##END=\n".to_vec()),
        ("pdata/1/2rr", i32_le(0..36)),
    ];
    let doc = read(&files).unwrap();
    let nmrglue: [[i32; 9]; 4] = [
        [0, 1, 2, 6, 7, 8, 12, 13, 14],
        [3, 4, 5, 9, 10, 11, 15, 16, 17],
        [18, 19, 20, 24, 25, 26, 30, 31, 32],
        [21, 22, 23, 27, 28, 29, 33, 34, 35],
    ];
    let spectrum = &doc.processings[0].spectra[0];
    assert_eq!(spectrum.shape, vec![4, 9]);
    assert_eq!(
        spectrum.values,
        nmrglue
            .as_flattened()
            .iter()
            .copied()
            .map(f64::from)
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_directory_reads_the_same_as_its_files_and_paths_ignore_case() {
    let dir = std::env::temp_dir().join(format!("bruker-document-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, data) in one_d() {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, data).unwrap();
    }
    let (_, from_dir) = read_document_dir(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(from_dir.document, read(&one_d()).unwrap());

    let upper: Vec<(String, Vec<u8>)> = one_d()
        .into_iter()
        .map(|(p, b)| (p.to_uppercase().replace('/', "\\"), b))
        .collect();
    let refs: Vec<(&str, &[u8])> = upper
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    let upper_doc = read_document(&refs).unwrap().document;
    let dropped: Vec<Option<&str>> = upper_doc.dropped_files.iter().map(|f| f.allowed).collect();
    assert_eq!(dropped, [Some("pdata/<n>/auditp.txt"), Some("audita.txt")]);
    assert_eq!(upper_doc, read(&one_d()).unwrap());
}

/// A 3D `3rrr` of 2 by 2 by 4 points (`proc3s`, `proc2s`, `procs` `SI`), tiled in submatrices of 1 by 2 by 2, untiles
/// to the position of each point, and a `1r` beside it reads with `procs` alone.
#[test]
fn a_three_d_spectrum_untiles_every_axis() {
    let (n3, n2, n1, x3, x2, x1): (i32, i32, i32, i32, i32, i32) = (2, 2, 4, 1, 2, 2);
    let mut tiled = Vec::new();
    for b3 in 0..n3 / x3 {
        for b2 in 0..n2 / x2 {
            for b1 in 0..n1 / x1 {
                for w3 in 0..x3 {
                    for w2 in 0..x2 {
                        for w1 in 0..x1 {
                            let (i3, i2, i1) = (b3 * x3 + w3, b2 * x2 + w2, b1 * x1 + w1);
                            tiled.push((i3 * n2 + i2) * n1 + i1);
                        }
                    }
                }
            }
        }
    }
    let files = vec![
        (
            "pdata/1/procs",
            b"##$BYTORDP= 0\n##$DTYPP= 0\n##$OFFSET= 10\n##$SF= 400\n##$SI= 4\n##$SW_p= 4000\n\
##$XDIM= 2\n##END=\n"
                .to_vec(),
        ),
        ("pdata/1/proc2s", b"##$SI= 2\n##$XDIM= 2\n##END=\n".to_vec()),
        ("pdata/1/proc3s", b"##$SI= 2\n##$XDIM= 1\n##END=\n".to_vec()),
        ("pdata/1/3rrr", i32_le(tiled)),
        ("pdata/1/1r", i32_le([1, 2, 3, 4])),
    ];
    let doc = read(&files).unwrap();
    assert!(doc.acquisition.is_none());
    assert!(doc.fid.is_none());
    let p = &doc.processings[0];
    assert_eq!(p.axes.len(), 3);
    assert_eq!(p.spectra.len(), 2);
    assert_eq!(p.spectra[0].shape, vec![4]);
    assert_eq!(p.spectra[1].parts, vec![Part::Real; 3]);
    assert_eq!(p.spectra[1].shape, vec![2, 2, 4]);
    assert_eq!(
        p.spectra[1].values,
        (0..16).map(f64::from).collect::<Vec<_>>()
    );
}

/// `AQ_mod` 0 (`qf`) and 2 (`qseq`) store real points, one per stored value, as nmrglue's `guess_shape` reads them, so
/// an odd `TD` is a whole row. `AQ_mod` 1 (`qsim`) pairs them as complex points, as 3 (`DQD`) does.
/// `AQ_mod` reads through one table, which is its domain and its refusal: a code the table lacks refuses `acqus`, and
/// with it the read when nothing else is left.
#[test]
fn an_aq_mod_outside_its_table_refuses_acqus() {
    for code in ["4", "-1", "7"] {
        let acqus = format!(
            "##$AQ_mod= {code}\n##$BYTORDA= 0\n##$DTYPA= 0\n##$SW_h= 100\n##$TD= 2\n##END=\n"
        );
        let files = [("acqus", acqus.into_bytes()), ("fid", i32_le([1, 2]))];
        assert!(
            refusal(&files).contains("an AQ_mod outside its table in acqus"),
            "{code}: {}",
            refusal(&files)
        );
    }
}

#[test]
fn real_acquisition_modes_decode_one_point_per_value() {
    let acqus = |mode: u8, td: u8| {
        format!(
            "##$AQ_mod= {mode}\n##$BYTORDA= 0\n##$DTYPA= 0\n##$SW_h= 100\n##$TD= {td}\n##END=\n"
        )
        .into_bytes()
    };
    for (mode, expected) in [(0, AcquisitionMode::Qf), (2, AcquisitionMode::Qseq)] {
        let doc = read(&[("acqus", acqus(mode, 3)), ("fid", i32_le([1, 2, 3]))]).unwrap();
        assert_eq!(doc.acquisition.unwrap().acquisition_mode, Some(expected));
        let fid = doc.fid.unwrap();
        assert_eq!(fid.points_per_row, 3);
        assert_eq!(fid.points, Points::Real(vec![1.0, 2.0, 3.0]));
    }
    let doc = read(&[("acqus", acqus(1, 4)), ("fid", i32_le([1, 2, 3, 4]))]).unwrap();
    assert_eq!(
        doc.acquisition.unwrap().acquisition_mode,
        Some(AcquisitionMode::Qsim)
    );
    let fid = doc.fid.unwrap();
    assert_eq!(
        fid.points,
        Points::Complex(vec![
            Complex { re: 1.0, im: 2.0 },
            Complex { re: 3.0, im: 4.0 }
        ])
    );
    assert!(
        refusal(&[("acqus", acqus(4, 4)), ("fid", i32_le([1, 2, 3, 4]))])
            .contains("an AQ_mod outside its table in acqus")
    );
}

/// When `acqus` `TD` is 0, `acqu` `TD` gives the row only when it fits the file exactly, and the document records that
/// it came from `acqu`. When it does not fit, the `fid` alone is refused and the rest of the experiment still reads.
#[test]
fn a_td_of_zero_takes_acqu_td_only_when_it_fits() {
    let acqus = ACQUS_1D.replace("TD= 200", "TD= 0");
    let mut files = one_d();
    files[0].1 = acqus.clone().into_bytes();
    files.push(("acqu", b"##$TD= 200\n##END=\n".to_vec()));
    let doc = read(&files).unwrap();
    let fid = doc.fid.as_ref().unwrap();
    assert_eq!(fid.td_source, TdSource::Acqu);
    assert_eq!(fid.td, 200);
    assert_eq!(fid.points_per_row, 100);
    assert_eq!(
        doc.dropped_file(FileIndex(10)),
        Some(&DropReason::NotDecoded)
    );

    files.last_mut().unwrap().1 = b"##$TD= 300\n##END=\n".to_vec();
    let doc = read(&files).unwrap();
    assert!(doc.fid.is_none());
    assert!(
        matches!(doc.dropped_file(FileIndex(1)), Some(DropReason::Refused(r)) if r.contains("a TD of 0"))
    );
    assert_eq!(doc.processings.len(), 2);
    assert_eq!(doc.processings[0].spectra.len(), 2);
}
