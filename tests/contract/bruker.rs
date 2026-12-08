//! Bruker TopSpin on the contract. Every fixture is synthetic: made-up points and made-up text.

use sequency_instruments::bruker::constants::{NUCLEI, PULSE_PROGRAMS, SOLVENTS};
use sequency_instruments::bruker::document::{
    BrukerDocument, DropReason, NO_REAL_PART, THREE_D, UNPLACED_SPECTRUM, UNTIMED_FID,
    UNTIMED_INDIRECT, read_document,
};
use sequency_instruments::document::{
    Counts, Decoded, Document, FnMode, Measurement, Nucleus, Part, Points, PulseProgram, Solvent,
};
use sequency_instruments::export::{self, NotWritten, jcamp_nmr};

use sequency_instruments::types::VendorFormat;

use crate::harness::{Files, Format};

fn file(name: &str, bytes: impl Into<Vec<u8>>) -> (String, Vec<u8>) {
    (name.to_owned(), bytes.into())
}

fn i32_le(values: impl IntoIterator<Item = i32>) -> Vec<u8> {
    values.into_iter().flat_map(i32::to_le_bytes).collect()
}

fn f64_be(values: impl IntoIterator<Item = f64>) -> Vec<u8> {
    values.into_iter().flat_map(f64::to_be_bytes).collect()
}

/// A 1D experiment in UTF-8: a complex `fid` of 8 points, one processing with `1r`, `1i` and a title, numbers with
/// leading zeros, exponents and 17 significant digits, a key `jcamp.rs` does not know, a string
/// outside its table, an identifier, a `$$` stamp, login and path, and an audit trail it drops.
fn one_d() -> Files {
    let acqus = "##TITLE= Parameter file, TopSpin 4.5.0\n##JCAMPDX= 5.0\n##ORIGIN= Bruker BioSpin GmbH\n\
##OWNER= made-up owner\n$$ 2026-05-29 14:52:03.540 +0800  someone@host\n$$ /made/up/1/acqus\n\
##$AQ_mod= 3\n##$BF1= 400.13\n##$BYTORDA= 0\n##$CNST= (0..2)\n1.5 0 -2e-05\n##$D= (0..1)\n0 0.002\n\
##$DATE= 1780000000\n##$DS= 2\n##$DTYPA= 0\n##$HOLDER= 12\n##$INSTRUM= <made-up>\n##$LOCKED= no\n\
##$MYKEY= 7201.5599999999995\n##$NAME= <>\n##$NC= 1\n##$NS= 16\n##$NUC1= <1H>\n##$O1= 2000.5\n##$PROBHD= <made-up probe>\n\
##$PULPROG= <zg30>\n##$RG= 101\n##$SFO1= 400.132\n##$SOLVENT= <CDCl3>\n##$SW= 10\n##$SW_h= 4000.5\n\
##$TD= 16\n##$TE= 298.1\n##END=\n";
    let procs = "##$AXNUC= <1H>\n##$BYTORDP= 0\n##$DTYPP= 0\n##$NC_proc= 0\n##$OFFSET= 10.5\n\
##$PHC0= 12.5\n##$PHC1= -3\n##$SF= 400.13\n##$SI= 8\n##$SW_p= 4000.5\n##$XDIM= 0\n##END=\n";
    vec![
        file("acqus", acqus),
        file(
            "fid",
            i32_le([3, -1, 4, -1, 5, -9, 2, -6, 5, 3, 5, -8, 9, 7, -9, 3]),
        ),
        file("pdata/1/procs", procs),
        file("pdata/1/1r", i32_le([8, 6, 7, 5, 3, 0, -9, 1])),
        file("pdata/1/1i", i32_le([-1, 2, -3, 4, -5, 6, -7, 8])),
        file("pdata/1/title", "made-up title\n"),
        file("audita.txt", "made-up audit\n"),
    ]
}

/// A 1D experiment in Windows-1252: big-endian `f64` points, a `fid` row padded with zeros to 1024 bytes, and 8-bit
/// text in a dedicated field, a parameter, a `$$` login and path, an unknown key's name and the title.
fn one_d_8bit() -> Files {
    let acqus = b"##TITLE= Parameter file\n$$ 2026-05-29 14:52:03 +0800  caf\xe9@host\n$$ /made/up/caf\xe9/1/acqus\n\
##$AQ_mod= 3\n##$BYTORDA= 1\n##$DTYPA= 2\n##$INSTRUM= <caf\xe9>\n##$M\xdcKEY= 2.5\n##$NC= 0\n\
##$PROBHD= <cr\xe8me>\n##$SW_h= 100\n##$TD= 4\n##END=\n";
    let mut fid = f64_be([0.5, -1.25, 3.0, 1e9]);
    fid.resize(1024, 0);
    let procs =
        "##$BYTORDP= 1\n##$DTYPP= 2\n##$OFFSET= 5\n##$SF= 100\n##$SI= 2\n##$SW_p= 100\n##END=\n";
    vec![
        file("acqus", acqus.to_vec()),
        file("fid", fid),
        file("pdata/1/procs", procs),
        file("pdata/1/1r", f64_be([1.5, -0.0])),
        file("pdata/1/title", b"cr\xe8me br\xfbl\xe9e\n".to_vec()),
    ]
}

/// A 2D experiment: a `ser` of 2 rows of 4 points, and a `2rr` of 2 by 4 points tiled in 2 by 2 submatrices. It builds
/// no measurement yet.
fn two_d() -> Files {
    let acqus = "##$AQ_mod= 3\n##$BYTORDA= 0\n##$DTYPA= 0\n##$NC= 0\n##$NUC1= <13C>\n##$SW_h= 100\n\
##$TD= 4\n##END=\n";
    let acqu2s = "##$FnMODE= 4\n##$NUC1= <1H>\n##$SW_h= 50\n##$TD= 2\n##END=\n";
    let procs = "##$BYTORDP= 0\n##$DTYPP= 0\n##$OFFSET= 10\n##$SF= 100.5\n##$SI= 4\n##$SW_p= 1000\n\
##$XDIM= 2\n##END=\n";
    let proc2s = "##$OFFSET= 150\n##$SF= 25.25\n##$SI= 2\n##$SW_p= 2500\n##$XDIM= 2\n##END=\n";
    vec![
        file("acqus", acqus),
        file("acqu2s", acqu2s),
        file("ser", i32_le([1, 2, 3, 4, 5, 6, 7, 8])),
        file("pdata/1/procs", procs),
        file("pdata/1/proc2s", proc2s),
        file("pdata/1/2rr", i32_le([1, 2, 5, 6, 3, 4, 7, 8])),
        file("pdata/1/2ii", i32_le([-1, -2, -5, -6, -3, -4, -7, -8])),
    ]
}

/// A 1D experiment sampled one channel at a time (`AQ_mod` 0, `qf`): a `fid` of 6 real points, which the open writer
/// takes as a FID of real points, timed by `1 / (2 SW_h)`.
fn one_d_real() -> Files {
    let acqus =
        "##$AQ_mod= 0\n##$BYTORDA= 0\n##$DTYPA= 0\n##$NC= 0\n##$SW_h= 500\n##$TD= 6\n##END=\n";
    vec![
        file("acqus", acqus),
        file("fid", i32_le([7, -3, 2, 0, -5, 1])),
    ]
}

/// [`one_d`] with every line of its parameter files ending in CR LF, as TopSpin writes on Windows, and its `OWNER`
/// followed on the same line by a tab and a `$$` comment, as every lab parameter file of the snapshot is laid out.
fn one_d_crlf() -> Files {
    one_d()
        .into_iter()
        .map(|(name, bytes)| {
            if name == "acqus" || name.ends_with("procs") {
                let text = String::from_utf8(bytes).unwrap().replace(
                    "##OWNER= made-up owner\n",
                    "##OWNER= 12\t$$ made-up comment\n",
                );
                (name, text.replace('\n', "\r\n").into_bytes())
            } else {
                (name, bytes)
            }
        })
        .collect()
}

/// [`one_d`] with the values of each array separated by tabs, and a tab after the `=` of a number.
fn one_d_tabs() -> Files {
    one_d()
        .into_iter()
        .map(|(name, bytes)| {
            if name == "acqus" {
                let text = String::from_utf8(bytes)
                    .unwrap()
                    .replace("1.5 0 -2e-05\n", "1.5\t0\t-2e-05\n")
                    .replace("0 0.002\n", "0\t0.002\n")
                    .replace("##$NS= 16\n", "##$NS=\t16\n");
                (name, text.into_bytes())
            } else {
                (name, bytes)
            }
        })
        .collect()
}

/// [`one_d`] with its `1i` and no `1r`: the processing is withheld as a 1D spectrum with no real part.
fn one_d_imaginary() -> Files {
    let mut files = one_d();
    files.retain(|(n, _)| n != "pdata/1/1r");
    files
}

/// The value of `##$key=` in `file`, read here apart from the reader.
fn header(files: &Files, name: &str, key: &str) -> Option<f64> {
    let (_, bytes) = files.iter().find(|(n, _)| n == name)?;
    let prefix = format!("##${key}= ");
    bytes
        .split(|&b| b == b'\n')
        .find_map(|line| line.strip_prefix(prefix.as_bytes()))
        .and_then(|v| std::str::from_utf8(v).ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
}

/// What the files declare in their own headers, read here apart from the reader: every FID or `ser` and every
/// processed spectrum, with its points; and, of those, what the reader's named gaps withhold.
///
/// - an FID holds `TD / 2` complex points when `AQ_mod` is 1 or 3, else `TD` real points, in each of the product of
///   the indirect dimensions' `TD` rows for a `ser`;
/// - a 1D processing with a `1r` or a `1i` counts as one spectrum of `SI` points; a 2D or 3D one counts each of its
///   parts, such as `2rr` and `2ii`, as a spectrum holding the product of its axes' `SI`;
/// - withheld: an FID with no `SW_h` above zero in `acqus`, a `ser` of real points, a 1D processing with no `1r`, a
///   spectrum with an axis lacking `SF` and `SW_p` above zero and `OFFSET`, and every `ser` and multidimensional
///   spectrum of an experiment whose `acqu2s` has no `SW_h` above zero, or that has an `acqu3s`.
fn declared_and_withheld(files: &Files) -> (Counts, Counts) {
    let has = |name: &str| files.iter().any(|(n, _)| n == name);
    let count = |name: &str, key: &str| header(files, name, key).unwrap_or(0.0).max(0.0) as usize;
    let positive = |name: &str, key: &str| header(files, name, key).is_some_and(|v| v > 0.0);
    let indirect_untimed = (has("acqu2s") && !positive("acqu2s", "SW_h")) || has("acqu3s");
    let (mut declared, mut withheld) = (Counts::default(), Counts::default());
    if has("fid") || has("ser") {
        let td = count("acqus", "TD");
        let complex = matches!(header(files, "acqus", "AQ_mod"), Some(m) if m == 1.0 || m == 3.0);
        let per_row = if complex { td / 2 } else { td };
        let rows: usize = if has("ser") {
            ["acqu2s", "acqu3s"]
                .iter()
                .filter(|n| has(n))
                .map(|n| count(n, "TD"))
                .product()
        } else {
            1
        };
        let fid = Counts {
            fids: 1,
            points: per_row * rows,
            ..Counts::default()
        };
        declared = declared + fid;
        let real_ser = has("ser") && !complex;
        if !positive("acqus", "SW_h") || real_ser || (has("ser") && indirect_untimed) {
            withheld = withheld + fid;
        }
    }
    for (name, _) in files {
        let Some(dir) = name.strip_suffix("/procs") else {
            continue;
        };
        let procs: Vec<String> = ["procs", "proc2s", "proc3s"]
            .iter()
            .map(|p| format!("{dir}/{p}"))
            .take_while(|p| has(p))
            .collect();
        let n = procs.len();
        let parts: Vec<String> = if n == 1 {
            let any = has(&format!("{dir}/1r")) || has(&format!("{dir}/1i"));
            if any {
                vec![format!("{dir}/1")]
            } else {
                vec![]
            }
        } else {
            (0..1 << n)
                .map(|bits: usize| {
                    let suffix: String = (0..n)
                        .map(|k| if bits >> k & 1 == 0 { 'r' } else { 'i' })
                        .collect();
                    format!("{dir}/{n}{suffix}")
                })
                .collect()
        };
        let placed = procs.iter().all(|p| {
            positive(p, "SF") && positive(p, "SW_p") && header(files, p, "OFFSET").is_some()
        });
        let no_real = n == 1 && !has(&format!("{dir}/1r"));
        for _ in parts.iter().filter(|p| n == 1 || has(p)) {
            let spectrum = Counts {
                spectra: 1,
                points: procs.iter().map(|p| count(p, "SI")).product(),
                ..Counts::default()
            };
            declared = declared + spectrum;
            if !placed || no_real || (n > 1 && indirect_untimed) {
                withheld = withheld + spectrum;
            }
        }
    }
    (declared, withheld)
}

struct Bruker;

impl Format for Bruker {
    type Doc = BrukerDocument;
    const NAME: &'static str = "Bruker TopSpin";
    const VENDOR: VendorFormat = VendorFormat::BrukerNmr;

    fn fixtures() -> Vec<Files> {
        vec![
            one_d(),
            one_d_8bit(),
            two_d(),
            one_d_real(),
            one_d_imaginary(),
            one_d_crlf(),
            one_d_tabs(),
        ]
    }

    /// The reader, refusing when it drops any file as refused: an accepted read then holds every file it decodes.
    fn read(files: &Files) -> Result<Decoded<BrukerDocument>, String> {
        let refs: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect();
        let decoded = read_document(&refs).map_err(|e| e.to_string())?;
        if let Some(f) = decoded
            .document
            .dropped_files
            .iter()
            .find(|f| matches!(f.reason, DropReason::Refused(_)))
        {
            return Err(format!("file {} is refused: {:?}", f.file.0, f.reason));
        }
        Ok(decoded)
    }

    fn fix_up(_files: &mut Files) {}

    /// What the files declare in their headers ([`declared_and_withheld`]). The harness counts the reader's named gaps
    /// with the measurements.
    fn declared(files: &Files) -> Counts {
        declared_and_withheld(files).0
    }
}

/// Every fixture as read writes every measurement, so fidelity checks each: Bruker's `UnsourcedTiming` gap is reached
/// only by injected probes.
#[test]
fn every_bruker_fixture_writes_every_measurement() {
    for files in Bruker::fixtures() {
        let doc = Bruker::read(&files).unwrap().document;
        assert_eq!(
            crate::harness::writer_gaps(Bruker::VENDOR, &doc).unwrap(),
            []
        );
    }
}

#[test]
fn bruker_topspin_passes_the_contract() {
    let tally = crate::harness::run::<Bruker>();
    assert!(tally.flipped > 0);
}

#[test]
fn bruker_topspin_keeps_its_text_in_the_review_store_alone() {
    for (files, slots) in Bruker::fixtures().into_iter().zip([9, 7, 0, 0, 9, 9, 9]) {
        let decoded = Bruker::read(&files).unwrap();
        let shown = format!("{:?} {:#?}", decoded.document, decoded.document);
        for text in [
            "made-up",
            "someone",
            "caf",
            "cr\u{e8}me",
            "MYKEY",
            "/made/up",
        ] {
            assert!(!shown.contains(text), "{text} in {shown}");
        }
        let values: Vec<String> = decoded
            .document
            .text_slots()
            .iter()
            .filter_map(|t| decoded.review.value(t.region()).map(|v| v.into_owned()))
            .collect();
        assert_eq!(values.len(), slots, "{values:?}");
    }
}

#[test]
fn bruker_topspin_1d_measurement_holds_its_fid_and_spectrum() {
    let decoded = Bruker::read(&one_d()).unwrap();
    let measurements = decoded.document.measurements();
    let [Measurement::Nmr(e)] = measurements.as_slice() else {
        panic!("{measurements:?}");
    };
    let fid = e.fid.as_ref().unwrap();
    assert_eq!(fid.factor, 2.0);
    assert_eq!(
        fid.real,
        Points::F64(vec![3.0, 4.0, 5.0, 2.0, 5.0, 5.0, 9.0, -9.0])
    );
    assert_eq!(fid.dwell_s, 1.0 / 4000.5);
    let spectrum = &e.spectra[0];
    assert_eq!(spectrum.axis.first_hz, 10.5 * 400.13);
    assert_eq!(spectrum.imag.as_ref().unwrap().get(0), Some(-1.0));
    assert_eq!(spectrum.phc0_deg, Some(12.5));
    assert_eq!(spectrum.phc1_deg, Some(-3.0));
    assert_eq!(e.params.nucleus.map(Nucleus::as_str), Some("1H"));
    assert_eq!(e.params.solvent.map(Solvent::as_str), Some("CDCl3"));
    assert_eq!(
        e.params.pulse_program.map(PulseProgram::as_str),
        Some("zg30")
    );
    assert_eq!(e.params.scans, Some(16));
    assert_eq!(e.params.relaxation_delay_s, Some(0.002));
}

/// Every constant the reader takes for a nucleus, solvent or pulse program is one the open writer's tables hold, so no
/// sourced value is lost on the way to the open file.
#[test]
fn every_sourced_nucleus_solvent_and_pulse_program_reaches_the_open_writer() {
    for value in NUCLEI.iter().map(|e| e.value).filter(|&v| v != "off") {
        assert!(Nucleus::from_table(value).is_some(), "nucleus {value}");
    }
    for value in SOLVENTS.iter().map(|e| e.value) {
        assert!(Solvent::from_table(value).is_some(), "solvent {value}");
    }
    for value in PULSE_PROGRAMS.iter().map(|e| e.value) {
        assert!(
            PulseProgram::from_table(value).is_some(),
            "pulse program {value}"
        );
    }
}

/// A 2D experiment maps onto the neutral multidimensional type: its `ser` as complex rows, each part of its processed
/// spectrum on two frequency axes in file name order, and its indirect dimension with the `SW_h` of `acqu2s`.
#[test]
fn bruker_topspin_2d_measurement_holds_its_ser_and_parts() {
    let decoded = Bruker::read(&two_d()).unwrap();
    let measurements = decoded.document.measurements();
    let [Measurement::NmrNd(e)] = measurements.as_slice() else {
        panic!("{measurements:?}");
    };
    assert!(Document::withheld(&decoded.document).is_empty());
    let ser = e.ser.as_ref().unwrap();
    assert_eq!(ser.real, Points::F64(vec![1.0, 3.0, 5.0, 7.0]));
    assert_eq!(ser.imag, Points::F64(vec![2.0, 4.0, 6.0, 8.0]));
    assert_eq!(ser.dwell_s, 1.0 / 100.0);
    let [axis] = e.indirect.as_slice() else {
        panic!("{:?}", e.indirect);
    };
    assert_eq!(axis.spectral_width_hz, 50.0);
    assert_eq!(axis.fn_mode, FnMode::States);
    assert_eq!(axis.size, 2);
    assert_eq!(axis.nucleus.map(Nucleus::as_str), Some("1H"));
    let [spectrum] = e.spectra.as_slice() else {
        panic!("{:?}", e.spectra);
    };
    assert_eq!(spectrum.axes[0].first_hz, 10.0 * 100.5);
    assert_eq!(spectrum.axes[1].first_hz, 150.0 * 25.25);
    assert_eq!(spectrum.axes[1].size, 2);
    let parts: Vec<Vec<Part>> = spectrum.quadrants.iter().map(|q| q.parts.clone()).collect();
    assert_eq!(
        parts,
        [
            vec![Part::Imaginary, Part::Imaginary],
            vec![Part::Real, Part::Real]
        ]
    );
    assert_eq!(
        spectrum.quadrants[1].values,
        Points::F64(vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0])
    );
}

/// An indirect dimension with no `FnMODE` is undefined: the reader builds the measurement, with `SW_h` of `acqu2s` as
/// its width, and the open writer withholds it, since no source gives its row timing.
#[test]
fn bruker_topspin_2d_with_no_fn_mode_is_built_and_the_writer_withholds_it() {
    let mut files = two_d();
    files[1].1 = b"##$NUC1= <1H>\n##$SW_h= 80\n##$TD= 2\n##END=\n".to_vec();
    let decoded = Bruker::read(&files).unwrap();
    let measurements = decoded.document.measurements();
    let [m @ Measurement::NmrNd(e)] = measurements.as_slice() else {
        panic!("{measurements:?}");
    };
    assert_eq!(e.indirect[0].fn_mode, FnMode::Undefined);
    assert_eq!(e.indirect[0].spectral_width_hz, 80.0);
    assert!(matches!(
        export::write(m, &crate::harness::id()),
        Err(NotWritten::Nmr(jcamp_nmr::Withheld::UnsourcedTiming))
    ));
}

/// With no `SW_h` in `acqu2s`, the `ser` and each 2D part are withheld, by name: TopSpin writes no `ND0` to derive the
/// width from.
#[test]
fn bruker_topspin_2d_with_no_indirect_width_names_its_gap() {
    let mut files = two_d();
    files[1].1 = b"##$FnMODE= 4\n##$TD= 2\n##END=\n".to_vec();
    let decoded = Bruker::read(&files).unwrap();
    assert!(decoded.document.measurements().is_empty());
    assert_eq!(names(&decoded.document), [UNTIMED_INDIRECT.name; 3]);
    assert_eq!(
        UNTIMED_INDIRECT.reason,
        "an indirect dimension with no acqu2s, no TD, or no SW_h above zero"
    );
}

/// A `fid` of real points (`AQ_mod` 0) builds a FID of real points, timed by the dwell `1 / (2 SW_h)`.
#[test]
fn bruker_topspin_real_fid_is_built() {
    let decoded = Bruker::read(&one_d_real()).unwrap();
    let measurements = decoded.document.measurements();
    let [Measurement::Nmr(e)] = measurements.as_slice() else {
        panic!("{measurements:?}");
    };
    let fid = e.fid.as_ref().unwrap();
    assert_eq!(fid.real, Points::F64(vec![7.0, -3.0, 2.0, 0.0, -5.0, 1.0]));
    assert_eq!(fid.imag, None);
    assert_eq!(fid.dwell_s, 1.0 / 1000.0);
}

/// With no `SW_h`, the 1D FID's points stay in the document and only the measurement is withheld, by name; with no
/// `SF`, so is the spectrum.
#[test]
fn bruker_topspin_1d_gaps_hold_the_points_and_name_what_is_withheld() {
    let mut files = one_d();
    for (name, bytes) in &mut files {
        if name == "acqus" || name == "pdata/1/procs" {
            let text = String::from_utf8(bytes.clone()).unwrap();
            let kept: Vec<&str> = text
                .lines()
                .filter(|l| !l.starts_with("##$SW_h=") && !l.starts_with("##$SF="))
                .collect();
            *bytes = (kept.join("\n") + "\n").into_bytes();
        }
    }
    let decoded = Bruker::read(&files).unwrap();
    assert!(decoded.document.measurements().is_empty());
    assert!(decoded.document.fid.is_some());
    assert!(!decoded.document.processings[0].spectra.is_empty());
    assert_eq!(
        names(&decoded.document),
        [UNPLACED_SPECTRUM.name, UNTIMED_FID.name]
    );
    assert_eq!(
        UNTIMED_FID.reason,
        "no SW_h above zero in acqus to time its points"
    );
    assert_eq!(
        UNPLACED_SPECTRUM.reason,
        "an axis with no SF and SW_p above zero and OFFSET to place its points"
    );
}

/// A 3D experiment builds no measurement: its `ser` is withheld, by name.
#[test]
fn bruker_topspin_3d_names_its_gap() {
    let mut files = two_d();
    files.retain(|(n, _)| !n.starts_with("pdata"));
    files[0].1 =
        b"##$AQ_mod= 3\n##$BYTORDA= 0\n##$DTYPA= 0\n##$NC= 0\n##$SW_h= 100\n##$TD= 2\n##END=\n"
            .to_vec();
    files.push(file(
        "acqu3s",
        "##$FnMODE= 4\n##$SW_h= 40\n##$TD= 2\n##END=\n",
    ));
    let decoded = Bruker::read(&files).unwrap();
    assert!(decoded.document.measurements().is_empty());
    assert_eq!(names(&decoded.document), [THREE_D.name]);
}

/// A 1D processing with a `1i` and no `1r` keeps its FID and withholds its spectrum by name, counted once with the
/// `1i`'s points.
#[test]
fn bruker_topspin_withholds_a_lone_1i_by_name() {
    let decoded = Bruker::read(&one_d_imaginary()).unwrap();
    let measurements = decoded.document.measurements();
    let [Measurement::Nmr(e)] = measurements.as_slice() else {
        panic!("one 1D experiment");
    };
    assert!(e.fid.is_some());
    assert!(e.spectra.is_empty());
    assert_eq!(names(&decoded.document), [NO_REAL_PART.name]);
    assert_eq!(decoded.document.withheld()[0].counts.points, 8);
}

/// The open writer's 2D gap counts as a gap only for the format `OPEN_WRITER_GAPS` lists it for.
#[test]
fn the_open_writer_gap_is_listed_for_bruker_alone() {
    let mut files = two_d();
    files[1].1 = b"##$NUC1= <1H>\n##$SW_h= 50\n##$TD= 2\n##END=\n".to_vec();
    let doc = Bruker::read(&files).unwrap().document;
    let gap = NotWritten::Nmr(jcamp_nmr::Withheld::UnsourcedTiming);
    assert_eq!(
        crate::harness::writer_gaps(Bruker::VENDOR, &doc).unwrap(),
        [gap]
    );
    let e = crate::harness::writer_gaps(VendorFormat::Unknown, &doc).unwrap_err();
    assert!(e.contains("does not list for Unknown"), "{e}");
}

/// The name of each withheld FID or spectrum, in order.
fn names(doc: &BrukerDocument) -> Vec<&'static str> {
    doc.withheld().iter().map(|w| w.name).collect()
}

/// What the document withholds, by its named gaps, is what the headers say it should, for each fixture and for each
/// gap fixture: the reader's gaps count as `declared_and_withheld` counts them apart from the reader.
#[test]
fn bruker_topspin_withholds_what_its_headers_say() {
    let mut cases = Bruker::fixtures();
    let mut untimed = two_d();
    untimed[1].1 = b"##$FnMODE= 4\n##$TD= 2\n##END=\n".to_vec();
    cases.push(untimed);
    for files in cases {
        let decoded = Bruker::read(&files).unwrap();
        let counted: Counts = decoded.document.withheld().iter().map(|w| w.counts).sum();
        assert_eq!(counted, declared_and_withheld(&files).1);
    }
}
