use super::*;
use crate::export::id::{NameKind, NamePart};

fn stamp() -> Stamp {
    Stamp::new(
        ExportId::release_name(NameKind::Product, 7, &[NamePart::Serial(2)]),
        "Sequency Labs",
        "Sequency Labs",
    )
    .unwrap()
}

fn uniform(delay: f64, interval: f64, run_length: f64) -> Times {
    Times {
        unit: StoredUnit::Named(Unit::Minute),
        delay: Some(delay),
        interval: Some(interval),
        run_length: Some(run_length),
        listed: None,
    }
}

fn listed(t: Vec<f64>) -> Times {
    Times {
        unit: StoredUnit::Named(Unit::Second),
        delay: t.first().copied(),
        interval: Some(0.0),
        run_length: t.last().copied(),
        listed: Some(t),
    }
}

fn uv(values: Vec<f64>) -> Channel {
    Channel {
        detector: Some(Detector::Absorbance {
            wavelength_nm: None,
        }),
        unit: Some(Unit::MilliAbsorbance),
        times: uniform(0.25, 0.125, 1.0),
        values,
        injection_volume: None,
    }
}

fn walk(bytes: &[u8]) -> Walk<'_> {
    Walk::new(bytes).unwrap()
}

fn raw(bytes: &[u8], name: &str) -> Vec<u8> {
    let w = walk(bytes);
    let v = w.vars.iter().find(|v| v.name == name.as_bytes()).unwrap();
    let begin = v.begin as usize;
    bytes[begin..begin + v.vsize as usize].to_vec()
}

fn be(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

#[test]
fn refuses_what_it_cannot_write() {
    assert_eq!(write(&uv(Vec::new()), &stamp()), Err(Withheld::NoPoints));
    assert_eq!(
        write(&uv(vec![1.0, f64::INFINITY]), &stamp()),
        Err(Withheld::NotFinite)
    );
    assert_eq!(
        write(&uv(vec![f64::NEG_INFINITY]), &stamp()),
        Err(Withheld::NotFinite)
    );
    let limit_f32 = f32::from_bits(0x7cee_5576);
    assert_eq!(f64::from(limit_f32), 9.900_000_048_566_208e36);
    let below_f32 = f32::from_bits(limit_f32.to_bits() - 1);
    for at_limit in [
        vec![1.0, f64::from(limit_f32)],
        vec![-f64::from(limit_f32)],
        vec![f64::from(FILL_F32)],
        vec![-f64::from(FILL_F32), 1.0],
        vec![f64::from(f32::MAX)],
        vec![FILL_LIMIT],
        vec![-FILL_LIMIT],
        vec![1e300],
    ] {
        assert_eq!(write(&uv(at_limit), &stamp()), Err(Withheld::PointAtFill));
    }
    assert!(
        write(
            &uv(vec![f64::from(below_f32), -f64::from(below_f32)]),
            &stamp()
        )
        .is_ok()
    );
    assert!(f64::from(below_f32) < FILL_LIMIT && FILL_LIMIT < f64::from(FILL_F32) * (1.0 - 1e-5));
    let mut mismatch = uv(vec![1.0, 2.0]);
    mismatch.times = listed(vec![0.0]);
    assert_eq!(
        write(&mismatch, &stamp()),
        Err(Withheld::TimesMismatch {
            times: 1,
            points: 2
        })
    );
    for times in [
        listed(vec![0.0, 2.0, 1.0]),
        uniform(0.0, 0.0, 0.0),
        uniform(1.0, -0.5, 0.0),
    ] {
        let mut c = uv(vec![1.0, 2.0, 3.0]);
        c.times = times;
        assert_eq!(write(&c, &stamp()), Err(Withheld::TimesNotIncreasing));
    }
    for (times, n) in [
        (listed(vec![0.0, 1.0, 1.0, 2.0]), 4),
        (listed(vec![1.0, 1.0, 1.0]), 3),
        (uniform(1.0, 0.0, 1.0), 1),
        (uniform(1.0, -1.0, 1.0), 1),
    ] {
        let mut c = uv(vec![1.0; n]);
        c.times = times;
        assert!(write(&c, &stamp()).is_ok());
    }
    let mut nan_time = uv(vec![1.0, 2.0]);
    nan_time.times = uniform(f64::NAN, 1.0, 2.0);
    assert_eq!(write(&nan_time, &stamp()), Err(Withheld::NotFinite));
}

#[test]
fn a_value_that_is_not_exactly_a_float_withholds_the_channel() {
    assert_eq!(
        write(&uv(vec![1.0, 0.1, 2.0]), &stamp()),
        Err(Withheld::NotF32Exact)
    );
    assert!(write(&uv(vec![1.0, f64::from(0.1_f32), 2.0]), &stamp()).is_ok());
    let not_exact = [
        uniform(0.0, 1.0 / 300.0, 1.0),
        uniform(0.1, 1.0, 2.0),
        uniform(0.0, 1.0, 16_777_217.0),
        listed(vec![0.0, 1.0 / 3.0, 2.0]),
        listed(vec![0.0, 0.1, 0.2]),
    ];
    for times in not_exact {
        let mut c = uv(vec![1.0, 2.0]);
        if let Some(t) = &times.listed {
            c.values = vec![1.0; t.len()];
        }
        c.times = times;
        assert_eq!(write(&c, &stamp()), Err(Withheld::NotF32Exact), "{c:?}");
    }
}

#[test]
fn a_value_the_template_has_no_slot_for_withholds_the_channel() {
    let mut cases = Vec::new();
    let mut c = uv(vec![1.0]);
    c.detector = Some(Detector::Absorbance {
        wavelength_nm: Some(254.0),
    });
    cases.push(c);
    let mut c = uv(vec![1.0]);
    c.unit = Some(Unit::Minute);
    cases.push(c);
    for unit in [
        StoredUnit::Disagreeing,
        StoredUnit::Scaled,
        StoredUnit::Named(Unit::Volt),
    ] {
        let mut c = uv(vec![1.0]);
        c.times.unit = unit;
        cases.push(c);
    }
    for c in cases {
        assert_eq!(write(&c, &stamp()), Err(Withheld::NoTemplateSlot), "{c:?}");
    }
}

#[test]
fn a_single_point_is_written() {
    let bytes = write(&uv(vec![7.0]), &stamp()).unwrap();
    assert_eq!(raw(&bytes, "actual_run_time_length"), be(&[1.0]));
    assert_eq!(raw(&bytes, "actual_delay_time"), be(&[0.25]));
    let mut listed = uv(vec![7.0]);
    listed.times = self::listed(vec![2.5]);
    let bytes = write(&listed, &stamp()).unwrap();
    assert_eq!(raw(&bytes, "actual_run_time_length"), be(&[2.5]));
    assert_eq!(raw(&bytes, "actual_sampling_interval"), be(&[0.0]));
}

fn swap(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let at = bytes.windows(from.len()).position(|w| w == from).unwrap();
    let mut out = bytes.to_vec();
    out[at..at + to.len()].copy_from_slice(to);
    out
}

fn gap(bytes: &[u8], fill: u8) -> Vec<u8> {
    let w = walk(bytes);
    let header = w.header_end;
    let mut out = bytes[..header].to_vec();
    for v in &w.vars {
        let at = (v.begin as u32).to_be_bytes();
        let pos = out.windows(4).rposition(|x| x == at).unwrap();
        out[pos..pos + 4].copy_from_slice(&(v.begin as u32 + 4).to_be_bytes());
    }
    out.extend([fill; 4]);
    out.extend_from_slice(&bytes[header..]);
    if fill == 0 {
        assert!(Walk::new(&out).is_ok());
    }
    out
}

#[test]
fn the_self_check_refuses_a_foreign_name_text_or_byte() {
    let good = write(&uv(vec![1.0, 2.0, 3.0]), &stamp()).unwrap();
    self_check(&good, &stamp()).unwrap();
    let other = Stamp {
        id: ExportId::release_name(NameKind::Product, 8, &[NamePart::Serial(2)]),
        ..stamp()
    };
    assert!(self_check(&good, &other).is_err());
    let detector = spelling(
        DETECTORS,
        Meaning::Detector(Detector::Absorbance {
            wavelength_nm: None,
        }),
    )
    .unwrap()
    .as_bytes();
    let unit = spelling(SIGNAL_UNITS, Meaning::Unit(Unit::MilliAbsorbance))
        .unwrap()
        .as_bytes();
    for bad in [
        swap(&good, b"Sequency Labs", b"Zhang Wei 123"),
        swap(&good, b"dataset_owner", b"operator_name"),
        swap(&good, detector, &vec![b'Z'; detector.len()]),
        swap(&good, unit, &vec![b'Z'; unit.len()]),
        swap(&good, b"actual_delay_time", b"sample_name_xxxxx"),
        swap(&good, b"Minutes", b"Minutez"),
        [good.as_slice(), &[0, 0, 0, 0]].concat(),
        gap(&good, b'x'),
        gap(&good, 0),
    ] {
        assert!(self_check(&bad, &stamp()).is_err());
    }
}

#[test]
fn the_self_check_refuses_text_the_walk_skips() {
    let good = write(&uv(vec![1.0, 2.0, 3.0]), &stamp()).unwrap();
    let mut numrecs = good.clone();
    numrecs[4..8].copy_from_slice(b"ZW12");
    assert!(self_check(&numrecs, &stamp()).is_err());
    let name_pad = swap(&good, b"_2_byte_string\0\0", b"_2_byte_stringZW");
    let value_pad = swap(&good, b"\0\0\0\x02C1\0\0", b"\0\0\0\x02C1\xE5\xBC");
    for bad in [name_pad, value_pad] {
        assert_ne!(bad, good);
        assert!(Walk::new(&bad).is_ok());
        assert_eq!(
            self_check(&bad, &stamp()),
            Err(Withheld::SelfCheck(
                "the header is not the one its walked values encode to"
            ))
        );
    }
}

#[test]
fn the_self_check_accepts_only_the_spellings_the_writer_gives() {
    assert!(writes(DETECTORS, b"UV-VIS"));
    assert!(!writes(DETECTORS, b"9065 UV-DAD"));
    assert!(!writes(DETECTORS, b"UV-VIS "));
    assert!(writes(TIME_UNITS, b"time in seconds") && writes(TIME_UNITS, b"Minutes"));
    assert!(!writes(TIME_UNITS, b"seconds") && !writes(TIME_UNITS, b"min"));
    for &(_, meaning) in SIGNAL_UNITS {
        let s = spelling(SIGNAL_UNITS, meaning).unwrap();
        assert!(writes(SIGNAL_UNITS, s.as_bytes()), "{s}");
    }
    assert!(!writes(SIGNAL_UNITS, b"Minutes"));
}

#[test]
fn the_self_check_refuses_a_repeated_variable() {
    let good = write(&uv(vec![1.0, 2.0, 3.0]), &stamp()).unwrap();
    let w = walk(&good);
    let vars = &w.vars;
    assert_eq!(vars.last().unwrap().name, b"ordinate_values");
    let header = w.header_end;
    let name = b"\0\0\0\x0fordinate_values";
    let entry_at = good[..header]
        .windows(name.len())
        .rposition(|x| x == name)
        .unwrap();
    let entry = good[entry_at..header].to_vec();
    let mut out = [&good[..header], entry.as_slice()].concat();
    let count: &[u8] = &[0, 0, 0, 0x0b, 0, 0, 0, vars.len() as u8];
    let at = out.windows(8).position(|x| x == count).unwrap();
    out[at + 7] += 1;
    let mut begins: Vec<u32> = vars.iter().map(|v| v.begin as u32).collect();
    begins.push(vars.last().unwrap().begin as u32);
    begins.sort_unstable();
    for old in begins.into_iter().rev() {
        let pos = out
            .windows(4)
            .rposition(|x| x == old.to_be_bytes())
            .unwrap();
        out[pos..pos + 4].copy_from_slice(&(old + entry.len() as u32).to_be_bytes());
    }
    let data_at = (out.len() + good.len() - header) as u32;
    let entry_end = out.len();
    out[entry_end - 4..].copy_from_slice(&data_at.to_be_bytes());
    out.extend_from_slice(&good[header..]);
    let ordinate = vars.last().unwrap();
    let data = ordinate.begin as usize..ordinate.begin as usize + ordinate.vsize as usize;
    out.extend_from_slice(&good[data]);
    let walked = Walk::new(&out).unwrap();
    assert_eq!(walked.vars.len(), vars.len() + 1);
    assert_eq!(
        self_check(&out, &stamp()),
        Err(Withheld::SelfCheck("a variable is repeated"))
    );
}

#[test]
fn the_axis_holds_what_is_stored_when_it_places_every_point() {
    let full = uniform(0.25, 0.125, 1.0);
    let t = vec![0.0, 0.5, 2.0];
    let bare = Times {
        unit: StoredUnit::Named(Unit::Second),
        delay: None,
        interval: None,
        run_length: None,
        listed: None,
    };
    let cases: Vec<(Times, Result<Axis, Withheld>)> = vec![
        (
            full.clone(),
            Ok(Axis {
                delay: Some(0.25),
                interval: Some(0.125),
                run_length: Some(1.0),
                listed: None,
            }),
        ),
        (
            Times {
                run_length: None,
                ..full.clone()
            },
            Ok(Axis {
                delay: Some(0.25),
                interval: Some(0.125),
                run_length: None,
                listed: None,
            }),
        ),
        (
            Times {
                delay: None,
                ..full.clone()
            },
            Err(Withheld::TimeAbsent),
        ),
        (
            Times {
                interval: None,
                ..full.clone()
            },
            Err(Withheld::TimeAbsent),
        ),
        (
            Times {
                run_length: Some(f64::INFINITY),
                ..full.clone()
            },
            Err(Withheld::NotFinite),
        ),
        (
            Times {
                run_length: Some(0.1),
                ..full
            },
            Err(Withheld::NotF32Exact),
        ),
        (bare.clone(), Err(Withheld::TimeAbsent)),
        (
            Times {
                listed: Some(t.clone()),
                ..bare.clone()
            },
            Ok(Axis {
                delay: None,
                interval: None,
                run_length: None,
                listed: Some(vec![0.0, 0.5, 2.0]),
            }),
        ),
        (
            Times {
                delay: Some(0.0),
                listed: Some(t),
                ..bare.clone()
            },
            Ok(Axis {
                delay: Some(0.0),
                interval: None,
                run_length: None,
                listed: Some(vec![0.0, 0.5, 2.0]),
            }),
        ),
        (
            Times {
                listed: Some(vec![0.0, f64::NAN, 2.0]),
                ..bare
            },
            Err(Withheld::NotFinite),
        ),
    ];
    for (i, (times, want)) in cases.into_iter().enumerate() {
        assert_eq!(axis(&times, 3), want, "case {i}");
    }
}
