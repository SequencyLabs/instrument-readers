//! The harness checked against itself: a toy format, and one broken variant of it for each check, which that check
//! must fail.
//!
//! A toy file is `TOY1`, a `u32` point count, an 8-byte text slot, that many `f32` points, and a 4-byte trailer the
//! reader drops. The toy vendor writer leaves the trailer out. A toy measurement may have a second file, `notes.txt`,
//! which is one text slot, so the harness runs on a file index other than 0.
//!
//! [`STRUCTURE_TERMINATOR`] and [`NUMBER_TERMINATOR`] end the 8-byte text slot at a NUL, with zero padding after it.
//!
//! Every variant passes the honesty check except the ones [`HONESTY_FAILS`] lists, each of which tags a byte whose flip
//! does not do what [`FieldKind`] says for its kind.

use sequency_instruments::document::Points;
use sequency_instruments::document::{
    AllowedDrop, AllowedWithheldMeasurement, Counts, Decoded, Document, Dropped, Encoding, Field,
    FieldKind, FileIndex, Measurement, Region, ReviewTexts, Text, WithheldMeasurement,
};
use sequency_instruments::export::jcamp_spectrum::{Ordinate, Spectrum1D, Technique};

use sequency_instruments::types::VendorFormat;

use crate::harness::{self, Files, Format};

/// Declares each variant as a `u8` const numbered by its place in the list, and [`VARIANTS`]: each variant's id,
/// name and honesty check. A variant is declared here or nowhere, so none can be left out of [`VARIANTS`], and
/// [`read_toy`] refuses to compile for an id past its end.
macro_rules! variants {
    ($($(#[doc = $doc:literal])* $bug:ident,)*) => {
        variants!(@number 0u8; $($(#[doc = $doc])* $bug,)*);
        const VARIANTS: [(u8, &str, Honesty); [$(stringify!($bug)),*].len()] =
            [$(($bug, stringify!($bug), honesty::<$bug> as Honesty)),*];
    };
    (@number $n:expr; $(#[doc = $doc:literal])* $bug:ident, $($rest:tt)*) => {
        $(#[doc = $doc])*
        const $bug: u8 = $n;
        variants!(@number $n + 1; $($rest)*);
    };
    (@number $n:expr;) => {};
}

/// A variant's honesty check: how many bits it flipped, or why it failed.
type Honesty = fn() -> Result<usize, String>;

variants! {
    GOOD,
    GAP,
    OVERLAP,
    NONZERO_DROP,
    LEAK,
    SHORT_READ,
    BREAKING_FIX_UP,
    ALLOWED_NONZERO_DROP,
    VENDOR_WRITER,
    VENDOR_WRITER_STILL_LISTED,
    UNLISTED,
    VENDOR_WRITER_KEEPS_TEXT,
    SIZED_BY_LENGTH,
    /// Tags the text slot's bytes as a measured value, which the document does not hold.
    TEXT_AS_MEASURED,
    /// Writes the text slot's last two bytes and the first point's first two, so only a probe that spans the slot and the
    /// point survives.
    LEAK_SPAN,
    /// Decodes the text slot as GBK and writes it re-encoded as UTF-8.
    REENCODE,
    /// Has a vendor writer that changes a point.
    VENDOR_WRITER_CHANGES_POINT,
    /// Has a vendor writer that keeps the trailer, which reads back as a dropped region.
    VENDOR_WRITER_KEEPS_TRAILER,
    /// Stores no bytes in the review store for its text slot.
    WRONG_REVIEW_BYTES,
    /// Withholds its spectrum from the open writers by a name it lists.
    WITHHELD,
    /// Withholds its spectrum from the open writers by a name it does not list.
    UNLISTED_WITHHELD,
    /// Sizes its points by the file length, like [`SIZED_BY_LENGTH`], and balances its counts by withholding whatever the
    /// header declares beyond them, under a listed name, from bytes it never read.
    WITHHELD_PLUG,
    /// Lists its withheld name twice.
    REPEATED_WITHHELD,
    /// Checks only `TOY` of the magic number, yet tags all four bytes a constant, so its fourth byte is not held.
    UNHELD_CONSTANT,
    /// Tags the trailer, which the reader neither checks nor holds, as structure instead of a dropped region.
    UNHELD_STRUCTURE,
    /// Has a fix-up that recomputes the point count from the file's length, as a real format's fix-up recomputes a length
    /// or a checksum, so the honesty check must read a flipped count without the fix-up.
    COUNT_FIXED_UP,
    /// Ends its text slot at a NUL and tags the terminator structure: a flipped terminator resizes the slot.
    STRUCTURE_TERMINATOR,
    /// Ends its text slot at a NUL, as [`STRUCTURE_TERMINATOR`] does, but tags the terminator a number, which the
    /// document does not hold: a flipped terminator only moves the slot.
    NUMBER_TERMINATOR,
}

struct ToyDoc<const BUG: u8> {
    text: Text,
    notes: Option<Text>,
    points: Vec<f32>,
    points_end: usize,
    trailer: Option<Region>,
    /// The terminated variants' NUL and the zero padding after it, up to byte 16.
    terminator: Option<Region>,
    /// Bytes of the file the leaking variants keep and write: four, so only a four-byte probe catches them.
    leak: Vec<u8>,
    /// The point count the header declares.
    declared: usize,
}

/// Compares the points by their bits, which is all a toy document holds.
impl<const BUG: u8> PartialEq for ToyDoc<BUG> {
    fn eq(&self, other: &Self) -> bool {
        self.points.len() == other.points.len()
            && self
                .points
                .iter()
                .zip(&other.points)
                .all(|(a, b)| a.to_bits() == b.to_bits())
    }
}

fn toy_file(points: &[f32], trailer: [u8; 4]) -> Vec<u8> {
    let mut out = b"TOY1".to_vec();
    out.extend_from_slice(&u32::try_from(points.len()).unwrap().to_le_bytes());
    out.extend_from_slice(b"made-up!");
    for p in points {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out.extend_from_slice(&trailer);
    out
}

fn read_toy<const BUG: u8>(files: &Files) -> Result<Decoded<ToyDoc<BUG>>, String> {
    const {
        assert!(
            (BUG as usize) < VARIANTS.len(),
            "a toy variant declared outside variants!"
        )
    };
    let mut review = ReviewTexts::new();
    let (data, notes) = match files.as_slice() {
        [(_, data)] => (data, None),
        [(_, data), (_, notes)] if !notes.is_empty() => (
            data,
            Some(review.slot(
                Region {
                    file: FileIndex(1),
                    offset: 0,
                    length: notes.len(),
                },
                notes,
                Encoding::Utf8,
            )),
        ),
        _ => return Err("one or two files".to_owned()),
    };
    let magic: &[u8] = if BUG == UNHELD_CONSTANT {
        b"TOY"
    } else {
        b"TOY1"
    };
    if !data.starts_with(magic) || (BUG == BREAKING_FIX_UP && data[4..8] == [0xFF; 4]) {
        return Err("not a toy file".to_owned());
    }
    let declared = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
    let n = if matches!(BUG, SIZED_BY_LENGTH | WITHHELD_PLUG) {
        (data.len() - 20) / 4
    } else {
        declared
    };
    let points_end = 16 + n * 4;
    if n < 2 || (data.len() != points_end && data.len() != points_end + 4) {
        return Err("a toy file's length differs from its count".to_owned());
    }
    let mut points: Vec<f32> = data[16..16 + n * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect();
    if points.iter().any(|p| !p.is_finite()) {
        return Err("a point is not finite".to_owned());
    }
    if BUG == SHORT_READ {
        points.pop();
    }
    let mut text_len = if BUG == OVERLAP { 9 } else { 8 };
    let mut terminator = None;
    if matches!(BUG, STRUCTURE_TERMINATOR | NUMBER_TERMINATOR) {
        let nul = data[8..16].iter().position(|&b| b == 0).unwrap_or(8);
        if nul == 0 || data[8 + nul..16].iter().any(|&b| b != 0) {
            return Err("a toy text slot that is empty or not zero padded".to_owned());
        }
        text_len = nul;
        terminator = (nul < 8).then(|| Region::single(8 + nul, 8 - nul));
    }
    let document = ToyDoc {
        text: review.slot(
            Region::single(8, text_len),
            if BUG == WRONG_REVIEW_BYTES {
                b""
            } else {
                &data[8..8 + text_len.min(8)]
            },
            Encoding::Ascii,
        ),
        terminator,
        notes,
        points,
        points_end,
        trailer: (data.len() > points_end).then(|| Region::single(points_end, 4)),
        leak: match BUG {
            LEAK => data[8..12].to_vec(),
            LEAK_SPAN => data[14..18].to_vec(),
            REENCODE => encoding_rs::GBK
                .decode_without_bom_handling(&data[8..16])
                .0
                .as_bytes()
                .to_vec(),
            _ => Vec::new(),
        },
        declared,
    };
    Ok(Decoded { document, review })
}

impl<const BUG: u8> Document for ToyDoc<BUG> {
    const ALLOWED_DROPPED: &'static [AllowedDrop] = if BUG == ALLOWED_NONZERO_DROP {
        &[AllowedDrop {
            name: "trailer",
            reason: "the toy trailer holds a checksum no reader verifies",
        }]
    } else {
        &[]
    };

    fn fields(&self) -> Vec<Field> {
        let mut fields = vec![
            Field {
                region: Region::single(0, 4),
                kind: FieldKind::Constant,
            },
            Field {
                region: Region::single(4, 4),
                kind: FieldKind::Structure,
            },
            Field {
                region: Region::single(16, self.points.len() * 4),
                kind: FieldKind::Measured,
            },
        ];
        if BUG == TEXT_AS_MEASURED {
            fields.push(Field {
                region: self.text.region(),
                kind: FieldKind::Measured,
            });
        }
        if let Some(t) = self.terminator {
            fields.push(Field {
                region: Region::single(t.offset, 1),
                kind: if BUG == NUMBER_TERMINATOR {
                    FieldKind::Number
                } else {
                    FieldKind::Structure
                },
            });
            if t.length > 1 {
                fields.push(Field {
                    region: Region::single(t.offset + 1, t.length - 1),
                    kind: FieldKind::Structure,
                });
            }
        }
        if BUG == UNHELD_STRUCTURE {
            fields.extend(self.trailer.map(|region| Field {
                region,
                kind: FieldKind::Structure,
            }));
        }
        fields
    }

    fn text_slots(&self) -> Vec<Text> {
        let text = (BUG != TEXT_AS_MEASURED).then_some(self.text);
        text.into_iter().chain(self.notes).collect()
    }

    /// The trailer, and the last point when the variant does not read it.
    fn dropped(&self) -> Vec<Dropped> {
        if BUG == GAP {
            return Vec::new();
        }
        let held_end = 16 + self.points.len() * 4;
        let unread = (held_end < self.points_end).then(|| Dropped {
            region: Region::single(held_end, self.points_end - held_end),
            name: "unread point",
        });
        self.trailer
            .filter(|_| BUG != UNHELD_STRUCTURE)
            .map(|region| Dropped {
                region,
                name: "trailer",
            })
            .into_iter()
            .chain(unread)
            .collect()
    }

    const ALLOWED_WITHHELD: &'static [AllowedWithheldMeasurement] = match BUG {
        WITHHELD | WITHHELD_PLUG => &[TOY_WITHHELD],
        REPEATED_WITHHELD => &[TOY_WITHHELD, TOY_WITHHELD],
        _ => &[],
    };

    fn withheld(&self) -> Vec<WithheldMeasurement> {
        let held = 4 * self.points.len();
        let (region, counts) = match BUG {
            WITHHELD | UNLISTED_WITHHELD | REPEATED_WITHHELD => (
                Region::single(16, held),
                Counts {
                    spectra: 1,
                    points: self.points.len(),
                    ..Counts::default()
                },
            ),
            WITHHELD_PLUG if self.declared > self.points.len() => {
                let missing = self.declared - self.points.len();
                (
                    Region::single(16 + held, 4 * missing),
                    Counts {
                        points: missing,
                        ..Counts::default()
                    },
                )
            }
            _ => return Vec::new(),
        };
        vec![WithheldMeasurement {
            regions: vec![region],
            name: TOY_WITHHELD.name,
            counts,
        }]
    }

    fn measurements(&self) -> Vec<Measurement> {
        if matches!(BUG, WITHHELD | UNLISTED_WITHHELD | REPEATED_WITHHELD) {
            return Vec::new();
        }
        vec![Measurement::Spectrum(Spectrum1D {
            technique: Technique::UvVis,
            ordinate: Ordinate::Absorbance,
            first_x: 200.0,
            last_x: 400.0,
            y: Points::F32(self.points.clone()),
            acquired_unix: None,
        })]
    }
}

const TOY_WITHHELD: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "toy spectrum",
    reason: "the toy variant withholds its spectrum to prove the fidelity check counts it",
};

struct Toy<const BUG: u8>;

impl<const BUG: u8> Format for Toy<BUG> {
    type Doc = ToyDoc<BUG>;
    const NAME: &'static str = match BUG {
        VENDOR_WRITER
        | VENDOR_WRITER_KEEPS_TEXT
        | VENDOR_WRITER_CHANGES_POINT
        | VENDOR_WRITER_KEEPS_TRAILER => "toy with a vendor writer",
        UNLISTED => "toy missing from the list",
        _ => "toy",
    };
    const VENDOR: VendorFormat = VendorFormat::Unknown;

    fn fixtures() -> Vec<Files> {
        let trailer = if matches!(BUG, NONZERO_DROP | ALLOWED_NONZERO_DROP) {
            *b"\x01\x02\x03\x04"
        } else {
            [0; 4]
        };
        let mut data = (
            "toy.dat".to_owned(),
            toy_file(&[0.25, 0.5, 0.75, 1.0, 1.25, 1.5], trailer),
        );
        if matches!(BUG, STRUCTURE_TERMINATOR | NUMBER_TERMINATOR) {
            data.1[8..16].copy_from_slice(b"made\0\0\0\0");
        }
        let notes = ("notes.txt".to_owned(), b"made-up notes".to_vec());
        vec![vec![data.clone()], vec![data, notes]]
    }

    fn read(files: &Files) -> Result<Decoded<ToyDoc<BUG>>, String> {
        read_toy(files)
    }

    fn fix_up(files: &mut Files) {
        if BUG == BREAKING_FIX_UP {
            files[0].1[4..8].copy_from_slice(&[0xFF; 4]);
        }
        if BUG == COUNT_FIXED_UP {
            let n = u32::try_from((files[0].1.len() - 20) / 4).unwrap();
            files[0].1[4..8].copy_from_slice(&n.to_le_bytes());
        }
    }

    fn declared(files: &Files) -> Counts {
        Counts {
            spectra: 1,
            points: u32::from_le_bytes(files[0].1[4..8].try_into().unwrap()) as usize,
            ..Counts::default()
        }
    }

    /// Writes the data file only. The notes file is one text slot, blanked to a zero length, which is no file at all,
    /// so the lab's length never shows.
    fn vendor_write(doc: &ToyDoc<BUG>) -> Option<Files> {
        let mut points: Vec<f32> = doc.points.clone();
        if BUG == VENDOR_WRITER_CHANGES_POINT {
            points[0] += 1.0;
        }
        matches!(
            BUG,
            VENDOR_WRITER
                | VENDOR_WRITER_STILL_LISTED
                | VENDOR_WRITER_KEEPS_TEXT
                | VENDOR_WRITER_CHANGES_POINT
                | VENDOR_WRITER_KEEPS_TRAILER
        )
        .then(|| {
            let mut file = toy_file(&points, [0; 4]);
            if BUG != VENDOR_WRITER_KEEPS_TRAILER {
                file.truncate(file.len() - 4);
            }
            if BUG != VENDOR_WRITER_KEEPS_TEXT {
                file[8..16].fill(0);
            }
            vec![("toy.dat".to_owned(), file)]
        })
    }

    fn outputs(doc: &ToyDoc<BUG>) -> Result<Vec<Vec<u8>>, String> {
        let mut out: Vec<Vec<u8>> = harness::open_files(doc)?
            .into_iter()
            .map(|f| f.bytes)
            .collect();
        out.push(doc.leak.clone());
        Ok(out)
    }
}

fn fixture<const BUG: u8>() -> (ToyDoc<BUG>, Files) {
    let files = Toy::<BUG>::fixtures().remove(0);
    (read_toy(&files).unwrap().document, files)
}

#[test]
fn a_good_toy_passes_every_check() {
    harness::run_toy::<Toy<GOOD>>();
    harness::run_toy::<Toy<COUNT_FIXED_UP>>();
    harness::run_toy::<Toy<STRUCTURE_TERMINATOR>>();
    harness::run_toy::<Toy<ALLOWED_NONZERO_DROP>>();
    harness::run_toy::<Toy<VENDOR_WRITER>>();
    harness::run_toy::<Toy<WITHHELD>>();
}

#[test]
fn coverage_fails_a_gap_an_overlap_and_a_nonzero_drop_it_does_not_allow() {
    let (doc, files) = fixture::<GAP>();
    let e = harness::coverage(&doc, &files).unwrap_err();
    assert!(e.contains("map to nothing"), "{e}");
    let (doc, files) = fixture::<OVERLAP>();
    let e = harness::coverage(&doc, &files).unwrap_err();
    assert!(e.contains("overlaps"), "{e}");
    let (doc, files) = fixture::<NONZERO_DROP>();
    let e = harness::coverage(&doc, &files).unwrap_err();
    assert!(e.contains("not all zero"), "{e}");
    let (doc, files) = fixture::<ALLOWED_NONZERO_DROP>();
    harness::coverage(&doc, &files).unwrap();
    let (doc, mut files) = fixture::<GOOD>();
    files[0].1.push(0);
    let e = harness::coverage(&doc, &files).unwrap_err();
    assert!(e.contains("map to nothing"), "{e}");
}

#[test]
fn injection_fails_a_reader_that_carries_lab_bytes() {
    let files = Toy::<LEAK>::fixtures().remove(0);
    let e = harness::injection::<Toy<LEAK>>(&files).unwrap_err();
    assert!(e.contains("survives"), "{e}");
}

#[test]
fn coverage_and_injection_reach_a_second_file() {
    let files = Toy::<GOOD>::fixtures().remove(1);
    let decoded = read_toy::<GOOD>(&files).unwrap();
    harness::review_store(&decoded, &files).unwrap();
    let missing = Decoded {
        document: decoded.document,
        review: ReviewTexts::new(),
    };
    let e = harness::review_store(&missing, &files).unwrap_err();
    assert!(e.contains("review store holds 0 slots"), "{e}");
    let doc = missing.document;
    harness::coverage(&doc, &files).unwrap();
    let mut longer = files.clone();
    longer[1].1.push(b'!');
    let e = harness::coverage(&doc, &longer).unwrap_err();
    assert!(e.contains("file 1"), "{e}");
    let tally = harness::injection::<Toy<GOOD>>(&files).unwrap();
    assert!(tally.in_text > 0);
}

#[test]
#[should_panic(expected = "no probe was read in a text slot")]
fn injection_fails_when_the_fix_up_hook_makes_every_read_refuse() {
    harness::run_toy::<Toy<BREAKING_FIX_UP>>();
}

#[test]
fn fidelity_fails_a_reader_that_returns_fewer_points_than_the_file_declares() {
    let (doc, files) = fixture::<SHORT_READ>();
    let e = harness::fidelity(&doc, &files, &Toy::<SHORT_READ>::declared(&files)).unwrap_err();
    assert!(e.contains("declare"), "{e}");
}

#[test]
fn fidelity_and_injection_count_withheld_data_only_by_a_listed_name() {
    let (doc, files) = fixture::<WITHHELD>();
    harness::fidelity(&doc, &files, &Toy::<WITHHELD>::declared(&files)).unwrap();
    harness::injection::<Toy<WITHHELD>>(&files).unwrap();
    let (doc, files) = fixture::<UNLISTED_WITHHELD>();
    let e =
        harness::fidelity(&doc, &files, &Toy::<UNLISTED_WITHHELD>::declared(&files)).unwrap_err();
    assert!(e.contains("not named in ALLOWED_WITHHELD"), "{e}");
    let e = harness::injection::<Toy<UNLISTED_WITHHELD>>(&files).unwrap_err();
    assert!(e.contains("not named in ALLOWED_WITHHELD"), "{e}");
    let (doc, files) = fixture::<REPEATED_WITHHELD>();
    let e =
        harness::fidelity(&doc, &files, &Toy::<REPEATED_WITHHELD>::declared(&files)).unwrap_err();
    assert!(e.contains("is repeated or has no reason"), "{e}");
}

#[test]
#[should_panic(expected = "not named in ALLOWED_WITHHELD")]
fn run_fails_a_reader_that_withholds_by_a_name_it_does_not_list() {
    harness::run_toy::<Toy<UNLISTED_WITHHELD>>();
}

#[test]
fn withheld_data_must_lie_in_measured_fields_of_the_files() {
    let (doc, files) = fixture::<WITHHELD>();
    let mut short = files.clone();
    short[0].1.truncate(20);
    let e = harness::withheld_counts(&doc, &short).unwrap_err();
    assert!(e.contains("not wholly in measured fields"), "{e}");
    let e = harness::withheld_counts(&doc, &Vec::new()).unwrap_err();
    assert!(e.contains("not wholly in measured fields"), "{e}");
}

#[test]
fn injection_fails_a_reader_that_balances_its_counts_with_data_it_never_read() {
    let (doc, files) = fixture::<WITHHELD_PLUG>();
    harness::fidelity(&doc, &files, &Toy::<WITHHELD_PLUG>::declared(&files)).unwrap();
    let e = harness::injection::<Toy<WITHHELD_PLUG>>(&files).unwrap_err();
    assert!(e.contains("not wholly in measured fields"), "{e}");
}

#[test]
fn injection_fails_a_reader_that_sizes_its_points_by_the_file_length() {
    let (doc, files) = fixture::<SIZED_BY_LENGTH>();
    harness::fidelity(&doc, &files, &Toy::<SIZED_BY_LENGTH>::declared(&files)).unwrap();
    let e = harness::injection::<Toy<SIZED_BY_LENGTH>>(&files).unwrap_err();
    assert!(e.contains("declare"), "{e}");
}

#[test]
fn read_back_runs_only_where_a_vendor_writer_exists_and_the_list_says_so() {
    let (doc, _) = fixture::<VENDOR_WRITER>();
    harness::read_back::<Toy<VENDOR_WRITER>>(&doc).unwrap();
    let (doc, _) = fixture::<VENDOR_WRITER_STILL_LISTED>();
    let e = harness::read_back::<Toy<VENDOR_WRITER_STILL_LISTED>>(&doc).unwrap_err();
    assert!(e.contains("remove the format"), "{e}");
    let (doc, _) = fixture::<UNLISTED>();
    let e = harness::read_back::<Toy<UNLISTED>>(&doc).unwrap_err();
    assert!(e.contains("does not list"), "{e}");
    let (doc, _) = fixture::<VENDOR_WRITER_KEEPS_TEXT>();
    let e = harness::read_back::<Toy<VENDOR_WRITER_KEEPS_TEXT>>(&doc).unwrap_err();
    assert!(e.contains("not blank"), "{e}");
}

#[test]
fn read_back_fails_a_vendor_file_that_changes_a_point_or_keeps_a_dropped_region() {
    let (doc, _) = fixture::<VENDOR_WRITER_CHANGES_POINT>();
    let e = harness::read_back::<Toy<VENDOR_WRITER_CHANGES_POINT>>(&doc).unwrap_err();
    assert!(e.contains("different document"), "{e}");
    let (doc, _) = fixture::<VENDOR_WRITER_KEEPS_TRAILER>();
    let e = harness::read_back::<Toy<VENDOR_WRITER_KEEPS_TRAILER>>(&doc).unwrap_err();
    assert!(e.contains("dropped regions"), "{e}");
}

#[test]
fn injection_catches_a_probe_that_spans_a_text_slot_and_a_measured_value() {
    let files = Toy::<LEAK_SPAN>::fixtures().remove(0);
    let e = harness::injection::<Toy<LEAK_SPAN>>(&files).unwrap_err();
    assert!(e.contains("offset: 14, length: 4"), "{e}");
}

#[test]
fn injection_catches_a_writer_that_decodes_and_re_encodes_text() {
    let files = Toy::<REENCODE>::fixtures().remove(0);
    let e = harness::injection::<Toy<REENCODE>>(&files).unwrap_err();
    let utf8: String = "张伟".bytes().map(|b| format!("{b:02x}")).collect();
    assert!(e.ends_with(&format!("as bytes {utf8}")), "{e}");
}

/// Runs the honesty check on every fixture of one variant.
fn honesty<const BUG: u8>() -> Result<usize, String> {
    let mut flipped = 0;
    for files in Toy::<BUG>::fixtures() {
        flipped += harness::honesty::<Toy<BUG>>(&files)?;
    }
    Ok(flipped)
}

/// The variants the honesty check fails, in the order [`variants!`] declares them, with the kind and byte it names.
const HONESTY_FAILS: [(u8, &str); 6] = [
    (SIZED_BY_LENGTH, "byte 4 of file 0, tagged Structure"),
    (TEXT_AS_MEASURED, "byte 8 of file 0, tagged Measured"),
    (WITHHELD_PLUG, "byte 4 of file 0, tagged Structure"),
    (UNHELD_CONSTANT, "byte 3 of file 0, tagged Constant"),
    (UNHELD_STRUCTURE, "byte 40 of file 0, tagged Structure"),
    (NUMBER_TERMINATOR, "byte 12 of file 0, tagged Number"),
];

#[test]
fn the_honesty_check_fails_exactly_the_variants_that_tag_bytes_they_do_not_hold() {
    let mut failed = Vec::new();
    for (bug, name, honesty) in VARIANTS {
        let result = honesty();
        if let Some((_, want)) = HONESTY_FAILS.iter().find(|(b, _)| *b == bug) {
            let e = result.expect_err(name);
            assert!(
                e.contains(&format!("{want}, reads back to an equal document")),
                "{name}: {e}"
            );
            failed.push(bug);
        } else {
            let flipped = result.unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(flipped > 0, "{name} flipped no bit");
        }
    }
    assert_eq!(
        failed,
        HONESTY_FAILS.map(|(b, _)| b).to_vec(),
        "every variant HONESTY_FAILS lists must run and fail"
    );
}

/// The variants that tag an unheld byte a constant, structure or a number that only moves a text slot pass every
/// check before honesty, so only the honesty check stands between them and a vendor writer that copies the byte.
#[test]
fn only_the_honesty_check_catches_an_unheld_constant_structure_or_number_byte() {
    fn first_failure<const BUG: u8>() -> Vec<&'static str> {
        Toy::<BUG>::fixtures()
            .iter()
            .map(|files| harness::check_fixture::<Toy<BUG>>(files).unwrap_err().0)
            .collect()
    }
    assert_eq!(first_failure::<UNHELD_CONSTANT>(), ["honesty", "honesty"]);
    assert_eq!(first_failure::<UNHELD_STRUCTURE>(), ["honesty", "honesty"]);
    assert_eq!(first_failure::<NUMBER_TERMINATOR>(), ["honesty", "honesty"]);
}

#[test]
fn the_review_store_check_fails_a_reader_that_stores_the_wrong_bytes() {
    let files = Toy::<WRONG_REVIEW_BYTES>::fixtures().remove(0);
    let decoded = read_toy::<WRONG_REVIEW_BYTES>(&files).unwrap();
    let e = harness::review_store(&decoded, &files).unwrap_err();
    assert!(e.contains("is not the file's bytes there"), "{e}");
}
