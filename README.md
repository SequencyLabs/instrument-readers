# sequency-instruments

This is a mirror of a folder in our internal codebase. While issues and PRs will be monitored, we won't accept direct contributions to this repository.

`sequency-instruments` parses binary analytical chemistry instrument files in pure Rust, with zero C dependencies and zero unsafe code. Python bindings are included in the `python` package and published to PyPI as `sequency-instruments`. Each format is moving to one reader and two writers, as [the reader and writer contract](WRITERS.md) describes.

## Supported formats

The library extracts unified metadata, method settings, peak tables, and traces from these file families:

- parses Shimadzu LabSolutions `.lcd` run files and `.lcm` method files stored in the OLE2 Compound File Binary Format, including `File Property` fields, `GUC.1.METHOD` mobile phases, flow, oven temperature, and gradients, `PDA.1.METHOD` wavelengths, `PT-*` peak tables, and delta-encoded chromatograms
- reads Bruker TopSpin NMR runs, including `acqus` and `procs` JCAMP-DX parameters, `BYTORDP` byte-order handling, `NC_proc` power-of-two scaling, and `1r` real spectra, and decodes a whole experiment directory into one typed document (`bruker::read_document`): the `fid` or `ser` as complex or real points by its `AQ_mod`, every processed spectrum of every `pdata/<procno>`, and every other file as a dropped file with its name. `bruker::read_dir`, `read_pdata` and `read_acqus` read through that document
- parses Agilent OpenLab CDS `.acaml` XML result sets and zipped `.dx` and `.rx` archives, including `Base/InjectionACAML` peaks and ChemStation `.CH` channels
- parses standalone Agilent ChemStation `.D` folders, `.ch` chromatograms, and `.ms` (`MSD1.MS`) total ion current traces
- parses ANDI Chromatography netCDF-3 `.cdf` files (CDF-1 and CDF-2)
- decodes Thermo Chromeleon 7 `SignHdr` `.raw` signal streams (`PtsLL2Df` blocks)
- reads Waters MassLynx `.raw` LC-MS directories (`_HEADER.TXT`, `_extern.inf`, `_FUNC*.IDX`, and 2-, 4-, 6-, and 8-byte `_FUNC*.DAT` traces)
- reads Newstyle (Qingbohua) NU3000 prep-HPLC XML datasets (`.Data`, `.FilterData`, `.icm` peaks, and `.sys` device metadata)
- reads Agilent MassHunter `.d` folders. Its closed tables come from the English and Chinese 10.0.10305.x installs, and the cleaner masks only person fields such as the operator and login

The Bruker reader has been checked on TopSpin 3.5, 4.4 and 4.5 datasets. The binary files under `pdata/<n>/` (`t1_disp`, `t1elim`, `t1peaks`, `t1ints`, `intgap` and `int`) hold numbers only, never text. A closed table takes its values from a vendor manual, a vendor example dataset, or an open reader's code pinned to a commit, never from a lab's files or an open reader's test data.

`detect` identifies file formats from magic bytes and filenames. `minmax_bins` reduces a dense curve for plotting and keeps its narrow peaks.

## Rust usage

Add `sequency-instruments` to `Cargo.toml`:

```toml
[dependencies]
sequency-instruments = "0.2"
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
