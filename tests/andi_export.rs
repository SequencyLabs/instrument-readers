//! ANDI chromatography export goldens: what the writer writes for synthetic detector channels, for
//! `tests/python/test_andi_reader.py`, which reads them with scipy's netCDF reader. This test also reads each golden
//! back through this crate's own ANDI reader, [`sequency_instruments::andi`], bit for bit.
//!
//! Every value here is synthetic, and every value and time is exactly a `float`, the only type the writer writes. The
//! goldens hold `-0.0`, subnormals and extremes, evenly spaced and listed times in minutes and seconds, each written in
//! its stored unit, an interval of 0.25 s held as a float in minutes, a channel with and without an injection time,
//! and missing points, NaN, which the writer writes as netCDF's default fill.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use sequency_instruments::andi::decimal::Decimal;
use sequency_instruments::andi::document::read_document;
use sequency_instruments::document::{Document, Domain, Measurement, Points, Unit};
use sequency_instruments::export::andi::{self, Channel, Detector, StoredUnit, Times, Withheld};
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::jcamp_spectrum::{Ordinate, Spectrum1D, Technique};

fn id() -> ExportId {
    ExportId::release_name(NameKind::Product, 0xA2D1, &[NamePart::Serial(1)])
}

/// Evenly spaced times in `unit`, each scalar as stored.
fn uniform(unit: Unit, delay: f64, interval: f64, run_length: f64) -> Times {
    Times {
        unit: StoredUnit::Named(unit),
        delay: Some(delay),
        interval: Some(interval),
        run_length: Some(run_length),
        listed: None,
    }
}

/// Listed times in `unit`, the delay the first, with the interval and run length as stored.
fn listed(unit: Unit, t: Vec<f64>, interval: f64, run_length: f64) -> Times {
    Times {
        unit: StoredUnit::Named(unit),
        delay: t.first().copied(),
        interval: Some(interval),
        run_length: Some(run_length),
        listed: Some(t),
    }
}

/// The injection volume `text` writes, a decimal the template's amounts admit.
fn volume(text: &[u8]) -> Option<Decimal> {
    Some(
        Decimal::parse(
            text,
            Domain::Decimal {
                min: 0.0,
                max: 1e15,
            },
        )
        .unwrap(),
    )
}

fn wide(v: &[f32]) -> Vec<f64> {
    v.iter().map(|&p| f64::from(p)).collect()
}

/// The goldens: each file's name and the channel it is written from.
fn cases() -> Vec<(String, Channel)> {
    let mut uv = vec![
        1.0e-7_f32,
        0.1,
        -0.0,
        0.5,
        1.0e-38,
        1.0e-45,
        f32::from_bits(0x7cee_5575),
        -12.75,
    ];
    uv.extend((0..24).map(|i| 0.25 + i as f32 / 7.0));
    vec![
        (
            "uv-absorbance.cdf".to_owned(),
            Channel {
                detector: Some(Detector::Absorbance {
                    wavelength_nm: None,
                }),
                unit: Some(Unit::MilliAbsorbanceUnit),
                times: uniform(Unit::Minute, 0.0, 0.25, 8.0),
                values: wide(&uv),
                injection_volume: volume(b"2.0"),
            },
        ),
        (
            "volts-uniform-seconds.cdf".to_owned(),
            Channel {
                detector: None,
                unit: Some(Unit::Volt),
                times: uniform(Unit::Second, 6.0, 3.0, 27.0),
                values: wide(&[
                    412.5,
                    1.0 / 3.0,
                    -0.0,
                    f32::from_bits(1),
                    2.0e-38,
                    1.0e22,
                    413.062_5,
                    400.0,
                ]),
                injection_volume: None,
            },
        ),
        (
            "listed-seconds.cdf".to_owned(),
            Channel {
                detector: Some(Detector::Absorbance {
                    wavelength_nm: None,
                }),
                unit: Some(Unit::Microvolt),
                times: listed(
                    Unit::Second,
                    vec![0.0, 1.0, 2.125, 3.0, 4.0625],
                    1.015_625,
                    4.5,
                ),
                values: wide(&[10.0, 12.5, 1.0e-7, 9.75, 0.0]),
                injection_volume: volume(b"10"),
            },
        ),
        (
            "missing-points.cdf".to_owned(),
            Channel {
                detector: None,
                unit: Some(Unit::Millivolt),
                times: uniform(Unit::Second, 0.0, 0.5, 3.5),
                values: vec![
                    1.5,
                    f64::NAN,
                    2.25,
                    -f64::NAN,
                    f64::from_bits(0x7ff8_0000_0000_0001),
                    0.0,
                    -0.0,
                    0.0,
                ],
                injection_volume: None,
            },
        ),
        (
            "conductivity-missing.cdf".to_owned(),
            Channel {
                detector: None,
                unit: Some(Unit::Microsiemens),
                times: listed(Unit::Minute, vec![0.0, 0.25, 0.5, 1.0], 0.0, 1.0),
                values: vec![f64::NAN, 0.125, f64::from(1.0_f32 / 3.0), f64::NAN],
                injection_volume: None,
            },
        ),
        (
            "unknown-detector-no-unit.cdf".to_owned(),
            Channel {
                detector: None,
                unit: None,
                times: Times {
                    unit: StoredUnit::Unnamed,
                    ..uniform(Unit::Minute, 0.125, f64::from(0.25_f32 / 60.0), 1.125)
                },
                values: wide(&[0.0, -0.0, 3.5, -2.0, 0.75]),
                injection_volume: None,
            },
        ),
        (
            "listed-from-half-minute.cdf".to_owned(),
            Channel {
                detector: None,
                unit: Some(Unit::Picoampere),
                times: listed(Unit::Minute, vec![0.5, 0.75, 1.0, 1.5], 0.25, 2.0),
                values: wide(&[40.0, 40.1, 39.9, 40.000_004]),
                injection_volume: None,
            },
        ),
        (
            "uniform-no-run-length.cdf".to_owned(),
            Channel {
                detector: Some(Detector::Absorbance {
                    wavelength_nm: None,
                }),
                unit: Some(Unit::MilliAbsorbanceUnit),
                times: Times {
                    run_length: None,
                    ..uniform(Unit::Minute, 0.0, 0.0078125, 0.0)
                },
                values: wide(&[0.5, 1.25, 3.0, 1.75, 0.5]),
                injection_volume: None,
            },
        ),
        (
            "listed-only.cdf".to_owned(),
            Channel {
                detector: None,
                unit: Some(Unit::Millivolt),
                times: Times {
                    unit: StoredUnit::Named(Unit::Second),
                    delay: None,
                    interval: None,
                    run_length: None,
                    listed: Some(vec![0.0, 0.5, 1.5, 1.5, 4.0]),
                },
                values: wide(&[2.0, 2.5, 7.0, 6.5, 2.25]),
                injection_volume: None,
            },
        ),
    ]
}

/// `v` as the `float` the writer writes for it: the fill for NaN.
#[allow(clippy::cast_possible_truncation)]
fn f32_bits(v: f64) -> u32 {
    if v.is_nan() {
        andi::FILL_F32.to_bits()
    } else {
        let f = v as f32;
        assert_eq!(f64::from(f).to_bits(), v.to_bits(), "{v} is not a float");
        f.to_bits()
    }
}

fn expected(c: &Channel) -> serde_json::Value {
    let n = c.values.len();
    let s = f32_bits;
    let unit = match c.times.unit {
        StoredUnit::Named(Unit::Minute) => Some("Minutes"),
        StoredUnit::Named(Unit::Second) => Some("time in seconds"),
        StoredUnit::Unnamed => None,
        u => panic!("no golden is in {u:?}"),
    };
    let scalar =
        |v: Option<f64>| v.map(|v| serde_json::json!({"source_bits": v.to_bits(), "bits": s(v)}));
    let times = serde_json::json!({
        "retention_unit": unit,
        "actual_delay_time": scalar(c.times.delay),
        "actual_sampling_interval": scalar(c.times.interval),
        "actual_run_time_length": scalar(c.times.run_length),
        "raw_data_retention": c.times.listed.as_ref().map(|t| serde_json::json!({
            "source_bits": t.iter().map(|v| v.to_bits()).collect::<Vec<u64>>(),
            "bits": t.iter().map(|&v| s(v)).collect::<Vec<u32>>(),
        })),
    });
    serde_json::json!({
        "npoints": n,
        "values": {
            "f32_bits": c.values.iter().map(|&p| f32_bits(p)).collect::<Vec<u32>>(),
            "missing": c.values.iter().map(|p| p.is_nan()).collect::<Vec<bool>>(),
        },
        "times": times,
        "detector_name": c.detector.map(|d| match d {
            Detector::Absorbance { wavelength_nm: None } => "UV-VIS",
            _ => panic!("no golden has this detector"),
        }),
        "detector_unit": c.unit.map_or("", |u| match u {
            Unit::MilliAbsorbanceUnit => "mAU",
            Unit::Volt => "Volts",
            Unit::Microvolt => "uV",
            Unit::Millivolt => "mV",
            Unit::Microsiemens => "uS",
            Unit::Picoampere => "pA",
            _ => panic!("no golden has this unit"),
        }),
        "experiment_title": id().as_str(),
        "sample_injection_volume": c.injection_volume.map(Decimal::text),
    })
}

/// `tests/andi` holds what the writer writes now, and what a reader should find in it. This writes them, then fails
/// when that changed them: check the change and commit it.
#[test]
fn andi_goldens_are_current() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/andi");
    std::fs::create_dir_all(&dir).unwrap();
    let mut want = serde_json::Map::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, channel) in cases() {
        want.insert(name.clone(), expected(&channel));
        files.push((name, andi::write(&channel, &id()).unwrap()));
    }
    let json = serde_json::to_string_pretty(&want).unwrap() + "\n";
    files.push(("expected.json".to_owned(), json.into_bytes()));
    let mut stale = Vec::new();
    for (name, bytes) in files {
        let path = dir.join(&name);
        if std::fs::read(&path).ok().as_deref() != Some(bytes.as_slice()) {
            std::fs::write(&path, bytes).unwrap();
            stale.push(name);
        }
    }
    assert!(
        stale.is_empty(),
        "{stale:?} in tests/andi were stale, so this test rewrote them: check the change and commit it"
    );
}

/// The crate's own ANDI reader reads every golden back to the channel it was written from, bit for bit: its detector,
/// unit and points, and its times in the unit the file stores them in, each as stored.
#[test]
fn the_crate_reader_reads_every_golden_back() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/andi");
    for (name, channel) in cases() {
        let bytes = std::fs::read(dir.join(&name)).unwrap();
        let doc = read_document(&bytes)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .document;
        let measurements = doc.measurements();
        let [Measurement::Channel(got)] = measurements.as_slice() else {
            panic!("{name}: not one channel");
        };
        let want = channel.clone();
        assert_eq!(
            (got.detector, got.unit, &got.times, got.injection_volume),
            (want.detector, want.unit, &want.times, want.injection_volume),
            "{name}"
        );
        let bits = |v: &[f64]| -> Vec<Option<u64>> {
            v.iter()
                .map(|p| (!p.is_nan()).then(|| p.to_bits()))
                .collect()
        };
        assert_eq!(bits(&got.values), bits(&want.values), "{name}");
    }
}

/// A point that is not exactly a `float` withholds the channel, which the run reports by name; the writer does not
/// round it.
#[test]
fn a_channel_with_one_point_that_is_not_a_float_is_withheld() {
    use sequency_instruments::export::{NotWritten, write_all};
    let mut channel = cases().remove(1).1;
    channel.values[3] = 0.1;
    let written = write_all(&[Measurement::Channel(channel)], &id());
    assert!(written.files.is_empty());
    assert_eq!(
        written.refused[0].reason,
        NotWritten::Channel(Withheld::NotF32Exact)
    );
}

/// A channel holding what the template has no slot for, a wavelength, or a detector or a unit no closed table spells,
/// is withheld whole.
#[test]
fn a_channel_the_template_has_no_slot_for_is_withheld() {
    let base = cases().remove(0).1;
    let mut cases = Vec::new();
    let mut c = base.clone();
    c.detector = Some(Detector::Absorbance {
        wavelength_nm: Some(254.0),
    });
    cases.push(c);
    let mut c = base.clone();
    c.detector = Some(Detector::Pressure);
    cases.push(c);
    let mut c = base;
    c.unit = Some(Unit::Bar);
    cases.push(c);
    for c in cases {
        assert_eq!(
            andi::write(&c, &id()),
            Err(Withheld::NoTemplateSlot),
            "{c:?}"
        );
    }
}

/// Two channels of one run, written together, get distinct file names, each the run's ID with its channel number, and
/// each file's `experiment_title` is its own name's ID.
#[test]
fn two_channels_of_one_run_get_distinct_names() {
    let measurements: Vec<Measurement> = cases()
        .into_iter()
        .take(2)
        .map(|(_, c)| Measurement::Channel(c))
        .collect();
    let written = sequency_instruments::export::write_all(&measurements, &id());
    assert!(written.refused.is_empty());
    let files = written.files;
    let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
    let run = id();
    assert_eq!(
        names,
        [
            format!("{}-C1.cdf", run.as_str()),
            format!("{}-C2.cdf", run.as_str())
        ]
    );
    for f in &files {
        let decoded = read_document(&f.bytes).unwrap();
        let title = match decoded.document.global("experiment_title") {
            Some(sequency_instruments::andi::document::Values::Chars(c)) => {
                c.value.text(&decoded.review)
            }
            _ => panic!("no experiment_title"),
        };
        assert_eq!(format!("{title}.cdf"), f.name);
    }
}

/// A run with one channel the writer refuses still writes its other channels, and returns the refusal with the
/// channel's index and ID for the caller to report.
#[test]
fn a_refused_channel_does_not_drop_the_others() {
    use sequency_instruments::export::{NotWritten, Refused, write_all};
    let mut channels: Vec<Channel> = cases().into_iter().take(3).map(|(_, c)| c).collect();
    channels[1].values = vec![1.0, f64::INFINITY];
    channels[1].times = uniform(Unit::Second, 0.0, 1.0, 1.0);
    let measurements: Vec<Measurement> = channels.into_iter().map(Measurement::Channel).collect();
    let written = write_all(&measurements, &id());
    let run = id();
    let names: Vec<&str> = written.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            format!("{}-C1.cdf", run.as_str()),
            format!("{}-C3.cdf", run.as_str())
        ]
    );
    assert_eq!(
        written.refused,
        [Refused {
            index: 1,
            id: run.with_part(NamePart::Channel(2)),
            reason: NotWritten::Channel(andi::Withheld::NotFinite),
        }]
    );
}

/// Two measurements of one run whose files would share a name, such as two spectra, which are both named
/// `spectrum.jdx`: the second is refused as `NameTaken`, and the first and the run's channel are still written.
#[test]
fn a_second_file_of_one_name_is_refused() {
    use sequency_instruments::export::{NotWritten, Refused, write_all};
    let spectrum = || {
        Measurement::Spectrum(Spectrum1D {
            technique: Technique::UvVis,
            ordinate: Ordinate::Absorbance,
            first_x: 200.0,
            last_x: 400.0,
            y: Points::F32(vec![0.5, 0.25, 0.125]),
            acquired_unix: None,
        })
    };
    let channel = Measurement::Channel(cases().remove(0).1);
    let written = write_all(&[spectrum(), channel, spectrum()], &id());
    let names: Vec<&str> = written.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names.len(), 2);
    assert_eq!(names[1], format!("{}-C1.cdf", id().as_str()));
    assert_eq!(
        written.refused,
        [Refused {
            index: 2,
            id: id(),
            reason: NotWritten::NameTaken,
        }]
    );
}
