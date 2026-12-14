use proptest::prelude::*;

use super::*;

fn pack_peak_record(rt_ms: i32, area: f64, height: f64, record_size: usize) -> Vec<u8> {
    let mut rec = vec![0u8; record_size];
    rec[0..4].copy_from_slice(&0x8010u32.to_le_bytes());
    rec[4..8].copy_from_slice(&rt_ms.to_le_bytes());
    rec[8..16].copy_from_slice(&area.to_le_bytes());
    rec[24..32].copy_from_slice(&height.to_le_bytes());
    rec
}

fn pack_trace_stream(interval_ms: u32, sub_blocks: &[&[u8]]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut total_points = 0;
    for &block in sub_blocks {
        let len = u16::try_from(block.len()).unwrap().to_le_bytes();
        total_points += decode_deltas(block, 0).unwrap().len();
        body.extend_from_slice(&len);
        body.extend_from_slice(block);
        body.extend_from_slice(&len);
    }
    let mut stream = vec![0u8; TRACE_HEADER_LEN];
    stream[0..4].copy_from_slice(b"RC\0\0");
    stream[4..8].copy_from_slice(&interval_ms.to_le_bytes());
    stream[8..12].copy_from_slice(&u32::try_from(total_points).unwrap().to_le_bytes());
    stream[12..16].copy_from_slice(
        &i32::try_from(TRACE_HEADER_LEN + body.len())
            .unwrap()
            .to_le_bytes(),
    );
    stream.extend_from_slice(&body);
    stream
}

#[test]
fn parse_gumm_xml_skips_empty_model_and_empty_upd_and_joins_split_text() {
    let xml = "  \n<?xml version=\"1.0\"?>\n\
<GUM>\n\
  <ModelName/>\n\
  <ModelName>CBM<!--x-->-20A</ModelName>\n\
  <UPD ID=\"A\"/>\n\
  <UPD ID=\"A\"><Val>1<x/>2</Val><Type>0</Type></UPD>\n\
</GUM>\0\0";

    let parsed = parse_gumm_xml(xml);
    assert_eq!(parsed.model_name.as_deref(), Some("CBM-20A"));
    let upd = &parsed.params["A"];
    assert_eq!((upd.val.as_str(), upd.kind), ("12", Some(UpdType::Decimal)));
}

#[test]
fn the_first_property_wins_and_a_zero_filetime_is_no_time() {
    assert_eq!(parse_properties(b"\0<a>1</a><a>2</a>")["a"], "1");
    assert_eq!(parse_filetime(Some("0"), Some("0")), None);
}

#[test]
fn shimadzu_peak_tables_decode_ver1_and_legacy_layouts() {
    let rows = [(550_278i32, 3000.0, 800.0), (652_800i32, 47_000.0, 9000.0)];

    let mut ver1 = b"VER1".to_vec();
    ver1.extend_from_slice(&2i32.to_le_bytes());
    ver1.extend_from_slice(&[0u8; 12]);
    for &(rt, area, height) in &rows {
        ver1.extend_from_slice(&pack_peak_record(rt, area, height, 1056));
    }

    let mut legacy = Vec::new();
    legacy.extend_from_slice(&2i32.to_le_bytes());
    legacy.extend_from_slice(&0i32.to_le_bytes());
    for &(rt, area, height) in &rows {
        legacy.extend_from_slice(&pack_peak_record(rt, area, height, 300));
    }

    for table_bytes in [&ver1, &legacy] {
        let peaks = parse_peak_table(table_bytes);
        assert_eq!(peaks.len(), 2);
        assert_eq!(
            (peaks[0].rt_min, peaks[0].area_pct, peaks[0].height),
            (Some(9.171), Some(6.0), Some(800.0))
        );
        assert_eq!(
            (peaks[1].rt_min, peaks[1].area_pct, peaks[1].height),
            (Some(10.88), Some(94.0), Some(9000.0))
        );
    }

    assert!(parse_peak_table(b"").is_empty());
    assert!(parse_peak_table(b"VER1").is_empty());
    let mut truncated = Vec::new();
    truncated.extend_from_slice(&1000i32.to_le_bytes());
    truncated.extend_from_slice(&[0u8; 44]);
    assert!(parse_peak_table(&truncated).is_empty());
}

#[test]
fn shimadzu_deltas_and_trace_sub_blocks_match_reference() {
    let sub1 = [0x05u8, 0x1E, 0x82, 0x21, 0x29, 0x3F, 0xF6];
    assert_eq!(decode_deltas(&sub1, 0).unwrap(), vec![5, 3, 300, 290]);
    assert_eq!(
        decode_deltas(&[0x6F, 0xFF, 0xFF, 0xFF], 0).unwrap(),
        vec![0x0FFF_FFFF]
    );
    assert_eq!(
        decode_deltas(&[0x05, 0x80, 0, 0, 0, 0], 30)
            .unwrap_err()
            .to_string(),
        "invalid Shimadzu .lcd data at byte 31: delta sign digit 8 exceeds 4-byte encoding"
    );
    assert_eq!(
        decode_deltas(&[0x05, 0x6F, 0xFF], 40).unwrap_err().kind(),
        Some(&Kind::Truncated { need: 4, have: 2 })
    );

    let stream = pack_trace_stream(500, &[&sub1, &[0x07]]);
    let (minutes, values) = parse_trace(&stream).unwrap();
    assert_eq!(values, vec![5, 3, 300, 290, 7]);
    for (i, &m) in minutes.iter().enumerate() {
        assert!((m - (i as f64 / 120.0)).abs() < 1e-12);
    }
}

proptest! {
    #[test]
    fn arbitrary_bytes_never_panic_the_stream_parsers(
        data in prop::collection::vec(any::<u8>(), 0..1024),
    ) {
        let _ = parse_properties(&data);
        let _ = parse_peak_table(&data);
        let _ = decode_deltas(&data, 0);
        let _ = parse_trace(&data);
        let text = String::from_utf8_lossy(&data);
        let _ = parse_filetime(Some(&text), Some(&text));
        let _ = parse_inj_vol(&text);
    }
}
