//! The harness checked against itself: a toy format, and one broken variant of it for each check, which that check
//! must fail.
//!
//! A toy file is `TOY1`, a `u32` point count, an 8-byte text slot, that many `f32` points, and a 4-byte trailer the
//! reader drops. The toy vendor writer leaves the trailer out. A toy measurement may have a second file, `notes.txt`,
//! which is one text slot, so the harness runs on a file index other than 0.
//!
//! A toy measurement is the points twice: as a UV/Vis spectrum, written as JCAMP-DX, and as a 254 nm UV channel with
//! listed times, written as ANDI netCDF, so fidelity runs on both kinds of open file.
//!
//! [`STRUCTURE_TERMINATOR`] and [`NUMBER_TERMINATOR`] end the 8-byte text slot at a NUL, with zero padding after it.
//!
//! Every variant passes the honesty check except the ones [`HONESTY_FAILS`] lists, each of which tags a byte whose flip
//! does not do what [`FieldKind`] says for its kind. Every variant passes the dropped-flip check except
//! [`DROPPED_READ`] and [`DROPPED_SLOT`], which read a byte they drop. Coverage fails the coder tails that are too long
//! or do not follow a measured field in their file.

use sequency_instruments::document::{
    AllowedDrop, AllowedWithheldMeasurement, Counts, Decoded, Document, Dropped, Encoding, Field,
    FieldKind, FileIndex, Measurement, Region, ReviewTexts, Text, WithheldMeasurement,
};
use sequency_instruments::document::{Points, Unit};
use sequency_instruments::export::andi::{Channel, Detector, StoredUnit, Times};
use sequency_instruments::export::jcamp_spectrum::{Ordinate, Spectrum1D, Technique};

use sequency_instruments::types::VendorFormat;

use crate::harness::{self, Files, Format};

/// Declares each variant as a `u8` const numbered by its place in the list, and [`VARIANTS`]: each variant's id,
/// name, honesty check and dropped-flip check. A variant is declared here or nowhere, so none can be left out of
/// [`VARIANTS`], and [`read_toy`] refuses to compile for an id past its end.
macro_rules! variants {
    ($($(#[doc = $doc:literal])* $bug:ident,)*) => {
        variants!(@number 0u8; $($(#[doc = $doc])* $bug,)*);
        const VARIANTS: [(u8, &str, FlipCheck, FlipCheck); [$(stringify!($bug)),*].len()] =
            [$(($bug, stringify!($bug), honesty::<$bug> as FlipCheck, dropped_flips::<$bug> as FlipCheck)),*];
    };
    (@number $n:expr; $(#[doc = $doc:literal])* $bug:ident, $($rest:tt)*) => {
        $(#[doc = $doc])*
        const $bug: u8 = $n;
        variants!(@number $n + 1; $($rest)*);
    };
    (@number $n:expr;) => {};
}

/// A variant's honesty or dropped-flip check: how many bits it flipped, or why it failed.
type FlipCheck = fn() -> Result<usize, String>;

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
    /// Drops the trailer, yet folds its first byte into the first point: a hidden channel only the dropped-flip check
    /// catches.
    DROPPED_READ,
    /// Drops the trailer and refuses a file whose trailer is not zero.
    DROPPED_CHECKED,
    /// Drops the trailer and ignores it, as [`GOOD`] does.
    DROPPED_IGNORED,
    /// Tags the trailer's first two bytes a coder tail and folds all but the lowest bit of the first into the last
    /// point, so that bit and the second byte are slack. It drops the trailer's other two bytes.
    CODER_TAIL,
    /// Tags three bytes a coder tail, as [`CODER_TAIL`] tags two.
    CODER_TAIL_LONG,
    /// Tags the trailer's last two bytes a coder tail, after the dropped first two rather than a measured field.
    CODER_TAIL_STRAY,
    /// Drops the trailer, yet sizes its text slot by bit 0 of the trailer's first byte.
    DROPPED_SLOT,
    /// Tags the trailer's first two bytes a coder tail, folds the first into the last point as [`CODER_TAIL`] does, and
    /// sizes its text slot by bit 0 of the second.
    CODER_TAIL_SLOT,
    /// Tags the last two bytes of `notes.txt` a coder tail, at the offset where the points end in the data file.
    CODER_TAIL_OTHER_FILE,
}

struct ToyDoc<const BUG: u8> {
    text: Text,
    notes: Option<Text>,
    points: Vec<f32>,
    points_end: usize,
    trailer: Option<Region>,
    /// The coder-tail variants' tail, inside the 4 trailing bytes.
    coder_tail: Option<Region>,
    /// [`CODER_TAIL_OTHER_FILE`]'s tail, the last two bytes of `notes.txt`.
    notes_tail: Option<Region>,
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
        [(_, data), (_, notes)] if !notes.is_empty() => {
            let length = if BUG == CODER_TAIL_OTHER_FILE {
                notes.len() - 2
            } else {
                notes.len()
            };
            (
                data,
                Some(review.slot(
                    Region {
                        file: FileIndex(1),
                        offset: 0,
                        length,
                    },
                    &notes[..length],
                    Encoding::Utf8,
                )),
            )
        }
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
    let coder_tail = (data.len() > points_end)
        .then(|| match BUG {
            CODER_TAIL => Some(Region::single(points_end, 2)),
            CODER_TAIL_LONG => Some(Region::single(points_end, 3)),
            CODER_TAIL_STRAY => Some(Region::single(points_end + 2, 2)),
            CODER_TAIL_SLOT => Some(Region::single(points_end, 2)),
            _ => None,
        })
        .flatten();
    let notes_tail = notes
        .filter(|_| BUG == CODER_TAIL_OTHER_FILE)
        .map(|t| Region {
            file: FileIndex(1),
            offset: t.region().end(),
            length: 2,
        });
    if let Some(tail) = coder_tail {
        let last = points.last_mut().unwrap();
        *last = f32::from_bits(last.to_bits() ^ u32::from(data[tail.offset] >> 1));
    }
    if data.len() > points_end {
        if BUG == DROPPED_READ {
            points[0] = f32::from_bits(points[0].to_bits() ^ u32::from(data[points_end]));
        }
        if BUG == DROPPED_CHECKED && data[points_end..].iter().any(|&b| b != 0) {
            return Err("a toy trailer that is not zero".to_owned());
        }
    }
    if BUG == SHORT_READ {
        points.pop();
    }
    let mut text_len = if BUG == OVERLAP { 9 } else { 8 };
    let slot_bit = match BUG {
        DROPPED_SLOT => Some(points_end),
        CODER_TAIL_SLOT => Some(points_end + 1),
        _ => None,
    };
    if slot_bit.is_some_and(|at| data.len() > at && data[at] & 1 == 1) {
        text_len = 7;
    }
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
        trailer: (data.len() > points_end).then(|| match coder_tail {
            Some(t) if t.offset == points_end => Region::single(t.end(), points_end + 4 - t.end()),
            Some(t) => Region::single(points_end, t.offset - points_end),
            None => Region::single(points_end, 4),
        }),
        coder_tail,
        notes_tail,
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
        fields.extend(
            self.coder_tail
                .into_iter()
                .chain(self.notes_tail)
                .map(|region| Field {
                    region,
                    kind: FieldKind::CoderTail,
                }),
        );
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
        let withheld = matches!(BUG, WITHHELD | UNLISTED_WITHHELD | REPEATED_WITHHELD);
        let spectrum = (!withheld).then(|| {
            Measurement::Spectrum(Spectrum1D {
                technique: Technique::UvVis,
                ordinate: Ordinate::Absorbance,
                first_x: 200.0,
                last_x: 400.0,
                y: Points::F32(self.points.clone()),
                acquired_unix: None,
            })
        });
        spectrum
            .into_iter()
            .chain([Measurement::Channel(Channel {
                detector: Some(Detector::Absorbance {
                    wavelength_nm: None,
                }),
                unit: Some(Unit::MilliAbsorbanceUnit),
                times: {
                    let t: Vec<f64> = (0..self.points.len()).map(|i| i as f64 * 0.5).collect();
                    Times {
                        unit: StoredUnit::Named(Unit::Minute),
                        delay: t.first().copied(),
                        interval: Some(0.5),
                        run_length: t.last().copied(),
                        listed: Some(t),
                    }
                },
                values: self.points.iter().map(|&p| f64::from(p)).collect(),
                injection_volume: None,
            })])
            .collect()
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
        let mut notes = ("notes.txt".to_owned(), b"made-up notes".to_vec());
        if BUG == CODER_TAIL_OTHER_FILE {
            notes.1.resize(40, b' ');
            notes.1.extend_from_slice(&[0, 0]);
        }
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
        let n = u32::from_le_bytes(files[0].1[4..8].try_into().unwrap()) as usize;
        Counts {
            spectra: 1,
            chromatograms: 1,
            points: 2 * n,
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
        let mut out: Vec<Vec<u8>> = harness::open_files(Self::VENDOR, doc)?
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
    let e = harness::fidelity(
        VendorFormat::Unknown,
        &doc,
        &files,
        &Toy::<SHORT_READ>::declared(&files),
    )
    .unwrap_err();
    assert!(e.contains("declare"), "{e}");
}

#[test]
fn fidelity_and_injection_count_withheld_data_only_by_a_listed_name() {
    let (doc, files) = fixture::<WITHHELD>();
    harness::fidelity(
        VendorFormat::Unknown,
        &doc,
        &files,
        &Toy::<WITHHELD>::declared(&files),
    )
    .unwrap();
    harness::injection::<Toy<WITHHELD>>(&files).unwrap();
    let (doc, files) = fixture::<UNLISTED_WITHHELD>();
    let e = harness::fidelity(
        VendorFormat::Unknown,
        &doc,
        &files,
        &Toy::<UNLISTED_WITHHELD>::declared(&files),
    )
    .unwrap_err();
    assert!(e.contains("not named in ALLOWED_WITHHELD"), "{e}");
    let e = harness::injection::<Toy<UNLISTED_WITHHELD>>(&files).unwrap_err();
    assert!(e.contains("not named in ALLOWED_WITHHELD"), "{e}");
    let (doc, files) = fixture::<REPEATED_WITHHELD>();
    let e = harness::fidelity(
        VendorFormat::Unknown,
        &doc,
        &files,
        &Toy::<REPEATED_WITHHELD>::declared(&files),
    )
    .unwrap_err();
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
    harness::fidelity(
        VendorFormat::Unknown,
        &doc,
        &files,
        &Toy::<WITHHELD_PLUG>::declared(&files),
    )
    .unwrap();
    let e = harness::injection::<Toy<WITHHELD_PLUG>>(&files).unwrap_err();
    assert!(e.contains("not wholly in measured fields"), "{e}");
}

#[test]
fn injection_fails_a_reader_that_sizes_its_points_by_the_file_length() {
    let (doc, files) = fixture::<SIZED_BY_LENGTH>();
    harness::fidelity(
        VendorFormat::Unknown,
        &doc,
        &files,
        &Toy::<SIZED_BY_LENGTH>::declared(&files),
    )
    .unwrap();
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
        flipped += harness::honesty::<Toy<BUG>>(&files)?.flipped;
    }
    Ok(flipped)
}

/// Runs the dropped-flip check on every fixture of one variant.
fn dropped_flips<const BUG: u8>() -> Result<usize, String> {
    let mut flipped = 0;
    for files in Toy::<BUG>::fixtures() {
        flipped += harness::dropped_flips::<Toy<BUG>>(&files)?.dropped_flipped;
    }
    Ok(flipped)
}

/// The variants the honesty check fails, in the order [`variants!`] declares them, with the byte, kind and outcome it
/// names.
const HONESTY_FAILS: [(u8, &str); 7] = [
    (
        SIZED_BY_LENGTH,
        "byte 4 of file 0, tagged Structure, reads back to an equal document",
    ),
    (
        TEXT_AS_MEASURED,
        "byte 8 of file 0, tagged Measured, reads back to an equal document",
    ),
    (
        WITHHELD_PLUG,
        "byte 4 of file 0, tagged Structure, reads back to an equal document",
    ),
    (
        UNHELD_CONSTANT,
        "byte 3 of file 0, tagged Constant, reads back to an equal document",
    ),
    (
        UNHELD_STRUCTURE,
        "byte 40 of file 0, tagged Structure, reads back to an equal document",
    ),
    (
        NUMBER_TERMINATOR,
        "byte 12 of file 0, tagged Number, reads back to an equal document",
    ),
    (
        CODER_TAIL_SLOT,
        "bit 0 of byte 41 of file 0, tagged CoderTail, changes only the text slots",
    ),
];

#[test]
fn the_honesty_check_fails_exactly_the_variants_that_tag_bytes_they_do_not_hold() {
    let mut failed = Vec::new();
    for (bug, name, honesty, _) in VARIANTS {
        let result = honesty();
        if let Some((_, want)) = HONESTY_FAILS.iter().find(|(b, _)| *b == bug) {
            let e = result.expect_err(name);
            assert!(e.contains(want), "{name}: {e}");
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
fn the_dropped_flip_check_fails_exactly_the_readers_that_read_a_byte_they_drop() {
    let prefix = "toy: toy.dat: in dropped region \"trailer\", flipping bit 0 of byte 40 of file 0";
    for (bug, name, _, dropped_flips) in VARIANTS {
        let result = dropped_flips();
        if bug == DROPPED_READ {
            let e = result.expect_err(name);
            assert_eq!(e, format!("{prefix}, changes the document"));
        } else if bug == DROPPED_SLOT {
            let e = result.expect_err(name);
            assert_eq!(e, format!("{prefix}, changes the text slots"));
        } else {
            result.unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
    for (bug, name, _, dropped_flips) in VARIANTS {
        if matches!(bug, DROPPED_CHECKED | DROPPED_IGNORED | GOOD) {
            assert!(
                dropped_flips().unwrap() > 0,
                "{name} flipped no dropped bit"
            );
        }
    }
}

/// A reader that folds a dropped byte into the document passes every check before this one: coverage sees the byte
/// dropped, and honesty flips only fields.
#[test]
fn only_the_dropped_flip_check_catches_a_reader_that_reads_a_byte_it_drops() {
    let failures: Vec<&str> = Toy::<DROPPED_READ>::fixtures()
        .iter()
        .map(|files| {
            harness::check_fixture::<Toy<DROPPED_READ>>(files)
                .unwrap_err()
                .0
        })
        .collect();
    assert_eq!(failures, ["dropped flips", "dropped flips"]);
    harness::run_toy::<Toy<DROPPED_CHECKED>>();
    harness::run_toy::<Toy<DROPPED_IGNORED>>();
}

/// [`CODER_TAIL`] has 9 slack bits per fixture: bit 0 of the first tail byte and all 8 bits of the second.
#[test]
fn the_coder_tail_check_passes_two_bytes_after_a_measured_field_and_counts_their_slack() {
    let tally = harness::run_toy::<Toy<CODER_TAIL>>();
    assert_eq!(tally.coder_slack, 2 * 9);
    assert!(
        tally
            .searched_outside_text
            .keys()
            .any(|k| k.contains("CoderTail")),
        "injection must still search coder tails: {tally:?}"
    );
    fn failures<const BUG: u8>() -> Vec<(&'static str, String)> {
        Toy::<BUG>::fixtures()
            .iter()
            .map(|files| harness::check_fixture::<Toy<BUG>>(files).unwrap_err())
            .collect()
    }
    for (check, e) in failures::<CODER_TAIL_LONG>() {
        assert_eq!(check, "coverage");
        assert!(e.contains("is longer than 2 bytes"), "{e}");
    }
    for (check, e) in failures::<CODER_TAIL_STRAY>() {
        assert_eq!(check, "coverage");
        assert!(
            e.contains("does not directly follow a measured field"),
            "{e}"
        );
    }
}

/// A coder tail in `notes.txt` at offset 40, where the points end in `toy.dat`, follows no measured field in its own
/// file.
#[test]
fn coverage_fails_a_coder_tail_after_a_measured_field_in_another_file() {
    let files = Toy::<CODER_TAIL_OTHER_FILE>::fixtures().remove(1);
    let doc = read_toy::<CODER_TAIL_OTHER_FILE>(&files).unwrap().document;
    let e = harness::coverage(&doc, &files).unwrap_err();
    assert!(
        e.contains(
            "file: FileIndex(1), offset: 40, length: 2 } does not directly follow a measured field"
        ),
        "{e}"
    );
}

#[test]
fn the_review_store_check_fails_a_reader_that_stores_the_wrong_bytes() {
    let files = Toy::<WRONG_REVIEW_BYTES>::fixtures().remove(0);
    let decoded = read_toy::<WRONG_REVIEW_BYTES>(&files).unwrap();
    let e = harness::review_store(&decoded, &files).unwrap_err();
    assert!(e.contains("is not the file's bytes there"), "{e}");
}

/// The channel check fails an ANDI file written from a channel that differs from the one it is checked against, in
/// any field it checks, with evenly spaced and listed times.
#[test]
fn channel_fidelity_fails_a_file_that_differs_from_its_channel() {
    use sequency_instruments::export::andi;
    let uniform = Channel {
        detector: Some(Detector::Absorbance {
            wavelength_nm: None,
        }),
        unit: Some(Unit::MilliAbsorbanceUnit),
        times: Times {
            unit: StoredUnit::Named(Unit::Minute),
            delay: Some(0.5),
            interval: Some(0.25),
            run_length: Some(1.25),
            listed: None,
        },
        values: vec![1.0, -0.0, 3.5],
        injection_volume: None,
    };
    let listed = Channel {
        detector: None,
        unit: Some(Unit::Microvolt),
        times: Times {
            unit: StoredUnit::Named(Unit::Second),
            delay: Some(125.0),
            interval: Some(125.0),
            run_length: Some(625.0),
            listed: Some(vec![125.0, 250.0, 500.0]),
        },
        values: vec![1.0, f64::NAN, f64::from(1.0e-45_f32)],
        injection_volume: None,
    };
    for good in [uniform, listed] {
        let bytes = andi::write(&good, &harness::id()).unwrap();
        crate::andi_writer::channel_fidelity(&good, &bytes).unwrap();
        let mut changed = Vec::new();
        let mut c = good.clone();
        c.unit = Some(Unit::Millivolt);
        changed.push(c);
        let mut c = good.clone();
        c.detector = Some(Detector::RefractiveIndex);
        changed.push(c);
        let mut c = good.clone();
        c.detector = match good.detector {
            Some(_) => None,
            None => Some(Detector::Absorbance {
                wavelength_nm: None,
            }),
        };
        changed.push(c);
        let mut c = good.clone();
        c.unit = None;
        changed.push(c);
        let t = &good.times;
        let scaled = |v: Option<f64>| v.map(|v| v * 60.0);
        for times in [
            Times {
                delay: scaled(t.delay),
                ..t.clone()
            },
            Times {
                interval: scaled(t.interval),
                ..t.clone()
            },
            Times {
                run_length: scaled(t.run_length),
                ..t.clone()
            },
            Times {
                listed: match &t.listed {
                    Some(l) => Some(l.iter().map(|v| v * 60.0).collect()),
                    None => Some(vec![0.5, 0.75, 1.0]),
                },
                ..t.clone()
            },
            Times {
                listed: None,
                ..t.clone()
            },
        ] {
            let mut c = good.clone();
            c.times = times;
            if c != good {
                changed.push(c);
            }
        }
        let mut c = good.clone();
        c.times.unit = match good.times.unit {
            StoredUnit::Named(Unit::Minute) => StoredUnit::Named(Unit::Second),
            _ => StoredUnit::Named(Unit::Minute),
        };
        changed.push(c);
        for c in changed {
            assert!(
                crate::andi_writer::channel_fidelity(&c, &bytes).is_err(),
                "{c:?} passed against a file written from {good:?}"
            );
        }
    }
}

/// The ANDI check reads the run length bit for bit, and refuses extremes: a file whose `actual_run_time_length` differs
/// from the channel's in its last bit fails on the run length, and a file that carries `detector_minimum_value` fails
/// on that, and on no earlier check.
#[test]
fn channel_fidelity_fails_a_file_whose_run_length_differs_or_that_carries_extremes() {
    use sequency_instruments::andi::document::read_document;
    use sequency_instruments::export::andi;
    let good = Channel {
        detector: None,
        unit: None,
        times: Times {
            unit: StoredUnit::Named(Unit::Minute),
            delay: Some(0.5),
            interval: Some(0.25),
            run_length: Some(1.25),
            listed: None,
        },
        values: vec![0.0, 2.5, -0.0],
        injection_volume: None,
    };
    let bytes = andi::write(&good, &harness::id()).unwrap();
    crate::andi_writer::channel_fidelity(&good, &bytes).unwrap();
    let doc = read_document(&bytes).unwrap().document;
    let v = doc.variable("actual_run_time_length").unwrap();
    let last = usize::try_from(v.begin + u64::from(v.vsize)).unwrap() - 1;
    let mut bad = bytes.clone();
    bad[last] ^= 1;
    assert_eq!(
        crate::andi_writer::channel_fidelity(&good, &bad),
        Err("an ANDI file's run length differs from the channel's".to_owned())
    );
    let renamed = bytes
        .windows(22)
        .position(|w| w == b"actual_run_time_length")
        .unwrap();
    let mut extremes = bytes.clone();
    extremes[renamed..renamed + 22].copy_from_slice(b"detector_minimum_value");
    assert_eq!(
        crate::andi_writer::channel_fidelity(&good, &extremes),
        Err("an ANDI file carries extremes or an injection time".to_owned())
    );
}

/// A gap `OPEN_WRITER_GAPS` lists for a format is unhit until a fixture or probe of that format counts it.
#[test]
fn a_listed_writer_gap_nothing_hits_fails() {
    let mut tally = harness::Tally::default();
    let unhit = harness::unhit_writer_gaps(VendorFormat::AndiCdf, &tally);
    assert_eq!(
        unhit.len(),
        harness::OPEN_WRITER_GAPS
            .iter()
            .filter(|(f, _)| *f == VendorFormat::AndiCdf)
            .count()
    );
    for gap in &unhit {
        tally.writer_gaps.insert(("toy".to_owned(), gap.clone()), 1);
    }
    assert_eq!(
        harness::unhit_writer_gaps(VendorFormat::AndiCdf, &tally),
        unhit
    );
    for gap in &unhit {
        tally
            .writer_gaps
            .insert(("AndiCdf".to_owned(), gap.clone()), 1);
    }
    assert!(harness::unhit_writer_gaps(VendorFormat::AndiCdf, &tally).is_empty());
    assert!(
        harness::unhit_writer_gaps(VendorFormat::Unknown, &harness::Tally::default()).is_empty()
    );
}

/// A writer refusal `OPEN_WRITER_GAPS` does not list for a format fails the harness, though it lists it for another.
#[test]
fn a_writer_gap_not_listed_for_its_format_fails() {
    let (doc, _) = fixture::<GOOD>();
    let mut channel = doc
        .measurements()
        .into_iter()
        .find_map(|m| match m {
            Measurement::Channel(c) => Some(c),
            _ => None,
        })
        .unwrap();
    channel.values[0] = f64::INFINITY;
    let gap =
        sequency_instruments::export::write(&Measurement::Channel(channel.clone()), &harness::id())
            .unwrap_err();
    assert!(
        !harness::OPEN_WRITER_GAPS.contains(&(VendorFormat::Unknown, gap)),
        "{gap}"
    );
    #[derive(PartialEq)]
    struct One(Channel);
    impl Document for One {
        const ALLOWED_DROPPED: &'static [AllowedDrop] = &[];
        fn fields(&self) -> Vec<Field> {
            Vec::new()
        }
        fn text_slots(&self) -> Vec<Text> {
            Vec::new()
        }
        fn dropped(&self) -> Vec<Dropped> {
            Vec::new()
        }
        fn measurements(&self) -> Vec<Measurement> {
            vec![Measurement::Channel(self.0.clone())]
        }
    }
    let e = harness::writer_gaps(VendorFormat::Unknown, &One(channel)).unwrap_err();
    assert!(
        e.contains("which OPEN_WRITER_GAPS does not list for Unknown"),
        "{e}"
    );
}
