#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tests::support::netcdf_builder::{AttrSpec, NetCdfBuilder, f32_bytes, f64_bytes};
use sequency_instruments::Error;
use sequency_instruments::andi::DropKind;
use sequency_instruments::andi::document::{self, AndiDocument, CharValue, Data, Numbers, Values};
use sequency_instruments::andi::{NcType, NetCdfVersion, parse_cdf};
use sequency_instruments::document::Unit;
use sequency_instruments::export::andi::{StoredUnit, Times};

fn bits(values: &[f32]) -> Vec<u32> {
    values.iter().map(|v| v.to_bits()).collect()
}

fn why(data: &[u8]) -> String {
    document::parse(data).unwrap_err().to_string()
}

fn walk(data: &[u8]) -> crate::netcdf::Walk<'_> {
    crate::netcdf::Walk::new(data).unwrap()
}

const TEXT: &[i8] = &[0x4d, 0x61, 0x64, 0x65, 0x2d, 0x75, 0x70];

#[test]
fn refuses_a_number_of_a_type_its_source_does_not_write() {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let peaks = b.dim("peak_number", 7);
    let bytes: Vec<u8> = TEXT.iter().map(|&b| b as u8).collect();
    b.add_var("peak_area", vec![peaks], vec![], NcType::Byte, bytes);
    assert!(why(&b.build()).contains("variable peak_area holds Byte"));

    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.global_attr("sample_injection_volume", AttrSpec::Bytes(TEXT));
    assert!(why(&b.build()).contains("sample_injection_volume holds Byte"));

    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 1);
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![("missing_value", AttrSpec::Bytes(TEXT))],
        NcType::Float,
        f32_bytes(&[1.0]),
    );
    assert!(why(&b.build()).contains("missing_value holds Byte"));

    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 1);
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![],
        NcType::Double,
        f64_bytes(&[1.0]),
    );
    assert!(why(&b.build()).contains("ordinate_values holds Double"));
}

#[test]
fn refuses_a_number_of_another_shape() {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 2);
    let peaks = b.dim("peak_number", 3);
    b.add_var(
        "ordinate_values",
        vec![points, peaks],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0; 6]),
    );
    assert!(why(&b.build()).contains("ordinate_values is not an array of one dimension"));

    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.add_var(
        "peak_area",
        vec![],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0]),
    );
    assert!(why(&b.build()).contains("peak_area is not an array of one dimension"));

    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 2);
    b.add_var(
        "actual_run_time_length",
        vec![points],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0, 2.0]),
    );
    assert!(why(&b.build()).contains("actual_run_time_length is not a scalar"));

    for (value, expected) in [
        (
            &[1.0f32, 2.0][..],
            "sample_injection_volume is not one number",
        ),
        (&[-1.0], "outside its domain"),
        (&[f32::NAN], "outside its domain"),
        (&[f32::INFINITY], "outside its domain"),
    ] {
        let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
        b.global_attr("sample_injection_volume", AttrSpec::Floats(value));
        assert!(why(&b.build()).contains(expected), "{expected}");
    }
}

#[test]
fn refuses_listed_times_on_another_dimension_than_the_signal() {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 4);
    let peaks = b.dim("peak_number", 2);
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0, 2.0, 3.0, 4.0]),
    );
    b.add_var(
        "raw_data_retention",
        vec![peaks],
        vec![],
        NcType::Float,
        f32_bytes(&[0.0, 1.0]),
    );
    assert!(why(&b.build()).contains("raw_data_retention is not on the dimension"));
}

#[test]
fn refuses_a_time_unit_name_in_another_case_or_scope() {
    for (name, global) in [
        ("Units", false),
        ("retention_unit", false),
        ("Retention_Unit", true),
        ("units", true),
        ("UNITS", true),
    ] {
        let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
        let peaks = b.dim("peak_number", 1);
        let unit = (name, AttrSpec::Chars("Minutes"));
        if global {
            b.global_attr(name, AttrSpec::Chars("Minutes"));
        }
        b.add_var(
            "peak_retention_time",
            vec![peaks],
            if global { vec![] } else { vec![unit] },
            NcType::Float,
            f32_bytes(&[1.5]),
        );
        assert!(
            why(&b.build()).contains("names a time unit in another case or scope"),
            "{name}"
        );
    }
}

#[test]
fn refuses_a_plural_time_unit_unless_it_holds_the_default() {
    let build = |name: &str, value: &str| {
        let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
        let peaks = b.dim("peak_number", 1);
        b.global_attr(name, AttrSpec::Chars(value));
        b.add_var(
            "peak_retention_time",
            vec![peaks],
            vec![],
            NcType::Float,
            f32_bytes(&[1.5]),
        );
        b.build()
    };
    for name in ["retention_units", "Retention_Units", "RETENTION_UNITS"] {
        for value in ["time in seconds", "time in seconds\0"] {
            let doc = document::parse(&build(name, value)).unwrap();
            assert_eq!(
                doc.minutes("peak_retention_time"),
                Some(vec![Some(1.5 / 60.0)]),
                "{name}"
            );
        }
        for value in ["Minutes", "Time in seconds", "seconds", ""] {
            assert!(
                why(&build(name, value)).contains("names a time unit in another case or scope"),
                "{name} {value}"
            );
        }
    }
}

#[test]
fn refuses_a_name_written_twice_or_padded() {
    let build = |dim: &str,
                 var: &str,
                 attrs: Vec<(&str, AttrSpec<'_>)>,
                 globals: Vec<(&str, AttrSpec<'_>)>| {
        let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
        let peaks = b.dim(dim, 1);
        for (name, value) in globals {
            b.global_attr(name, value);
        }
        b.add_var(var, vec![peaks], attrs, NcType::Float, f32_bytes(&[1.5]));
        b.build()
    };
    let minutes = AttrSpec::Chars("Minutes");
    let seconds = AttrSpec::Chars("seconds");
    let time = "peak_retention_time";
    for (data, expected) in [
        (
            build(
                "peak_number",
                time,
                vec![("units", minutes), ("units", seconds)],
                vec![],
            ),
            "a variable attribute name is written twice",
        ),
        (
            build(
                "peak_number",
                time,
                vec![],
                vec![("retention_unit", minutes), ("retention_unit", seconds)],
            ),
            "a global attribute name is written twice",
        ),
        (
            build("peak_number", time, vec![("units\0", minutes)], vec![]),
            "a variable attribute name holds a NUL or ends in whitespace",
        ),
        (
            build("peak_number", time, vec![("Units ", minutes)], vec![]),
            "a variable attribute name holds a NUL or ends in whitespace",
        ),
        (
            build(
                "peak_number",
                time,
                vec![],
                vec![("retention_unit\t", minutes)],
            ),
            "a global attribute name holds a NUL or ends in whitespace",
        ),
        (
            build("peak_number", "peak_retention_time\0", vec![], vec![]),
            "a variable name holds a NUL or ends in whitespace",
        ),
        (
            build("peak_number ", time, vec![], vec![]),
            "a dimension name holds a NUL or ends in whitespace",
        ),
    ] {
        assert!(why(&data).contains(expected), "{expected}");
    }
}

#[test]
fn reads_a_time_unit_on_the_signal_as_no_unit() {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 2);
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![("units", AttrSpec::Chars("Minutes"))],
        NcType::Float,
        f32_bytes(&[60.0, 120.0]),
    );
    let doc = document::parse(&b.build()).unwrap();
    let c = doc.channel().unwrap();
    assert_eq!(c.unit, None);
    assert_eq!(doc.minutes("ordinate_values"), None);
}

fn class_vp(retention_unit: &'static str, interval: f32, retention: f32) -> Vec<u8> {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 4);
    let peaks = b.dim("peak_number", 1);
    b.global_attr("retention_unit", AttrSpec::Chars(retention_unit));
    b.global_attr("detector_unit", AttrSpec::Chars("Volts"));
    for (name, value) in [
        ("actual_run_time_length", 6.0),
        ("actual_sampling_interval", interval),
        ("actual_delay_time", 0.0),
    ] {
        b.add_var(name, vec![], vec![], NcType::Float, f32_bytes(&[value]));
    }
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0, 2.0, 3.0, 4.0]),
    );
    b.add_var(
        "peak_retention_time",
        vec![peaks],
        vec![],
        NcType::Float,
        f32_bytes(&[retention]),
    );
    b.build()
}

#[test]
fn reads_each_time_in_the_retention_unit() {
    let data = class_vp("Minutes", 0.25 / 60.0, 1.5);
    let dataset = parse_cdf(&data).unwrap();
    assert_eq!(dataset.run_time_length_s, Some(360.0));
    assert_eq!(dataset.peaks[0].rt_min, Some(1.5));
    let interval = f64::from(0.25f32 / 60.0);
    assert_eq!(dataset.sampling_interval_s, Some(interval * 60.0));
    let doc = read(&data).unwrap();
    let c = doc.channel().unwrap();
    assert_eq!(
        c.times,
        Times {
            unit: StoredUnit::Named(Unit::Minute),
            delay: Some(0.0),
            interval: Some(interval),
            run_length: Some(6.0),
            listed: None,
        }
    );
    assert_eq!(c.unit, Some(Unit::Volt));

    let dataset = parse_cdf(&class_vp("time in seconds", 0.25, 90.0)).unwrap();
    assert_eq!(dataset.run_time_length_s, Some(6.0));
    assert_eq!(dataset.peaks[0].rt_min, Some(1.5));
}

#[test]
fn reads_a_time_in_its_own_units_first() {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let peaks = b.dim("peak_number", 1);
    b.global_attr("retention_unit", AttrSpec::Chars("seconds"));
    b.add_var(
        "peak_retention_time",
        vec![peaks],
        vec![("units", AttrSpec::Chars("min"))],
        NcType::Float,
        f32_bytes(&[1.5]),
    );
    let doc = read(&b.build()).unwrap();
    assert_eq!(doc.minutes("peak_retention_time"), Some(vec![Some(1.5)]));
}

#[test]
fn refuses_a_time_unit_outside_its_table_and_keeps_another_unit_as_text() {
    for unit in ["Time - Minutes", "Time in Seconds", "SECONDS"] {
        let why = document::parse(&class_vp(unit, 0.25, 90.0))
            .unwrap_err()
            .to_string();
        assert!(why.contains("retention_unit names a unit outside"), "{why}");
    }
    for unit in ["made-up", "mV"] {
        let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
        let peaks = b.dim("peak_number", 1);
        b.add_var(
            "peak_retention_time",
            vec![peaks],
            vec![("units", AttrSpec::Chars(unit))],
            NcType::Float,
            f32_bytes(&[1.5]),
        );
        let why = document::parse(&b.build()).unwrap_err().to_string();
        assert!(why.contains("outside the time units"), "{unit}: {why}");
    }
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 1);
    b.global_attr("detector_unit", AttrSpec::Chars("A.U."));
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0]),
    );
    let doc = read(&b.build()).unwrap();
    assert_eq!(doc.signal_unit(), None);
    assert!(matches!(
        one_global("detector_unit", b"A.U."),
        CharValue::Lab(_)
    ));
}

fn read(data: &[u8]) -> Result<AndiDocument, Error> {
    document::parse(data)
}

const SIGNAL: [f32; 6] = [1.5, -2.0, 0.0, 1.0e-6, 3.25, 9.0e3];
const RETENTION: [f32; 2] = [61.5, 122.0];

const GLOBALS: [(&str, &[u8]); 6] = [
    ("dataset_completeness", b"C1+C2\0"),
    ("netcdf_revision", b"VERSION of Jan  2 2000 01:02:03 $\0"),
    ("injection_date_time_stamp", b"20000102030405-0130\0"),
    ("dataset_date_time_stamp", b"20000102030405Z"),
    ("sample_name", b"lab sample\0\0\0"),
    ("detector_unit", b"mAU\0"),
];

fn chars(text: &[u8]) -> AttrSpec<'_> {
    AttrSpec::Raw(NcType::Char, text)
}

fn lab(signal_vsize: u32) -> NetCdfBuilder<'static> {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    for (name, len) in [
        ("_8_byte_string", 8),
        ("point_number", 6),
        ("peak_number", 2),
    ] {
        b.dim(name, len);
    }
    for (name, text) in GLOBALS {
        b.global_attr(name, chars(text));
    }
    b.global_attr("sample_injection_volume", AttrSpec::Floats(&[2.5]));
    let signal_attrs = vec![
        ("uniform_sampling_flag", chars(b"Y\0")),
        ("scale_factor", AttrSpec::Doubles(&[0.5])),
    ];
    b.add_var(
        "ordinate_values",
        vec![1],
        signal_attrs,
        NcType::Float,
        f32_bytes(&SIGNAL),
    )
    .vsize = Some(signal_vsize);
    b.add_var(
        "peak_retention_time",
        vec![2],
        vec![],
        NcType::Float,
        f32_bytes(&RETENTION),
    )
    .gap = 12;
    let codes = b" V M\0\0\0\0SV \0\0\0\0\0".to_vec();
    b.add_var(
        "peak_start_detection_code",
        vec![2, 0],
        vec![],
        NcType::Char,
        codes,
    );
    let names = b"peak a\0\0\0\0\0\0\0\0\0\0".to_vec();
    b.add_var("peak_name", vec![2, 0], vec![], NcType::Char, names);
    b
}

fn sample() -> Vec<u8> {
    lab(24).reserve(20).build()
}

#[test]
fn andi_decodes_every_array_to_the_count_its_header_declares() {
    let data = sample();
    let doc = read(&data).unwrap();
    assert_eq!(doc.variables.len(), 3);
    let dim = |v: &document::Variable, i: usize| doc.dimensions[v.dims[i]].length.unwrap() as usize;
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
    let names = rows("peak_name");
    assert!(matches!(&names[0].value, CharValue::Lab(t) if t == "peak a"));
    assert_eq!(names[1].value, CharValue::Empty);
}

#[test]
fn andi_types_every_global_by_its_vocabulary_entry() {
    let doc = read(&sample()).unwrap();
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
    assert!(doc.globals.iter().all(|a| a.name != "dataset_completeness"));
    assert!(matches!(text("sample_name"), CharValue::Lab(t) if t == "lab sample"));
    assert_eq!(text("detector_unit").constant(), Some("mAU"));
    assert_eq!(
        value("sample_injection_volume"),
        Values::Numbers(Numbers::Floats(vec![2.5]))
    );
    for name in ["injection_date_time_stamp", "dataset_date_time_stamp"] {
        assert!(matches!(text(name), CharValue::Lab(_)), "{name}");
        let written = sample_global(name);
        assert_eq!(text(name).text().as_bytes(), written, "{name}");
    }
}

fn sample_global(name: &str) -> Vec<u8> {
    let (_, value) = GLOBALS.into_iter().find(|a| a.0 == name).unwrap();
    value.split(|&b| b == 0).next().unwrap().to_vec()
}

fn try_global(name: &'static str, value: &[u8]) -> Result<CharValue, String> {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.global_attr(name, chars(value));
    let data = b.build();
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
        ("detector_unit", "pA"),
        ("detector_unit", "mV"),
        ("retention_unit", "minutes"),
        ("retention_unit", "min"),
    ] {
        assert_eq!(
            one_global(name, value.as_bytes()).constant(),
            Some(value),
            "{name}"
        );
    }
    for unit in [&b"made-up unit"[..], b"mau", b"nA"] {
        assert!(matches!(
            one_global("detector_unit", unit),
            CharValue::Lab(_)
        ));
        let why = try_global("retention_unit", unit).unwrap_err();
        assert!(why.contains("unit outside its table"), "{why}");
    }
    assert_eq!(one_global("detector_unit", b"  "), CharValue::Blank);
    assert_eq!(one_global("detector_unit", b" "), CharValue::Blank);
    assert_eq!(CharValue::Blank.text(), " ");
}

#[test]
fn andi_parses_numbers_written_as_text_and_formats_them_back() {
    for value in ["1.00", "34.0"] {
        let v = one_global("sample_injection_volume", value.as_bytes());
        assert!(matches!(v, CharValue::Number(_)), "{value:?}");
        assert_eq!(v.text(), value);
    }
    for value in [&b"two grams"[..], b"-1", b"007"] {
        let v = one_global("sample_injection_volume", value);
        assert!(matches!(v, CharValue::Lab(_)), "{value:?}");
    }
}

#[test]
fn andi_drops_only_bounded_regions_and_names_those_that_may_hold_anything() {
    let data = sample();
    let doc = walk(&data);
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
fn andi_names_what_follows_the_last_variable_and_drops_a_gap_of_any_value() {
    let data = sample();
    let doc = walk(&data);
    let room = 128 - data.len() % 128;
    let tail_of = |tail: &[u8]| {
        let mut longer = data.clone();
        longer.extend_from_slice(tail);
        read(&longer).unwrap();
        let last = *walk(&longer).dropped.last().unwrap();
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
    read(&probed).unwrap();
    assert!(walk(&probed).dropped.contains(gap), "a gap of any value");

    let padding = doc
        .dropped
        .iter()
        .find(|d| d.kind == DropKind::Padding)
        .unwrap();
    let mut probed = data.clone();
    probed[padding.start] = b'Q';
    assert!(
        walk(&probed).dropped.contains(padding),
        "alignment padding of any value"
    );
    let read = read(&probed).unwrap();
    assert!(!format!("{:?}", read.globals).contains('Q'));
}

#[test]
fn andi_reads_record_variables_and_offsets_of_64_bits() {
    for numrecs in [3, u32::MAX] {
        let mut b = NetCdfBuilder::new(NetCdfVersion::Offset64).numrecs(numrecs);
        b.dim("peak_number", 0);
        let flags = vec![vec![0, 1], vec![0, 0], vec![0, 1]];
        b.add_record_var(
            "manually_reintegrated_peaks",
            vec![0],
            vec![],
            NcType::Short,
            flags,
        );
        let times = [1.0f32, 2.0, 3.0]
            .map(|v| v.to_be_bytes().to_vec())
            .to_vec();
        b.add_record_var("peak_retention_time", vec![0], vec![], NcType::Float, times);
        let data = b.build();
        let doc = read(&data).unwrap();
        assert_eq!(
            walk(&data).declared_numrecs,
            (numrecs != u32::MAX).then_some(3)
        );
        assert_eq!(doc.variables.len(), 1);
        assert_eq!(
            doc.variables[0].data,
            Data::Numbers(Numbers::Floats(vec![1.0, 2.0, 3.0]))
        );
        assert_eq!(doc.variables[0].shape, [3]);
    }
}

#[test]
fn andi_skips_an_unlisted_attribute_or_variable() {
    let mut b = lab(24);
    b.global_attr("lab_note", chars(b"secret\0"));
    let note = vec![("lab_attr", chars(b"x"))];
    b.add_var(
        "lab_text_variable",
        vec![0],
        note,
        NcType::Char,
        b"labvalue".to_vec(),
    );
    let data = b.build();
    let doc = read(&data).unwrap();
    assert!(doc.globals.iter().all(|a| a.name != "lab_note"));
    assert_eq!(doc.variables.len(), 3);

    let mut numeric = lab(24);
    numeric.add_var("lab_channel", vec![1], vec![], NcType::Float, vec![0; 24]);
    let data = numeric.build();
    let doc = read(&data).unwrap();
    assert!(doc.variables.iter().all(|v| v.name != "lab_channel"));
}

#[test]
fn andi_refuses_a_type_or_layout_it_cannot_place() {
    let mut wrong_type = lab(24);
    wrong_type.global_attr("operator_name", AttrSpec::Floats(&[1.0]));
    let why = read(&wrong_type.build()).unwrap_err();
    assert!(
        why.to_string()
            .contains("not the type its ANDI entry gives"),
        "{why}"
    );

    let why = read(&lab(28).build()).unwrap_err();
    assert!(why.to_string().contains("declares vsize"), "{why}");

    let mut extra_dimension = lab(24);
    extra_dimension.dim("lab_dimension", 1);
    read(&extra_dimension.build()).unwrap();

    let mut data = sample();
    let first = read(&data).unwrap().variables[0].begin;
    let first = u32::try_from(first).unwrap().to_be_bytes();
    let at = data.windows(4).position(|w| w == first).unwrap();
    data[at..at + 4].copy_from_slice(&8u32.to_be_bytes());
    let why = read(&data).unwrap_err();
    assert!(why.to_string().contains("inside the header"), "{why}");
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
    let why = document::parse(&data).unwrap_err();
    assert!(why.to_string().contains("past the file"), "{why}");
}
