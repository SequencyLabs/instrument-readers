# sequency-instruments

This is a mirror of a folder in our internal codebase. While issues and PRs will be monitored, we won't accept direct contributions to this repository.

`sequency-instruments` parses binary analytical chemistry instrument files in pure Rust, with zero C dependencies and zero unsafe code. Python bindings are included in the `python` package and published to PyPI as `sequency-instruments`.

Each format is moving to one reader and two writers, as [the reader and writer contract](WRITERS.md) describes.

## Supported formats

The library extracts unified metadata, method settings, peak tables, and traces from eight file families:

- parses Shimadzu LabSolutions `.lcd` run files and `.lcm` method files stored in the OLE2 Compound File Binary Format, including `File Property` fields, `GUC.1.METHOD` mobile phases, flow, oven temperature, and gradients, `PDA.1.METHOD` wavelengths, `PT-*` peak tables, and delta-encoded chromatograms
- reads Bruker TopSpin NMR runs, including `acqus` and `procs` JCAMP-DX parameters, `BYTORDP` byte-order handling, `NC_proc` power-of-two scaling, and `1r` real spectra, and decodes a whole experiment directory into one typed document (`bruker::read_document`): the `fid` or `ser` as complex or real points by its `AQ_mod`, every processed spectrum of every `pdata/<procno>`, and every other file as a dropped file with its name. `bruker::read_dir`, `read_pdata` and `read_acqus` read through that document
- parses Agilent OpenLab CDS `.acaml` XML result sets and zipped `.dx` and `.rx` archives, including `Base/InjectionACAML` peaks and ChemStation `.CH` channels
- parses standalone Agilent ChemStation `.D` folders, `.ch` chromatograms, and `.ms` (`MSD1.MS`) total ion current traces
- parses ANDI Chromatography netCDF-3 `.cdf` files (CDF-1 and CDF-2)
- decodes Thermo Chromeleon 7 `SignHdr` `.raw` signal streams (`PtsLL2Df` blocks)
- reads Waters MassLynx `.raw` LC-MS directories (`_HEADER.TXT`, `_extern.inf`, `_FUNC*.IDX`, and 2-, 4-, 6-, and 8-byte `_FUNC*.DAT` traces)
- reads Newstyle (Qingbohua) NU3000 prep-HPLC XML datasets (`.Data`, `.FilterData`, `.icm` peaks, and `.sys` device metadata)

`export::jcamp_nmr` writes JCAMP-DX 6.0 NMR files from a neutral `document::NmrExperiment` that a reader builds. It writes a 1D FID as `NTUPLES NMR FID`, or as `XYDATA` when its points are real, and each processed spectrum as `XYDATA` or `NTUPLES NMR SPECTRUM`. Each array is written in full, as stored, with the factor that scales it. Parameters are typed numbers, closed-table nuclei, solvents and pulse programs, and a release name spelled from a UUID and numbers. A self-check parses every file again before returning it.

`document::NmrNd` is the neutral multidimensional NMR experiment: a `ser` over any number of indirect dimensions (`acqu2s`, `acqu3s`) and each part of each processed spectrum over its axes (`procs`, `proc2s`, `proc3s`). `export::jcamp_nmr_2d` writes a 2D `NmrNd` in the nD NMR form of JCAMP-DX 6.0: the `ser` as `NTUPLES nD NMR FID`, a real and an imaginary page per increment, and each quadrant of each processed spectrum (`2rr`, `2ri`, `2ir`, `2ii`) as `NTUPLES nD NMR SPECTRUM`, a page per F1 row. Both axes' frequencies, widths, offsets, sizes and nuclei, and the indirect dimension's `FnMODE` and acquisition scheme, go with them. The `ser` rows are evenly spaced in `T1`, so the draft's `SW1` formula gives `$F1 SW_h`. The Bruker reader builds an `NmrNd` for every 2D experiment. The writer withholds an experiment of three or more dimensions until a 3D writer exists.

`detect` identifies file formats from magic bytes and filenames. `minmax_bins` reduces a dense curve for plotting and keeps its narrow peaks.

## Rust usage

Add `sequency-instruments` to `Cargo.toml`:

```toml
[dependencies]
sequency-instruments = "0.2"
```

Read a single file with automatic format detection:

```rust
use std::fs;

let bytes = fs::read("sample.lcd")?;
let reading = sequency_instruments::read(Some("sample.lcd"), &bytes)?;
println!("technique={} peaks={} traces={}", reading.technique, reading.peaks.len(), reading.traces.len());
```

Read a multi-file bundle such as a Bruker NMR directory or an OpenLab result set:

```rust
let reading = sequency_instruments::bruker::read_dir(std::path::Path::new("10"))?;
for trace in &reading.traces {
    let preview = sequency_instruments::minmax_bins(&trace.points, 400);
    println!("{}: {} points", trace.label, preview.len());
}
```

## Python usage

Install the prebuilt wheel from PyPI:

```sh
pip install sequency-instruments
```

Parse a Shimadzu run from Python:

```python
from pathlib import Path
import sequency_instruments as si

data = Path("sample.lcd").read_bytes()
run = si.shimadzu_read_run(data)
print(run.sample_name, run.instrument, len(run.peaks))

for trace in si.shimadzu_chromatograms(data):
    print(trace.label, len(trace.points))
```

Format-specific helpers are also exported for OLE2 containers (`ole_layout`), Shimadzu `.lcd` and `.lcm` files (`shimadzu_read_run`, `shimadzu_read_lcm`, `shimadzu_deltas`, `shimadzu_chromatograms`), Bruker NMR files (`bruker_parse_acqus`, `bruker_read_pdata`, `bruker_read_dir`), and OpenLab archives (`openlab_parse_acaml`, `openlab_read_dx`, `openlab_parse_rx_peaks`). Version 0.2.0 removed the Python `detect`, `read` and `read_files`, the other single-format readers, `Trace.downsample_lttb`, `Trace.downsample_minmax` and `InstrumentReading.main_peak`, and the Rust `Trace::downsample_lttb`, `Trace::downsample_minmax` and `lttb`.

## Development

Run the Rust checks from the repository root:

```sh
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

Check or build the Python extension from the repository root:

```sh
cargo check --manifest-path python/Cargo.toml
maturin build --manifest-path python/Cargo.toml
```

## License

Dual-licensed under the [MIT License](LICENSE-MIT) and the [Apache License, Version 2.0](LICENSE-APACHE).
