#![allow(clippy::unwrap_used)]

use serde_json::Value;

type Files = Vec<(String, Vec<u8>)>;

pub(crate) fn goldens() -> [(&'static str, Files); 4] {
    [
        ("tests/andi", crate::andi_export::golden_cases()),
        ("tests/jcamp_nmr", crate::jcamp_nmr_export::golden_cases()),
        (
            "tests/jcamp_nmr_2d",
            crate::jcamp_nmr_2d_export::golden_cases(),
        ),
        (
            "tests/jcamp_spectrum",
            crate::jcamp_spectrum_export::golden_cases(),
        ),
    ]
    .map(|(dir, cases)| (dir, with_expected(cases)))
}

fn with_expected(cases: Vec<(String, Vec<u8>, Value)>) -> Files {
    let mut expected = serde_json::Map::new();
    let mut files = Vec::new();
    for (name, bytes, want) in cases {
        expected.insert(name.clone(), want);
        files.push((name, bytes));
    }
    let json = serde_json::to_string_pretty(&expected).unwrap() + "\n";
    files.push(("expected.json".to_owned(), json.into_bytes()));
    files
}

#[test]
fn goldens_are_current() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let stale: Vec<String> = goldens()
        .into_iter()
        .flat_map(|(dir, files)| {
            files
                .into_iter()
                .filter(move |(name, bytes)| {
                    std::fs::read(root.join(dir).join(name)).ok().as_deref()
                        != Some(bytes.as_slice())
                })
                .map(move |(name, _)| format!("{dir}/{name}"))
        })
        .collect();
    assert!(
        stale.is_empty(),
        "{stale:?} are stale: run `mise run generate` and commit the change"
    );
}
