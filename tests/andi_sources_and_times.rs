//! The ANDI vocabulary cites only files a named vendor wrote, and every time reads in the unit the file gives it: the
//! variable's `units`, else the global `retention_unit`, else seconds. Fixtures are synthetic: no lab values.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/netcdf_builder.rs"]
mod netcdf_builder;

use netcdf_builder::{AttrSpec, NetCdfBuilder, f32_bytes};
use sequency_instruments::andi::document::{self, AndiDocument, VENDOR_FILES};
use sequency_instruments::andi::{NcType, NetCdfVersion, parse_cdf};
use sequency_instruments::document::{Document, Measurement, Source, Unit};
use sequency_instruments::export::andi::{StoredUnit, Times};

/// Every entry that cites an AIA test file cites one a named vendor wrote, and none cites another lab's file.
#[test]
fn cites_only_test_files_a_named_vendor_wrote() {
    let sources = document::vocabulary()
        .into_iter()
        .map(|(_, _, s)| s)
        .chain(document::constants().into_iter().map(|(_, _, s)| s));
    for source in sources {
        match source {
            Source::VendorExample(f) => {
                let file = f.strip_prefix(document::AIA_TEST_FILE).unwrap();
                assert!(VENDOR_FILES.contains(&file), "{file}");
            }
            Source::Published(f) => panic!("{f} is another lab's file"),
            _ => {}
        }
    }
}

/// A run laid out as the Shimadzu test file `CLASSVP.CDF`: times in the global `retention_unit`, a 6-minute run
/// sampled every 0.25 seconds, and one peak.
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

fn read(data: &[u8]) -> AndiDocument {
    document::read_document(data).unwrap().document
}

#[test]
fn reads_each_time_in_the_retention_unit() {
    let data = class_vp("Minutes", 0.25 / 60.0, 1.5);
    let dataset = parse_cdf(&data).unwrap();
    assert_eq!(dataset.run_time_length_s, Some(360.0));
    assert_eq!(dataset.peaks[0].rt_min, Some(1.5));
    let interval = f64::from(0.25f32 / 60.0);
    assert_eq!(dataset.sampling_interval_s, Some(interval * 60.0));
    let doc = read(&data);
    let measurements = doc.measurements();
    let [Measurement::Channel(c)] = measurements.as_slice() else {
        panic!("not one channel");
    };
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

/// A time variable's own `units` overrides the global `retention_unit`.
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
    let doc = read(&b.build());
    assert_eq!(doc.minutes("peak_retention_time"), Some(vec![Some(1.5)]));
}

/// A time unit scales the numbers, so one outside its table fails the read, as does a signal unit on a time. A signal
/// unit only labels the values, so one outside its table is the lab's text and names no unit.
#[test]
fn refuses_a_time_unit_outside_its_table_and_keeps_another_unit_as_text() {
    for unit in ["Time - Minutes", "Time in Seconds", "SECONDS"] {
        let why = document::read_document(&class_vp(unit, 0.25, 90.0))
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
        let why = document::read_document(&b.build()).unwrap_err().to_string();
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
    let doc = read(&b.build());
    assert_eq!(doc.signal_unit(), None);
    assert_eq!(doc.text_slots().len(), 1);
}
