#![allow(clippy::expect_used, clippy::unwrap_used)]

use sequency_instruments::thermo::document::{
    ALLOWED_DROPPED, INSTRUMENT_MODELS, MsOrder, PREAMBLE_POLARITY, Polarity, ScanType, Text,
    Timestamp, Unit, Value,
};
use sequency_instruments::thermo::domain;
use sequency_instruments::thermo::{
    FILE_HEADER_LEN, FILE_TYPE_RAW, GdhType, INJECTION_LEN, MAGIC, PEAK_RECORD_LEN,
    RAW_FILE_INFO_FIXED_LEN, RUN_HEADER_LEN, SCAN_EVENT_PREAMBLE_LEN,
    SEQ_ROW_MID_WORD_BEFORE_STRING, SEQ_ROW_MIN_LEN, SEQ_ROW_STRING_COUNT, VERSION,
    decode_peak_pairs, decode_peak_record, decode_scan_index, decode_scan_range, ms_header_offset,
    ms_header_ranges, parse_raw_document, parse_run, parse_run_head, read_raw, read_raw_document,
};

fn pstr(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = (units.len() as u32).to_le_bytes().to_vec();
    out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    out
}

fn put(buf: &mut [u8], at: usize, bytes: &[u8]) {
    buf[at..at + bytes.len()].copy_from_slice(bytes);
}

struct Event {
    segment: u32,
    constants: [u8; 4],
    reactions: Vec<(f64, f64, f64)>,
}

struct Scan {
    event: u32,
    rt: f64,
    peaks: Vec<(f32, f32)>,
}

fn gdh(fields: &[(u32, u32, &str)]) -> Vec<u8> {
    let mut out = (fields.len() as u32).to_le_bytes().to_vec();
    for &(dtype, len, label) in fields {
        out.extend_from_slice(&dtype.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&pstr(label));
    }
    out
}

fn run_header(kind: u32, at: usize, scans: u32, status_records: u32) -> Vec<u8> {
    let mut rh = vec![0u8; RUN_HEADER_LEN];
    put(&mut rh, 0, &1u32.to_le_bytes());
    put(&mut rh, 16, &status_records.to_le_bytes());
    if kind == 0 {
        put(&mut rh, 8, &1u32.to_le_bytes());
        put(&mut rh, 12, &scans.to_le_bytes());
        put(&mut rh, 0x30, &900.0f64.to_le_bytes());
        put(&mut rh, 0x38, &40.0f64.to_le_bytes());
        put(&mut rh, 0x40, &500.0f64.to_le_bytes());
        put(&mut rh, 0x48, &0.5f64.to_le_bytes());
        put(&mut rh, 0x50, &2.5f64.to_le_bytes());
        put(&mut rh, 0x248, &1u32.to_le_bytes());
        put(&mut rh, 0x1CD4, &scans.to_le_bytes());
        put(&mut rh, 0x1CD8, &1u32.to_le_bytes());
    }
    put(&mut rh, 0xE80, &0.5f64.to_le_bytes());
    put(&mut rh, 0x1CE8, &2u32.to_le_bytes());
    put(&mut rh, 0x1CEC, &2u32.to_le_bytes());
    put(&mut rh, 0x1D28, &kind.to_le_bytes());
    put(&mut rh, 0x1D30, &(at as u64).to_le_bytes());
    rh
}

fn build_raw(events: &[Event], scans: &[Scan], packet_type: u32) -> Vec<u8> {
    build_raw_with(events, scans, packet_type, "", "On")
}

fn build_raw_with(
    events: &[Event],
    scans: &[Scan],
    packet_type: u32,
    serial: &str,
    mode: &str,
) -> Vec<u8> {
    let mut buf = vec![0u8; FILE_HEADER_LEN];
    put(&mut buf, 0, MAGIC);
    put(&mut buf, 0x22, &FILE_TYPE_RAW.to_le_bytes());
    put(&mut buf, 0x24, &VERSION.to_le_bytes());
    put(&mut buf, 0x28, &133_400_000_000_000_000u64.to_le_bytes());
    put(&mut buf, 0x98, &133_400_000_000_000_000u64.to_le_bytes());

    let mut row = vec![0u8; INJECTION_LEN];
    put(&mut row, 24, &1.0f64.to_le_bytes());
    put(&mut row, 56, &1.0f64.to_le_bytes());
    buf.extend_from_slice(&row);
    for i in 0..SEQ_ROW_STRING_COUNT {
        if i == SEQ_ROW_MID_WORD_BEFORE_STRING {
            buf.extend_from_slice(&0u32.to_le_bytes());
        }
        buf.extend_from_slice(&pstr(if i == 1 { "Sample 7" } else { "" }));
    }
    buf.extend_from_slice(&[0u8; 24]);
    buf.extend_from_slice(&pstr(""));

    let rfi = buf.len();
    assert_eq!(rfi, raw_file_info_at());
    buf.extend_from_slice(&[0u8; RAW_FILE_INFO_FIXED_LEN]);
    for _ in 0..6 {
        buf.extend_from_slice(&pstr(""));
    }
    let data_addr = buf.len();
    put(&mut buf, rfi + 0x328, &(data_addr as u64).to_le_bytes());

    let mut index = Vec::new();
    for (i, scan) in scans.iter().enumerate() {
        let start = (buf.len() - data_addr) as u32;
        for &(mz, intensity) in &scan.peaks {
            buf.extend_from_slice(&mz.to_le_bytes());
            buf.extend_from_slice(&intensity.to_le_bytes());
        }
        buf.extend(std::iter::repeat_n(0u8, scan.peaks.len()));
        let packet = (buf.len() - data_addr) as u64;
        let mut header = [0u8; 56];
        put(&mut header, 4, &40.0f32.to_le_bytes());
        put(&mut header, 8, &500.0f32.to_le_bytes());
        put(&mut header, 12, &0.25f64.to_le_bytes());
        put(&mut header, 20, &start.to_le_bytes());
        put(
            &mut header,
            48,
            &((scan.peaks.len() * 8) as u32).to_le_bytes(),
        );
        buf.extend_from_slice(&header);

        let tic: f64 = scan.peaks.iter().map(|&(_, i)| f64::from(i)).sum();
        let mut entry = [0u8; 88];
        put(&mut entry, 8, &scan.event.to_le_bytes());
        put(&mut entry, 12, &(i as u32 + 1).to_le_bytes());
        put(&mut entry, 16, &packet_type.to_le_bytes());
        put(&mut entry, 20, &2u32.to_le_bytes());
        put(&mut entry, 24, &scan.rt.to_le_bytes());
        put(&mut entry, 32, &tic.to_le_bytes());
        put(&mut entry, 40, &100.0f64.to_le_bytes());
        put(&mut entry, 48, &91.0f64.to_le_bytes());
        put(&mut entry, 56, &40.0f64.to_le_bytes());
        put(&mut entry, 64, &500.0f64.to_le_bytes());
        put(&mut entry, 72, &packet.to_le_bytes());
        index.extend_from_slice(&entry);
    }

    let aux_data = buf.len();
    buf.extend_from_slice(&0u32.to_le_bytes());
    let aux = buf.len();
    buf.extend_from_slice(&run_header(5, aux, 0, 3));
    for w in [1u32, 5, 1] {
        buf.extend_from_slice(&w.to_le_bytes());
    }
    for _ in 0..8 {
        buf.extend_from_slice(&pstr(""));
    }
    buf.extend_from_slice(&gdh(&[]));
    buf.extend_from_slice(&gdh(&[
        (0, 0, "Pump"),
        (10, 0, "Pump Pressure"),
        (13, 4, "Pump Mode"),
        (11, 0, "Oven Temperature"),
    ]));
    let aux_log = buf.len();
    for (t, pressure, oven) in [
        (0.1f32, 120.5f32, 40.0f64),
        (1.0, 121.0, 80.0),
        (2.0, 0.0, 120.0),
    ] {
        buf.extend_from_slice(&t.to_le_bytes());
        buf.extend_from_slice(&pressure.to_le_bytes());
        let mut slot = [0u8; 8];
        for (i, unit) in mode.encode_utf16().enumerate() {
            put(&mut slot, 2 * i, &unit.to_le_bytes());
        }
        buf.extend_from_slice(&slot);
        buf.extend_from_slice(&oven.to_le_bytes());
    }
    let aux_errors = buf.len();
    buf.extend_from_slice(&0u32.to_le_bytes());
    let aux_end = buf.len();
    for (off, v) in [
        (0x1CF0, aux_end),
        (0x1CF8, aux_data),
        (0x1D00, aux_log),
        (0x1D08, aux_errors),
    ] {
        put(&mut buf, aux + off, &(v as u64).to_le_bytes());
    }

    let ms = buf.len();
    buf.extend_from_slice(&run_header(0, ms, scans.len() as u32, 1));
    for w in [1u32, 0, 0] {
        buf.extend_from_slice(&w.to_le_bytes());
    }
    for s in ["", "TSQ 9610", serial, "", "", "", "", ""] {
        buf.extend_from_slice(&pstr(s));
    }
    buf.extend_from_slice(&gdh(&[(10, 0, "Ion Source Temp Actual:")]));
    let ms_log = buf.len();
    buf.extend_from_slice(&0.0f32.to_le_bytes());
    buf.extend_from_slice(&250.0f32.to_le_bytes());
    let ms_errors = buf.len();
    buf.extend_from_slice(&0u32.to_le_bytes());

    let segments = events.iter().map(|e| e.segment + 1).max().unwrap_or(1);
    buf.extend_from_slice(&segments.to_le_bytes());
    for (i, event) in events.iter().enumerate() {
        if i == 0 || events[i - 1].segment != event.segment {
            let in_segment = events.iter().filter(|e| e.segment == event.segment).count();
            buf.extend_from_slice(&(in_segment as u32).to_le_bytes());
        }
        let mut preamble = [0u8; SCAN_EVENT_PREAMBLE_LEN];
        put(&mut preamble, PREAMBLE_POLARITY, &event.constants);
        buf.extend_from_slice(&preamble);
        buf.extend_from_slice(&(event.reactions.len() as u32).to_le_bytes());
        for &(mass, width, energy) in &event.reactions {
            buf.extend_from_slice(&mass.to_le_bytes());
            buf.extend_from_slice(&width.to_le_bytes());
            buf.extend_from_slice(&energy.to_le_bytes());
            buf.extend_from_slice(&1u32.to_le_bytes());
            buf.extend_from_slice(&[0u8; 28]);
        }
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&40.0f64.to_le_bytes());
        buf.extend_from_slice(&500.0f64.to_le_bytes());
        buf.extend_from_slice(&[0u8; 12]);
        buf.extend_from_slice(&pstr("Scan"));
    }
    buf.extend_from_slice(&gdh(&[(3, 0, "Scan Has Saturated Peaks:")]));
    buf.extend_from_slice(&gdh(&[(10, 0, "Electron Energy:")]));
    buf.extend_from_slice(&70.0f32.to_le_bytes());
    let ms_index = buf.len();
    buf.extend_from_slice(&index);
    let ms_trailer = buf.len();
    buf.extend_from_slice(&0u32.to_le_bytes());
    for (i, _) in scans.iter().enumerate() {
        buf.push(u8::from(i == 0));
    }
    for (off, v) in [
        (0x1CF0, ms_index),
        (0x1CF8, data_addr),
        (0x1D00, ms_log),
        (0x1D08, ms_errors),
        (0x1D18, ms_trailer),
        (0x1D20, ms_trailer),
    ] {
        put(&mut buf, ms + off, &(v as u64).to_le_bytes());
    }

    for (i, (kind, at)) in [(5u32, aux), (0, ms)].into_iter().enumerate() {
        let slot = rfi + 0x330 + 16 * i;
        put(&mut buf, slot, &kind.to_le_bytes());
        put(&mut buf, slot + 8, &(at as u64).to_le_bytes());
    }
    put(&mut buf, rfi + 0x1C, &2u32.to_le_bytes());
    put(&mut buf, rfi + 0x20, &2u32.to_le_bytes());
    buf
}

fn raw_file_info_at() -> usize {
    let sample_name_bytes = 2 * "Sample 7".len();
    let autosampler_info_bytes = 24 + 4;
    FILE_HEADER_LEN + SEQ_ROW_MIN_LEN + sample_name_bytes + autosampler_info_bytes
}

fn events() -> Vec<Event> {
    vec![
        Event {
            segment: 0,
            constants: [1, 0, 1, 0],
            reactions: Vec::new(),
        },
        Event {
            segment: 0,
            constants: [1, 0, 2, 3],
            reactions: vec![(300.25, 1.0, 25.0)],
        },
        Event {
            segment: 0,
            constants: [1, 0, 0xFF, 0],
            reactions: vec![(91.0, 0.7, 15.0)],
        },
    ]
}

fn scans() -> Vec<Scan> {
    vec![
        Scan {
            event: 0,
            rt: 0.5,
            peaks: vec![(50.0, 100.0), (91.0, 500.0), (120.5, 7.0)],
        },
        Scan {
            event: 1,
            rt: 1.0,
            peaks: vec![(150.0, 42.0)],
        },
        Scan {
            event: 2,
            rt: 1.5,
            peaks: Vec::new(),
        },
        Scan {
            event: 0,
            rt: 2.0,
            peaks: vec![(60.0, 1.0), (61.0, 2.0)],
        },
    ]
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn u64_at(data: &[u8], at: usize) -> usize {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap()) as usize
}

fn declared_status(data: &[u8], run_header: usize) -> (usize, usize) {
    let records = u32_at(data, run_header + 16) as usize;
    let mut at = run_header + RUN_HEADER_LEN + 12;
    let skip_pstr = |at: &mut usize| *at += 4 + 2 * u32_at(data, *at) as usize;
    for _ in 0..8 {
        skip_pstr(&mut at);
    }
    if u32_at(data, run_header + 0x1D28) != 0 {
        assert_eq!(u32_at(data, at), 0, "empty pre-status header");
        at += 4;
    }
    let fields = u32_at(data, at);
    at += 4;
    let mut numeric = 0;
    for _ in 0..fields {
        if (1..=11).contains(&u32_at(data, at)) {
            numeric += 1;
        }
        at += 8;
        skip_pstr(&mut at);
    }
    (numeric, records)
}

fn declared_counts(data: &[u8], ms_run_header: usize) -> (usize, usize) {
    let first = u32_at(data, ms_run_header + 8);
    let last = u32_at(data, ms_run_header + 12);
    let scans = (last - first + 1) as usize;
    let index = u64_at(data, ms_run_header + 0x1CF0);
    let data_addr = u64_at(data, ms_run_header + 0x1CF8);
    let points = (0..scans)
        .map(|i| {
            let packet = data_addr + u64_at(data, index + 88 * i + 72);
            u32_at(data, packet + 48) as usize / 8
        })
        .sum();
    (scans, points)
}

#[test]
fn scan_point_and_channel_counts_equal_the_counts_the_file_declares() {
    let data = build_raw(&events(), &scans(), 24);
    let doc = read_raw_document(&data).expect("document");

    assert_eq!(doc.controllers.len(), 2);
    let ms_run_header = parse_raw_document(&data)
        .expect("parse")
        .controllers
        .iter()
        .map(|c| c.run_header_offset)
        .find(|&rh| u32_at(&data, rh + 0x1D28) == 0)
        .expect("MS controller");
    let (scans, points) = declared_counts(&data, ms_run_header);
    assert_eq!((scans, points), (4, 6));
    assert_eq!(doc.scans().count(), scans);
    assert_eq!(doc.point_count(), points);
    for scan in doc.scans() {
        assert_eq!(scan.mz.values.len(), scan.intensity.values.len());
    }

    let parsed = parse_raw_document(&data).expect("parse");
    let mut declared_channels = 0;
    for (index, c) in parsed.controllers.iter().enumerate() {
        let (numeric, records) = declared_status(&data, c.run_header_offset);
        declared_channels += numeric;
        let channels: Vec<_> = doc
            .channels()
            .into_iter()
            .filter(|ch| ch.controller == index)
            .collect();
        assert_eq!(channels.len(), numeric);
        for channel in channels {
            assert_eq!(channel.times.values.len(), records);
            assert_eq!(channel.values.values.len(), records);
        }
    }
    assert_eq!(declared_channels, 3);
    assert_eq!(doc.channels().len(), declared_channels);
}

#[test]
fn every_scan_keeps_its_arrays_event_constants_and_precursor() {
    let data = build_raw(&events(), &scans(), 24);
    let doc = read_raw_document(&data).expect("document");
    let scans: Vec<_> = doc.scans().collect();

    assert_eq!(scans[0].mz.values, [50.0, 91.0, 120.5]);
    assert_eq!(scans[0].intensity.values, [100.0, 500.0, 7.0]);
    assert_eq!(scans[0].mz.unit, Unit::MassToCharge);
    assert_eq!(scans[0].intensity.unit, Unit::Count);
    assert_eq!(scans[0].ms_order, MsOrder::Ms1);
    assert_eq!(scans[0].ms_order.level(), Some(1));
    assert_eq!(scans[0].polarity, Polarity::Positive);
    assert_eq!(scans[0].scan_type, ScanType::Full);
    assert_eq!(scans[0].precursor, None);
    assert_eq!(scans[0].start_time.value, 0.5);
    assert_eq!(scans[0].start_time.unit, Unit::Minute);

    let precursor = scans[1].precursor.expect("MS2 precursor");
    assert_eq!(scans[1].ms_order, MsOrder::Ms2);
    assert_eq!(scans[1].ms_order.level(), Some(2));
    assert_eq!(scans[1].scan_type, ScanType::Srm);
    assert_eq!(precursor.mass.value, 300.25);
    assert_eq!(precursor.isolation_width.value, 1.0);
    assert_eq!(precursor.collision_energy.value, 25.0);

    assert_eq!(scans[2].ms_order, MsOrder::Parent);
    assert_eq!(scans[2].ms_order.level(), None);
    assert_eq!(scans[2].precursor, None);
    assert!(scans[2].mz.values.is_empty());
    let ms = doc.controllers[1].ms.as_ref().expect("MS data");
    assert_eq!(ms.events[scans[2].event].reactions[0].mass.value, 91.0);
    assert_eq!(scans[3].number, 4);
    assert_eq!(scans[3].mz.values, [60.0, 61.0]);
    assert_eq!(ms.tune_records.len(), 1);
}

#[test]
fn status_logs_become_channels_and_lab_text_stays_a_lab_slot() {
    let data = build_raw(&events(), &scans(), 24);
    let doc = read_raw_document(&data).expect("document");
    let channels = doc.channels();
    let pump = channels
        .iter()
        .find(|c| c.label.as_str() == "Pump Pressure")
        .expect("pump channel");
    assert_eq!(pump.times.values, [0.1, 1.0, 2.0]);
    assert_eq!(pump.times.unit, Unit::Minute);
    assert_eq!(pump.values.values, [120.5, 121.0, 0.0]);
    let oven = channels
        .iter()
        .find(|c| c.label.as_str() == "Oven Temperature")
        .expect("oven channel");
    assert_eq!(oven.values.values, [40.0, 80.0, 120.0]);

    assert_eq!(doc.sample.sample_name, Text::Lab("Sample 7".to_owned()));
    assert!(
        doc.dropped
            .iter()
            .any(|d| d.name.starts_with("ScanEvent preamble"))
    );
}

#[test]
fn the_existing_total_ion_current_reader_is_unchanged() {
    let data = build_raw(&events(), &scans(), 24);
    let reading = read_raw(&data).expect("reading");
    assert_eq!(reading.traces.len(), 1);
    assert_eq!(reading.traces[0].points.len(), 4);
    assert_eq!(reading.traces[0].points[0], (0.5, 607.0));
}

#[test]
fn unknown_event_constants_and_packet_types_are_refused() {
    let refusal = |events: &[Event], packet_type: u32| {
        read_raw_document(&build_raw(events, &scans(), packet_type))
            .expect_err("refused")
            .to_string()
    };
    for (event, byte, value, reason) in [
        (0, 0, 0, "polarity"),
        (0, 1, 1, "data mode"),
        (0, 2, 2, "MS order with 0 reactions"),
        (1, 2, 3, "MS order with 1 reactions"),
        (1, 3, 2, "scan type with 1 reactions"),
        (0, 3, 4, "scan type with 0 reactions"),
    ] {
        let mut bad = events();
        bad[event].constants[byte] = value;
        assert!(
            refusal(&bad, 24).contains(&format!("unknown ScanEvent {reason}")),
            "{reason}"
        );
    }
    assert!(refusal(&events(), 21).contains("unsupported packet type 21"));
}

#[test]
fn ranged_reads_give_the_documents_scans_and_peaks() {
    let data = build_raw(&events(), &scans(), 24);
    let doc = read_raw_document(&data).expect("document");
    let header = ms_header_offset(&data).expect("prefix").expect("MS") as usize;
    let ((bounds, bounds_len), (pointers, pointers_len)) =
        ms_header_ranges(header as u64).expect("ranges");
    let (index, index_len, data_offset) = decode_scan_range(
        &data[bounds as usize..bounds as usize + bounds_len],
        &data[pointers as usize..pointers as usize + pointers_len],
    )
    .expect("scan range");
    let ranged = decode_scan_index(
        &data[index as usize..index as usize + index_len],
        data_offset,
    )
    .expect("index");

    let scans: Vec<_> = doc.scans().collect();
    assert_eq!(ranged.minutes.len(), scans.len());
    for (i, scan) in scans.iter().enumerate() {
        assert_eq!(ranged.minutes[i], scan.start_time.value);
        assert_eq!(ranged.tic[i], scan.total_ion_current.value);
        let record = data_offset as usize + ranged.offsets[i] as usize;
        let (start, size) =
            decode_peak_record(&data[record..record + PEAK_RECORD_LEN]).expect("record");
        let peaks = data_offset as usize + start as usize;
        let (mz, intensity) =
            decode_peak_pairs(&data[peaks..peaks + size as usize]).expect("pairs");
        let as_f64 = |v: &[f32]| v.iter().copied().map(f64::from).collect::<Vec<_>>();
        assert_eq!(mz, as_f64(&scan.mz.values));
        assert_eq!(intensity, as_f64(&scan.intensity.values));
    }

    let run = parse_run(&data).expect("run");
    assert_eq!(run.scans as usize, scans.len());
    assert_eq!(run.rows[0].sample_name, "Sample 7");
    assert_eq!(run.instrument.as_deref(), Some("Thermo TSQ 9610"));
}

#[test]
fn every_point_is_kept_bit_for_bit_in_stored_order() {
    let peaks = vec![
        (500.5f32, 3.0f32),
        (50.25, 0.0),
        (50.25, 0.0),
        (120.0, -7.5),
        (99.999, f32::MIN_POSITIVE),
        (0.1, 1.0e15),
    ];
    let mut runs = scans();
    runs[1].peaks.clone_from(&peaks);
    let doc = read_raw_document(&build_raw(&events(), &runs, 24)).expect("document");
    let scan = doc.scans().nth(1).expect("scan 2");
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    let (mz, intensity): (Vec<f32>, Vec<f32>) = peaks.into_iter().unzip();
    assert_eq!(bits(&scan.mz.values), bits(&mz));
    assert_eq!(bits(&scan.intensity.values), bits(&intensity));
}

#[test]
fn identifier_like_text_is_a_lab_slot_never_a_constant() {
    let data = build_raw_with(&events(), &scans(), 24, "1234567", "12");
    let doc = read_raw_document(&data).expect("document");
    let ms = &doc.controllers[1];
    assert_eq!(ms.instrument.serial, Text::Lab("1234567".to_owned()));
    let mode = doc.controllers[0].status_log[0].values[2].clone();
    assert_eq!(mode, Value::Text(Text::Lab("12".to_owned())));
    assert_eq!(doc.sample.row_number, Text::Lab("0".to_owned()));
}

#[test]
fn a_scan_range_spanning_every_u32_scan_number_is_not_empty() {
    let mut bounds = 0u32.to_le_bytes().to_vec();
    bounds.extend_from_slice(&u32::MAX.to_le_bytes());
    let pointers = [0u8; 16];
    let (_, index_len, _) = decode_scan_range(&bounds, &pointers).expect("range");
    assert!(index_len > 0);
}

#[test]
fn every_dropped_region_is_named_with_its_reason_and_covers_the_unread_words() {
    let data = build_raw(&events(), &scans(), 24);
    let doc = read_raw_document(&data).expect("document");
    for region in &doc.dropped {
        assert!(
            ALLOWED_DROPPED.iter().any(|&(name, _)| name == region.name),
            "{} is not in ALLOWED_DROPPED",
            region.name
        );
    }
    let at = |name: &str| -> Vec<(usize, usize)> {
        doc.dropped
            .iter()
            .filter(|d| d.name == name)
            .map(|d| (d.offset, d.length))
            .collect()
    };
    assert_eq!(at("InjectionData unknown1"), [(FILE_HEADER_LEN, 4)]);
    assert_eq!(at("InjectionData unknown2"), [(FILE_HEADER_LEN + 8, 4)]);
    let words: Vec<usize> = parse_raw_document(&data)
        .expect("parse")
        .controllers
        .iter()
        .map(|c| c.run_header_offset + RUN_HEADER_LEN)
        .collect();
    assert_eq!(
        at("InstID header words"),
        words.iter().map(|&w| (w, 12)).collect::<Vec<_>>()
    );
    let mid = at("SeqRow word before string 16");
    assert_eq!(mid.len(), 1);
    assert_eq!(u32_at(&data, mid[0].0), 0);
}

#[test]
fn only_a_sourced_model_is_a_constant_and_everything_else_is_a_slot() {
    let data = build_raw(&events(), &scans(), 24);
    let doc = read_raw_document(&data).expect("document");
    for &(model, source) in INSTRUMENT_MODELS {
        assert!(!model.is_empty() && !source.is_empty());
    }
    let ms = &doc.controllers[1];
    assert_eq!(ms.instrument.model, Text::Vendor("TSQ 9610".to_owned()));
    assert!(matches!(ms.instrument.software_version, Text::Lab(_)));
    for field in &doc.controllers[0].status_fields {
        assert!(matches!(field.label, Text::Lab(_)));
    }
    let scan_events = &ms.ms.as_ref().expect("MS data").events;
    assert_eq!(scan_events[0].name, Text::Lab("Scan".to_owned()));

    let other = build_raw_with(&events(), &scans(), 24, "", "On");
    let doc = read_raw_document(&other).expect("document");
    assert!(matches!(doc.controllers[1].channel_tag, Text::Lab(_)));
}

#[test]
fn a_status_date_is_a_typed_timestamp() {
    let t = Timestamp::parse("10/9/2023 3:04:05 PM +08:00").expect("timestamp");
    assert_eq!(t.utc_seconds, 19_639 * 86_400 + 7 * 3600 + 4 * 60 + 5);
    assert_eq!(t.offset_minutes, 480);
    let midnight = Timestamp::parse("1/1/2000 12:00:00 AM -05:30").expect("timestamp");
    assert_eq!(midnight.utc_seconds, 10_957 * 86_400 + 5 * 3600 + 30 * 60);
    for bad in [
        "2/30/2023 1:00:00 PM +00:00",
        "13/1/2023 1:00:00 PM +00:00",
        "1/1/2023 0:00:00 AM +00:00",
        "1/1/1989 1:00:00 PM +00:00",
        "1/1/2023 1:00:00 PM +15:00",
        "1/1/2023 13:00:00",
    ] {
        assert_eq!(Timestamp::parse(bad), None, "{bad}");
    }
}

#[test]
fn numbers_declare_the_domain_the_parser_checks() {
    let data = build_raw(&events(), &scans(), 24);
    let doc = read_raw_document(&data).expect("document");
    let scan = doc.scans().next().expect("scan");
    assert_eq!(scan.start_time.domain, domain::MINUTES);
    assert_eq!(scan.total_ion_current.domain, domain::SIGNED_ION_CURRENT);
    assert_eq!(scan.mz.unit, Unit::MassToCharge);
    let run = doc.controllers[1].run.expect("MS run bounds");
    assert_eq!(run.low_mz.domain, domain::MZ);
    assert!(doc.controllers[0].run.is_none());
    assert!(domain::SIGNED_ION_CURRENT.contains(-5.0));
    assert!(!domain::ION_CURRENT.contains(-5.0));
    assert!(!domain::MZ.contains(2e5));
    assert!(!domain::MINUTES.contains(f64::NAN));
}

#[test]
fn parse_run_fails_on_a_file_the_document_refuses_and_only_parse_run_head_reads_a_cut_one() {
    let mut bad = events();
    bad[0].constants[0] = 0;
    let refused = build_raw(&bad, &scans(), 24);
    let error = parse_run(&refused).expect_err("refused").to_string();
    assert!(error.contains("unknown ScanEvent polarity"), "{error}");

    let data = build_raw(&events(), &scans(), 24);
    let header = ms_header_offset(&data).expect("prefix").expect("MS") as usize;
    let head = &data[..header + 0x100];
    assert!(parse_run(head).is_err());
    let cut = parse_run_head(head).expect("cut-short run");
    assert_eq!(cut.scans, 4);
    assert_eq!(cut.rows[0].sample_name, "Sample 7");
}

#[test]
fn strongest_ions_subtracts_constant_background_and_finds_analyte_apex() {
    let mut run_scans = Vec::new();
    for i in 1..=20 {
        let rt = f64::from(i) * 0.2;
        let peak = (10_000.0 * (1.0 - ((rt - 2.0) / 0.6).abs()).max(0.0)) as f32;
        let mut peaks = vec![(73.0f32, 5_000.0f32), (207.0f32, 4_000.0f32)];
        if peak > 0.0 {
            peaks.push((91.0, peak));
            peaks.push((91.5, peak * 0.5));
            peaks.push((106.0, peak * 0.4));
        }
        run_scans.push(Scan {
            event: 0,
            rt,
            peaks,
        });
    }
    let data = build_raw(&events(), &run_scans, 24);
    let ions = sequency_instruments::thermo::strongest_ions(&data, 15).expect("strongest ions");
    assert_eq!(ions.len(), 2);
    assert!((ions[0].mz - 91.0).abs() < 0.15);
    assert!((ions[0].rel_intensity - 100.0).abs() < 1e-6);
    assert!((ions[0].rt_min - 2.0).abs() < 0.25);
    assert!((ions[1].mz - 106.0).abs() < 0.15);
    assert!((ions[1].rel_intensity - 40.0).abs() < 1.0);
}

#[test]
fn raw_file_info_refusals_and_a_run_stopped_before_acquisition() {
    let data = build_raw(&events(), &scans(), 24);
    let rfi = raw_file_info_at();
    assert!(read_raw_document(&data).is_ok());

    let mut too_many = data.clone();
    put(&mut too_many, rfi + 0x1C, &65u32.to_le_bytes());
    put(&mut too_many, rfi + 0x20, &65u32.to_le_bytes());
    let error = parse_raw_document(&too_many)
        .expect_err("65 controllers")
        .to_string();
    assert!(error.contains("controller counts (65, 65)"), "{error}");

    let mut moved = data.clone();
    let data_addr = u64_at(&data, rfi + 0x328);
    put(
        &mut moved,
        rfi + 0x328,
        &(data_addr as u64 + 4).to_le_bytes(),
    );
    let error = parse_raw_document(&moved)
        .expect_err("data_addr")
        .to_string();
    assert!(
        error.contains("does not match end of header/method section"),
        "{error}"
    );
    let mut stopped = data[..data_addr].to_vec();
    put(&mut stopped, rfi + 0x1C, &0u32.to_le_bytes());
    put(&mut stopped, rfi + 0x20, &0u32.to_le_bytes());
    stopped[rfi + 0x330..rfi + 0x330 + 2 * 16].fill(0);
    let doc = parse_raw_document(&stopped).expect("a run stopped before acquisition");
    assert!(doc.controllers.is_empty());

    let mut other_version = data.clone();
    put(&mut other_version, 0x24, &(VERSION + 1).to_le_bytes());
    let error = parse_raw_document(&other_version)
        .expect_err("version 67")
        .to_string();
    assert!(
        error.contains("Finnigan file version 67, not 66"),
        "{error}"
    );
}

#[test]
fn a_scan_outside_segment_zero_is_refused() {
    let mut shifted = scans();
    shifted[0].event = 1 << 16;
    let error = read_raw_document(&build_raw(&events(), &shifted, 24))
        .expect_err("segment 1 in the scan index")
        .to_string();
    assert!(
        error.contains("unexpected ScanIndex header fields (0, 0, 65536,"),
        "{error}"
    );

    let mut split = events();
    split[1].segment = 1;
    split[2].segment = 1;
    let error = read_raw_document(&build_raw(&split, &scans(), 24))
        .expect_err("event in segment 1")
        .to_string();
    assert!(error.contains("its event lies in segment 1"), "{error}");
}

#[test]
fn generic_data_types_follow_their_wire_codes() {
    let expected = [
        (GdhType::Heading, 0),
        (GdhType::Boolean, 1),
        (GdhType::OnOff, 1),
        (GdhType::YesNo, 1),
        (GdhType::I8, 1),
        (GdhType::U8, 1),
        (GdhType::I16, 2),
        (GdhType::U16, 2),
        (GdhType::I32, 4),
        (GdhType::U32, 4),
        (GdhType::F32, 4),
        (GdhType::F64, 8),
        (GdhType::Ascii, 7),
        (GdhType::Utf16, 14),
    ];
    for (code, (dtype, len)) in expected.into_iter().enumerate() {
        assert_eq!(GdhType::from_wire(code as u32), Some(dtype));
        assert_eq!(dtype.record_len(7), Some(len), "{dtype:?}");
    }
    assert_eq!(GdhType::from_wire(14), None);
    assert_eq!(GdhType::Utf16.record_len(usize::MAX), None);

    let mut bad = build_raw(&events(), &scans(), 24);
    let label = pstr("Electron Energy:");
    let at = bad
        .windows(label.len())
        .position(|w| w == label)
        .expect("TuneGDH label");
    put(&mut bad, at - 8, &14u32.to_le_bytes());
    let error = parse_raw_document(&bad).expect_err("type 14").to_string();
    assert!(
        error.contains("unsupported GenericDataDescriptor type 14 in TuneGDH"),
        "{error}"
    );
}
