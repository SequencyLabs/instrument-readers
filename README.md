# sequency-instruments

This repository is a mirror of a folder in our internal codebase. We monitor issues and pull requests. We do not accept direct contributions.

This library reads files from analytical chemistry instruments. It is pure Rust. It has no C dependencies and no unsafe code.

## Install and read a run

Add `sequency-instruments = "2"` to Cargo.toml for Rust.

```rust
let bytes = std::fs::read("run.cdf")?;
let reading = sequency_instruments::read(Some("run.cdf"), &bytes)?;
println!("{} with {} traces", reading.technique, reading.traces.len());
```

For Python, run `pip install sequency-instruments`.

```python
import sequency_instruments as si

with open("run.cdf", "rb") as f:
    reading = si.read("run.cdf", f.read())
print(reading.technique, len(reading.traces))
```

The [API documentation](https://docs.rs/sequency-instruments) lists all functions and formats.

## License

You can use this library under the [MIT License](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE).
