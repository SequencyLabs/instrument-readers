#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use sequency_instruments::export::{ExportId, NameKind, Stamp, write};
use sequency_instruments::{read, read_files};
use sequency_instruments_fuzz::{borrowed, files, name};

static STAMP: LazyLock<Stamp> = LazyLock::new(|| {
    let id = ExportId::release_name(NameKind::Product, 1, &[]);
    Stamp::new(id, "Fuzz Lab", "Fuzz Owner").expect("a valid stamp")
});

fuzz_target!(|data: &[u8]| {
    if let Some((&index, rest)) = data.split_first() {
        if let Ok(reading) = read(Some(name(index)), rest) {
            let _ = write(&reading, &STAMP);
        }
    }
    if let Some(files) = files(data) {
        if let Ok(reading) = read_files(&borrowed(&files)) {
            let _ = write(&reading, &STAMP);
        }
    }
});
