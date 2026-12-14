#![no_main]

use libfuzzer_sys::fuzz_target;
use sequency_instruments::{detect, read, read_ranged, read_scan};
use sequency_instruments_fuzz::name;

fuzz_target!(|data: &[u8]| {
    let Some((&index, data)) = data.split_first() else {
        return;
    };
    let name = name(index);
    let _ = detect(Some(name), data);
    let _ = read(Some(name), data);
    let _ = read(None, data);
    let _ = read_ranged(Some(name), &mut &data[..]);
    let _ = read_scan(&mut &data[..], usize::from(index));
});
