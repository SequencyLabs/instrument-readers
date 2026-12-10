#![allow(clippy::unwrap_used)]

use sequency_instruments::masshunter::{
    AGILENT_HEADER_LEN as PROFILE_HEADER, MSPROFILE_TYPE, profile_blocks,
};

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

#[test]
fn a_profile_is_walked_scan_by_scan_and_one_that_cannot_be_is_not() {
    let full = scan(6, &[7, 0, 9, 1, 2, 3]);
    let short = scan(6, &[7, -(2 * 4 + 3), 5]);
    let data = [&header()[..], &short, &full, &short].concat();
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
    let over = [&header()[..], &scan(2, &[1, 2, 3])].concat();
    assert_eq!(profile_blocks(&over), Err(PROFILE_HEADER));
    let mut untyped = data;
    untyped[..2].fill(0);
    assert_eq!(profile_blocks(&untyped), Err(0));
}

fn header() -> [u8; PROFILE_HEADER] {
    let mut header = [0; PROFILE_HEADER];
    header[..2].copy_from_slice(&MSPROFILE_TYPE);
    header
}
