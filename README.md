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
sequency-instruments = "1"
```

For Python, run this command:

```sh
pip install sequency-instruments
```

## License

You can use this library under the [MIT License](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE).
