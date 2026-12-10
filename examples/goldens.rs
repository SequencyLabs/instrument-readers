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
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for (name, files) in goldens::goldens() {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        for (name, bytes) in files {
            let path = dir.join(name);
            std::fs::write(&path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
        }
        println!("wrote crates/sequency-instruments/{name}");
    }
    Ok(())
}
