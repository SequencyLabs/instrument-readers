//! Walking an `MSProfile.bin` by its scans, as its layout check does (`written::signal`).

#![allow(clippy::unwrap_used)]

use sequency_instruments::masshunter::{PROFILE_HEADER, profile_blocks};

/// A run-length-encoded scan of `points` points, at a flight-time step of 0.25, holding `stream`.
fn scan(points: u32, stream: &[i32]) -> Vec<u8> {
    [
        &18_472.0f64.to_le_bytes()[..],
        &0.25f64.to_le_bytes(),
        &(points | 0x90 << 24).to_le_bytes(),
        &0i32.to_le_bytes(),
        &stream
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    ]
    .concat()
}

/// Each scan ends where the next of its step and point count starts, even one that leaves its last zeros out, and the last where the file
/// does; a scan that is not run-length encoded, or whose stream gives more points than its scan has, is where the walk
/// stops.
#[test]
fn a_profile_is_walked_scan_by_scan_and_one_that_cannot_be_is_not() {
    let full = scan(6, &[7, 0, 9, 1, 2, 3]);
    let short = scan(6, &[7, -(2 * 4 + 3), 5]);
    let data = [&[0; PROFILE_HEADER][..], &short, &full, &short].concat();
    let ends = [
        short.len(),
        short.len() + full.len(),
        data.len() - PROFILE_HEADER,
    ];
    assert_eq!(
        profile_blocks(&data),
        Ok(vec![
            (PROFILE_HEADER, PROFILE_HEADER + ends[0]),
            (PROFILE_HEADER + ends[0], PROFILE_HEADER + ends[1]),
            (PROFILE_HEADER + ends[1], data.len()),
        ])
    );
    let mut unencoded = data.clone();
    unencoded[PROFILE_HEADER + 19] = 0;
    assert_eq!(profile_blocks(&unencoded), Err(PROFILE_HEADER));
    let over = [&[0; PROFILE_HEADER][..], &scan(2, &[1, 2, 3])].concat();
    assert_eq!(profile_blocks(&over), Err(PROFILE_HEADER));
}
