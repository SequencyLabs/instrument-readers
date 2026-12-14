# sequency-instruments

This repository is a mirror of a folder in our internal codebase. We monitor issues and pull requests. We do not accept direct contributions.

This library reads files from analytical chemistry instruments. It is pure Rust. It has no C dependencies and no unsafe code.

## Formats

- Agilent ChemStation, OpenLab CDS and MassHunter
- ANDI chromatography netCDF
- Bruker TopSpin NMR
- MestReNova
- Newstyle NU3000
- Shimadzu LabSolutions
- Thermo Chromeleon, Finnigan and OMNIC
- UV-Vis spectrophotometer exports
- Waters MassLynx

## Install

For Rust, add this line to `Cargo.toml`:

```toml
sequency-instruments = "2"
```

For Python, run this command:

```sh
pip install sequency-instruments
```

## Use

Rust:

```rust
let bytes = std::fs::read("run.cdf")?;
let reading = sequency_instruments::read(Some("run.cdf"), &bytes)?;
println!("{} with {} traces", reading.technique, reading.traces.len());
```

Python:

```python
import sequency_instruments as si

with open("run.cdf", "rb") as f:
    reading = si.read("run.cdf", f.read())
print(reading.technique, len(reading.traces))
```

The [API documentation](https://docs.rs/sequency-instruments) lists all functions and formats.

## License

You can use this library under the [MIT License](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE).
