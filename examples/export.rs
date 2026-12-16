#![doc = "Reads an instrument file and writes it to its open format. Run: `cargo run --example export -- <file> <folder>`."]

use std::error::Error;
use std::path::Path;

use sequency_instruments::export::{ExportId, Stamp, write};
use sequency_instruments::read;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(path), Some(out)) = (args.next(), args.next()) else {
        return Err("usage: export <file> <output folder>".into());
    };
    let reading = read(Some(&path), &std::fs::read(&path)?)?;

    let id: ExportId = "prod_01h455vb4pex5vsknk084sn02q".parse()?;
    let stamp = Stamp::new(id, "Example Lab", "Example Owner")?;
    std::fs::create_dir_all(&out)?;
    for file in write(&reading, &stamp)? {
        let target = Path::new(&out).join(&file.name);
        std::fs::write(&target, &file.bytes)?;
        println!("wrote {}", target.display());
    }
    Ok(())
}
