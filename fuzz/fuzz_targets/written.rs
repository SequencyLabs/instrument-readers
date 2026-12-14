#![no_main]

use libfuzzer_sys::fuzz_target;
use sequency_instruments::written::{self, Format, clean, format_of, measure, pack, unpack};
use sequency_instruments_fuzz::{borrowed, files};

fuzz_target!(|data: &[u8]| {
    let Some(files) = files(data) else { return };
    let files = borrowed(&files);
    let sniffed: Vec<_> = files.iter().map(|&(p, d)| (p, Some(d))).collect();
    let _ = format_of(&sniffed);
    for &(path, data) in &files {
        for format in Format::ALL {
            let _ = written::read(format, path, data);
        }
        let _ = measure::measured(&files, path);
    }
    let _ = unpack(&files);
    let _ = pack(&files);
    if let Ok(cleaned) = clean(&files) {
        let shipped: Vec<_> = cleaned
            .iter()
            .map(|c| {
                let (path, lab) = files[c.index];
                measure::Shipped {
                    path,
                    lab,
                    copy: Some(c.changed.as_deref().unwrap_or(lab)),
                }
            })
            .collect();
        let _ = measure::changed(&shipped);
    }
});
