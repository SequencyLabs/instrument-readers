//! JCAMP-DX 6.0 writer for a 2D NMR experiment: the acquired `ser` as `NTUPLES nD NMR FID` and each quadrant of
//! each processed spectrum as `NTUPLES nD NMR SPECTRUM`, written from a neutral [`NmrNd`] with one
//! indirect dimension. It withholds an experiment of any other dimension count ([`Withheld::Dimensions`]).
//!
//! The layout follows "README for the JCAMP-DX nD-NMR test file round robin" (`http://www.jcamp-dx.org/drafts/readme.pdf`),
//! the draft that describes JCAMP-DX 6.0 for 2D NMR: `##NUM DIM= 2`; `##.ACQUISITION SCHEME` when the draft has a
//! term for the [`FnMode`]; an attribute table whose independent variables are `T1, T2` for a FID and `F1, F2` for a
//! spectrum, with `##.NUCLEUS` per axis and one `##FIRST` and `##LAST` entry per column, blank for the dependent
//! variables, whose firsts are in the pages; then one `##PAGE= T1=` or `##PAGE= F1=` per row, each with its own
//! `##FIRST` and a `(T2++(R..R)), PROFILE` or `(F2++(Y..Y)), PROFILE` data table.
//!
//! A `ser`'s rows are evenly spaced in `T1`, row `k` at `k / (n * SW_h)`, where `SW_h` is the indirect dimension's
//! spectral width and `n` the draft's `n` for its [`FnMode`] ([`sw1_n`]). So the draft's
//! `SW1 = (VAR_DIM_T1 - 1) / (n * (LAST_T1 - FIRST_T1))` gives back `SW_h`. For States and States-TPPI these `T1`
//! values are nominal: the acquisition runs rows `2j` and `2j + 1` at one `d0`, and the even spacing is what the draft's
//! formula needs. An echo-antiecho or undefined experiment is withheld ([`Withheld::UnsourcedTiming`]), since no cited
//! source gives its row timing. The draft does not say how a FID row's imaginary
//! values pair with its real ones. This writer gives each row a real page and then an imaginary page,
//! `(T2++(I..I))`, at the same `T1`, as the 1D FID pairs its pages, and gives each page its `##NPOINTS` as the 1D
//! writer does.
//!
//! The writer is clean by construction, as [`crate::export::jcamp_nmr`] is: every label value is a finite number, a
//! constant of this module or of the closed tables ([`Nucleus`], [`FnMode`] and the 1D tables), or the
//! [`ExportId`]. Each point prints as stored, in its stored type's shortest positional form ([`Points`]), with the
//! factor that scales it to the vendor's intensity. The file passes the self-check every JCAMP-DX writer shares
//! ([`jcamp::self_check`]), which also holds it to the data blocks and points its `##VAR_DIM` declares, or it is
//! withheld.
//!
//! The arrays are row-major with F1 slowest ([`Ser`], [`Quadrant`]): row `k` of a `ser` is the `k`th increment as the
//! file stores it, and row `k` of a processed quadrant is the `k`th F1 point, high frequency first, after the reader
//! has untiled the file's `XDIM` submatrices. That is the order nmrglue 0.12 gives both (commit `f4a2c1f3cbb499e6b9d91d38cb5355776fe0b047`,
//! `nmrglue/fileio/bruker.py`): `guess_shape` sizes a `ser` as `TD` of `acqu2s` rows of `TD` of `acqus` values,
//! each row padded to 1024 bytes, and `reorder_submatrix` places submatrix `n` of a `2rr` at the `n`th index of
//! `np.ndindex` over the grid of submatrices, so the last axis, F2, varies fastest.

use crate::document::{
    Entry, FnMode, IndirectAxis, NmrNd, Nucleus, Points, Quadrant, Ser, Source, SpectrumNd,
};
use crate::export::OpenFile;
use crate::export::id::ExportId;
use crate::export::jcamp::{
    self, Allowed, Labels, Pages, Writer, format_f64, optional, parse_number, point_text,
};
use crate::export::jcamp_nmr::{
    Withheld, check_axis, check_factor, frequency_at, is_nucleus, is_pulse_program, is_solvent,
    optional_number, scaled, write_axis, write_header, write_params,
};

/// File name of the acquired `ser` this module writes.
pub const SER_NAME: &str = "ser.jdx";

/// File name of quadrant `q` of an experiment's `n`th processed spectrum, counting from 1: `spectrum-1-rr.jdx`.
#[must_use]
pub fn spectrum_name(n: usize, q: &Quadrant) -> String {
    format!("spectrum-{n}-{}.jdx", q.suffix())
}

/// Writes the `ser` and every quadrant of every processed spectrum, named [`SER_NAME`] and [`spectrum_name`].
/// Withholds the whole experiment when it has none of them, or when any file cannot be written or fails its check.
pub fn write(experiment: &NmrNd, id: &ExportId) -> Result<Vec<OpenFile>, Withheld> {
    only_indirect(experiment)?;
    let mut out = Vec::new();
    if let Some(ser) = &experiment.ser {
        out.push(OpenFile {
            name: SER_NAME.to_owned(),
            bytes: write_ser(ser, experiment, id)?,
        });
    }
    for (i, spectrum) in experiment.spectra.iter().enumerate() {
        for q in &spectrum.quadrants {
            out.push(OpenFile {
                name: spectrum_name(i + 1, q),
                bytes: write_quadrant(spectrum, q, experiment, id)?,
            });
        }
    }
    if out.is_empty() {
        return Err(Withheld::NoData);
    }
    Ok(out)
}

/// Checks a `rows` by `columns` array and returns `columns`.
fn check_grid(rows: usize, values: &[&Points]) -> Result<usize, Withheld> {
    let len = values[0].len();
    if rows == 0 || len == 0 {
        return Err(Withheld::EmptyArray);
    }
    if !len.is_multiple_of(rows) || values.iter().any(|v| v.len() != len) {
        return Err(Withheld::LengthMismatch);
    }
    if !values.iter().all(|v| v.all_finite()) {
        return Err(Withheld::NotFinite);
    }
    Ok(len / rows)
}

fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

fn write_nuclei(w: &mut Writer, indirect: &IndirectAxis, direct: Option<Nucleus>) {
    if let (Some(f1), Some(f2)) = (indirect.nucleus, direct) {
        w.label(".NUCLEUS", &format!("{}, {}", f1.as_str(), f2.as_str()));
    }
}

/// "README for the JCAMP-DX nD-NMR test file round robin", the draft this module follows.
const ROUND_ROBIN: Source = Source::Standard(
    "README for the JCAMP-DX nD-NMR test file round robin, http://www.jcamp-dx.org/drafts/readme.pdf",
);

/// The draft's `##.ACQUISITION SCHEME` term for `mode`: `NOT PHASE SENSITIVE` for QF, the one mode Bruker lists as
/// phase insensitive ([`FnMode`]), or the phase-sensitive technique the draft names, `STATES`, `TPPI` or
/// `TPPI-STATES`. `None` for QSEQ, echo-antiecho and undefined: QSEQ is phase sensitive, but the draft names no such
/// technique, and has no term for the other two.
#[must_use]
pub const fn acquisition_scheme(mode: FnMode) -> Option<Entry<&'static str>> {
    let term = match mode {
        FnMode::Qf => "NOT PHASE SENSITIVE",
        FnMode::Tppi => "TPPI",
        FnMode::States => "STATES",
        FnMode::StatesTppi => "TPPI-STATES",
        FnMode::Qseq | FnMode::EchoAntiecho | FnMode::Undefined => return None,
    };
    Some(Entry::new(term, ROUND_ROBIN))
}

/// Bruker's account of how each `FnMODE` steps the indirect evolution time, from which [`sw1_n`] follows.
///
/// The parameter `IN0` is `1 / (ND0 * SW_h)` in every mode: "Acquisition Commands and Parameters", version 014,
/// `SW`, gives `SWH(F1) = 1 / (ND0 * IN0)`. How `mc` spends it differs by mode, in "Pulse Programming", TopSpin 2.1
/// version 2.1.1 (January 28, 2008), section 5.1, "The mc macro statement in 2D", pages 89 to 94: for QSEQ and TPPI
/// "the value for the delay increment is divided by 2 during run time" and `id0` runs after every FID; for States
/// and States-TPPI `id0` runs in the outer loop, after every second FID; for QF it creates one loop with `id0` after
/// every FID.
const BRUKER_MC: Source = Source::VendorDoc(
    "Bruker BioSpin, Pulse Programming, TopSpin 2.1 version 2.1.1, January 28, 2008, section 5.1, The mc macro \
     statement in 2D, pages 89 to 94; Acquisition Commands and Parameters, version 014, SW and ND0",
);

/// The draft's `n` in `SW1 = (VAR_DIM_T1 - 1) / (n * (LAST_T1 - FIRST_T1))`, "1 or 2, depending on the pulse
/// experiment": the rows Bruker's `mc` acquires for each `1 / SW_h` of evolution time, as `BRUKER_MC` cites. QF
/// steps `ND0 * IN0 = 1 / SW_h` after every row, so 1. QSEQ and TPPI step half of that after every row, and States
/// and States-TPPI step all of it after every second row, so 2.
///
/// `None` for echo-antiecho and undefined. For echo-antiecho, the manual says only that `mc` "creates two loops" and
/// runs the clause's first argument in the inner loop and its second in the outer loop; it shows no expansion, so where
/// `id0` runs depends on the pulse program, and nmrglue 0.12 (`add_axis_to_udic`) only names the mode. Undefined means
/// the pulse program has no `mc` statement and processing falls back to `MC2` (page 90), so the mode is unknown. The
/// writer withholds both ([`Withheld::UnsourcedTiming`]).
#[must_use]
pub const fn sw1_n(mode: FnMode) -> Option<Entry<u32>> {
    let n = match mode {
        FnMode::Qf => 1,
        FnMode::Qseq | FnMode::Tppi | FnMode::States | FnMode::StatesTppi => 2,
        FnMode::EchoAntiecho | FnMode::Undefined => return None,
    };
    Some(Entry::new(n, BRUKER_MC))
}

/// Writes `##NUM DIM` and the acquisition scheme of the indirect dimension.
fn write_dims(w: &mut Writer, a: &IndirectAxis) {
    w.number("NUM DIM", 2.0);
    if let Some(scheme) = acquisition_scheme(a.fn_mode) {
        w.label(".ACQUISITION SCHEME", scheme.value);
    }
}

fn write_indirect(w: &mut Writer, a: &IndirectAxis) {
    optional_number(w, "$F1 SFO1", a.observe_mhz);
    w.number("$F1 SW_h", a.spectral_width_hz);
    optional_number(w, "$F1 O1", a.transmitter_offset_hz);
    w.number("$F1 FnMODE", a.fn_mode.code() as f64);
}

/// Writes an attribute table's `##FIRST` or `##LAST`: a number for each independent variable, then a blank entry
/// for each of the `dependent` variables, as the draft writes `##LAST= LAST_T1, LAST_T2, ,`.
fn bounds(w: &mut Writer, label: &str, values: [f64; 2], dependent: usize) -> Result<(), Withheld> {
    if !values.iter().all(|v| v.is_finite()) {
        return Err(Withheld::NotFinite);
    }
    let mut text = format!("{}, {},", format_f64(values[0]), format_f64(values[1]));
    for _ in 1..dependent {
        text.push_str(" ,");
    }
    w.label(label, &text);
    Ok(())
}

/// The one indirect dimension of a 2D experiment, with a positive spectral width and a sourced `n` ([`sw1_n`]).
fn only_indirect(experiment: &NmrNd) -> Result<(&IndirectAxis, u32), Withheld> {
    let [axis] = experiment.indirect.as_slice() else {
        return Err(Withheld::Dimensions);
    };
    if !positive(axis.spectral_width_hz) {
        return Err(Withheld::InvalidAxis);
    }
    let n = sw1_n(axis.fn_mode).ok_or(Withheld::UnsourcedTiming)?;
    Ok((axis, n.value))
}

/// Writes a `ser` as `NTUPLES nD NMR FID`: per row a real page and an imaginary page at its `T1`.
pub fn write_ser(ser: &Ser, experiment: &NmrNd, id: &ExportId) -> Result<Vec<u8>, Withheld> {
    let (axis, sw1_n) = only_indirect(experiment)?;
    let rows = axis.size;
    let n = check_grid(rows, &[&ser.real, &ser.imag])?;
    check_factor(ser.factor)?;
    if !positive(ser.dwell_s) {
        return Err(Withheld::InvalidAxis);
    }
    let f = ser.factor;
    let step = 1.0 / (f64::from(sw1_n) * axis.spectral_width_hz);
    let t1 = |k: usize| k as f64 * step;
    let mut w = Writer::new();
    write_header(&mut w, id, "nD NMR FID", "NTUPLES");
    write_dims(&mut w, axis);
    write_params(&mut w, &experiment.params, experiment.params.observe_mhz);
    w.number("$TD", 2.0 * n as f64);
    write_indirect(&mut w, axis);
    w.number("$F1 TD", rows as f64);
    w.label("NTUPLES", "nD NMR FID");
    w.label("VAR_NAME", "TIME1, TIME2, FID/REAL, FID/IMAG");
    w.label("SYMBOL", "T1, T2, R, I");
    write_nuclei(&mut w, axis, experiment.params.nucleus);
    w.label("VAR_TYPE", "INDEPENDENT, INDEPENDENT, DEPENDENT, DEPENDENT");
    w.label("VAR_FORM", "AFFN, AFFN, AFFN, AFFN");
    w.numbers("VAR_DIM", &[rows as f64, n as f64, n as f64, n as f64]);
    w.label(
        "UNITS",
        "SECONDS, SECONDS, ARBITRARY UNITS, ARBITRARY UNITS",
    );
    bounds(&mut w, "FIRST", [0.0, 0.0], 2)?;
    bounds(
        &mut w,
        "LAST",
        [t1(rows - 1), (n - 1) as f64 * ser.dwell_s],
        2,
    )?;
    w.numbers("FACTOR", &[1.0, ser.dwell_s, f, f]);
    for k in 0..rows {
        let page = format!("T1={}", format_f64(t1(k)));
        let first = [
            t1(k),
            0.0,
            scaled(&ser.real, k * n, f)?,
            scaled(&ser.imag, k * n, f)?,
        ];
        for (values, table) in [
            (&ser.real, "(T2++(R..R)), PROFILE"),
            (&ser.imag, "(T2++(I..I)), PROFILE"),
        ] {
            w.label("PAGE", &page);
            w.numbers("FIRST", &first);
            w.number("NPOINTS", n as f64);
            w.label("DATA TABLE", table);
            w.data(n, |i| i as f64, |i| point_text(values, k * n + i));
        }
    }
    w.label("END NTUPLES", "nD NMR FID");
    w.label("END", "");
    finish(w, id)
}

/// Writes one quadrant of a 2D processed spectrum as `NTUPLES nD NMR SPECTRUM`: one page per F1 row.
pub fn write_quadrant(
    spectrum: &SpectrumNd,
    q: &Quadrant,
    experiment: &NmrNd,
    id: &ExportId,
) -> Result<Vec<u8>, Withheld> {
    let (indirect, _) = only_indirect(experiment)?;
    let [f2, f1] = spectrum.axes.as_slice() else {
        return Err(Withheld::Dimensions);
    };
    if q.parts.len() != 2 {
        return Err(Withheld::Dimensions);
    }
    if spectrum
        .quadrants
        .iter()
        .filter(|o| o.parts == q.parts)
        .count()
        > 1
    {
        return Err(Withheld::DuplicatePart);
    }
    let rows = f1.size;
    let n = check_grid(rows, &[&q.values])?;
    if n != f2.size {
        return Err(Withheld::LengthMismatch);
    }
    check_factor(spectrum.factor)?;
    check_axis(f1)?;
    check_axis(f2)?;
    let last = [frequency_at(f1, rows - 1), frequency_at(f2, n - 1)];
    let f = spectrum.factor;
    let mut w = Writer::new();
    write_header(&mut w, id, "nD NMR SPECTRUM", "NTUPLES");
    write_dims(&mut w, indirect);
    write_params(&mut w, &experiment.params, Some(f2.reference_mhz));
    write_indirect(&mut w, indirect);
    w.label("$QUADRANT", &q.suffix().to_uppercase());
    write_axis(&mut w, "$", f2);
    write_axis(&mut w, "$F1 ", f1);
    w.label("NTUPLES", "nD NMR SPECTRUM");
    w.label("VAR_NAME", "FREQUENCY1, FREQUENCY2, SPECTRUM");
    w.label("SYMBOL", "F1, F2, Y");
    write_nuclei(&mut w, indirect, experiment.params.nucleus);
    w.label("VAR_TYPE", "INDEPENDENT, INDEPENDENT, DEPENDENT");
    w.label("VAR_FORM", "AFFN, AFFN, AFFN");
    w.numbers("VAR_DIM", &[rows as f64, n as f64, n as f64]);
    w.label("UNITS", "HZ, HZ, ARBITRARY UNITS");
    bounds(&mut w, "FIRST", [f1.first_hz, f2.first_hz], 1)?;
    bounds(&mut w, "LAST", last, 1)?;
    w.numbers("FACTOR", &[1.0, 1.0, f]);
    for k in 0..rows {
        let row_hz = frequency_at(f1, k);
        w.label("PAGE", &format!("F1={}", format_f64(row_hz)));
        w.numbers(
            "FIRST",
            &[row_hz, f2.first_hz, scaled(&q.values, k * n, f)?],
        );
        w.number("NPOINTS", n as f64);
        w.label("DATA TABLE", "(F2++(Y..Y)), PROFILE");
        w.data(
            n,
            |i| frequency_at(f2, i),
            |i| point_text(&q.values, k * n + i),
        );
    }
    w.label("END NTUPLES", "nD NMR SPECTRUM");
    w.label("END", "");
    finish(w, id)
}

fn finish(w: Writer, id: &ExportId) -> Result<Vec<u8>, Withheld> {
    let bytes = w.finish().ok_or(Withheld::NotFinite)?;
    self_check(&bytes, id)?;
    Ok(bytes)
}

/// A `##PAGE` value: `T1=` or `F1=` and a number.
fn is_page(value: &str) -> bool {
    value
        .strip_prefix("T1=")
        .or_else(|| value.strip_prefix("F1="))
        .and_then(parse_number)
        .is_some()
}

/// Two nuclei from the closed table, `F1, F2`.
fn is_nucleus_pair(value: &str) -> bool {
    value
        .split_once(", ")
        .is_some_and(|(a, b)| Nucleus::from_table(a).is_some() && Nucleus::from_table(b).is_some())
}

/// An attribute table's `##FIRST` or `##LAST`: two numbers, then one or two blank entries ([`bounds`]).
fn is_bounds(value: &str) -> bool {
    let (numbers, blanks) = match value.split_once(", ") {
        Some((a, rest)) => match rest.split_once(',') {
            Some((b, blanks)) => ([a, b], blanks),
            None => return false,
        },
        None => return false,
    };
    numbers.iter().all(|v| parse_number(v).is_some()) && matches!(blanks, "" | " ,")
}

/// A page's `##FIRST`, numbers alone, or the attribute table's ([`is_bounds`]).
fn is_first(value: &str) -> bool {
    is_bounds(value) || value.split(", ").all(|v| parse_number(v).is_some())
}

/// A `FnMODE` code this writer writes: one with a sourced row timing ([`sw1_n`]).
fn is_fn_mode(value: &str) -> bool {
    parse_number(value)
        .filter(|v| v.fract() == 0.0)
        .and_then(|v| FnMode::from_code(v as i64))
        .is_some_and(|m| sw1_n(m).is_some())
}

/// A `##.ACQUISITION SCHEME` term [`acquisition_scheme`] gives some mode.
fn is_scheme(value: &str) -> bool {
    FnMode::ALL
        .into_iter()
        .filter_map(acquisition_scheme)
        .any(|e| e.value == value)
}

/// A `ser` holds a real and an imaginary page per increment (`##VAR_DIM= rows, n, n, n`); a quadrant one page per
/// row (`##VAR_DIM= rows, n, n`). Each page holds `n` points.
fn pages_2d(dims: &[usize]) -> Option<Pages> {
    match *dims {
        [rows, t2, r, i] if t2 == r && r == i => Some(Pages {
            blocks: rows.checked_mul(2)?,
            points: t2,
        }),
        [rows, f2, y] if f2 == y => Some(Pages {
            blocks: rows,
            points: f2,
        }),
        _ => None,
    }
}

const DATA_TYPES: &[&str] = &["nD NMR FID", "nD NMR SPECTRUM"];

/// Every label this module writes, and what its value may be. Labels may come in any order and repeat, as a page's
/// do; `##TITLE=` and `##END=` are checked for every file.
const LABELS: Labels = Labels {
    ordered: false,
    pages: pages_2d,
    list: &[
        optional("TITLE", Allowed::Id),
        optional("JCAMP-DX", Allowed::Const(&["6.00"])),
        optional("DATA TYPE", Allowed::Const(DATA_TYPES)),
        optional("DATA CLASS", Allowed::Const(&["NTUPLES"])),
        optional("ORIGIN", Allowed::Const(&[jcamp::ORIGIN])),
        optional("OWNER", Allowed::Const(&[jcamp::OWNER])),
        optional("NUM DIM", Allowed::Const(&["2"])),
        optional(".ACQUISITION SCHEME", Allowed::Check(is_scheme)),
        optional(".OBSERVE NUCLEUS", Allowed::Check(is_nucleus)),
        optional(".OBSERVE FREQUENCY", Allowed::Number),
        optional(".SOLVENT NAME", Allowed::Check(is_solvent)),
        optional(".PULSE SEQUENCE", Allowed::Check(is_pulse_program)),
        optional("$TE", Allowed::Number),
        optional("$SFO1", Allowed::Number),
        optional("$BF1", Allowed::Number),
        optional("$SW_h", Allowed::Number),
        optional("$O1", Allowed::Number),
        optional("$GRPDLY", Allowed::Number),
        optional("$DECIM", Allowed::Number),
        optional("$DSPFVS", Allowed::Number),
        optional("$NS", Allowed::Number),
        optional("$DS", Allowed::Number),
        optional("$RG", Allowed::Number),
        optional("$D1", Allowed::Number),
        optional("$TD", Allowed::Number),
        optional("$SF", Allowed::Number),
        optional("$OFFSET", Allowed::Number),
        optional("$SW_p", Allowed::Number),
        optional("$SI", Allowed::Number),
        optional("$F1 SFO1", Allowed::Number),
        optional("$F1 SW_h", Allowed::Number),
        optional("$F1 O1", Allowed::Number),
        optional("$F1 FnMODE", Allowed::Check(is_fn_mode)),
        optional("$F1 TD", Allowed::Number),
        optional("$F1 SF", Allowed::Number),
        optional("$F1 OFFSET", Allowed::Number),
        optional("$F1 SW_p", Allowed::Number),
        optional("$F1 SI", Allowed::Number),
        optional("$QUADRANT", Allowed::Const(&["RR", "RI", "IR", "II"])),
        optional("NTUPLES", Allowed::Const(DATA_TYPES)),
        optional(
            "VAR_NAME",
            Allowed::Const(&[
                "TIME1, TIME2, FID/REAL, FID/IMAG",
                "FREQUENCY1, FREQUENCY2, SPECTRUM",
            ]),
        ),
        optional("SYMBOL", Allowed::Const(&["T1, T2, R, I", "F1, F2, Y"])),
        optional(".NUCLEUS", Allowed::Check(is_nucleus_pair)),
        optional(
            "VAR_TYPE",
            Allowed::Const(&[
                "INDEPENDENT, INDEPENDENT, DEPENDENT, DEPENDENT",
                "INDEPENDENT, INDEPENDENT, DEPENDENT",
            ]),
        ),
        optional(
            "VAR_FORM",
            Allowed::Const(&["AFFN, AFFN, AFFN, AFFN", "AFFN, AFFN, AFFN"]),
        ),
        optional("VAR_DIM", Allowed::Numbers),
        optional(
            "UNITS",
            Allowed::Const(&[
                "SECONDS, SECONDS, ARBITRARY UNITS, ARBITRARY UNITS",
                "HZ, HZ, ARBITRARY UNITS",
            ]),
        ),
        optional("FIRST", Allowed::Check(is_first)),
        optional("LAST", Allowed::Check(is_bounds)),
        optional("FACTOR", Allowed::Numbers),
        optional("PAGE", Allowed::Check(is_page)),
        optional("NPOINTS", Allowed::Number),
        optional(
            "DATA TABLE",
            Allowed::Const(&[
                "(T2++(R..R)), PROFILE",
                "(T2++(I..I)), PROFILE",
                "(F2++(Y..Y)), PROFILE",
            ]),
        ),
        optional("END NTUPLES", Allowed::Const(DATA_TYPES)),
        optional("END", Allowed::Empty),
    ],
};

/// Parses a written file again with the check every JCAMP-DX writer shares ([`jcamp`]), against this module's labels
/// and the pages its `##VAR_DIM` declares.
pub fn self_check(bytes: &[u8], id: &ExportId) -> Result<(), Withheld> {
    jcamp::self_check(bytes, id, &LABELS).map_err(Withheld::SelfCheck)
}
