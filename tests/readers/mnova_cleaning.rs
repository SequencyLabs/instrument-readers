//! A MestReNova document cleaned the way the Python cleaner cleans one: each value its reader places masked in
//! place, and each embedded file masked and deflated back into its stream.

#![allow(clippy::unwrap_used)]

use crate::common;

use common::{be32 as be, mnova_file_entry, mnova_row as row, qt};
use sequency_instruments::{mnova, written};

fn file(name: &str, text: &[u8]) -> Vec<u8> {
    mnova_file_entry(name, text, &format!("//nmr-pc/zhangsan/1/{name}"))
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
    let owner = qt("XXXXXXXX");
    assert!(clean.windows(owner.len()).any(|w| w == owner));
    let line = b"##OWNER= XXXXXXXX\n";
    assert!(embedded.windows(line.len()).any(|w| w == line));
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

fn row_document(rows: &[Vec<u8>]) -> Vec<u8> {
    [
        &b"Mestrelab Research S.L.\xf1\xe2\xd3\xc4"[..],
        &[0; 64],
        &rows.concat(),
    ]
    .concat()
}

fn person_values(doc: &[u8]) -> Vec<String> {
    written::read("mnova", "d.mnova", doc)
        .unwrap()
        .iter()
        .map(|v| {
            let units: Vec<u16> = v
                .value
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_be_bytes(c))
                .collect();
            String::from_utf16_lossy(&units)
        })
        .collect()
}

#[test]
fn bruker_masks_usera1_in_an_acqus() {
    let acqus = b"##TITLE= Parameter file, TopSpin 4.5.0\n##$USERA1= <zhangsan>\n##END=\n";
    let found = written::read("bruker", "1/acqus", acqus).unwrap();
    assert!(found.iter().any(|v| v.value == b"zhangsan"));
}

#[test]
fn a_user_parameter_row_is_masked_as_bruker_masks_it_and_a_name_or_title_row_is_not() {
    let d = row_document(&[
        row("Owner", "zhangsan", "OWNER", "", 1001, 14),
        row("USERA1", "lisi", "USERA1", "", 1001, 14),
        row("USER", "wangwu", "USER", "", 1001, 14),
        row("USERP2", "zhaoliu", "USERP2", "", 1001, 14),
        row("Name", "SAMPLE-01", "NAME", "", 1001, 14),
        row("Title", "proton", "TITLE", "", 1001, 14),
    ]);
    assert_eq!(person_values(&d), ["zhangsan", "lisi", "wangwu", "zhaoliu"]);
}
