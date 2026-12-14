#![allow(clippy::unwrap_used)]

use serde_json::Value;

type Files = Vec<(String, Vec<u8>)>;

fn goldens() -> [(&'static str, Files); 4] {
    [
        ("tests/andi", super::andi_export::golden_cases()),
        ("tests/jcamp_nmr", super::jcamp_nmr_export::golden_cases()),
        (
            "tests/jcamp_nmr_2d",
            super::jcamp_nmr_2d_export::golden_cases(),
        ),
        (
            "tests/jcamp_spectrum",
            super::jcamp_spectrum_export::golden_cases(),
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
    let write = std::env::var_os("WRITE_GOLDENS").is_some();
    let mut stale = Vec::new();
    for (dir, files) in goldens() {
        for (name, bytes) in files {
            let path = std::path::Path::new(dir).join(&name);
            if std::fs::read(&path).ok().as_deref() == Some(bytes.as_slice()) {
                continue;
            }
            if write {
                std::fs::write(&path, bytes).unwrap();
            } else {
                stale.push(format!("{dir}/{name}"));
            }
        }
    }
    assert!(
        stale.is_empty(),
        "{stale:?} are stale: run `mise run generate` and commit the change"
    );
}
