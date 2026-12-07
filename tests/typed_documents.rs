//! Each reader decodes every value of a file into its typed document, and every array to the count its file's header
//! declares. Fixtures are synthetic: no lab values.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use sequency_instruments::omnic::{self, XUnit};

/// The bits of each float, so arrays compare exactly.
fn bits(values: &[f32]) -> Vec<u32> {
    values.iter().map(|v| v.to_bits()).collect()
}

fn le(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// An OMNIC file of a key 2 header and key 3 points, laid out after the directory.
fn spa(header: Vec<u8>, points: &[f32]) -> Vec<u8> {
    let blocks = [(2u8, header), (3, le(points))];
    let mut out = vec![0u8; 304 + blocks.len() * 16];
    out[0..20].copy_from_slice(b"Spectral Data File\r\n");
    out[30] = b'T';
    out[286..292].copy_from_slice(b"\x1a\x00\x01\x00\xca\x03");
    out[292..294].copy_from_slice(&3u16.to_le_bytes());
    out[294..296].copy_from_slice(&u16::try_from(blocks.len()).unwrap().to_le_bytes());
    out[296..300].copy_from_slice(&3_900_000_000u32.to_le_bytes());
    out[300..304].copy_from_slice(&2u32.to_le_bytes());
    for (i, (key, payload)) in blocks.into_iter().enumerate() {
        let base = 304 + i * 16;
        let at = u32::try_from(out.len()).unwrap();
        out[base] = key;
        out[base + 2..base + 6].copy_from_slice(&at.to_le_bytes());
        out[base + 6..base + 10]
            .copy_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&payload);
    }
    out
}

const SPECTRUM: [f32; 5] = [0.5, -1.25, 3.0e-3, 7.75, 100.0];

/// A key 2 header of `points` points in absorbance, with x-axis unit `x_code`.
fn key2(points: i32, x_code: u8) -> Vec<u8> {
    let mut key2 = vec![0u8; 140];
    key2[4..8].copy_from_slice(&points.to_le_bytes());
    key2[8] = x_code;
    key2[12] = 17;
    key2[16..20].copy_from_slice(&3999.5f32.to_le_bytes());
    key2[20..24].copy_from_slice(&450.0f32.to_le_bytes());
    key2
}

#[test]
fn omnic_labels_the_x_axis_from_its_closed_table_and_refuses_any_other_code() {
    for (code, unit, label) in [
        (1u8, XUnit::Wavenumber, "cm-1"),
        (2, XUnit::DataPoints, "data points"),
        (3, XUnit::Nanometers, "nm"),
        (4, XUnit::Micrometers, "um"),
        (32, XUnit::RamanShift, "cm-1"),
    ] {
        let data = spa(key2(5, code), &SPECTRUM);
        let parsed = omnic::parse_document(&data).unwrap();
        assert_eq!(
            (parsed.x_unit, parsed.x_unit.code()),
            (unit, u32::from(code))
        );
        let reading = omnic::read_spa(&data).unwrap();
        assert_eq!(reading.traces[0].x_unit, label);
        let y: Vec<f32> = reading.traces[0]
            .points
            .iter()
            .rev()
            .map(|p| p.1 as f32)
            .collect();
        assert_eq!(bits(&y), bits(&SPECTRUM));
        assert_eq!(
            omnic::document::read_document(&data).is_ok(),
            unit == XUnit::Wavenumber,
            "only wavenumbers place on the open writer's axis"
        );
    }
    for code in [0u8, 5, 31, 33] {
        let data = spa(key2(5, code), &SPECTRUM);
        let why = omnic::parse_document(&data).unwrap_err().to_string();
        assert!(why.contains("x-axis unit code"), "{why}");
    }
    let mut wide = key2(5, 1);
    wide[9] = 1;
    assert!(omnic::parse_document(&spa(wide, &SPECTRUM)).is_err());
}

/// Text that is neither UTF-8 nor GBK reads, labeled as the shared `Encoding::detect` gives it.
#[test]
fn omnic_labels_text_that_is_neither_utf8_nor_gbk_by_the_shared_detection() {
    use sequency_instruments::document::{Document, Encoding};
    let mut data = spa(key2(5, 1), &SPECTRUM);
    data[31..33].copy_from_slice(b"\xff\xff");
    let doc = omnic::document::read_document(&data).unwrap().document;
    let title = doc.text_slots()[0];
    assert_eq!(title.region().offset, 30);
    assert_eq!(title.encoding(), Encoding::Windows1252);
}

mod andi_cdf {
    use super::bits;
    use sequency_instruments::InstrumentError;
    use sequency_instruments::andi::document::{
        self, AndiDocument, CharValue, Data, Numbers, Revision, Values, Zone,
    };
    use sequency_instruments::document::{Decoded, ReviewTexts, Source};
    use sequency_instruments::netcdf::DropKind;

    /// The document `data` decodes to, without its review store.
    fn read(data: &[u8]) -> Result<AndiDocument, InstrumentError> {
        document::read_document(data).map(|d| d.document)
    }

    /// A netCDF attribute: its name, type code, element count and bytes (unpadded).
    type Attr = (&'static str, u32, u32, Vec<u8>);

    fn chars(text: &[u8]) -> (u32, u32, Vec<u8>) {
        (2, u32::try_from(text.len()).unwrap(), text.to_vec())
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    struct Var {
        name: &'static str,
        dims: Vec<u32>,
        attrs: Vec<Attr>,
        nc_type: u32,
        vsize: u32,
        /// One payload per record, or one for a fixed variable.
        data: Vec<Vec<u8>>,
        /// Zero bytes written before the variable's data.
        gap: usize,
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

    /// A file of `dims`, `globals` and `vars`, with `reserve` zero bytes after the header, each variable's `gap` of
    /// zero bytes before it, and `tail` bytes at the end. Record variables are interleaved by record.
    fn cdf(
        offset64: bool,
        numrecs: u32,
        dims: &[(&str, u32)],
        globals: &[Attr],
        vars: &[Var],
        reserve: usize,
        tail: &[u8],
    ) -> Vec<u8> {
        let header = |begins: &[u64]| {
            let mut out = if offset64 {
                b"CDF\x02".to_vec()
            } else {
                b"CDF\x01".to_vec()
            };
            out.extend_from_slice(&numrecs.to_be_bytes());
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
                out.extend_from_slice(&v.vsize.to_be_bytes());
                if offset64 {
                    out.extend_from_slice(&begin.to_be_bytes());
                } else {
                    out.extend_from_slice(&u32::try_from(*begin).unwrap().to_be_bytes());
                }
            }
            out
        };
        let head_len = header(&vec![0; vars.len()]).len();
        let mut body = vec![0u8; reserve];
        let mut begins = vec![0u64; vars.len()];
        let fixed: Vec<usize> = (0..vars.len())
            .filter(|&i| {
                vars[i].data.len() == 1
                    && !vars[i]
                        .dims
                        .first()
                        .is_some_and(|&d| dims[d as usize].1 == 0)
            })
            .collect();
        let records: Vec<usize> = (0..vars.len()).filter(|i| !fixed.contains(i)).collect();
        let mut place = |i: usize, payload: &[u8], body: &mut Vec<u8>, first: bool| {
            if first {
                body.extend(std::iter::repeat_n(0u8, vars[i].gap));
                begins[i] = (head_len + body.len()) as u64;
            }
            body.extend_from_slice(payload);
            pad(body);
        };
        for &i in &fixed {
            place(i, &vars[i].data[0], &mut body, true);
        }
        let nrec = records.first().map_or(0, |&i| vars[i].data.len());
        for r in 0..nrec {
            for &i in &records {
                let payload = vars[i]
                    .data
                    .get(r)
                    .expect("every record variable has each record");
                place(i, payload, &mut body, r == 0);
            }
        }
        body.extend_from_slice(tail);
        let mut out = header(&begins);
        out.extend_from_slice(&body);
        out
    }

    const SIGNAL: [f32; 6] = [1.5, -2.0, 0.0, 1.0e-6, 3.25, 9.0e3];
    const RETENTION: [f32; 2] = [61.5, 122.0];

    fn global(n: &'static str, text: &[u8]) -> Attr {
        let (t, c, b) = chars(text);
        (n, t, c, b)
    }

    fn ldims() -> Vec<(&'static str, u32)> {
        vec![
            ("_8_byte_string", 8),
            ("point_number", 6),
            ("peak_number", 2),
        ]
    }

    fn lglobals() -> Vec<Attr> {
        vec![
            global("dataset_completeness", b"C1+C2\0"),
            global("netcdf_revision", b"VERSION of Jan  2 2000 01:02:03 $\0"),
            global("injection_date_time_stamp", b"20000102030405-0130\0"),
            global("dataset_date_time_stamp", b"20000102030405Z"),
            global("sample_name", b"lab sample\0\0\0"),
            global("detector_unit", b"mAU\0"),
            (
                "sample_injection_volume",
                5,
                1,
                2.5f32.to_be_bytes().to_vec(),
            ),
        ]
    }

    fn lvars(signal_vsize: u32) -> Vec<Var> {
        vec![
            Var {
                name: "ordinate_values",
                dims: vec![1],
                attrs: vec![
                    global("uniform_sampling_flag", b"Y\0"),
                    ("scale_factor", 6, 1, 0.5f64.to_be_bytes().to_vec()),
                ],
                nc_type: 5,
                vsize: signal_vsize,
                data: vec![floats(&SIGNAL)],
                gap: 0,
            },
            Var {
                name: "peak_retention_time",
                dims: vec![2],
                attrs: vec![],
                nc_type: 5,
                vsize: 8,
                data: vec![floats(&RETENTION)],
                gap: 12,
            },
            Var {
                name: "peak_start_detection_code",
                dims: vec![2, 0],
                attrs: vec![],
                nc_type: 2,
                vsize: 16,
                data: vec![b" V M\0\0\0\0SV \0\0\0\0\0".to_vec()],
                gap: 0,
            },
            Var {
                name: "peak_name",
                dims: vec![2, 0],
                attrs: vec![],
                nc_type: 2,
                vsize: 16,
                data: vec![b"peak a\0\0\0\0\0\0\0\0\0\0".to_vec()],
                gap: 0,
            },
        ]
    }

    fn sample() -> Vec<u8> {
        cdf(false, 0, &ldims(), &lglobals(), &lvars(24), 20, b"")
    }

    #[test]
    fn andi_decodes_every_array_to_the_count_its_header_declares() {
        let data = sample();
        let Decoded {
            document: doc,
            review,
        } = document::read_document(&data).unwrap();
        assert_eq!(doc.variables.len(), 4);
        let dim =
            |v: &document::Variable, i: usize| doc.dimensions[v.dims[i]].length.unwrap() as usize;
        for v in &doc.variables {
            match (&v.data, v.name.as_str()) {
                (Data::Numbers(Numbers::Floats(values)), "ordinate_values") => {
                    assert_eq!(values.len(), dim(v, 0));
                    assert_eq!(values.len(), 6);
                    assert_eq!(bits(values), bits(&SIGNAL));
                }
                (Data::Numbers(Numbers::Floats(values)), "peak_retention_time") => {
                    assert_eq!(values.len(), dim(v, 0));
                    assert_eq!(bits(values), bits(&RETENTION));
                }
                (Data::Rows(rows), _) => {
                    assert_eq!(rows.len(), dim(v, 0));
                    assert_eq!(rows.len(), 2);
                    assert!(rows.iter().all(|r| r.width == dim(v, 1)));
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        let rows = |n: &str| match &doc.variables.iter().find(|v| v.name == n).unwrap().data {
            Data::Rows(r) => r.clone(),
            _ => unreachable!(),
        };
        let codes = rows("peak_start_detection_code");
        assert!(
            matches!(&codes[0].value, CharValue::Lab(t) if review.value(t.region()).as_deref() == Some(" V M"))
        );
        assert_eq!(codes[1].value.constant(), Some("SV "));
        let names = rows("peak_name");
        assert!(
            matches!(&names[0].value, CharValue::Lab(t) if review.value(t.region()).as_deref() == Some("peak a"))
        );
        assert_eq!(names[1].value, CharValue::Empty);
    }

    #[test]
    fn andi_types_every_global_by_its_vocabulary_entry() {
        let Decoded {
            document: doc,
            review,
        } = document::read_document(&sample()).unwrap();
        let value = |n: &str| {
            doc.globals
                .iter()
                .find(|a| a.name == n)
                .unwrap()
                .values
                .clone()
        };
        let text = |n: &str| match value(n) {
            Values::Chars(c) => c.value,
            other => panic!("{n}: {other:?}"),
        };
        assert_eq!(text("dataset_completeness").constant(), Some("C1+C2"));
        assert!(matches!(
            text("netcdf_revision"),
            CharValue::Revision(Revision::Built {
                month: 1,
                day: 2,
                space_padded: true,
                year: 2000,
                ..
            })
        ));
        assert!(
            matches!(text("injection_date_time_stamp"), CharValue::Timestamp(t) if t.zone == Zone::Offset(-90) && t.second == 5)
        );
        assert!(
            matches!(text("dataset_date_time_stamp"), CharValue::Timestamp(t) if t.zone == Zone::Utc)
        );
        assert!(
            matches!(text("sample_name"), CharValue::Lab(t) if review.value(t.region()).as_deref() == Some("lab sample"))
        );
        assert_eq!(text("detector_unit").constant(), Some("mAU"));
        assert_eq!(
            value("sample_injection_volume"),
            Values::Numbers(Numbers::Floats(vec![2.5]))
        );
        for name in [
            "netcdf_revision",
            "injection_date_time_stamp",
            "dataset_date_time_stamp",
        ] {
            let written = sample_global(name);
            assert_eq!(text(name).text(&review).as_bytes(), written, "{name}");
        }
    }

    fn sample_global(name: &str) -> Vec<u8> {
        let (_, _, _, value) = lglobals().into_iter().find(|a| a.0 == name).unwrap();
        value.split(|&b| b == 0).next().unwrap().to_vec()
    }

    /// Decodes one global attribute of `value` in an otherwise empty ANDI file.
    fn try_global(name: &'static str, value: &[u8]) -> Result<CharValue, String> {
        let data = cdf(false, 0, &[], &[global(name, value)], &[], 0, &[]);
        let doc = read(&data).map_err(|e| e.to_string())?;
        match &doc.globals[0].values {
            Values::Chars(c) => Ok(c.value.clone()),
            other => panic!("{name}: {other:?}"),
        }
    }

    fn one_global(name: &'static str, value: &[u8]) -> CharValue {
        try_global(name, value).unwrap()
    }

    #[test]
    fn andi_types_every_unit_and_enumerated_value_the_template_and_test_files_list() {
        for (name, value) in [
            ("detector_unit", "mAU"),
            ("detector_unit", "Absorbance Unit"),
            ("detector_unit", "uV"),
            ("detector_name", "UV-VIS"),
            ("retention_unit", "time in seconds"),
            ("retention_unit", "Minutes"),
            ("peak_amount_unit", "ng/mL"),
            ("sample_type", "control"),
            ("separation_experiment_type", "Gas Liquid Chromatography"),
            ("languages", "English-only for now"),
            ("aia_template_revision", "1.0.1"),
            ("uniform_sampling_flag", "N"),
        ] {
            assert_eq!(
                one_global(name, value.as_bytes()).constant(),
                Some(value),
                "{name}"
            );
        }
        let entries = document::constants();
        assert!(entries.contains(&(
            "detector_unit",
            "mAU",
            Source::Standard(
                "Unit Ontology UO:0000269 absorbance unit with the prefix UO:0000297 milli"
            )
        )));
        assert!(entries.contains(&(
            "detector_unit",
            "Absorbance Unit",
            document::Section::DetectionMethod.source()
        )));
        for (name, unit) in [
            ("detector_unit", "pA"),
            ("detector_unit", "mV"),
            ("retention_unit", "minutes"),
            ("retention_unit", "min"),
        ] {
            assert_eq!(one_global(name, unit.as_bytes()).constant(), Some(unit));
            assert!(entries.contains(&(name, unit, document::UDUNITS)));
        }
        for unit in [&b"made-up unit"[..], b"mau", b"nA"] {
            assert!(matches!(
                one_global("detector_unit", unit),
                CharValue::Lab(_)
            ));
            let why = try_global("retention_unit", unit).unwrap_err();
            assert!(why.contains("unit outside its table"), "{why}");
        }
        assert_eq!(one_global("peak_amount_unit", b"  "), CharValue::Blank);
        assert_eq!(one_global("peak_amount_unit", b" "), CharValue::Blank);
        assert_eq!(CharValue::Blank.text(&ReviewTexts::new()), " ");
        assert!(
            document::vocabulary()
                .iter()
                .all(|(_, name, _)| !matches!(*name, "retention_time" | "injection_method_name"))
        );
    }

    #[test]
    fn andi_parses_numbers_written_as_text_and_formats_them_back() {
        for (name, value, formatted) in [
            ("netcdf_revision", "2.0", "2.0"),
            ("netcdf_revision", "2.3.2", "2.3.2"),
            (
                "netcdf_revision",
                "VERSION of Jan  9 2020 23:59:60 $",
                "VERSION of Jan  9 2020 23:59:60 $",
            ),
            (
                "dataset_date_time_stamp",
                "20000102030405-0000",
                "20000102030405-0000",
            ),
            (
                "dataset_date_time_stamp",
                "20000102030405+0000",
                "20000102030405+0000",
            ),
            (
                "dataset_date_time_stamp",
                "20000102030405-0130",
                "20000102030405-0130",
            ),
            (
                "dataset_date_time_stamp",
                "20000102030405",
                "20000102030405",
            ),
            ("sample_amount", "1.00", "1.00"),
            ("sample_injection_volume", "34.0", "34.0"),
            (
                "dataset_date_time_stamp",
                "20000229235959",
                "20000229235959",
            ),
            (
                "netcdf_revision",
                "VERSION of Feb 29 2000 12:00:00 $",
                "VERSION of Feb 29 2000 12:00:00 $",
            ),
        ] {
            let v = one_global(name, value.as_bytes());
            assert!(
                !matches!(v, CharValue::Lab(_)),
                "{name} {value:?} fell to lab text"
            );
            assert_eq!(v.text(&ReviewTexts::new()), formatted, "{name}");
            assert_eq!(
                one_global(name, formatted.as_bytes()),
                v,
                "{name} reads back"
            );
        }
        assert!(matches!(
            one_global("dataset_date_time_stamp", b"20000102030405-0000"),
            CharValue::Timestamp(t) if t.zone == Zone::UnknownOffset
        ));
        for (name, value) in [
            ("sample_amount", &b"two grams"[..]),
            ("sample_amount", b" 34.0"),
            ("sample_amount", b"-1"),
            ("dataset_date_time_stamp", b"default"),
            ("dataset_date_time_stamp", b"20000102030405+1500"),
            ("netcdf_revision", b"VERSION of Jan 39 2020 12:00:00 $"),
            ("netcdf_revision", b"VERSION of Jan  9 2020 99:00:00 $"),
            ("netcdf_revision", b"VERSION of Feb 29 1900 12:00:00 $"),
            ("netcdf_revision", b"VERSION of Apr 31 2020 12:00:00 $"),
            ("netcdf_revision", b"2.00"),
            ("netcdf_revision", b"02.1"),
            ("sample_amount", b"007"),
            ("sample_amount", b"-0"),
            ("sample_amount", b"-0.0"),
            ("sample_amount", b"01.5"),
            ("dataset_date_time_stamp", b"20010231000000"),
            ("dataset_date_time_stamp", b"20010229000000"),
            ("dataset_date_time_stamp", b"20000631000000"),
            ("dataset_date_time_stamp", b"20000100000000"),
        ] {
            assert!(
                matches!(one_global(name, value), CharValue::Lab(_)),
                "{name} {value:?}"
            );
        }
    }

    #[test]
    fn andi_refuses_a_scalar_outside_its_domain() {
        let volume = |v: f32| ("sample_injection_volume", 5, 1, v.to_be_bytes().to_vec());
        for bad in [-1.0f32, f32::NAN, f32::INFINITY] {
            let data = cdf(false, 0, &[], &[volume(bad)], &[], 0, &[]);
            let why = read(&data).unwrap_err().to_string();
            assert!(why.contains("outside its domain"), "{why}");
        }
        let flag = |v: i16| Var {
            name: "manually_reintegrated_peaks",
            dims: vec![0],
            attrs: vec![],
            nc_type: 3,
            vsize: 4,
            data: vec![[1i16, v].iter().flat_map(|x| x.to_be_bytes()).collect()],
            gap: 0,
        };
        let dims = [("peak_number", 2)];
        assert!(read(&cdf(false, 0, &dims, &[], &[flag(0)], 0, &[])).is_ok());
        assert!(read(&cdf(false, 0, &dims, &[], &[flag(2)], 0, &[])).is_err());
    }

    #[test]
    fn andi_drops_only_bounded_regions_and_names_those_that_may_hold_anything() {
        let data = sample();
        let doc = read(&data).unwrap();
        let mut total = 0;
        for pair in doc.dropped.windows(2) {
            assert!(pair[0].end <= pair[1].start, "{pair:?}");
        }
        for d in &doc.dropped {
            if d.kind == DropKind::Padding {
                assert!(d.end - d.start <= 3 || data[d.start..d.end].iter().all(|&b| b == 0));
            }
            if d.kind == DropKind::Gap {
                assert!(data[d.start..d.end].iter().all(|&b| b == 0));
            }
            total += d.end - d.start;
        }
        let kinds = |k: DropKind| doc.dropped.iter().filter(|d| d.kind == k).count();
        assert_eq!(
            kinds(DropKind::Gap),
            2,
            "the header's reserve, the gap before a variable"
        );
        assert!(total < data.len());
    }

    #[test]
    fn andi_names_what_follows_the_last_variable_and_refuses_a_non_zero_gap() {
        let data = sample();
        let doc = read(&data).unwrap();
        let room = 128 - data.len() % 128;
        let tail_of = |tail: &[u8]| {
            let mut longer = data.clone();
            longer.extend_from_slice(tail);
            let doc = read(&longer).unwrap();
            let last = *doc.dropped.last().unwrap();
            assert_eq!((last.start, last.end), (data.len(), longer.len()));
            last.kind
        };
        assert_eq!(tail_of(&vec![0x1A; room]), DropKind::DosEofFiller);
        assert_eq!(tail_of(&vec![0x1A; room + 1]), DropKind::TrailingBytes);
        for tail in [&b"\0"[..], b"QPZZ", b"\x1a\x1aQ"] {
            assert_eq!(tail_of(tail), DropKind::TrailingBytes);
        }

        let gap = doc
            .dropped
            .iter()
            .find(|d| d.kind == DropKind::Gap)
            .unwrap();
        let mut probed = data.clone();
        probed[gap.start] = b'Q';
        let why = read(&probed).unwrap_err().to_string();
        assert!(why.contains("non-zero"), "{why}");

        let padding = doc
            .dropped
            .iter()
            .find(|d| d.kind == DropKind::Padding)
            .unwrap();
        let mut probed = data.clone();
        probed[padding.start] = b'Q';
        let read = read(&probed).unwrap();
        assert!(
            read.dropped.contains(padding),
            "alignment padding of any value"
        );
        assert!(!format!("{:?}", read.globals).contains('Q'));
    }

    #[test]
    fn andi_keeps_text_after_a_terminator_as_a_text_slot() {
        let data = sample();
        let doc = read(&data).unwrap();
        let codes = doc
            .variables
            .iter()
            .find(|v| v.name == "peak_start_detection_code")
            .unwrap();
        let at = usize::try_from(codes.begin).unwrap() + 5;
        let mut probed = data.clone();
        probed[at..at + 3].copy_from_slice(b"old");
        let Decoded {
            document: doc,
            review,
        } = document::read_document(&probed).unwrap();
        let codes = doc
            .variables
            .iter()
            .find(|v| v.name == "peak_start_detection_code")
            .unwrap();
        let Data::Rows(rows) = &codes.data else {
            unreachable!()
        };
        assert!(
            matches!(&rows[0].after, Some(t) if review.value(t.region()).as_deref() == Some("old"))
        );
        assert!(rows[1].after.is_none());
        assert!(doc.dropped.iter().all(|d| d.end <= at || d.start >= at + 3));
    }

    /// Text after a terminator that is neither UTF-8 nor GBK is a text slot, labeled as the shared `Encoding::detect`
    /// gives it, like any text after a terminator.
    #[test]
    fn andi_keeps_text_after_a_terminator_that_is_neither_utf8_nor_gbk_as_a_slot() {
        use sequency_instruments::document::{Document, Encoding};
        let data = sample();
        let codes = read(&data)
            .unwrap()
            .variables
            .into_iter()
            .find(|v| v.name == "peak_start_detection_code")
            .unwrap();
        let at = usize::try_from(codes.begin).unwrap() + 5;
        let mut probed = data;
        probed[at..at + 3].copy_from_slice(b"\xff\xfe\x01");
        let doc = read(&probed).unwrap();
        let tail = doc
            .text_slots()
            .into_iter()
            .find(|t| t.region().offset == at)
            .unwrap();
        assert_eq!(tail.encoding(), Encoding::Windows1252);
        assert!(doc.dropped.iter().all(|d| d.end <= at || d.start >= at + 3));
    }

    #[test]
    fn andi_reads_record_variables_and_offsets_of_64_bits() {
        let dims = [("peak_number", 0)];
        let vars = [
            Var {
                name: "manually_reintegrated_peaks",
                dims: vec![0],
                attrs: vec![],
                nc_type: 3,
                vsize: 4,
                data: vec![vec![0, 1], vec![0, 0], vec![0, 1]],
                gap: 0,
            },
            Var {
                name: "peak_retention_time",
                dims: vec![0],
                attrs: vec![],
                nc_type: 5,
                vsize: 4,
                data: [1.0f32, 2.0, 3.0]
                    .iter()
                    .map(|v| v.to_be_bytes().to_vec())
                    .collect(),
                gap: 0,
            },
        ];
        for numrecs in [3, u32::MAX] {
            let data = cdf(true, numrecs, &dims, &[], &vars, 0, b"");
            let doc = read(&data).unwrap();
            assert_eq!(doc.numrecs, 3);
            assert_eq!(doc.declared_numrecs, (numrecs != u32::MAX).then_some(3));
            assert_eq!(
                doc.variables[0].data,
                Data::Numbers(Numbers::Shorts(vec![1, 0, 1]))
            );
            assert_eq!(
                doc.variables[1].data,
                Data::Numbers(Numbers::Floats(vec![1.0, 2.0, 3.0]))
            );
            assert_eq!(doc.variables[0].shape, [3]);
            let begin = usize::try_from(doc.variables[0].begin).unwrap();
            let in_data: usize = doc
                .dropped
                .iter()
                .filter(|d| d.start >= begin)
                .map(|d| d.end - d.start)
                .sum();
            assert_eq!(in_data, 3 * 2, "each record's two bytes of short padding");
        }
    }

    #[test]
    fn andi_drops_an_unlisted_attribute_or_text_variable_and_refuses_an_unlisted_number() {
        let mut globals = lglobals();
        globals.push(global("lab_note", b"secret\0"));
        let mut vars = lvars(24);
        vars.push(Var {
            name: "lab_text_variable",
            dims: vec![0],
            attrs: vec![global("lab_attr", b"x")],
            nc_type: 2,
            vsize: 8,
            data: vec![b"labvalue".to_vec()],
            gap: 0,
        });
        let data = cdf(false, 0, &ldims(), &globals, &vars, 0, b"");
        let doc = read(&data).unwrap();
        assert!(doc.globals.iter().all(|a| a.name != "lab_note"));
        assert_eq!(doc.variables.len(), lvars(24).len());
        let unlisted: Vec<_> = doc
            .dropped
            .iter()
            .filter(|d| d.kind == DropKind::Unlisted)
            .map(|d| &data[d.start..d.end])
            .collect();
        assert_eq!(
            unlisted.len(),
            3,
            "the attribute, the variable's header and its data"
        );
        for needle in [&b"secret"[..], b"lab_text_variable", b"labvalue"] {
            assert!(
                unlisted
                    .iter()
                    .any(|run| run.windows(needle.len()).any(|w| w == needle))
            );
        }
        for pair in doc.dropped.windows(2) {
            assert!(pair[0].end <= pair[1].start, "{pair:?}");
        }

        let mut numeric = lvars(24);
        numeric.push(Var {
            name: "lab_channel",
            dims: vec![1],
            attrs: vec![],
            nc_type: 5,
            vsize: 24,
            data: vec![vec![0; 24]],
            gap: 0,
        });
        let why = read(&cdf(false, 0, &ldims(), &lglobals(), &numeric, 0, b"")).unwrap_err();
        assert!(
            why.to_string().contains("not in the ANDI vocabulary"),
            "{why}"
        );
    }

    #[test]
    fn andi_refuses_a_name_type_or_layout_it_cannot_place() {
        let mut wrong_type = lglobals();
        wrong_type.push(("operator_name", 5, 1, 1.0f32.to_be_bytes().to_vec()));
        let why = read(&cdf(false, 0, &ldims(), &wrong_type, &lvars(24), 0, b"")).unwrap_err();
        assert!(
            why.to_string()
                .contains("not the type its ANDI entry gives"),
            "{why}"
        );

        let why = read(&cdf(false, 0, &ldims(), &lglobals(), &lvars(28), 0, b"")).unwrap_err();
        assert!(why.to_string().contains("declares vsize"), "{why}");

        let mut dims = ldims();
        dims.push(("lab_dimension", 1));
        assert!(read(&cdf(false, 0, &dims, &lglobals(), &lvars(24), 0, b"")).is_err());

        let mut data = sample();
        let first = read(&data).unwrap().variables[0].begin;
        let first = u32::try_from(first).unwrap().to_be_bytes();
        let at = data.windows(4).position(|w| w == first).unwrap();
        data[at..at + 4].copy_from_slice(&8u32.to_be_bytes());
        let why = read(&data).unwrap_err();
        assert!(why.to_string().contains("inside the header"), "{why}");
    }
}

#[test]
fn andi_refuses_a_record_count_the_file_cannot_hold() {
    let mut data = b"CDF\x01\xff\xff\xff\xfe".to_vec();
    data.extend_from_slice(&10u32.to_be_bytes());
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&12u32.to_be_bytes());
    data.extend_from_slice(b"point_number");
    data.extend_from_slice(&0u32.to_be_bytes());
    data.extend_from_slice(&[0; 8]);
    data.extend_from_slice(&11u32.to_be_bytes());
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&15u32.to_be_bytes());
    data.extend_from_slice(b"ordinate_values\0");
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&0u32.to_be_bytes());
    data.extend_from_slice(&[0; 8]);
    data.extend_from_slice(&5u32.to_be_bytes());
    data.extend_from_slice(&4u32.to_be_bytes());
    let begin = u32::try_from(data.len() + 4).unwrap();
    data.extend_from_slice(&begin.to_be_bytes());
    data.extend_from_slice(&[0; 8]);
    let why = sequency_instruments::andi::document::read_document(&data).unwrap_err();
    assert!(why.to_string().contains("past the file"), "{why}");
}
