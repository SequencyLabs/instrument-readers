use super::*;

#[test]
fn a_file_the_reader_does_not_decode_is_not_refused() {
    let mut files = one_d();
    files.push(("pdata/1/sub/1r", b"not a spectrum".to_vec()));
    files.push(("lists/pp/zg30", b"pulse program".to_vec()));
    files.push(("pdata/x/procs", b"##$SI= 1\n".to_vec()));
    let doc = read(&files).unwrap();
    assert!(doc.refused.is_empty());

    let acqus = doc
        .parameter_files
        .iter()
        .find(|f| f.name == "acqus")
        .unwrap();
    assert_eq!(acqus.parameters.len(), 1);
    assert_eq!(acqus.parameters[0].key, "TITLE");
    assert_eq!(
        show(&acqus.parameters[0].values),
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

#[test]
fn the_comment_path_and_stamp_are_typed() {
    let acqus = ACQUS_1D.replace(
        "##END=\n",
        "$$ 2026-05-29 14:52:03.540 +0800  someone@host\n$$ D:/data/sample-7/1/acqus\n##END=\n",
    );
    let mut files = one_d();
    files[0].1 = acqus.clone().into_bytes();
    let doc = read(&files).unwrap();
    let acq = doc.acquisition.as_ref().unwrap();
    assert_eq!(acq.data_path.as_deref(), Some("D:/data/sample-7/1/acqus"));
    let stamp = acq.stamped_at.unwrap();
    assert_eq!(stamp.to_seconds_string(), "2026-05-29 14:52:03 +0800");
    assert!(Timestamp::DOMAIN.contains(Value::Int(stamp.unix_nanos().unwrap())));
    let file = &doc.parameter_files[0];
    assert_eq!(
        show(&file.parameter("$$").unwrap().values),
        ["text:someone@host"]
    );
}

#[test]
fn every_parameter_value_is_typed() {
    let extra = "##JCAMPDX= 5.0\n##OWNER= someone\n##$CNST= (0..2)\n0 -1.5e3 4\n##$HOLDER= 12\n\
##$LOCKED= yes\n##$PROBHD= <5 mm probe>\n##$SPNAM= (0..2)\n<Q3.1000> <Bip720,50,20.1> <>\n\
##ORIGIN= Bruker BioSpin GmbH\n##$PROBINPUTS= (0..1)\n<1H> <13C/15N>\n##$CFDGTYP= 1\n##$NEWFLAG= yes\n##END=\n";
    let acqus = ACQUS_1D.replace("##END=\n", extra);
    let mut files = one_d();
    files[0].1 = acqus.clone().into_bytes();
    let doc = read(&files).unwrap();
    let file = &doc.parameter_files[0];
    let values = |key: &str| show(&file.parameter(key).unwrap().values);
    assert_eq!(values("JCAMPDX"), ["text:5.0"]);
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
    assert_eq!(values("$HOLDER"), ["num:Int(12)"]);
    assert_eq!(values("$LOCKED"), ["flag:true"]);
    assert_eq!(values("$PROBHD"), ["text:5 mm probe"]);
    assert_eq!(
        values("$SPNAM"),
        ["text:Q3.1000", "text:Bip720,50,20.1", "empty"]
    );
    assert_eq!(values("ORIGIN"), ["text:Bruker BioSpin GmbH"]);
    assert_eq!(file.parameter("$PROBINPUTS").unwrap().count, Some(2));
    assert_eq!(values("$PROBINPUTS"), ["text:1H", "text:13C/15N"]);
    assert_eq!(values("$CFDGTYP"), ["num:Int(1)"]);
    assert_eq!(values("$NEWFLAG"), ["flag:true"]);
    assert!(file.parameter("$TD").is_none());
}

fn read_with(extra: &[u8]) -> BrukerDocument {
    let mut acqus = ACQUS_1D.trim_end_matches("##END=\n").as_bytes().to_vec();
    acqus.extend_from_slice(extra);
    acqus.extend_from_slice(b"##END=\n");
    let mut files = one_d();
    files[0].1 = acqus;
    let doc = read(&files).unwrap();
    let fid = doc.fid.as_ref().unwrap();
    assert_eq!((fid.td, fid.rows, fid.points_per_row), (200, 1, 100));
    assert_eq!(
        doc.acquisition.as_ref().unwrap().axes[0]
            .td
            .unwrap()
            .as_f64(),
        200.0
    );
    doc
}

#[test]
fn a_string_that_is_not_utf8_reads_in_its_encoding() {
    let cases: [(&[u8], &str); 6] = [
        (b"\xd6\xd0\xce\xc4", "\u{4e2d}\u{6587}"),
        (b"\x93a\x94", "\u{201c}a\u{201d}"),
        (
            b"Caf\xe9 cr\xe8me, M\xfcller",
            "Caf\u{e9} cr\u{e8}me, M\u{fc}ller",
        ),
        (b"caf\xe9 \x81", "caf\u{e9} \u{81}"),
        (b"M\xfcller", "M\u{fc}ller"),
        (b"J\xf6rg Fran\xe7ois", "J\u{f6}rg Fran\u{e7}ois"),
    ];
    for (bytes, decoded) in cases {
        let mut extra = b"##OWNER= ".to_vec();
        extra.extend_from_slice(bytes);
        extra.extend_from_slice(b"\n##$PROBHD= <");
        extra.extend_from_slice(bytes);
        extra.extend_from_slice(b">\n##$LOCNUC= <\xc3\xa9>\n");
        let doc = read_with(&extra);
        let file = &doc.parameter_files[0];
        let want = [format!("text:{decoded}")];
        assert_eq!(show(&file.parameter("OWNER").unwrap().values), want);
        assert_eq!(show(&file.parameter("$PROBHD").unwrap().values), want);
        assert_eq!(
            show(&file.parameter("$LOCNUC").unwrap().values),
            ["text:\u{e9}"]
        );
    }
}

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
            refusal(&files).contains(&format!("in acqus: {key} is not one number")),
            "{key}: {}",
            refusal(&files)
        );
    }
    let mut files = one_d();
    files[0].1 = ACQUS_1D
        .replace("##$NS= 16", "##$NS= <many>")
        .replace("##$SOLVENT= <CDCl3>", "##$SOLVENT= 4")
        .into_bytes();
    let doc = read(&files).unwrap();
    assert_eq!(doc.fid.as_ref().unwrap().td, 200);
    let file = &doc.parameter_files[0];
    assert_eq!(show(&file.parameter("$NS").unwrap().values), ["text:many"]);
    assert!(matches!(
        file.parameter("$SOLVENT").unwrap().values[..],
        [ParameterValue::Whole(_)]
    ));
    assert_eq!(doc.acquisition.as_ref().unwrap().solvent, None);
}
