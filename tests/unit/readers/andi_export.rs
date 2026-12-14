#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use crate::tests::common::stored;
use sequency_instruments::document::{Domain, Unit};
use sequency_instruments::export::andi::{
    self, Channel, Decimal, Detector, StoredUnit, Times, Withheld,
};
use sequency_instruments::export::id::{ExportId, NameKind, NamePart};
use sequency_instruments::export::{self, NotWritten, Stamp, Stored};

fn stamp() -> Stamp {
    Stamp::new(
        ExportId::release_name(NameKind::Product, 0xA2D1, &[NamePart::Serial(1)]),
        "Sequency Labs",
        "Sequency Labs",
    )
    .unwrap()
}

fn uniform(unit: Unit, delay: f64, interval: f64, run_length: f64) -> Times {
    Times {
        unit: StoredUnit::Named(unit),
        delay: Some(delay),
        interval: Some(interval),
        run_length: Some(run_length),
        listed: None,
    }
}

fn listed(unit: Unit, t: Vec<f64>, interval: f64, run_length: f64) -> Times {
    Times {
        unit: StoredUnit::Named(unit),
        delay: t.first().copied(),
        interval: Some(interval),
        run_length: Some(run_length),
        listed: Some(t),
    }
}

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

pub(crate) fn cases() -> Vec<(String, Channel)> {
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
                unit: Some(Unit::MilliAbsorbance),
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
                unit: Some(Unit::MilliAbsorbance),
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
            Unit::MilliAbsorbance => "mAU",
            Unit::Volt => "Volts",
            Unit::Microvolt => "uV",
            Unit::Millivolt => "mV",
            Unit::Microsiemens => "uS",
            Unit::Picoampere => "pA",
            _ => panic!("no golden has this unit"),
        }),
        "experiment_title": stamp().id.as_str(),
        "sample_injection_volume": c.injection_volume.map(Decimal::text),
    })
}

pub(crate) fn golden_cases() -> Vec<(String, Vec<u8>, serde_json::Value)> {
    cases()
        .into_iter()
        .map(|(name, channel)| {
            let want = expected(&channel);
            let [file] = export::write(&stored(Stored::Channel(channel)), &stamp())
                .unwrap()
                .try_into()
                .unwrap();
            assert_eq!(file.name, format!("{}.cdf", stamp().id.as_str()));
            (name, file.bytes, want)
        })
        .collect()
}

#[test]
fn the_reader_and_the_writer_give_back_every_golden() {
    let dir = Path::new("tests/andi");
    for (name, _) in cases() {
        let bytes = std::fs::read(dir.join(&name)).unwrap();
        let read = sequency_instruments::read(Some(&name), &bytes).unwrap();
        let [file] = export::write(&read, &stamp()).unwrap().try_into().unwrap();
        assert!(file.bytes == bytes, "{name}");
    }
}

#[test]
fn a_channel_with_one_point_that_is_not_a_float_is_withheld() {
    let mut channel = cases().remove(1).1;
    channel.values[3] = 0.1;
    assert_eq!(
        export::write(&stored(Stored::Channel(channel)), &stamp()),
        Err(NotWritten::Channel(Withheld::NotF32Exact))
    );
}
