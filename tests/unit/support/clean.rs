#![allow(clippy::unwrap_used)]

use sequency_instruments::written::{self, measure};

pub(crate) fn clean_and_verify(files: &[(&str, &[u8])]) -> Vec<Vec<u8>> {
    let out = written::clean(files).unwrap();
    let shipped: Vec<measure::Shipped<'_>> = files
        .iter()
        .enumerate()
        .map(|(i, &(path, lab))| measure::Shipped {
            lab,
            path,
            copy: out
                .iter()
                .find(|c| c.index == i)
                .and_then(|c| c.changed.as_deref()),
        })
        .collect();
    let diffs = measure::changed(&shipped).unwrap();
    assert!(diffs.is_empty(), "measure::changed flagged: {diffs:?}");

    let cleaned: Vec<Vec<u8>> = files
        .iter()
        .enumerate()
        .map(|(i, &(_, lab))| {
            out.iter()
                .find(|c| c.index == i)
                .and_then(|c| c.changed.clone())
                .unwrap_or_else(|| lab.to_vec())
        })
        .collect();

    let second_in: Vec<(&str, &[u8])> = files
        .iter()
        .zip(&cleaned)
        .map(|(&(p, _), b)| (p, b.as_slice()))
        .collect();
    for (cf, &(path, _)) in written::clean(&second_in).unwrap().iter().zip(files) {
        assert!(cf.changed.is_none(), "clean not idempotent for {path}");
    }
    cleaned
}
