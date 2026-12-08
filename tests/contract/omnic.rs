//! OMNIC `.spa` on the contract. Every fixture is synthetic: made-up points and made-up text.

use sequency_instruments::document::{Counts, Decoded};
use sequency_instruments::omnic::document::{SpaDocument, read_document};
use sequency_instruments::types::VendorFormat;

use crate::harness::{Files, Format};

const HEADER_LEN: usize = 304;

/// An `.spa` file: the header with `title`, then a 16-byte directory entry and the payload for each block. A key 130
/// block's entry takes its sequence number from its order among them, counting from 1.
fn spa(title: &[u8], blocks: &[(u8, u8, &[u8])]) -> Vec<u8> {
    let mut out = vec![0u8; HEADER_LEN + blocks.len() * 16];
    out[0..20].copy_from_slice(b"Spectral Data File\r\n");
    out[30..30 + title.len()].copy_from_slice(title);
    out[286..292].copy_from_slice(b"\x1a\x00\x01\x00\xca\x03");
    out[292..294].copy_from_slice(&1u16.to_le_bytes());
    out[294..296].copy_from_slice(&u16::try_from(blocks.len()).unwrap().to_le_bytes());
    out[296..300].copy_from_slice(&3_950_000_000u32.to_le_bytes());
    out[300..304].copy_from_slice(&2u32.to_le_bytes());
    let mut sequence = 0u16;
    for (i, &(key, sub, payload)) in blocks.iter().enumerate() {
        let base = HEADER_LEN + i * 16;
        let offset = u32::try_from(out.len()).unwrap();
        out[base] = key;
        out[base + 1] = sub;
        out[base + 2..base + 6].copy_from_slice(&offset.to_le_bytes());
        out[base + 6..base + 10]
            .copy_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        if key == 130 {
            sequence += 1;
            out[base + 10..base + 12].copy_from_slice(&sequence.to_le_bytes());
        }
        out.extend_from_slice(payload);
    }
    out
}

/// A key 2 spectrum header: `n` points, wavenumbers in cm⁻¹, `y_code`, from `first` to `last`.
fn key2(n: u32, y_code: u8, first: f32, last: f32) -> Vec<u8> {
    let mut h = vec![0u8; 140];
    h[4..8].copy_from_slice(&n.to_le_bytes());
    h[8] = 1;
    h[12] = y_code;
    h[16..20].copy_from_slice(&first.to_le_bytes());
    h[20..24].copy_from_slice(&last.to_le_bytes());
    h
}

fn floats(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn minimal() -> Vec<u8> {
    let points = floats([0.125, 0.5, 1.25, 0.75, 0.0625]);
    spa(
        b"Synthetic",
        &[(2, 0, &key2(5, 0x11, 4000.0, 400.0)), (3, 0, &points)],
    )
}

/// A spectrum with a comment, a history, interferograms and bench parameters, in transmittance percent.
fn rich() -> Vec<u8> {
    let n = 64u32;
    let points = floats((0..n).map(|i| 100.0 - (i as f32).sqrt() * 3.0));
    let mut ifg_header = vec![0u8; 24];
    ifg_header[0..4].copy_from_slice(&4u32.to_le_bytes());
    let ifg = floats([0.5, -0.25, 0.125, -0.0625]);
    let comment = b"made-up comment\0".to_vec();
    let history = b"Collect Sample\r\n\t made-up history line\r\n\0".to_vec();
    spa(
        b"Synthetic transmittance",
        &[
            (2, 0, &key2(n, 0x10, 3999.5, 450.25)),
            (3, 0, &points),
            (4, 0, &comment),
            (27, 0, &history),
            (100, 0, &ifg_header),
            (101, 0, &ifg_header),
            (102, 0, &ifg),
            (103, 0, &ifg),
            (106, 0, &[0u8; 56]),
            (128, 1, &[0u8; 128]),
        ],
    )
}

/// A spectrum with every other block the reader knows: peak labels (key 104), flags (key 105), bench parameters with
/// values other than zero (key 106), and the experiment, system status and report table sub-blocks of key 130.
fn annotated() -> Vec<u8> {
    let n = 8u32;
    let points = floats((0..n).map(|i| 0.5 + i as f32 / 16.0));
    let mut header = key2(n, 0x11, 4000.0, 400.0);
    header[0..4].copy_from_slice(&3u32.to_le_bytes());
    header[24..28].copy_from_slice(&1.5f32.to_le_bytes());
    let mut peaks = 2u32.to_le_bytes().to_vec();
    for (x, y, label) in [
        (1715.5f32, 0.85f32, b"made-up peak".as_slice()),
        (2950.25, 0.25, b""),
    ] {
        peaks.extend_from_slice(&0x1008u16.to_le_bytes());
        peaks.extend(floats([x, x + 1.0, y]));
        peaks.extend_from_slice(label);
        peaks.push(0);
    }
    peaks.extend_from_slice(&[0u8; 3]);
    let mut aux = vec![0u8; 12];
    aux[0] = 2;
    aux[2] = 4;
    aux[4..8].copy_from_slice(&0x0080_1000u32.to_le_bytes());
    let mut bench = vec![0u8; 56];
    bench[0..4].copy_from_slice(&7u32.to_le_bytes());
    bench[20..24].copy_from_slice(&2.5f32.to_le_bytes());
    bench[24..28].copy_from_slice(&15_798.0f32.to_le_bytes());
    bench[52..56].copy_from_slice(&0x10u32.to_le_bytes());

    let mut experiment = vec![0u8; 932];
    experiment[0..2].copy_from_slice(&0x0079u16.to_le_bytes());
    experiment[2..6].copy_from_slice(&925u32.to_le_bytes());
    experiment[6..10].copy_from_slice(&1u32.to_le_bytes());
    experiment[10..24].copy_from_slice(b"C:\\made-up.exp");
    experiment[90..97].copy_from_slice(b"made-up");
    experiment[409..411].copy_from_slice(&3u16.to_le_bytes());
    experiment[413..420].copy_from_slice(b"made-up");
    experiment[515..519].copy_from_slice(&5u32.to_le_bytes());
    experiment[531..535].copy_from_slice(&4.0f32.to_le_bytes());

    let mut status = 0x009eu16.to_le_bytes().to_vec();
    let payload: Vec<u8> = [
        &2u16.to_le_bytes()[..],
        &5u16.to_le_bytes(),
        b"{rtf\0",
        &3u16.to_le_bytes(),
        b"OK\0",
    ]
    .concat();
    status.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    status.extend_from_slice(&payload);
    status.resize(status.len().next_multiple_of(4), 0);

    let body = b"made-up table";
    let body_len = 4 + body.len() + 1;
    let mut table = vec![0u8; (532 + body_len).next_multiple_of(4)];
    table[0..2].copy_from_slice(&0x00abu16.to_le_bytes());
    table[2..6].copy_from_slice(&526u32.to_le_bytes());
    table[6..8].copy_from_slice(&1u16.to_le_bytes());
    table[8..17].copy_from_slice(b"PEAKTABLE");
    table[520..524].copy_from_slice(&0x42u32.to_le_bytes());
    table[532..536].copy_from_slice(&u32::try_from(body_len).unwrap().to_le_bytes());
    table[536..536 + body.len()].copy_from_slice(body);

    spa(
        b"Synthetic annotated",
        &[
            (2, 0, &header),
            (3, 0, &points),
            (104, 0, &peaks),
            (105, 0, &aux),
            (106, 0, &bench),
            (130, 0, &experiment),
            (130, 0, &status),
            (130, 0, &table),
        ],
    )
}

pub struct Omnic;

impl Format for Omnic {
    type Doc = SpaDocument;
    const NAME: &'static str = "OMNIC .spa";
    const VENDOR: VendorFormat = VendorFormat::OmnicSpa;

    fn fixtures() -> Vec<Files> {
        vec![
            vec![("minimal.spa".to_owned(), minimal())],
            vec![("rich.spa".to_owned(), rich())],
            vec![("annotated.spa".to_owned(), annotated())],
        ]
    }

    fn read(files: &Files) -> Result<Decoded<SpaDocument>, String> {
        match files.as_slice() {
            [(_, data)] => read_document(data).map_err(|e| e.to_string()),
            _ => Err("an .spa measurement is one file".to_owned()),
        }
    }

    /// An `.spa` file has no checksum, and its lengths are the directory's, which a probe may break.
    fn fix_up(_files: &mut Files) {}

    /// One spectrum of the point count at byte 4 of the key 2 block, found through the directory.
    fn declared(files: &Files) -> Counts {
        let data = &files[0].1;
        let u32_at = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let entries = usize::from(u16::from_le_bytes([data[294], data[295]]));
        let header = (0..entries)
            .map(|i| HEADER_LEN + i * 16)
            .find(|&base| data[base] == 2)
            .map(|base| u32_at(base + 2) as usize)
            .unwrap();
        Counts {
            spectra: 1,
            points: u32_at(header + 4) as usize,
            ..Counts::default()
        }
    }
}

/// Runs every check, and prints the injection and honesty tally, which the pull request reports.
#[test]
fn omnic_spa_passes_the_contract() {
    let tally = crate::harness::run::<Omnic>();
    assert!(tally.flipped > 0);
}

#[test]
fn omnic_spa_refuses_a_unit_no_writer_can_scale_or_place() {
    let points = floats([1.0, 2.0]);
    for header in [key2(2, 0x0F, 4000.0, 400.0), {
        let mut h = key2(2, 0x11, 4000.0, 400.0);
        h[8] = 3;
        h
    }] {
        let file = spa(b"", &[(2, 0, &header), (3, 0, &points)]);
        assert!(read_document(&file).is_err());
    }
    assert!(
        read_document(&spa(
            b"",
            &[(2, 0, &key2(2, 0x11, 4000.0, 400.0)), (3, 0, &points)]
        ))
        .is_ok()
    );
}

#[test]
fn omnic_spa_measurement_is_the_spectrum_alone() {
    use sequency_instruments::document::{Document, Measurement};
    use sequency_instruments::export::jcamp_spectrum::{Ordinate, Technique};
    let doc = read_document(&rich()).unwrap().document;
    let measurements = doc.measurements();
    let [Measurement::Spectrum(s)] = measurements.as_slice() else {
        panic!("not one spectrum");
    };
    assert_eq!(
        (s.technique, s.ordinate),
        (Technique::Infrared, Ordinate::TransmittancePercent)
    );
    assert_eq!((s.first_x, s.last_x), (3999.5, 450.25));
    assert_eq!(s.y.len(), 64);
    assert_eq!(s.acquired_unix, Some(3_950_000_000 - 2_209_075_200));
    assert_eq!(doc.text_slots().len(), 3);
}

/// The interferograms, bench parameters and peak positions are in the document, typed, for the vendor writer, and no
/// open file carries them.
#[test]
fn omnic_spa_holds_its_vendor_only_numbers_and_arrays() {
    use sequency_instruments::document::{Document, FieldKind};
    use sequency_instruments::omnic::NumberRole;
    use sequency_instruments::omnic::document::Word;
    let doc = read_document(&rich()).unwrap().document;
    let ifg = [0.5, -0.25, 0.125, -0.0625];
    assert_eq!(doc.sample_interferogram.as_deref(), Some(&ifg[..]));
    assert_eq!(doc.background_interferogram.as_deref(), Some(&ifg[..]));
    let doc = read_document(&annotated()).unwrap().document;
    let peaks: Vec<Word> = doc.vendor_values(NumberRole::PeakPosition).collect();
    assert_eq!(
        peaks,
        [1715.5, 1716.5, 0.85, 2950.25, 2951.25, 0.25].map(Word::F32)
    );
    let bench: Vec<Word> = doc.vendor_values(NumberRole::Bench).collect();
    assert_eq!(bench.len(), 10);
    assert_eq!(bench[0], Word::U32(7));
    assert_eq!(bench[5], Word::F32(2.5));
    assert_eq!(bench[6], Word::F32(15_798.0));
    assert!(doc.sample_interferogram.is_none());
    let open = crate::harness::open_files(Omnic::VENDOR, &doc).unwrap();
    let text = String::from_utf8(open[0].bytes.clone()).unwrap();
    assert!(!text.contains("1715.5") && !text.contains("15798"));
    let directory = 304..304 + 8 * 16;
    for f in doc.fields() {
        if directory.contains(&f.region.offset) {
            assert!(
                matches!(f.kind, FieldKind::Structure | FieldKind::Number),
                "{f:?}"
            );
            let in_entry = (f.region.offset - 304) % 16;
            if (2..10).contains(&in_entry) {
                assert_eq!(f.kind, FieldKind::Structure, "{f:?}");
            }
        }
    }
}

/// The lab's text is in the review store the reader returns beside the document, and nowhere in the document.
#[test]
fn omnic_spa_keeps_its_text_in_the_review_store_alone() {
    use sequency_instruments::document::{Document, Region};
    let Decoded { document, review } = read_document(&rich()).unwrap();
    let title = Region::single(30, b"Synthetic transmittance".len());
    assert_eq!(
        review.value(title).as_deref(),
        Some("Synthetic transmittance")
    );
    assert_eq!(review.slots().count(), document.text_slots().len());
    let shown = format!("{document:?} {review:?}");
    assert!(
        !shown.contains("Synthetic") && !shown.contains("made-up"),
        "{shown}"
    );
}

/// ASCII text is labeled ASCII, text with other UTF-8 is labeled UTF-8, and each terminator stays outside its slot. The
/// report table's name is structure, not text.
#[test]
fn omnic_spa_labels_each_slot_and_keeps_terminators_outside() {
    use sequency_instruments::document::{Document, Encoding, FieldKind};
    let data = annotated();
    let doc = read_document(&data).unwrap().document;
    let slots = doc.text_slots();
    let fields = doc.fields();
    assert!(!slots.is_empty());
    for t in &slots {
        let r = t.region();
        assert_eq!(t.encoding(), Encoding::Ascii, "{r:?}");
        assert!(!data[r.offset..r.offset + r.length].contains(&0), "{r:?}");
        let end = r.offset + r.length;
        assert_eq!(data[end], 0, "{r:?}");
        let terminator = fields
            .iter()
            .find(|f| (f.region.offset..f.region.offset + f.region.length).contains(&end));
        assert_eq!(
            terminator.map(|f| f.kind),
            Some(FieldKind::Structure),
            "{r:?}"
        );
    }
    let name = data.windows(9).position(|w| w == b"PEAKTABLE").unwrap();
    assert!(slots.iter().all(|t| {
        let r = t.region();
        !(r.offset..r.offset + r.length).contains(&name)
    }));
    assert!(fields.iter().any(|f| f.kind == FieldKind::Structure
        && (f.region.offset..f.region.offset + f.region.length).contains(&name)));

    let comment = "made-up caf\u{e9}\0".as_bytes();
    let utf8 = spa(
        b"Synthetic",
        &[
            (2, 0, &key2(1, 0x11, 4000.0, 400.0)),
            (3, 0, &floats([0.5])),
            (4, 0, comment),
        ],
    );
    let doc = read_document(&utf8).unwrap().document;
    let encodings: Vec<Encoding> = doc.text_slots().iter().map(|t| t.encoding()).collect();
    assert_eq!(encodings, [Encoding::Ascii, Encoding::Utf8]);
}

/// A string whose length the file declares must end in its terminator, so one that does not fails the read.
#[test]
fn omnic_spa_refuses_a_declared_string_without_its_terminator() {
    let mut data = annotated();
    let at = data.windows(3).position(|w| w == b"OK\0").unwrap();
    data[at + 2] = b'X';
    let why = read_document(&data).unwrap_err().to_string();
    assert!(why.contains("missing NUL terminator"), "{why}");
}
