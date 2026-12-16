use super::{Log, Scan, put, raw};
use crate::thermo::types::{
    FILE_HEADER_LEN, FieldType, ParsedRaw, ParsedScan, RUN_HEADER_SCAN_BOUNDS,
    RUN_HEADER_SCAN_POINTERS, SEQ_ROW_MIN_LEN, VERSION,
};
use crate::thermo::{
    decode_scan_range, head_reading, ms_header, parse_raw_document, read_document, read_ranged,
    read_raw, read_scan,
};
use crate::{Error, Kind, VendorFormat};

const RAW_FILE_INFO_AT: usize = FILE_HEADER_LEN + SEQ_ROW_MIN_LEN + 2 * "Sample 7".len() + 24 + 4;

fn u64_at(data: &[u8], at: usize) -> usize {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap()) as usize
}

fn scans(doc: &ParsedRaw) -> impl Iterator<Item = &ParsedScan> {
    doc.controllers
        .iter()
        .filter_map(|c| c.ms.as_ref())
        .flat_map(|ms| ms.scans.iter())
}

#[test]
fn every_scan_keeps_its_time_and_every_point_bit_for_bit_in_stored_order() {
    let peaks = vec![
        (500.5f32, 3.0f32),
        (50.25, 0.0),
        (50.25, 0.0),
        (120.0, -7.5),
        (99.999, f32::MIN_POSITIVE),
        (0.1, 1.0e15),
        (2e5, f32::NAN),
    ];
    let doc = read_document(&raw(|r| r.scans[1].peaks.clone_from(&peaks))).expect("document");
    assert_eq!(doc.controllers.len(), 2);
    let scans: Vec<_> = scans(&doc).collect();
    assert_eq!(scans.len(), 4);
    assert_eq!(scans[0].mz, [50.0, 91.0, 120.5]);
    assert_eq!(scans[0].intensity, [100.0, 500.0, 7.0]);
    assert_eq!(scans[0].start_time_min, 0.5);
    assert!(scans[2].mz.is_empty() && scans[2].intensity.is_empty());
    assert_eq!(scans[3].mz, [60.0, 61.0]);
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    let (mz, intensity): (Vec<f32>, Vec<f32>) = peaks.into_iter().unzip();
    assert_eq!(bits(&scans[1].mz), bits(&mz));
    assert_eq!(bits(&scans[1].intensity), bits(&intensity));
}

#[test]
fn ranged_reads_and_the_total_ion_current_reader_give_the_documents_scans() {
    let data = raw(|_| ());
    let doc = read_document(&data).expect("document");
    let header = ms_header(&data).expect("prefix").expect("MS");
    assert_eq!((header.bounds.len, header.pointers.len), (8, 16));
    assert_eq!(
        header.pointers.offset - header.bounds.offset,
        (RUN_HEADER_SCAN_POINTERS - RUN_HEADER_SCAN_BOUNDS) as u64
    );
    let ranged = read_ranged(&data, &mut &data[..]).expect("ranged");

    let scans: Vec<_> = scans(&doc).collect();
    let tic = &ranged.traces[0].points;
    assert_eq!(tic.len(), scans.len());
    for (i, scan) in scans.iter().enumerate() {
        assert_eq!(tic[i], (scan.start_time_min, scan.total_ion_current));
        let peaks = read_scan(&data, &mut &data[..], i).expect("peaks");
        let want: Vec<(f64, f64)> = scan
            .mz
            .iter()
            .zip(&scan.intensity)
            .map(|(&mz, &y)| (f64::from(mz), f64::from(y)))
            .collect();
        assert_eq!(peaks.points, want);
    }
    assert!(read_scan(&data, &mut &data[..], scans.len()).is_err());

    let reading = read_raw(&data).expect("reading");
    assert_eq!(reading.sample_name.as_deref(), Some("Sample 7"));
    assert_eq!(reading.instrument.as_deref(), Some("Thermo TSQ 9610"));
    assert_eq!(reading.traces.len(), 1);
    assert_eq!(reading.traces[0].points.len(), 4);
    assert_eq!(reading.traces[0].points[0], (0.5, 607.0));

    let head = &data[..header.bounds.offset as usize + 0x100];
    assert!(read_raw(head).is_err());
    let cut = head_reading(head).expect("cut-short run");
    assert_eq!(cut.method.scans, Some(4));
    assert_eq!(cut.sample_name.as_deref(), Some("Sample 7"));
}

#[test]
fn a_scan_range_spanning_every_u32_scan_number_is_not_empty() {
    let mut bounds = 0u32.to_le_bytes().to_vec();
    bounds.extend_from_slice(&u32::MAX.to_le_bytes());
    let range = decode_scan_range(&bounds, &[0u8; 16]).expect("range");
    assert!(range.index.len > 0);
}

#[test]
fn strongest_ions_subtracts_constant_background_and_finds_analyte_apex() {
    let scans = (1..=20)
        .map(|i| {
            let rt = f64::from(i) * 0.2;
            let peak = (10_000.0 * (1.0 - ((rt - 2.0) / 0.6).abs()).max(0.0)) as f32;
            let mut peaks = vec![(73.0f32, 5_000.0f32), (207.0f32, 4_000.0f32)];
            if peak > 0.0 {
                peaks.extend([(91.0, peak), (91.5, peak * 0.5), (106.0, peak * 0.4)]);
            }
            Scan {
                event: 0,
                rt,
                peaks,
            }
        })
        .collect();
    let data = raw(|r| r.scans = scans);
    let ions = crate::read(Some("run.raw"), &data).expect("a run").peaks;
    let ion = |i: usize| -> (f64, f64, f64) {
        let p = &ions[i];
        (p.x.unwrap(), p.height.unwrap(), p.rt_min.unwrap())
    };
    assert_eq!(ions.len(), 2);
    assert!((ion(0).0 - 91.0).abs() < 0.15);
    assert!((ion(0).1 - 100.0).abs() < 1e-6);
    assert!((ion(0).2 - 2.0).abs() < 0.25);
    assert!((ion(1).0 - 106.0).abs() < 0.15);
    assert!((ion(1).1 - 40.0).abs() < 1.0);
}

#[test]
fn a_run_stopped_before_acquisition_reads_and_a_cut_one_is_truncated() {
    let data = raw(|_| ());
    let rfi = RAW_FILE_INFO_AT;
    let data_addr = u64_at(&data, rfi + 0x328);
    let mut stopped = data[..data_addr].to_vec();
    put(&mut stopped, rfi + 0x1C, &0u32.to_le_bytes());
    put(&mut stopped, rfi + 0x20, &0u32.to_le_bytes());
    stopped[rfi + 0x330..rfi + 0x330 + 2 * 16].fill(0);
    let doc = parse_raw_document(&stopped).expect("a run stopped before acquisition");
    assert!(doc.controllers.is_empty());

    for len in [FILE_HEADER_LEN - 1, data.len() / 2] {
        let err = parse_raw_document(&data[..len]).expect_err("a cut file");
        assert!(
            matches!(
                err,
                Error::Invalid {
                    format: VendorFormat::ThermoRaw,
                    at: Some(_),
                    kind: Kind::Truncated { .. },
                    ..
                }
            ),
            "{len}: {err:?}"
        );
    }
}

#[test]
fn the_document_and_parse_run_refuse_what_they_cannot_read() {
    let data = raw(|_| ());
    let rfi = RAW_FILE_INFO_AT;
    let patched = |at: usize, bytes: &[u8]| {
        let mut data = data.clone();
        put(&mut data, at, bytes);
        data
    };
    let probes = [
        (raw(|r| r.packet_type = 21), "unsupported packet type 21"),
        (
            raw(|r| {
                r.status = Log {
                    fields: vec![(14, 0, "Ion Source Temp Actual:")],
                    records: 0,
                    bytes: Vec::new(),
                }
            }),
            "unsupported GenericDataDescriptor type 14 in StatusLogGDH",
        ),
        (
            raw(|r| {
                r.status = Log {
                    fields: vec![(0, 0, ""); 64],
                    records: 256,
                    bytes: vec![0; 1024],
                }
            }),
            "256 InstLog records of 64 fields do not fit in 1024 bytes",
        ),
        (patched(rfi + 0x1C, &[65, 0, 0, 0]), "controller count 65"),
        (
            patched(0x24, &(VERSION + 1).to_le_bytes()),
            "Finnigan file version 67, not 66",
        ),
    ];
    for (data, reason) in probes {
        let error = read_document(&data).expect_err(reason).to_string();
        assert!(error.contains(reason), "{reason}: {error}");
        let error = read_raw(&data).expect_err(reason).to_string();
        assert!(error.contains(reason), "read_raw {reason}: {error}");
    }
    assert_eq!(FieldType::Utf16(usize::MAX).record_len(), None);
}
