//! Each ANDI number has the netCDF type and shape its source writes, the listed times are the signal's, and a time
//! unit no name the vocabulary holds can carry is refused rather than dropped. Fixtures are synthetic: no lab values.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/netcdf_builder.rs"]
mod netcdf_builder;

use netcdf_builder::{AttrSpec, NetCdfBuilder, f32_bytes, f64_bytes};
use sequency_instruments::andi::document::{self, Scope};
use sequency_instruments::andi::{NcType, NetCdfVersion};
use sequency_instruments::document::{Document, FileFree, Measurement};

fn why(data: &[u8]) -> String {
    document::read_document(data).unwrap_err().to_string()
}

/// Bytes that would read as text if the reader took them as numbers.
const TEXT: &[i8] = &[0x4d, 0x61, 0x64, 0x65, 0x2d, 0x75, 0x70];

/// A byte array, a byte global and a byte fill cannot carry text into the document: no source writes `BYTE` for an
/// ANDI number. A double signal and a short peak area are refused the same way, since the template declares both
/// `float`.
#[test]
fn refuses_a_number_of_a_type_its_source_does_not_write() {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let peaks = b.dim("peak_number", 7);
    let bytes: Vec<u8> = TEXT.iter().map(|&b| b as u8).collect();
    b.add_var("peak_area", vec![peaks], vec![], NcType::Byte, bytes);
    assert!(why(&b.build()).contains("variable peak_area holds Byte"));

    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.global_attr("sample_amount", AttrSpec::Bytes(TEXT));
    assert!(why(&b.build()).contains("sample_amount holds Byte"));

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

/// A signal of two dimensions, a scalar peak array, an array where the template writes a scalar, and a global of two
/// numbers where it writes one are refused.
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

    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.global_attr("sample_amount", AttrSpec::Floats(&[1.0, 2.0]));
    assert!(why(&b.build()).contains("sample_amount is not one number"));
}

/// Each listed time is a point's time, so `raw_data_retention` on another dimension than the signal's is refused.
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

/// `Units` on a time, a global `Retention_Unit`, a `retention_unit` on a variable and a global `units` would each be
/// dropped as unlisted and the times read in seconds, so each fails the read.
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

/// No source defines the plural `retention_units`, but `EXAMPLE.CDF` and `PCB.CDF` write it holding the default,
/// `time in seconds`, which reads the same as dropping it. In any case, any other value fails the read rather than
/// letting the times read in seconds.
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
            let doc = document::read_document(&build(name, value)).unwrap();
            assert_eq!(
                doc.document.minutes("peak_retention_time"),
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

/// netCDF-C reads the first of two attributes of one name and another reader may read the last, so `units` written as
/// `Minutes` then `seconds` would read 60 times off in one of them. A name padded with a NUL or trailing whitespace is
/// not the name it pads, so dropping it would read minutes as seconds. Each fails the read.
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

/// The signal's unit comes from `SIGNAL_UNITS` alone, so a time unit on `ordinate_values` names no unit. Only a time
/// variable reads in minutes.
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
    let doc = document::read_document(&b.build()).unwrap().document;
    let measurements = doc.measurements();
    let [Measurement::Channel(c)] = measurements.as_slice() else {
        panic!("not one channel");
    };
    assert_eq!(c.unit, None);
    assert_eq!(doc.minutes("ordinate_values"), None);
}

/// The document holds each name by its place in the vocabulary, and is `FileFree`.
#[test]
fn holds_each_name_by_its_place_in_the_vocabulary() {
    fn file_free<T: FileFree>(_: &T) {}
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.global_attr("sample_name", AttrSpec::Chars("made-up"));
    let doc = document::read_document(&b.build()).unwrap().document;
    file_free(&doc);
    let name = doc.globals[0].name;
    assert_eq!(name.scope(), Scope::Global);
    assert_eq!(name, "sample_name");
}
