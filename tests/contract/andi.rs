//! ANDI chromatography `.cdf` on the contract. Every fixture is synthetic: made-up points and made-up text.

use sequency_instruments::andi::document::{AndiDocument, read_document};
use sequency_instruments::document::{Counts, Decoded};
use sequency_instruments::types::VendorFormat;

use crate::harness::{Files, Format};

const CHAR: u32 = 2;
const FLOAT: u32 = 5;
const DOUBLE: u32 = 6;

/// A netCDF attribute: its name, type code, element count and bytes, unpadded.
type Attr = (&'static str, u32, u32, Vec<u8>);

fn text(name: &'static str, value: &[u8]) -> Attr {
    (
        name,
        CHAR,
        u32::try_from(value.len()).unwrap(),
        value.to_vec(),
    )
}

fn number(name: &'static str, nc_type: u32, value: Vec<u8>) -> Attr {
    (name, nc_type, 1, value)
}

/// A fixed variable: its name, dimension ids, attributes, type code and data, unpadded.
struct Var {
    name: &'static str,
    dims: Vec<u32>,
    attrs: Vec<Attr>,
    nc_type: u32,
    data: Vec<u8>,
}

fn pad(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn name(out: &mut Vec<u8>, n: &str) {
    out.extend_from_slice(&u32::try_from(n.len()).unwrap().to_be_bytes());
    out.extend_from_slice(n.as_bytes());
    pad(out);
}

fn attrs(out: &mut Vec<u8>, list: &[Attr]) {
    if list.is_empty() {
        out.extend_from_slice(&[0; 8]);
        return;
    }
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend_from_slice(&u32::try_from(list.len()).unwrap().to_be_bytes());
    for (n, t, count, bytes) in list {
        name(out, n);
        out.extend_from_slice(&t.to_be_bytes());
        out.extend_from_slice(&count.to_be_bytes());
        out.extend_from_slice(bytes);
        pad(out);
    }
}

/// A classic netCDF file of `dims`, `globals` and fixed `vars`, each variable's data right after the last, then `tail`.
fn cdf(dims: &[(&str, u32)], globals: &[Attr], vars: &[Var], tail: &[u8]) -> Vec<u8> {
    let header = |begins: &[u32]| {
        let mut out = b"CDF\x01".to_vec();
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&10u32.to_be_bytes());
        out.extend_from_slice(&u32::try_from(dims.len()).unwrap().to_be_bytes());
        for (n, len) in dims {
            name(&mut out, n);
            out.extend_from_slice(&len.to_be_bytes());
        }
        attrs(&mut out, globals);
        out.extend_from_slice(&11u32.to_be_bytes());
        out.extend_from_slice(&u32::try_from(vars.len()).unwrap().to_be_bytes());
        for (v, begin) in vars.iter().zip(begins) {
            name(&mut out, v.name);
            out.extend_from_slice(&u32::try_from(v.dims.len()).unwrap().to_be_bytes());
            for d in &v.dims {
                out.extend_from_slice(&d.to_be_bytes());
            }
            attrs(&mut out, &v.attrs);
            out.extend_from_slice(&v.nc_type.to_be_bytes());
            let vsize = u32::try_from(v.data.len().next_multiple_of(4)).unwrap();
            out.extend_from_slice(&vsize.to_be_bytes());
            out.extend_from_slice(&begin.to_be_bytes());
        }
        out
    };
    let mut begins = Vec::new();
    let mut at = u32::try_from(header(&vec![0; vars.len()]).len()).unwrap();
    for v in vars {
        begins.push(at);
        at += u32::try_from(v.data.len().next_multiple_of(4)).unwrap();
    }
    let mut out = header(&begins);
    for v in vars {
        out.extend_from_slice(&v.data);
        pad(&mut out);
    }
    out.extend_from_slice(tail);
    out
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn doubles(values: &[f64]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// Fixed-width rows, each NUL-padded to `width`.
fn rows(values: &[&[u8]], width: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for v in values {
        let mut row = v.to_vec();
        row.resize(width, 0);
        out.extend_from_slice(&row);
    }
    out
}

/// A float signal with uniform times, and the template's administrative text, numbers and timestamps.
fn minimal() -> Vec<u8> {
    named(b"mAU\0", b"UV-VIS\0")
}

/// `minimal` with this `detector_unit` and `detector_name`.
fn named(unit: &[u8], detector: &[u8]) -> Vec<u8> {
    cdf(
        &[("point_number", 8)],
        &[
            text("dataset_completeness", b"C1+C2\0"),
            text("aia_template_revision", b"1.0\0"),
            text("netcdf_revision", b"3.6.3\0"),
            text("sample_name", b"made-up sample\0"),
            text("dataset_date_time_stamp", b"20240101120000+0100\0"),
            text("sample_amount", b"1.00\0"),
            text("detector_unit", unit),
            text("detector_name", detector),
        ],
        &[
            Var {
                name: "actual_sampling_interval",
                dims: vec![],
                attrs: vec![],
                nc_type: FLOAT,
                data: floats(&[0.5]),
            },
            Var {
                name: "actual_delay_time",
                dims: vec![],
                attrs: vec![],
                nc_type: FLOAT,
                data: floats(&[0.0]),
            },
            Var {
                name: "ordinate_values",
                dims: vec![0],
                attrs: vec![],
                nc_type: FLOAT,
                data: floats(&[0.125, 0.5, 1.25, 0.75, 0.0625, -0.25, 3.5, 0.0]),
            },
        ],
        &[],
    )
}

/// A scaled signal with a fill value and listed times, a peak table, an unlisted attribute, an unused dimension,
/// text left after a terminator, and the DOS end-of-file filler.
fn annotated() -> Vec<u8> {
    let mut file = cdf(
        &[
            ("point_number", 6),
            ("peak_number", 2),
            ("_2_byte_string", 2),
            ("_32_byte_string", 32),
            ("_255_byte_string", 255),
        ],
        &[
            text("operator_name", b"made-up\0old"),
            text("detector_name", b"made-up detector"),
            text("made_up_vendor_note", b"made-up note"),
            text("injection_date_time_stamp", b"20240229235959Z"),
        ],
        &[
            Var {
                name: "ordinate_values",
                dims: vec![0],
                attrs: vec![
                    text("units", b"mV"),
                    number("scale_factor", DOUBLE, doubles(&[0.5])),
                    number("_FillValue", FLOAT, floats(&[-1.0])),
                ],
                nc_type: FLOAT,
                data: floats(&[10.0, 12.0, -1.0, 40.0, 22.0, 8.0]),
            },
            Var {
                name: "raw_data_retention",
                dims: vec![0],
                attrs: vec![text("units", b"seconds")],
                nc_type: FLOAT,
                data: floats(&[0.0, 1.5, 3.0, 4.5, 6.0, 7.5]),
            },
            Var {
                name: "peak_retention_time",
                dims: vec![1],
                attrs: vec![],
                nc_type: FLOAT,
                data: floats(&[1.5, 4.5]),
            },
            Var {
                name: "peak_area",
                dims: vec![1],
                attrs: vec![],
                nc_type: FLOAT,
                data: floats(&[12.25, 3.5]),
            },
            Var {
                name: "peak_name",
                dims: vec![1, 3],
                attrs: vec![],
                nc_type: CHAR,
                data: rows(&[b"made-up peak", b""], 32),
            },
            Var {
                name: "peak_start_detection_code",
                dims: vec![1, 2],
                attrs: vec![],
                nc_type: CHAR,
                data: rows(&[b"B", b"V"], 2),
            },
        ],
        &[],
    );
    let filler = 128 - file.len() % 128;
    file.extend(std::iter::repeat_n(0x1A, filler));
    file
}

/// Bytes after the last variable that are not the DOS filler.
fn trailing() -> Vec<u8> {
    cdf(
        &[("point_number", 3)],
        &[text("detector_unit", b"pA")],
        &[Var {
            name: "ordinate_values",
            dims: vec![0],
            attrs: vec![],
            nc_type: FLOAT,
            data: floats(&[1.0, 2.0, 0.5]),
        }],
        b"made-up trailer",
    )
}

pub struct Andi;

impl Format for Andi {
    type Doc = AndiDocument;
    const NAME: &'static str = "ANDI .cdf";
    const VENDOR: VendorFormat = VendorFormat::AndiCdf;

    fn fixtures() -> Vec<Files> {
        vec![
            vec![("minimal.cdf".to_owned(), minimal())],
            vec![("annotated.cdf".to_owned(), annotated())],
            vec![("trailing.cdf".to_owned(), trailing())],
        ]
    }

    fn read(files: &Files) -> Result<Decoded<AndiDocument>, String> {
        match files.as_slice() {
            [(_, data)] => read_document(data).map_err(|e| e.to_string()),
            _ => Err("a .cdf measurement is one file".to_owned()),
        }
    }

    /// A netCDF file has no checksum, and its lengths are the header's, which a probe may break.
    fn fix_up(_files: &mut Files) {}

    /// One channel of as many points as the signal variable's dimensions hold, read from the header here: the
    /// `ordinate_values` variable, in a file with no record variables.
    fn declared(files: &Files) -> Counts {
        let header = Header::read(&files[0].1);
        let signal = header.vars.iter().find(|(n, _)| n == b"ordinate_values");
        signal.map_or_else(Counts::default, |(_, dims)| Counts {
            chromatograms: 1,
            points: dims
                .iter()
                .map(|&d| header.dims[d as usize] as usize)
                .product(),
            ..Counts::default()
        })
    }
}

/// The dimension lengths and each variable's name and dimension ids, read from a classic netCDF header.
struct Header {
    dims: Vec<u32>,
    vars: Vec<(Vec<u8>, Vec<u32>)>,
}

/// A cursor over a netCDF header.
struct Words<'a> {
    data: &'a [u8],
    at: usize,
}

impl Words<'_> {
    fn word(&mut self) -> u32 {
        let v = u32::from_be_bytes(self.data[self.at..self.at + 4].try_into().unwrap());
        self.at += 4;
        v
    }

    fn name(&mut self) -> Vec<u8> {
        let len = self.word() as usize;
        let name = self.data[self.at..self.at + len].to_vec();
        self.at += len.next_multiple_of(4);
        name
    }

    fn skip_attrs(&mut self) {
        self.word();
        for _ in 0..self.word() {
            self.name();
            let size = match self.word() {
                1 | 2 => 1,
                3 => 2,
                4 | 5 => 4,
                _ => 8,
            };
            let n = self.word() as usize;
            self.at += (n * size).next_multiple_of(4);
        }
    }
}

impl Header {
    fn read(data: &[u8]) -> Self {
        let mut w = Words { data, at: 8 };
        w.word();
        let dims = (0..w.word())
            .map(|_| {
                w.name();
                w.word()
            })
            .collect();
        w.skip_attrs();
        w.word();
        let vars = (0..w.word())
            .map(|_| {
                let name = w.name();
                let dims = (0..w.word()).map(|_| w.word()).collect();
                w.skip_attrs();
                w.at += 12;
                (name, dims)
            })
            .collect();
        Self { dims, vars }
    }
}

/// Runs every check, and prints the injection and honesty tally, which the pull request reports.
#[test]
fn andi_cdf_passes_the_contract() {
    let tally = crate::harness::run::<Andi>();
    assert!(tally.flipped > 0);
}

/// The channel holds every point through the scaling and fill attributes, its unit and detector from the closed tables,
/// and its times as the file gives them.
#[test]
fn andi_cdf_measurement_is_one_channel() {
    use sequency_instruments::document::{Document, Measurement, Unit};
    use sequency_instruments::export::andi::{Detector, Times};
    let doc = read_document(&minimal()).unwrap().document;
    let measurements = doc.measurements();
    let [Measurement::Channel(c)] = measurements.as_slice() else {
        panic!("not one channel");
    };
    assert_eq!(c.unit, Some(Unit::MilliAbsorbanceUnit));
    assert_eq!(
        c.detector,
        Some(Detector::Absorbance {
            wavelength_nm: None
        })
    );
    assert_eq!(
        c.times,
        Times::Uniform {
            start_minutes: 0.0,
            interval_minutes: 0.5 / 60.0
        }
    );
    assert_eq!(c.values, [0.125, 0.5, 1.25, 0.75, 0.0625, -0.25, 3.5, 0.0]);

    let doc = read_document(&annotated()).unwrap().document;
    let measurements = doc.measurements();
    let [Measurement::Channel(c)] = measurements.as_slice() else {
        panic!("not one channel");
    };
    assert_eq!((c.unit, c.detector), (Some(Unit::Millivolt), None));
    assert_eq!(
        c.times,
        Times::Listed([0.0, 1.5, 3.0, 4.5, 6.0, 7.5].map(|t| t / 60.0).to_vec())
    );
    assert_eq!(c.values[..2], [5.0, 6.0]);
    assert!(c.values[2].is_nan());
    assert_eq!(c.values[3..], [20.0, 11.0, 4.0]);
}

/// A signal unit or a detector name outside its table is the lab's text, so the channel has neither a unit nor a
/// detector. Neither refuses the read: a signal unit only labels the values.
#[test]
fn andi_cdf_channel_has_no_unit_or_detector_that_nothing_sources() {
    use sequency_instruments::document::{Document, Measurement, Unit};
    use sequency_instruments::export::andi::Detector;
    let channel = |unit: &[u8], detector: &[u8]| {
        let doc = read_document(&named(unit, detector)).unwrap().document;
        let measurements = doc.measurements();
        let [Measurement::Channel(c)] = measurements.as_slice() else {
            panic!("not one channel");
        };
        (c.unit, c.detector)
    };
    assert_eq!(channel(b"Intens", b"tot"), (None, None));
    assert_eq!(channel(b"counts/uV second", b"CDM-2"), (None, None));
    assert_eq!(channel(b"A.U.", b"flame ionization"), (None, None));
    assert_eq!(
        channel(b"uS", b"9065 UV-DAD"),
        (
            Some(Unit::Microsiemens),
            Some(Detector::Absorbance {
                wavelength_nm: None
            })
        )
    );
}

/// No type the document holds can hold text from the file: it does not compile otherwise.
#[test]
fn andi_and_omnic_documents_hold_no_text_from_the_file() {
    fn file_free<T: sequency_instruments::document::FileFree>() {}
    file_free::<sequency_instruments::andi::document::AndiDocument>();
    file_free::<sequency_instruments::omnic::document::SpaDocument>();
}

/// The lab's text is in the review store the reader returns beside the document, and nowhere in the document. Nor is
/// the name of an attribute the document drops as unlisted.
#[test]
fn andi_cdf_keeps_its_text_in_the_review_store_alone() {
    use sequency_instruments::document::Document;
    let Decoded { document, review } = read_document(&annotated()).unwrap();
    let values: Vec<String> = document
        .text_slots()
        .iter()
        .map(|t| review.value(t.region()).unwrap().into_owned())
        .collect();
    assert!(values.contains(&"made-up".to_owned()));
    assert!(values.contains(&"old".to_owned()));
    assert!(values.contains(&"made-up peak".to_owned()));
    assert_eq!(review.slots().count(), document.text_slots().len());
    let shown = format!("{document:?} {review:?}");
    assert!(
        !shown.contains("made-up") && !shown.contains("made_up"),
        "the lab's text and an unlisted name the file gives: {shown}"
    );
    let names: Vec<&str> = document.dropped().iter().map(|d| d.name).collect();
    for name in ["unlisted", "unused dimension", "dos eof filler"] {
        assert!(names.contains(&name), "{names:?}");
    }
    let doc = read_document(&trailing()).unwrap().document;
    assert!(doc.dropped().iter().any(|d| d.name == "trailing bytes"));
}
