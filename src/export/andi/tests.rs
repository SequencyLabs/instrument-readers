use super::*;
use crate::export::id::{NameKind, NamePart};

fn id() -> ExportId {
    ExportId::release_name(NameKind::Product, 7, &[NamePart::Serial(2)])
}

/// Evenly spaced times in minutes, each scalar as stored.
fn uniform(delay: f64, interval: f64, run_length: f64) -> Times {
    Times {
        unit: StoredUnit::Named(Unit::Minute),
        delay: Some(delay),
        interval: Some(interval),
        run_length: Some(run_length),
        listed: None,
    }
}

/// Listed times in seconds, with a stored delay of the first, an interval of 0 and a run length of the last.
fn listed(t: Vec<f64>) -> Times {
    Times {
        unit: StoredUnit::Named(Unit::Second),
        delay: t.first().copied(),
        interval: Some(0.0),
        run_length: t.last().copied(),
        listed: Some(t),
    }
}

/// A UV channel with no wavelength, its times in minutes: the first at 0.25 min, then every 0.125 min, and a stored
/// run length of 1 min, which is not the last point's time.
fn uv(values: Vec<f64>) -> Channel {
    Channel {
        detector: Some(Detector::Absorbance {
            wavelength_nm: None,
        }),
        unit: Some(Unit::MilliAbsorbanceUnit),
        times: uniform(0.25, 0.125, 1.0),
        values,
        injection_volume: None,
    }
}

fn walk(bytes: &[u8]) -> Walk<'_> {
    Walk::new(bytes).unwrap()
}

/// The bytes of variable `name`.
fn raw(bytes: &[u8], name: &str) -> Vec<u8> {
    let w = walk(bytes);
    let v = w.vars.iter().find(|v| v.name == name.as_bytes()).unwrap();
    let begin = v.begin as usize;
    bytes[begin..begin + v.vsize as usize].to_vec()
}

/// The value bytes of global attribute `name`.
fn global<'a>(bytes: &'a [u8], name: &str) -> Option<&'a [u8]> {
    walk(bytes)
        .globals
        .iter()
        .find(|a| a.name == name.as_bytes())
        .map(|a| a.value)
}

fn be(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

#[test]
fn writes_every_value_bit_for_bit_as_a_float() {
    let below_fill = f32::from_bits(0x7cee_5575);
    let f32s = [-0.0_f32, f32::from_bits(1), 0.1, below_fill, -1.5];
    let bytes = write(&uv(f32s.iter().map(|&v| f64::from(v)).collect()), &id()).unwrap();
    let w = walk(&bytes);
    assert!(w.vars.iter().all(|v| v.nc_type == NcType::Float));
    assert_eq!(raw(&bytes, "ordinate_values"), be(&f32s));
    assert!(w.vars.iter().all(|v| !v.name.starts_with(b"detector_m")));
    assert_eq!(raw(&bytes, "actual_sampling_interval"), be(&[0.125]));
    assert_eq!(raw(&bytes, "actual_delay_time"), be(&[0.25]));
    assert_eq!(raw(&bytes, "actual_run_time_length"), be(&[1.0]));
    assert_eq!(global(&bytes, "retention_unit"), Some(&b"Minutes"[..]));
    assert!(
        w.vars
            .iter()
            .filter(|v| v.name != b"ordinate_values")
            .all(|v| v.attrs.is_empty())
    );
    assert_eq!(
        global(&bytes, "experiment_title"),
        Some(id().as_str().as_bytes())
    );
    assert_eq!(
        global(&bytes, "detector_unit"),
        signal_unit_spelling(Unit::MilliAbsorbanceUnit).map(str::as_bytes)
    );
    assert_eq!(
        global(&bytes, "detector_name"),
        detector_spelling(Detector::Absorbance {
            wavelength_nm: None
        })
        .map(str::as_bytes)
    );
    assert!(global(&bytes, "injection_date_time_stamp").is_none());
    assert!(
        w.globals
            .iter()
            .all(|a| !a.name.windows(10).any(|n| n == b"wavelength"))
    );
    assert!(w.vars.iter().all(|v| v.name != b"raw_data_retention"));

    let values = [1.0_f32 / 3.0, -0.0, f32::from_bits(1), 1e30];
    let times = [0.0_f32, 15.0, 22.5, 60.0];
    let mut channel = uv(values.iter().map(|&v| f64::from(v)).collect());
    channel.times = Times {
        interval: Some(20.0),
        run_length: Some(61.5),
        ..listed(times.iter().map(|&v| f64::from(v)).collect())
    };
    let bytes = write(&channel, &id()).unwrap();
    assert_eq!(raw(&bytes, "ordinate_values"), be(&values));
    assert_eq!(raw(&bytes, "raw_data_retention"), be(&times));
    assert_eq!(raw(&bytes, "actual_run_time_length"), be(&[61.5]));
    assert_eq!(raw(&bytes, "actual_sampling_interval"), be(&[20.0]));
    let w = walk(&bytes);
    let ordinate = w
        .vars
        .iter()
        .find(|v| v.name == b"ordinate_values")
        .unwrap();
    assert_eq!(ordinate.attrs[0].value, b"N");
}

/// A NaN point, a missing one, is written as the fill value, which `_FillValue` declares.
#[test]
fn a_missing_point_is_written_as_the_fill_value() {
    assert_eq!(FILL_F32.to_bits(), netcdf3::NC_FILL_F32.to_bits());
    let bytes = write(&uv(vec![2.0, f64::NAN, -1.0]), &id()).unwrap();
    assert_eq!(raw(&bytes, "ordinate_values"), be(&[2.0, FILL_F32, -1.0]));
    let w = walk(&bytes);
    let fill = &w
        .vars
        .iter()
        .find(|v| v.name == b"ordinate_values")
        .unwrap()
        .attrs[1];
    assert_eq!(
        (fill.name, fill.nc_type, fill.value),
        (
            &b"_FillValue"[..],
            NcType::Float,
            &FILL_F32.to_be_bytes()[..]
        )
    );

    let bytes = write(&uv(vec![f64::NAN, -f64::NAN]), &id()).unwrap();
    assert_eq!(raw(&bytes, "ordinate_values"), be(&[FILL_F32; 2]));
}

#[test]
fn refuses_what_it_cannot_write() {
    assert_eq!(write(&uv(Vec::new()), &id()), Err(Withheld::NoPoints));
    assert_eq!(
        write(&uv(vec![1.0, f64::INFINITY]), &id()),
        Err(Withheld::NotFinite)
    );
    assert_eq!(
        write(&uv(vec![f64::NEG_INFINITY]), &id()),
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
        assert_eq!(write(&uv(at_limit), &id()), Err(Withheld::PointAtFill));
    }
    assert!(
        write(
            &uv(vec![f64::from(below_f32), -f64::from(below_f32)]),
            &id()
        )
        .is_ok()
    );
    assert!(f64::from(below_f32) < FILL_LIMIT && FILL_LIMIT < f64::from(FILL_F32) * (1.0 - 1e-5));
    let mut mismatch = uv(vec![1.0, 2.0]);
    mismatch.times = listed(vec![0.0]);
    assert_eq!(
        write(&mismatch, &id()),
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
        assert_eq!(write(&c, &id()), Err(Withheld::TimesNotIncreasing));
    }
    for (times, n) in [
        (listed(vec![0.0, 1.0, 1.0, 2.0]), 4),
        (listed(vec![1.0, 1.0, 1.0]), 3),
        (uniform(1.0, 0.0, 1.0), 1),
        (uniform(1.0, -1.0, 1.0), 1),
    ] {
        let mut c = uv(vec![1.0; n]);
        c.times = times;
        assert!(write(&c, &id()).is_ok());
    }
    let mut nan_time = uv(vec![1.0, 2.0]);
    nan_time.times = uniform(f64::NAN, 1.0, 2.0);
    assert_eq!(write(&nan_time, &id()), Err(Withheld::NotFinite));
}

/// A point, or a time, that is not exactly a `float` withholds the channel: the writer does not round. A stored run
/// length of 2^24 + 1 s is not a float.
#[test]
fn a_value_that_is_not_exactly_a_float_withholds_the_channel() {
    assert_eq!(
        write(&uv(vec![1.0, 0.1, 2.0]), &id()),
        Err(Withheld::NotF32Exact)
    );
    assert!(write(&uv(vec![1.0, f64::from(0.1_f32), 2.0]), &id()).is_ok());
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
        assert_eq!(write(&c, &id()), Err(Withheld::NotF32Exact), "{c:?}");
    }
}

/// A channel holding what the template has no slot for, or a detector or unit no closed table spells, is withheld
/// whole.
#[test]
fn a_value_the_template_has_no_slot_for_withholds_the_channel() {
    let mut cases = Vec::new();
    let mut c = uv(vec![1.0]);
    c.detector = Some(Detector::Absorbance {
        wavelength_nm: Some(254.0),
    });
    cases.push(c);
    for detector in [
        Detector::Fluorescence {
            excitation_nm: Some(280.0),
            emission_nm: None,
        },
        Detector::Fluorescence {
            excitation_nm: None,
            emission_nm: Some(350.0),
        },
        Detector::Pressure,
    ] {
        let mut c = uv(vec![1.0]);
        c.detector = Some(detector);
        cases.push(c);
    }
    let mut c = uv(vec![1.0]);
    c.unit = Some(Unit::Bar);
    cases.push(c);
    for unit in [
        StoredUnit::Disagreeing,
        StoredUnit::Scaled,
        StoredUnit::Named(Unit::Millisecond),
        StoredUnit::Named(Unit::Volt),
    ] {
        let mut c = uv(vec![1.0]);
        c.times.unit = unit;
        cases.push(c);
    }
    for c in cases {
        assert_eq!(write(&c, &id()), Err(Withheld::NoTemplateSlot), "{c:?}");
    }
}

/// One point is a channel, its time variables written as stored.
#[test]
fn a_single_point_is_written() {
    let bytes = write(&uv(vec![7.0]), &id()).unwrap();
    assert_eq!(raw(&bytes, "actual_run_time_length"), be(&[1.0]));
    assert_eq!(raw(&bytes, "actual_delay_time"), be(&[0.25]));
    let mut listed = uv(vec![7.0]);
    listed.times = self::listed(vec![2.5]);
    let bytes = write(&listed, &id()).unwrap();
    assert_eq!(raw(&bytes, "actual_run_time_length"), be(&[2.5]));
    assert_eq!(raw(&bytes, "actual_sampling_interval"), be(&[0.0]));
}

/// With no detector the file has no `detector_name`, which the template does not require; with no unit,
/// `detector_unit`, which it requires, is the empty string.
#[test]
fn no_detector_or_unit_omits_or_empties_its_attribute() {
    let mut channel = uv(vec![1.0, 2.0]);
    channel.detector = None;
    channel.unit = None;
    let bytes = write(&channel, &id()).unwrap();
    assert!(global(&bytes, "detector_name").is_none());
    assert_eq!(global(&bytes, "detector_unit"), Some(&b""[..]));
    self_check(&bytes, &id()).unwrap();
}

/// Times are written in the unit they are stored in, bit for bit, with `retention_unit` naming it: minutes as minutes,
/// seconds as seconds, and a float in minutes whose seconds would not be a float, such as Shimadzu's 0.25 s interval as
/// minutes, too. Milliseconds, which the time unit table does not spell, withhold the channel. Times in no unit the
/// source names are written with no `retention_unit`.
#[test]
fn times_are_written_in_their_stored_unit() {
    let interval = f64::from(0.25_f32 / 60.0);
    for (unit, spelling, times) in [
        (Unit::Minute, "Minutes", vec![0.0, interval, 0.5, 1.0, 1.5]),
        (
            Unit::Second,
            "time in seconds",
            vec![0.0, 0.25, 0.5, 1.0, 1.5],
        ),
    ] {
        let mut channel = uv(vec![0.0; times.len()]);
        channel.times = listed(times.clone());
        channel.times.interval = Some(interval);
        channel.times.unit = StoredUnit::Named(unit);
        let bytes = write(&channel, &id()).unwrap();
        #[allow(clippy::cast_possible_truncation)]
        let want: Vec<f32> = times.iter().map(|&t| t as f32).collect();
        assert_eq!(raw(&bytes, "raw_data_retention"), be(&want));
        #[allow(clippy::cast_possible_truncation)]
        let interval_f32 = interval as f32;
        assert_eq!(raw(&bytes, "actual_sampling_interval"), be(&[interval_f32]));
        assert_eq!(global(&bytes, "retention_unit"), Some(spelling.as_bytes()));
    }
    let mut ms = uv(vec![0.0, 1.0]);
    ms.times = listed(vec![0.0, 125.0]);
    ms.times.unit = StoredUnit::Named(Unit::Millisecond);
    assert_eq!(write(&ms, &id()), Err(Withheld::NoTemplateSlot));
    let mut unknown = uv(vec![0.0, 1.0]);
    unknown.times.unit = StoredUnit::Unnamed;
    let bytes = write(&unknown, &id()).unwrap();
    assert!(global(&bytes, "retention_unit").is_none());
    assert_eq!(raw(&bytes, "actual_sampling_interval"), be(&[0.125]));
}

/// Each channel's file is named by its own ID.
#[test]
fn the_file_name_is_the_id() {
    let channel = id().with_part(NamePart::Channel(3));
    assert_eq!(file_name(&channel), format!("{}-C3.cdf", id().as_str()));
}

/// Replaces `from` with `to`, of the same length, once.
fn swap(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let at = bytes.windows(from.len()).position(|w| w == from).unwrap();
    let mut out = bytes.to_vec();
    out[at..at + to.len()].copy_from_slice(to);
    out
}

/// `bytes` with four bytes of `fill` between the header and the first variable, every offset moved to match.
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
    let good = write(&uv(vec![1.0, 2.0, 3.0]), &id()).unwrap();
    self_check(&good, &id()).unwrap();
    let other = ExportId::release_name(NameKind::Product, 8, &[NamePart::Serial(2)]);
    assert!(self_check(&good, &other).is_err());
    let detector = detector_spelling(Detector::Absorbance {
        wavelength_nm: None,
    })
    .unwrap()
    .as_bytes();
    let unit = signal_unit_spelling(Unit::MilliAbsorbanceUnit)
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
        assert!(self_check(&bad, &id()).is_err());
    }
}

/// The bytes before the first variable are exactly the header its walked values encode to, so the self-check refuses
/// a header the walk reads past: text in the padding after a name or a value. A foreign `numrecs` the walk refuses.
#[test]
fn the_self_check_refuses_text_the_walk_skips() {
    let good = write(&uv(vec![1.0, 2.0, 3.0]), &id()).unwrap();
    let mut numrecs = good.clone();
    numrecs[4..8].copy_from_slice(b"ZW12");
    assert!(self_check(&numrecs, &id()).is_err());
    let name_pad = swap(&good, b"_2_byte_string\0\0", b"_2_byte_stringZW");
    let value_pad = swap(&good, b"\0\0\0\x02C1\0\0", b"\0\0\0\x02C1\xE5\xBC");
    for bad in [name_pad, value_pad] {
        assert_ne!(bad, good);
        assert!(Walk::new(&bad).is_ok());
        assert_eq!(
            self_check(&bad, &id()),
            Err(Withheld::SelfCheck(
                "the header is not the one its walked values encode to"
            ))
        );
    }
}

/// The self-check accepts exactly the spellings the writer gives: the first of each table's spellings of a value, so
/// another spelling the reader reads, such as a second detector name for UV/Vis absorbance, is refused.
#[test]
fn the_self_check_accepts_only_the_spellings_the_writer_gives() {
    use crate::andi::vocabulary::{writes_detector, writes_signal_unit, writes_time_unit};
    assert!(writes_detector(b"UV-VIS"));
    assert!(!writes_detector(b"9065 UV-DAD"));
    assert!(!writes_detector(b"UV-VIS "));
    assert!(writes_time_unit(b"time in seconds") && writes_time_unit(b"Minutes"));
    assert!(!writes_time_unit(b"seconds") && !writes_time_unit(b"min"));
    for u in Unit::ALL {
        if let Some(s) = signal_unit_spelling(*u) {
            assert!(writes_signal_unit(s.as_bytes()), "{s}");
        }
    }
    assert!(!writes_signal_unit(b"Minutes"));
}

/// A file with a variable entry repeated, its data after the file's so the two do not overlap, is refused for that,
/// though the walk reads it and the header encodes back to its own bytes.
#[test]
fn the_self_check_refuses_a_repeated_variable() {
    let good = write(&uv(vec![1.0, 2.0, 3.0]), &id()).unwrap();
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
        self_check(&out, &id()),
        Err(Withheld::SelfCheck("a variable is repeated"))
    );
}

/// [`axis`] writes a channel whose stored times place every point, each stored scalar as stored and none derived, and
/// withholds one whose times do not, as [`Withheld::TimeAbsent`].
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

/// A time variable the source does not store is left out of the file, and the rest are written as stored.
#[test]
fn a_time_not_stored_is_left_out() {
    let mut c = uv(vec![1.0, 2.0, 3.0]);
    c.times.run_length = None;
    let bytes = write(&c, &id()).unwrap();
    let names: Vec<&[u8]> = walk(&bytes).vars.iter().map(|v| v.name).collect();
    assert_eq!(
        names,
        [
            &b"actual_sampling_interval"[..],
            b"actual_delay_time",
            b"ordinate_values"
        ]
    );
    assert_eq!(raw(&bytes, "actual_delay_time"), be(&[0.25]));
    assert_eq!(raw(&bytes, "actual_sampling_interval"), be(&[0.125]));

    c.times = Times {
        unit: StoredUnit::Named(Unit::Second),
        delay: None,
        interval: None,
        run_length: None,
        listed: Some(vec![0.0, 0.5, 2.0]),
    };
    let bytes = write(&c, &id()).unwrap();
    let names: Vec<&[u8]> = walk(&bytes).vars.iter().map(|v| v.name).collect();
    assert_eq!(names, [&b"ordinate_values"[..], b"raw_data_retention"]);
    assert_eq!(raw(&bytes, "raw_data_retention"), be(&[0.0, 0.5, 2.0]));
}
