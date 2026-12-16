#![doc = "Reads an instrument file and prints what it holds. Run: `cargo run --example read -- <file>`."]

use std::error::Error;

use sequency_instruments::read;

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args().nth(1).ok_or("usage: read <file>")?;
    let bytes = std::fs::read(&path)?;
    let reading = read(Some(&path), &bytes)?;

    println!("format:    {}", reading.vendor_format.name());
    println!("technique: {}", reading.technique);
    if let Some(sample) = &reading.sample_name {
        println!("sample:    {sample}");
    }
    if let Some(acquired) = &reading.acquired_at {
        println!("acquired:  {acquired}");
    }
    for trace in &reading.traces {
        println!(
            "trace:     {} ({} points, {} by {})",
            trace.label,
            trace.points.len(),
            trace.x_unit,
            trace.y_unit
        );
    }
    for peak in &reading.peaks {
        let at = peak.rt_min.or(peak.x).unwrap_or(f64::NAN);
        println!("peak:      at {at:.3}, area {:?}", peak.area);
    }
    Ok(())
}
