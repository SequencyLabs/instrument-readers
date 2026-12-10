#[allow(dead_code, unused_imports)]
#[path = "../tests/readers/andi_export.rs"]
mod andi_export;
#[path = "../tests/readers/goldens.rs"]
mod goldens;
#[allow(dead_code, unused_imports)]
#[path = "../tests/readers/jcamp_nmr_2d_export.rs"]
mod jcamp_nmr_2d_export;
#[allow(dead_code, unused_imports)]
#[path = "../tests/readers/jcamp_nmr_export.rs"]
mod jcamp_nmr_export;
#[allow(dead_code, unused_imports)]
#[path = "../tests/readers/jcamp_spectrum_export.rs"]
mod jcamp_spectrum_export;

fn main() -> Result<(), String> {
    let package = std::env::var("CARGO_MANIFEST_DIR")
        .map_err(|e| format!("CARGO_MANIFEST_DIR: {e}; run it with cargo run"))?;
    std::env::set_current_dir(&package).map_err(|e| format!("cd {package}: {e}"))?;
    for (name, files) in goldens::goldens() {
        let dir = std::path::Path::new(name);
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        for (name, bytes) in files {
            let path = dir.join(name);
            std::fs::write(&path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
        }
        println!("wrote crates/sequency-instruments/{name}");
    }
    Ok(())
}
