//! A MestReNova document cleaned the way the Python cleaner cleans one: each value its reader places masked in
//! place, and each embedded file masked and deflated back into its stream.

#![allow(clippy::unwrap_used)]

use std::io::Write as _;

use sequency_instruments::{mnova, written};

fn qt(text: &str) -> Vec<u8> {
    qt_bytes(
        &text
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>(),
    )
}

fn qt_bytes(data: &[u8]) -> Vec<u8> {
    [&(data.len() as u32).to_be_bytes()[..], data].concat()
}

fn be(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// An entry of a file table: its name, flags and dates, its text in qCompress's frame, the path it came from, and a
/// null string.
fn file(name: &str, text: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(text).unwrap();
    let stream = encoder.finish().unwrap();
    [
        qt(name),
        be(&[0x1f, 0]),
        b"\0%\x8bO\x03\x19\xde\x9c\xff".repeat(3),
        vec![0; 4],
        be(&[stream.len() as u32 + 4, text.len() as u32]),
        stream,
        qt(&format!("//nmr-pc/zhangsan/1/{name}")),
        vec![0xff; 4],
    ]
    .concat()
}

/// A parameter row: its header and id, the acqus key it shows or else its formula, a tag, its value, the id's last
/// byte, and its label. MestReNova 6 writes a shorter header, and an empty string where 14 writes a null one before
/// a formula.
fn row(label: &str, value: &str, key: &str, formula: &str, id: u32, version: u32) -> Vec<u8> {
    let header = [&be(&[13, 5, 0])[..], &[1], &be(&[id, 1])].concat();
    let header = if version == 14 {
        [header, be(&[8, 0xffff_ffff, 0])].concat()
    } else {
        [header, be(&[0])].concat()
    };
    let none = if version == 14 {
        vec![0xff; 4]
    } else {
        vec![0; 4]
    };
    let shows = if key.is_empty() {
        let formula = if formula.is_empty() {
            vec![0xff; 4]
        } else {
            qt(formula)
        };
        [none, formula].concat()
    } else {
        [qt("acqus"), qt(key)].concat()
    };
    let value = if value.is_empty() {
        vec![0xff; 4]
    } else {
        qt(value)
    };
    [header, shows, vec![0xff], value, vec![id as u8], qt(label)].concat()
}

/// The parameter table MestReNova's import writes, each row's label after it.
fn table(version: u32) -> Vec<u8> {
    [
        row(
            "Data File Name",
            "//nmr-pc/zhangsan/20250905/1/fid",
            "",
            "",
            1007,
            version,
        ),
        row(
            "Title",
            "20250905.1.fid",
            "",
            "=brukerExpName(datafile(_FILEPATH_), parm.txt(NAME))",
            1001,
            version,
        ),
        row(
            "Comment",
            "李四的样品",
            "",
            "=Str.trimStr(title())",
            1001,
            version,
        ),
        row(
            "Origin",
            "Bruker BioSpin GmbH & Co. KG",
            "ORIGIN",
            "",
            1001,
            version,
        ),
        row("Owner", "zhangsan", "OWNER", "", 1001, version),
        row("Solvent", "DMSO", "$SOLVENT", "", 1001, version),
    ]
    .concat()
}

/// A document of one experiment after `head`, its acqus in a file table, then an FID of four float32 points.
fn document(head: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let acqus = b"##TITLE= Parameter file, TopSpin 4.5.0\n##$NUC1= <1H>\n##OWNER= zhangsan\n\
        $$ D:/nmr_data/zhangsan/20250905/1/acqus\n";
    let points: Vec<u8> = [1.5f32, -2.0, 3.25, 0.5]
        .iter()
        .flat_map(|p| p.to_be_bytes())
        .collect();
    let fid_header = b"\0\0\0\0\x01\0\0\x04\0\x05\0\x04\0\0\x01";
    let fid = [
        &be(&[(fid_header.len() + points.len()) as u32])[..],
        fid_header,
        &points,
    ]
    .concat();
    let doc = [
        &b"Mestrelab Research S.L.\xf1\xe2\xd3\xc4"[..],
        &[0; 64],
        head,
        &be(&[1]),
        &file("acqus", acqus),
        b"\x78\x9c not a stream",
        &[0; 16],
        &fid,
    ]
    .concat();
    (doc, fid)
}

/// An embedded file's name, and where its entry, stream, path and the bytes after it sit.
type Entry = (
    String,
    (usize, usize),
    usize,
    usize,
    (usize, usize),
    (usize, usize),
);

fn entries(content: &[u8]) -> Vec<Entry> {
    mnova::parse_embedded(content)
        .unwrap()
        .into_iter()
        .map(|e| (e.name, e.entry, e.start, e.end, e.path, e.after))
        .collect()
}

#[test]
fn a_cleaned_document_keeps_its_records_spectra_and_fids_where_they_were() {
    let (doc, fid) = document(&table(14));
    let mut clean = doc.clone();
    for v in written::read("mnova", "d.mnova", &doc).unwrap() {
        let at = v.at.unwrap();
        for b in &mut clean[at..at + v.value.len()] {
            if *b != 0 {
                *b = b'X';
            }
        }
    }
    let members: Vec<(String, Vec<u8>)> = written::unpack(&[("d.mnova", &doc)])
        .unwrap()
        .into_iter()
        .map(|(key, text)| {
            (
                key,
                String::from_utf8(text)
                    .unwrap()
                    .replace("zhangsan", "XXXXXXXX")
                    .into_bytes(),
            )
        })
        .collect();
    let mut files = vec![("d.mnova", &clean[..])];
    files.extend(members.iter().map(|(key, text)| (key.as_str(), &text[..])));
    let clean = written::pack(&files).unwrap().remove(0).1.into_owned();

    assert_eq!((clean.len(), entries(&clean)), (doc.len(), entries(&doc)));
    let rows = |content: &[u8]| {
        mnova::parse_rows(content)
            .unwrap()
            .into_iter()
            .map(|r| (r.span, r.label, r.key, r.formula, r.value))
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(&clean), rows(&doc));
    let measurements = mnova::parse_measurements(&doc);
    assert!(!measurements.is_empty());
    assert!(measurements.iter().all(|&(a, b)| clean[a..b] == doc[a..b]));
    assert_eq!(clean.windows(fid.len()).filter(|w| *w == fid).count(), 1);
    let embedded: Vec<u8> = mnova::parse_embedded(&clean)
        .unwrap()
        .into_iter()
        .flat_map(|e| e.text)
        .collect();
    let wide: Vec<u8> = "zhangsan"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    for (haystack, needle) in [(&embedded, &b"zhangsan"[..]), (&clean, &wide)] {
        assert!(!haystack.windows(needle.len()).any(|w| w == needle));
    }
    let solvent = qt("DMSO");
    assert!(clean.windows(solvent.len()).any(|w| w == solvent));
}

#[test]
fn a_mestrenova_6_row_reads_its_label_key_and_formula() {
    let (doc, _) = document(&table(6));
    let rows: Vec<_> = mnova::parse_rows(&doc)
        .unwrap()
        .into_iter()
        .map(|r| (r.label, r.key, r.formula.is_some()))
        .take(5)
        .collect();
    let own = |s: &str| Some(s.to_owned());
    assert_eq!(
        rows,
        [
            (own("Data File Name"), None, true),
            (own("Title"), None, true),
            (own("Comment"), None, true),
            (own("Origin"), own("ORIGIN"), false),
            (own("Owner"), own("OWNER"), false),
        ]
    );
}
