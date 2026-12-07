//! Hashes what decides how the cleaner masks a file in Rust into `SEQUENCY_INSTRUMENTS_SOURCE`:
//! the `sequency-instruments` crate's manifest and sources, its readers among them, and every file
//! of this bridge's `src`. So the version of what the cleaner makes changes with its code
//! (`sequency_engine.masking.VERSION`). And it names the commit the API processor's deploy built it for, from
//! `SEQUENCY_DEPLOYED` (infra/runner/api-processor/deploy.sh), in `SEQUENCY_DEPLOYED`, empty for any other build, so a
//! cleaner built from a branch is never taken for the deployed one (`sequency_engine.clean.built_for_deploy`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const HASHED: [&str; 3] = ["../Cargo.toml", "../src", "src"];

fn files(path: &Path, found: &mut Vec<PathBuf>) -> io::Result<()> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            files(&entry?.path(), found)?;
        }
    } else {
        found.push(path.to_path_buf());
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut found = Vec::new();
    for path in HASHED {
        println!("cargo:rerun-if-changed={path}");
        files(Path::new(path), &mut found)?;
    }
    found.sort();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for file in found {
        let name = file.to_string_lossy().replace('\\', "/");
        for byte in name.bytes().chain([0]).chain(fs::read(&file)?) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    println!("cargo:rustc-env=SEQUENCY_INSTRUMENTS_SOURCE={hash:016x}");
    println!("cargo:rerun-if-env-changed=SEQUENCY_DEPLOYED");
    let deployed = std::env::var("SEQUENCY_DEPLOYED").unwrap_or_default();
    println!("cargo:rustc-env=SEQUENCY_DEPLOYED={deployed}");
    Ok(())
}
