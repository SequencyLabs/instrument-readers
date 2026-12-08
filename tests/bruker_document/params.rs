//! Every byte of every parameter file is a typed value, a text slot or dropped, and lab text never reaches the document.

use super::*;

/// Every file of the folder is decoded or dropped whole, nested folders included, and every byte of a parameter file
/// the document does not hold is a dropped region of it.
#[test]
fn every_file_and_parameter_byte_is_decoded_or_dropped() {
    let mut files = one_d();
    files.push(("pdata/1/sub/1r", b"not a spectrum".to_vec()));
    files.push(("lists/pp/zg30", b"pulse program".to_vec()));
    files.push(("pdata/x/procs", b"##$SI= 1\n".to_vec()));
    let Decoded {
        document: doc,
        review,
    } = decoded(&files).unwrap();
    let dropped: Vec<u32> = doc.dropped_files.iter().map(|f| f.file.0).collect();
    assert_eq!(dropped, [8, 9, 10, 11, 12]);
    let uncovered: Vec<u32> = doc.uncovered().iter().map(|f| f.file.0).collect();
    assert_eq!(uncovered, [10, 12]);

    let acqus = doc
        .parameter_files
        .iter()
        .find(|f| f.name == "acqus")
        .unwrap();
    assert_eq!(acqus.length, ACQUS_1D.len());
    assert_eq!(acqus.parameters.len(), 1);
    assert_eq!(acqus.parameters[0].key, Key::Vendor("TITLE".to_owned()));
    assert_eq!(
        show(&review, &acqus.parameters[0].values),
        ["text:Parameter file, TopSpin 4.5.0"]
    );
    let names: Vec<(&str, Option<u32>)> = doc
        .parameter_files
        .iter()
        .map(|f| (f.name, f.procno))
        .collect();
    assert_eq!(
        names,
        [("acqus", None), ("procs", Some(1)), ("procs", Some(2))]
    );
}

/// The `$$` path and stamp of `acqus` are in the document: the path as a text slot, the stamp as a typed timestamp. The
/// login on the stamp's line is a text slot of the `$$` parameter.
#[test]
fn the_comment_path_and_stamp_are_typed() {
    let acqus = ACQUS_1D.replace(
        "##END=\n",
        "$$ 2026-05-29 14:52:03.540 +0800  someone@host\n$$ D:/data/sample-7/1/acqus\n##END=\n",
    );
    let mut files = one_d();
    files[0].1 = acqus.clone().into_bytes();
    let Decoded {
        document: doc,
        review,
    } = decoded(&files).unwrap();
    let acq = doc.acquisition.as_ref().unwrap();
    assert_eq!(
        slot(&review, acq.data_path.as_ref()).as_deref(),
        Some("D:/data/sample-7/1/acqus")
    );
    let stamp = acq.stamped_at.unwrap();
    assert_eq!(stamp.to_seconds_string(), "2026-05-29 14:52:03 +0800");
    assert!(Timestamp::DOMAIN.contains(Value::Int(stamp.unix_nanos().unwrap())));
    let file = &doc.parameter_files[0];
    assert_eq!(
        show(&review, &file.parameter("$$").unwrap().values),
        ["text:someone@host"]
    );
}

/// Every value of a parameter file is typed, whether a dedicated field holds it or not: numbers by their grammar,
/// flags, empty strings, strings of a closed table as constants and all others as text slots, and numbers that name a
/// thing as text slots. Only structure is left: framing, keys, whitespace and array counts.
#[test]
fn every_parameter_value_is_typed() {
    let extra = "##JCAMPDX= 5.0\n##OWNER= someone\n##$CNST= (0..2)\n0 -1.5e3 4\n##$HOLDER= 12\n\
##$LOCKED= yes\n##$PROBHD= <5 mm probe>\n##$SPNAM= (0..2)\n<Q3.1000> <Bip720,50,20.1> <>\n##END=\n";
    let acqus = ACQUS_1D.replace("##END=\n", extra);
    let mut files = one_d();
    files[0].1 = acqus.clone().into_bytes();
    let Decoded {
        document: doc,
        review,
    } = decoded(&files).unwrap();
    let file = &doc.parameter_files[0];
    let values = |key: &str| show(&review, &file.parameter(key).unwrap().values);
    assert_eq!(values("JCAMPDX"), ["const:5.0"]);
    assert_eq!(values("OWNER"), ["text:someone"]);
    assert_eq!(file.parameter("$CNST").unwrap().count, Some(3));
    assert_eq!(
        file.parameter("$CNST").unwrap().values,
        [
            ParameterValue::Whole(Scalar::int(0).unwrap()),
            ParameterValue::Real(Scalar::decimal(-1500.0).unwrap()),
            ParameterValue::Whole(Scalar::int(4).unwrap()),
        ]
    );
    assert_eq!(values("$HOLDER"), ["text:12"]);
    assert_eq!(values("$LOCKED"), ["flag:true"]);
    assert_eq!(values("$PROBHD"), ["text:5 mm probe"]);
    assert_eq!(
        values("$SPNAM"),
        ["const:Q3.1000", "text:Bip720,50,20.1", "empty"]
    );
    assert!(file.parameter("$TD").is_none());

    let value_text: usize = [
        "Parameter file, TopSpin 4.5.0",
        "3",
        "600.13",
        "0",
        "0",
        "1.5",
        "0.002",
        "0",
        "1780000000",
        "1664",
        "1",
        "2",
        "20",
        "0",
        "67.98",
        "spect",
        "2",
        "16",
        "1H",
        "3700.5",
        "zg30",
        "101",
        "600.1337005",
        "CDCl3",
        "20.5",
        "12335.5",
        "200",
        "298.1",
        "5.0",
        "someone",
        "0",
        "-1.5e3",
        "4",
        "12",
        "yes",
        "5 mm probe",
        "Q3.1000",
        "Bip720,50,20.1",
    ]
    .iter()
    .map(|s| s.len())
    .sum();
    assert_eq!(file.value_bytes, value_text);
}

/// `ALLOWED_DROPPED` names each file the reader may drop, with `<n>` for a run of digits, and nothing else.
#[test]
fn allowed_dropped_names_each_file_and_nothing_else() {
    assert!(allowed_drop("pdata/12/peaklist.xml").is_some());
    assert!(allowed_drop("PDATA\\3\\Peaks").is_some());
    assert!(allowed_drop("stanprogram4388").is_some());
    assert!(allowed_drop("lists/pp/zg30").is_some());
    assert!(allowed_drop("pdata/x/peaks").is_none());
    assert!(allowed_drop("stanprogram").is_none());
    assert!(allowed_drop("lists/pp/my_program").is_none());
    assert!(allowed_drop("sample-7.pdf").is_none());
    for a in ALLOWED_DROPPED {
        assert!(!a.name.contains('*') && !a.reason.is_empty(), "{}", a.name);
        assert_eq!(a.name.to_lowercase(), a.name);
    }
}

/// `acqus` with `extra` added before `##END=` reads, and its `TD` of 200 still places one row of 100 complex points.
fn read_with(extra: &[u8]) -> (BrukerDocument, ReviewTexts) {
    let mut acqus = ACQUS_1D.trim_end_matches("##END=\n").as_bytes().to_vec();
    acqus.extend_from_slice(extra);
    acqus.extend_from_slice(b"##END=\n");
    let mut files = one_d();
    files[0].1 = acqus;
    let Decoded {
        document: doc,
        review,
    } = decoded(&files).unwrap();
    let fid = doc.fid.as_ref().unwrap();
    assert_eq!((fid.td, fid.rows, fid.points_per_row), (200, 1, 100));
    assert_eq!(
        doc.acquisition.as_ref().unwrap().axes[0]
            .td
            .unwrap()
            .as_f64(),
        200.0
    );
    (doc, review)
}

/// An `ORIGIN` in the sourced table is a constant. One outside it, such as the XWIN-NMR `ORIGIN` no Bruker document
/// or example shows, is a text slot, not a refusal.
#[test]
fn an_origin_outside_its_table_is_a_text_slot() {
    let (doc, review) = read_with(b"##ORIGIN= Bruker BioSpin GmbH\n");
    let origin = doc.parameter_files[0].parameter("ORIGIN").unwrap();
    assert_eq!(show(&review, &origin.values), ["const:Bruker BioSpin GmbH"]);
    let uxnmr = "UXNMR, Bruker Analytische Messtechnik GmbH";
    let (doc, review) = read_with(format!("##ORIGIN= {uxnmr}\n").as_bytes());
    let origin = doc.parameter_files[0].parameter("ORIGIN").unwrap();
    assert_eq!(show(&review, &origin.values), [format!("text:{uxnmr}")]);
}

/// A `PROBINPUTS` item outside the list the cleaner knows is a text slot, beside the items inside it.
#[test]
fn a_probinputs_item_outside_its_list_is_a_text_slot() {
    let (doc, review) = read_with(b"##$PROBINPUTS= (0..1)\n<1H> <13C/15N>\n");
    let inputs = param(&review, &doc.parameter_files[0], "$PROBINPUTS").unwrap();
    assert_eq!(inputs.count, Some(2));
    assert_eq!(show(&review, &inputs.values), ["text:1H", "text:13C/15N"]);
}

/// A key `jcamp.rs` does not know is a parameter like any other, its value typed by what it holds.
#[test]
fn an_unknown_key_is_a_parameter() {
    let (doc, review) = read_with(b"##$CFDGTYP= 1\n##$NEWFLAG= yes\n");
    let file = &doc.parameter_files[0];
    let cfdgtyp = param(&review, file, "$CFDGTYP").unwrap();
    assert!(matches!(cfdgtyp.key, Key::Text(_)));
    assert_eq!(show(&review, &cfdgtyp.values), ["num:Int(1)"]);
    assert_eq!(
        show(&review, &param(&review, file, "$NEWFLAG").unwrap().values),
        ["flag:true"]
    );
}

/// A file that is not UTF-8 reads as GBK only when it decodes as GBK into Han text, else as Windows-1252, else as
/// Latin-1, and its strings past ASCII are text slots in that encoding. Accented Western text reads as Windows-1252.
#[test]
fn a_string_that_is_not_utf8_reads_in_its_encoding() {
    let cases: [(&[u8], Encoding, &str); 6] = [
        (b"\xd6\xd0\xce\xc4", Encoding::Gbk, "\u{4e2d}\u{6587}"),
        (b"\x93a\x94", Encoding::Windows1252, "\u{201c}a\u{201d}"),
        (
            b"Caf\xe9 cr\xe8me, M\xfcller",
            Encoding::Windows1252,
            "Caf\u{e9} cr\u{e8}me, M\u{fc}ller",
        ),
        (b"caf\xe9 \x81", Encoding::Latin1, "caf\u{e9} \u{81}"),
        (b"M\xfcller", Encoding::Windows1252, "M\u{fc}ller"),
        (
            b"J\xf6rg Fran\xe7ois",
            Encoding::Windows1252,
            "J\u{f6}rg Fran\u{e7}ois",
        ),
    ];
    for (bytes, encoding, decoded) in cases {
        let mut extra = b"##OWNER= ".to_vec();
        extra.extend_from_slice(bytes);
        extra.extend_from_slice(b"\n##$PROBHD= <");
        extra.extend_from_slice(bytes);
        extra.extend_from_slice(b">\n");
        let (doc, review) = read_with(&extra);
        let file = &doc.parameter_files[0];
        assert_eq!(
            encoding_of(&file.parameter("$PROBHD").unwrap().values),
            encoding
        );
        let want = [format!("text:{decoded}")];
        assert_eq!(
            show(&review, &file.parameter("OWNER").unwrap().values),
            want
        );
        assert_eq!(
            show(&review, &file.parameter("$PROBHD").unwrap().values),
            want
        );
    }
}

/// In a file that is not UTF-8, each string past ASCII reads in the encoding detected for it alone: one whose bytes
/// are valid UTF-8 reads as UTF-8, and one beside it that is not reads as Windows-1252.
#[test]
fn each_string_in_an_8bit_file_reads_in_its_own_encoding() {
    let (doc, review) = read_with(b"##$PROBHD= <\xc3\xa9>\n##$LOCNUC= <\xe9>\n");
    let file = &doc.parameter_files[0];
    let probhd = &file.parameter("$PROBHD").unwrap().values;
    let locnuc = &file.parameter("$LOCNUC").unwrap().values;
    assert_eq!(encoding_of(probhd), Encoding::Utf8);
    assert_eq!(encoding_of(locnuc), Encoding::Windows1252);
    assert_eq!(show(&review, probhd), ["text:\u{e9}"]);
    assert_eq!(show(&review, locnuc), ["text:\u{e9}"]);
}

/// A value of a kind other than its dedicated field holds is refused for a key that places or scales the points, and
/// is a parameter for any other key.
#[test]
fn a_value_of_another_kind_is_refused_only_for_a_placing_key() {
    for key in ["TD", "BYTORDA", "DTYPA", "NC", "SW", "SFO1", "O1", "AQ_mod"] {
        let mut files = one_d();
        let acqus = ACQUS_1D
            .lines()
            .map(|l| {
                if l.starts_with(&format!("##${key}=")) {
                    format!("##${key}= <x>")
                } else {
                    l.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        files[0].1 = format!("{acqus}\n").into_bytes();
        assert!(
            refusal(&files).contains(&format!("not one number in acqus: {key}")),
            "{key}: {}",
            refusal(&files)
        );
    }
    let mut files = one_d();
    files[0].1 = ACQUS_1D
        .replace("##$NS= 16", "##$NS= <many>")
        .replace("##$SOLVENT= <CDCl3>", "##$SOLVENT= 4")
        .into_bytes();
    let Decoded {
        document: doc,
        review,
    } = decoded(&files).unwrap();
    assert_eq!(doc.fid.as_ref().unwrap().td, 200);
    let file = &doc.parameter_files[0];
    assert_eq!(
        show(&review, &file.parameter("$NS").unwrap().values),
        ["text:many"]
    );
    assert!(matches!(
        file.parameter("$SOLVENT").unwrap().values[..],
        [ParameterValue::Whole(_)]
    ));
    assert_eq!(doc.acquisition.as_ref().unwrap().solvent, None);
}

/// The name of a key `jcamp.rs` does not know is lab text, whether a standard `##` key or a private `##$` one: a text
/// slot, never a field, and absent from the document's `Debug`.
#[test]
fn an_unknown_keys_name_is_a_text_slot_and_never_in_the_document() {
    let extra = b"##SECRETSAMPLE= x\n##$SECRETKEY= 3\n";
    let (doc, review) = read_with(extra);
    let acqus = [ACQUS_1D.trim_end_matches("##END=\n").as_bytes(), &extra[..]].concat();
    let shown = format!("{doc:?} {doc:#?}");
    for name in ["SECRETSAMPLE", "SECRETKEY"] {
        assert!(!shown.contains(name), "{name} is in the document");
        let at = acqus
            .windows(name.len())
            .position(|w| w == name.as_bytes())
            .unwrap();
        let region = Region {
            file: FileIndex(0),
            offset: at,
            length: name.len(),
        };
        assert!(
            doc.text_slots().iter().any(|t| t.region() == region),
            "{name}"
        );
        assert!(
            doc.fields().iter().all(|f| f.region.file != region.file
                || f.region.end() <= region.offset
                || region.end() <= f.region.offset),
            "{name} overlaps a field"
        );
        assert_eq!(review.value(region).as_deref(), Some(name));
    }
}

/// `PartialEq` compares what the document holds: renumbering the `pdata` folders from 1 keeps it equal, and so does a
/// text slot blanked to nothing. A constant still differs from no value. The same points stored tiled and untiled
/// differ by the `XDIM` each holds as written, and so do `XDIM= 0` and `XDIM` equal to `SI`, which both leave an axis
/// untiled.
#[test]
fn equality_ignores_procno_numbers_and_blank_slots_but_sees_xdim() {
    let base = read(&one_d()).unwrap();
    let renumbered: Vec<(&str, Vec<u8>)> = one_d()
        .into_iter()
        .map(|(p, b)| {
            let p = match p.strip_prefix("pdata/2/") {
                Some(rest) => match rest {
                    "procs" => "pdata/7/procs",
                    "1r" => "pdata/7/1r",
                    _ => "pdata/7/auditp.txt",
                },
                None => p,
            };
            (p, b)
        })
        .collect();
    let renumbered = read(&renumbered).unwrap();
    assert_eq!(renumbered.processings[1].procno, 7);
    assert_eq!(base, renumbered);

    let tiled = read(&[
        (
            "pdata/1/procs",
            b"##$BYTORDP= 0\n##$DTYPP= 0\n##$SI= 4\n##$XDIM= 2\n##END=\n".to_vec(),
        ),
        ("pdata/1/proc2s", b"##$SI= 2\n##$XDIM= 2\n##END=\n".to_vec()),
        ("pdata/1/2rr", i32_le([0, 1, 4, 5, 2, 3, 6, 7])),
    ])
    .unwrap();
    let untiled = read(&[
        (
            "pdata/1/procs",
            b"##$BYTORDP= 0\n##$DTYPP= 0\n##$SI= 4\n##$XDIM= 4\n##END=\n".to_vec(),
        ),
        ("pdata/1/proc2s", b"##$SI= 2\n##$XDIM= 2\n##END=\n".to_vec()),
        ("pdata/1/2rr", i32_le(0..8)),
    ])
    .unwrap();
    assert_ne!(
        tiled.processings[0].axes[0].submatrix,
        untiled.processings[0].axes[0].submatrix
    );
    assert_eq!(tiled.processings[0].spectra, untiled.processings[0].spectra);
    assert_ne!(tiled, untiled);
    let unwritten = read(&[
        (
            "pdata/1/procs",
            b"##$BYTORDP= 0\n##$DTYPP= 0\n##$SI= 4\n##$XDIM= 0\n##END=\n".to_vec(),
        ),
        ("pdata/1/proc2s", b"##$SI= 2\n##$XDIM= 2\n##END=\n".to_vec()),
        ("pdata/1/2rr", i32_le(0..8)),
    ])
    .unwrap();
    assert_eq!(
        unwritten.processings[0].axes[0].submatrix,
        untiled.processings[0].axes[0].submatrix
    );
    assert_ne!(unwritten, untiled);

    let with_slot = |instrum: &str, solvent: &str| {
        let acqus = ACQUS_1D
            .replace("##$INSTRUM= <spect>", instrum)
            .replace("##$SOLVENT= <CDCl3>", solvent);
        read(&[("acqus", acqus.into_bytes())]).unwrap()
    };
    let typed = with_slot("##$INSTRUM= <spect>", "##$SOLVENT= <a lab mix>");
    assert!(typed.acquisition.as_ref().unwrap().instrument.is_some());
    assert_eq!(typed, with_slot("##$INSTRUM= <>", "##$SOLVENT= <>"));
    assert_eq!(typed, with_slot("", ""));
    assert_ne!(typed, with_slot("", "##$SOLVENT= <CDCl3>"));
}
