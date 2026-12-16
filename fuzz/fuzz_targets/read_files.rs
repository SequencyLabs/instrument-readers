#![no_main]

use libfuzzer_sys::fuzz_target;
use sequency_instruments::read_files;
use sequency_instruments_fuzz::{borrowed, files};

fuzz_target!(|data: &[u8]| {
    if let Some(files) = files(data) {
        let _ = read_files(&borrowed(&files));
    }
});
