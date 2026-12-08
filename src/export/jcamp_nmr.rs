//! JCAMP-DX 6.0 NMR writer: a 1D FID as `NTUPLES NMR FID`, or `XYDATA` when its points are real, and each processed spectrum as `XYDATA` or
//! `NTUPLES NMR SPECTRUM`, written from a neutral [`NmrExperiment`] that a reader builds.
//!
//! The writer is clean by construction. It takes no files and no strings from a lab file. Every label value it writes
//! is one of these:
//! - a finite number from the struct, or a count or ratio of them;
//! - a constant of this module;
//! - a closed-table entry ([`Nucleus`], [`Solvent`], [`PulseProgram`]), each holding the table's own `&'static str`;
//! - an [`ExportId`], written as `##TITLE`, which this module spells from a UUID and numbers alone.
//!
//! `##ORIGIN` and `##OWNER` are [`ORIGIN`] and [`OWNER`]. The writer emits no `$$` comments, and no sample name,
//! path or instrument name.
//!
//! The arrays are written in full, with no downsampling or normalization: each stored value as written in the
//! vendor file, with the factor that scales it to the vendor's intensity (`2^NC` for a Bruker FID, `2^NC_proc` for
//! a Bruker spectrum). Every number prints as a positional decimal in its shortest round-trip form
//! for its stored type ([`Points`]), so parsing the text as that type gives back the stored bits.
//!
//! [`self_check`] parses every file again before it is returned, with the check every JCAMP-DX writer shares
//! ([`jcamp`]). It accepts only labels from a closed list, each with a value of the kind its label allows, and data
//! lines of numbers alone whose count matches `NPOINTS`. A file that fails is withheld ([`Withheld`]), never returned.

use crate::document::{
    Fid, FrequencyAxis, NmrExperiment, NmrParams, Nucleus, Points, PulseProgram, Solvent, Spectrum,
};
use crate::export::OpenFile;
use crate::export::id::ExportId;
use crate::export::jcamp::{self, Allowed, Labels, Pages, Writer, optional, point_text};
pub use crate::export::jcamp::{ORIGIN, OWNER};
/// Media type of a JCAMP-DX file.
pub const MEDIA_TYPE: &str = "chemical/x-jcamp-dx";
/// File name of the FID this module writes.
pub const FID_NAME: &str = "fid.jdx";
/// File name of an experiment's `n`th processed spectrum, counting from 1, in the order the experiment lists them.
#[must_use]
pub fn spectrum_name(n: usize) -> String {
    format!("spectrum-{n}.jdx")
}

/// Why an experiment's JCAMP-DX file is withheld. Each reason is this module's own text and names no lab value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Withheld {
    /// The experiment has neither a FID nor a processed spectrum.
    #[error("the experiment has neither a FID nor a processed spectrum")]
    NoData,
    /// An array has no points.
    #[error("an array has no points")]
    EmptyArray,
    /// A real array and its imaginary array differ in length.
    #[error("a real array and its imaginary array differ in length")]
    LengthMismatch,
    /// A data value, factor or axis value is not finite, or a factor is zero.
    #[error("a data value, factor or axis value is not finite, or a factor is zero")]
    NotFinite,
    /// The FID dwell time or the spectral width is not positive.
    #[error("the FID dwell time or the spectral width is not positive")]
    InvalidAxis,
    /// The experiment has a count of dimensions the writer does not write yet: the JCAMP-DX writer is 1D and 2D.
    #[error("the experiment has a count of dimensions this writer does not write yet")]
    Dimensions,
    /// The indirect dimension's acquisition mode has no sourced row timing: echo-antiecho or undefined, for which no
    /// source this crate cites shows how the evolution time steps.
    #[error("the indirect dimension's acquisition mode has no sourced row timing yet")]
    UnsourcedTiming,
    /// A processed spectrum holds the same part, such as `rr`, more than once.
    #[error("a processed spectrum holds the same part more than once")]
    DuplicatePart,
    /// The written file failed the self-check.
    #[error("the written file failed the self-check: {0}")]
    SelfCheck(&'static str),
}

/// Writes an experiment's FID and each of its processed spectra, named [`FID_NAME`] and [`spectrum_name`]. Withholds the whole experiment when it has none of
/// them, or when any file cannot be written or fails [`self_check`].
pub fn write(experiment: &NmrExperiment, id: &ExportId) -> Result<Vec<OpenFile>, Withheld> {
    let mut out = Vec::new();
    if let Some(fid) = &experiment.fid {
        out.push(OpenFile {
            name: FID_NAME.to_owned(),
            bytes: write_fid(fid, &experiment.params, id)?,
        });
    }
    for (i, spectrum) in experiment.spectra.iter().enumerate() {
        out.push(OpenFile {
            name: spectrum_name(i + 1),
            bytes: write_spectrum(spectrum, &experiment.params, id)?,
        });
    }
    if out.is_empty() {
        return Err(Withheld::NoData);
    }
    Ok(out)
}

/// Writes a FID and checks it: `NTUPLES NMR FID` with a page of real and a page of imaginary values for complex
/// points, and `XYDATA` for real points.
pub fn write_fid(fid: &Fid, params: &NmrParams, id: &ExportId) -> Result<Vec<u8>, Withheld> {
    check_pair(&fid.real, fid.imag.as_ref())?;
    check_factor(fid.factor)?;
    if !(fid.dwell_s.is_finite() && fid.dwell_s > 0.0) {
        return Err(Withheld::InvalidAxis);
    }
    let n = fid.real.len();
    let f = fid.factor;
    let last_t = (n - 1) as f64 * fid.dwell_s;
    let mut w = Writer::new();
    let Some(imag) = &fid.imag else {
        write_header(&mut w, id, "NMR FID", "XYDATA");
        write_params(&mut w, params, params.observe_mhz);
        w.label(".ACQUISITION MODE", fid.mode.jcamp());
        w.number("$TD", n as f64);
        w.label("XUNITS", "SECONDS");
        w.label("YUNITS", "ARBITRARY UNITS");
        w.number("XFACTOR", fid.dwell_s);
        w.number("YFACTOR", f);
        w.number("FIRSTX", 0.0);
        w.number("LASTX", last_t);
        w.number("DELTAX", fid.dwell_s);
        w.number("FIRSTY", scaled(&fid.real, 0, f)?);
        w.number("NPOINTS", n as f64);
        w.label("XYDATA", "(X++(Y..Y))");
        w.data(n, |i| i as f64, |i| point_text(&fid.real, i));
        w.label("END", "");
        return finish(w, id);
    };
    let first = [scaled(&fid.real, 0, f)?, scaled(imag, 0, f)?];
    let last = [scaled(&fid.real, n - 1, f)?, scaled(imag, n - 1, f)?];
    write_header(&mut w, id, "NMR FID", "NTUPLES");
    write_params(&mut w, params, params.observe_mhz);
    w.label(".ACQUISITION MODE", fid.mode.jcamp());
    w.number("$TD", 2.0 * n as f64);
    w.label("NTUPLES", "NMR FID");
    w.label("VAR_NAME", "TIME, FID/REAL, FID/IMAG, PAGE NUMBER");
    w.label("SYMBOL", "X, R, I, N");
    w.label("VAR_TYPE", "INDEPENDENT, DEPENDENT, DEPENDENT, PAGE");
    w.label("VAR_FORM", "AFFN, AFFN, AFFN, AFFN");
    w.numbers("VAR_DIM", &[n as f64, n as f64, n as f64, 2.0]);
    w.label("UNITS", "SECONDS, ARBITRARY UNITS, ARBITRARY UNITS, NONE");
    w.numbers("FIRST", &[0.0, first[0], first[1], 1.0]);
    w.numbers("LAST", &[last_t, last[0], last[1], 2.0]);
    w.numbers("FACTOR", &[fid.dwell_s, f, f, 1.0]);
    for (page, symbol, values) in [(1, 'R', &fid.real), (2, 'I', imag)] {
        w.label("PAGE", if page == 1 { "N=1" } else { "N=2" });
        w.number("NPOINTS", n as f64);
        w.label(
            "DATA TABLE",
            if symbol == 'R' {
                "(X++(R..R)), XYDATA"
            } else {
                "(X++(I..I)), XYDATA"
            },
        );
        w.data(n, |i| i as f64, |i| point_text(values, i));
    }
    w.label("END NTUPLES", "NMR FID");
    w.label("END", "");
    finish(w, id)
}

/// Writes a processed spectrum and checks it: `XYDATA` when it has only real points, and `NTUPLES NMR SPECTRUM`
/// with a real and an imaginary page when it has both.
pub fn write_spectrum(
    spectrum: &Spectrum,
    params: &NmrParams,
    id: &ExportId,
) -> Result<Vec<u8>, Withheld> {
    check_pair(&spectrum.real, spectrum.imag.as_ref())?;
    let axis = &spectrum.axis;
    if axis.size != spectrum.real.len() {
        return Err(Withheld::LengthMismatch);
    }
    check_factor(spectrum.factor)?;
    check_axis(axis)?;
    let n = spectrum.real.len();
    let x = |i: usize| frequency_at(axis, i);
    let last_x = x(n - 1);
    if !last_x.is_finite() {
        return Err(Withheld::NotFinite);
    }
    let f = spectrum.factor;
    let real = [
        scaled(&spectrum.real, 0, f)?,
        scaled(&spectrum.real, n - 1, f)?,
    ];
    let mut w = Writer::new();
    match &spectrum.imag {
        None => {
            write_header(&mut w, id, "NMR SPECTRUM", "XYDATA");
            write_params(&mut w, params, Some(axis.reference_mhz));
            write_processing(&mut w, spectrum);
            w.label("XUNITS", "HZ");
            w.label("YUNITS", "ARBITRARY UNITS");
            w.number("XFACTOR", 1.0);
            w.number("YFACTOR", f);
            w.number("FIRSTX", axis.first_hz);
            w.number("LASTX", last_x);
            w.number("DELTAX", -axis.spectral_width_hz / n as f64);
            w.number("FIRSTY", real[0]);
            w.number("NPOINTS", n as f64);
            w.label("XYDATA", "(X++(Y..Y))");
            w.data(n, x, |i| point_text(&spectrum.real, i));
            w.label("END", "");
        }
        Some(imag) => {
            write_header(&mut w, id, "NMR SPECTRUM", "NTUPLES");
            write_params(&mut w, params, Some(axis.reference_mhz));
            write_processing(&mut w, spectrum);
            w.label("NTUPLES", "NMR SPECTRUM");
            w.label(
                "VAR_NAME",
                "FREQUENCY, SPECTRUM/REAL, SPECTRUM/IMAG, PAGE NUMBER",
            );
            w.label("SYMBOL", "X, R, I, N");
            w.label("VAR_TYPE", "INDEPENDENT, DEPENDENT, DEPENDENT, PAGE");
            w.label("VAR_FORM", "AFFN, AFFN, AFFN, AFFN");
            w.numbers("VAR_DIM", &[n as f64, n as f64, n as f64, 2.0]);
            w.label("UNITS", "HZ, ARBITRARY UNITS, ARBITRARY UNITS, NONE");
            let first_i = scaled(imag, 0, f)?;
            let last_i = scaled(imag, n - 1, f)?;
            w.numbers("FIRST", &[axis.first_hz, real[0], first_i, 1.0]);
            w.numbers("LAST", &[last_x, real[1], last_i, 2.0]);
            w.numbers("FACTOR", &[1.0, f, f, 1.0]);
            for (page, values) in [(1, &spectrum.real), (2, imag)] {
                w.label("PAGE", if page == 1 { "N=1" } else { "N=2" });
                w.number("NPOINTS", n as f64);
                w.label(
                    "DATA TABLE",
                    if page == 1 {
                        "(X++(R..R)), XYDATA"
                    } else {
                        "(X++(I..I)), XYDATA"
                    },
                );
                w.data(n, x, |i| point_text(values, i));
            }
            w.label("END NTUPLES", "NMR SPECTRUM");
            w.label("END", "");
        }
    }
    finish(w, id)
}

fn finish(w: Writer, id: &ExportId) -> Result<Vec<u8>, Withheld> {
    let bytes = w.finish().ok_or(Withheld::NotFinite)?;
    self_check(&bytes, id)?;
    Ok(bytes)
}

fn check_pair(real: &Points, imag: Option<&Points>) -> Result<(), Withheld> {
    if real.is_empty() {
        return Err(Withheld::EmptyArray);
    }
    if imag.is_some_and(|i| i.len() != real.len()) {
        return Err(Withheld::LengthMismatch);
    }
    if real.all_finite() && imag.is_none_or(Points::all_finite) {
        Ok(())
    } else {
        Err(Withheld::NotFinite)
    }
}

/// Point `i` as printed, parsed back and scaled by `factor` ([`jcamp::scaled_first`]), or withheld when not finite.
pub(crate) fn scaled(values: &Points, i: usize, factor: f64) -> Result<f64, Withheld> {
    jcamp::scaled_first(values, i, factor).ok_or(Withheld::NotFinite)
}

/// Checks a frequency axis: a finite first point, and a positive width and reference.
pub(crate) fn check_axis(a: &FrequencyAxis) -> Result<(), Withheld> {
    if !a.first_hz.is_finite() {
        return Err(Withheld::NotFinite);
    }
    let positive = |v: f64| v.is_finite() && v > 0.0;
    if !(positive(a.spectral_width_hz) && positive(a.reference_mhz)) {
        return Err(Withheld::InvalidAxis);
    }
    Ok(())
}

/// The frequency of point `i` along `a`, in Hz: `first_hz - i * spectral_width_hz / size`.
pub(crate) fn frequency_at(a: &FrequencyAxis, i: usize) -> f64 {
    a.first_hz + i as f64 * (-a.spectral_width_hz / a.size as f64)
}

pub(crate) fn check_factor(factor: f64) -> Result<(), Withheld> {
    if factor.is_finite() && factor != 0.0 {
        Ok(())
    } else {
        Err(Withheld::NotFinite)
    }
}

pub(crate) fn optional_number(w: &mut Writer, label: &str, v: Option<f64>) {
    if let Some(v) = v.filter(|v| v.is_finite()) {
        w.number(label, v);
    }
}

pub(crate) fn write_header(w: &mut Writer, id: &ExportId, data_type: &str, class: &str) {
    w.label("TITLE", id.as_str());
    w.label("JCAMP-DX", "6.00");
    w.label("DATA TYPE", data_type);
    w.label("DATA CLASS", class);
    w.label("ORIGIN", ORIGIN);
    w.label("OWNER", OWNER);
}

/// Writes the acquisition parameters, with `observe_mhz` as `.OBSERVE FREQUENCY`: `SFO1` for a FID, whose X is
/// time, and the axis reference `SF` for a spectrum, whose X in Hz divided by it gives ppm.
pub(crate) fn write_params(w: &mut Writer, p: &NmrParams, observe_mhz: Option<f64>) {
    if let Some(n) = p.nucleus {
        w.label(".OBSERVE NUCLEUS", &format!("^{}", n.as_str()));
    }
    optional_number(w, ".OBSERVE FREQUENCY", observe_mhz);
    if let Some(s) = p.solvent {
        w.label(".SOLVENT NAME", s.as_str());
    }
    if let Some(pp) = p.pulse_program {
        w.label(".PULSE SEQUENCE", pp.as_str());
    }
    optional_number(w, "$TE", p.temperature_k);
    optional_number(w, "$SFO1", p.observe_mhz);
    optional_number(w, "$BF1", p.base_mhz);
    optional_number(w, "$SW_h", p.spectral_width_hz);
    optional_number(w, "$O1", p.transmitter_offset_hz);
    optional_number(w, "$GRPDLY", p.group_delay);
    optional_number(w, "$DECIM", p.decim);
    optional_number(w, "$DSPFVS", p.dspfvs.map(|v| v as f64));
    optional_number(w, "$NS", p.scans.map(|v| v as f64));
    optional_number(w, "$DS", p.dummy_scans.map(|v| v as f64));
    optional_number(w, "$RG", p.receiver_gain);
    optional_number(w, "$D1", p.relaxation_delay_s);
}

/// Writes an axis's processing parameters, each label after `prefix`: `$` for the direct axis, `$F1 ` for F1.
pub(crate) fn write_axis(w: &mut Writer, prefix: &str, a: &FrequencyAxis) {
    w.number(&format!("{prefix}SF"), a.reference_mhz);
    w.number(&format!("{prefix}OFFSET"), a.first_hz / a.reference_mhz);
    w.number(&format!("{prefix}SW_p"), a.spectral_width_hz);
    w.number(&format!("{prefix}SI"), a.size as f64);
}

/// Writes a spectrum's own processing parameters, each from the spectrum itself.
fn write_processing(w: &mut Writer, s: &Spectrum) {
    write_axis(w, "$", &s.axis);
    optional_number(w, "$PHC0", s.phc0_deg);
    optional_number(w, "$PHC1", s.phc1_deg);
}

const DATA_TYPES: &[&str] = &["NMR FID", "NMR SPECTRUM"];

pub(crate) fn is_nucleus(value: &str) -> bool {
    value
        .strip_prefix('^')
        .and_then(Nucleus::from_table)
        .is_some()
}

pub(crate) fn is_solvent(value: &str) -> bool {
    Solvent::from_table(value).is_some()
}

pub(crate) fn is_pulse_program(value: &str) -> bool {
    PulseProgram::from_table(value).is_some()
}

/// A 1D NTUPLES file holds a real and an imaginary page (`##VAR_DIM= n, n, n, 2`), each of `n` points.
fn pages_1d(dims: &[usize]) -> Option<Pages> {
    match *dims {
        [x, r, i, 2] if x == r && r == i => Some(Pages {
            blocks: 2,
            points: x,
        }),
        _ => None,
    }
}

/// Every label this module writes, and what its value may be. A label not listed fails [`self_check`]. Labels may
/// come in any order and repeat, as a page's do; `##TITLE=` and `##END=` are checked for every file.
const LABELS: Labels = Labels {
    ordered: false,
    pages: pages_1d,
    list: &[
        optional("TITLE", Allowed::Id),
        optional("JCAMP-DX", Allowed::Const(&["6.00"])),
        optional("DATA TYPE", Allowed::Const(DATA_TYPES)),
        optional("DATA CLASS", Allowed::Const(&["NTUPLES", "XYDATA"])),
        optional("ORIGIN", Allowed::Const(&[ORIGIN])),
        optional("OWNER", Allowed::Const(&[OWNER])),
        optional(".OBSERVE NUCLEUS", Allowed::Check(is_nucleus)),
        optional(".OBSERVE FREQUENCY", Allowed::Number),
        optional(".SOLVENT NAME", Allowed::Check(is_solvent)),
        optional(".PULSE SEQUENCE", Allowed::Check(is_pulse_program)),
        optional(
            ".ACQUISITION MODE",
            Allowed::Const(&["SINGLE", "SEQUENTIAL", "SIMULTANEOUS"]),
        ),
        optional("$TE", Allowed::Number),
        optional("$SFO1", Allowed::Number),
        optional("$BF1", Allowed::Number),
        optional("$SF", Allowed::Number),
        optional("$SW_h", Allowed::Number),
        optional("$O1", Allowed::Number),
        optional("$OFFSET", Allowed::Number),
        optional("$TD", Allowed::Number),
        optional("$SI", Allowed::Number),
        optional("$GRPDLY", Allowed::Number),
        optional("$DECIM", Allowed::Number),
        optional("$DSPFVS", Allowed::Number),
        optional("$NS", Allowed::Number),
        optional("$DS", Allowed::Number),
        optional("$RG", Allowed::Number),
        optional("$D1", Allowed::Number),
        optional("$SW_p", Allowed::Number),
        optional("$PHC0", Allowed::Number),
        optional("$PHC1", Allowed::Number),
        optional("NTUPLES", Allowed::Const(DATA_TYPES)),
        optional(
            "VAR_NAME",
            Allowed::Const(&[
                "TIME, FID/REAL, FID/IMAG, PAGE NUMBER",
                "FREQUENCY, SPECTRUM/REAL, SPECTRUM/IMAG, PAGE NUMBER",
            ]),
        ),
        optional("SYMBOL", Allowed::Const(&["X, R, I, N"])),
        optional(
            "VAR_TYPE",
            Allowed::Const(&["INDEPENDENT, DEPENDENT, DEPENDENT, PAGE"]),
        ),
        optional("VAR_FORM", Allowed::Const(&["AFFN, AFFN, AFFN, AFFN"])),
        optional("VAR_DIM", Allowed::Numbers),
        optional(
            "UNITS",
            Allowed::Const(&[
                "SECONDS, ARBITRARY UNITS, ARBITRARY UNITS, NONE",
                "HZ, ARBITRARY UNITS, ARBITRARY UNITS, NONE",
            ]),
        ),
        optional("FIRST", Allowed::Numbers),
        optional("LAST", Allowed::Numbers),
        optional("FACTOR", Allowed::Numbers),
        optional("PAGE", Allowed::Const(&["N=1", "N=2"])),
        optional("NPOINTS", Allowed::Number),
        optional(
            "DATA TABLE",
            Allowed::Const(&["(X++(R..R)), XYDATA", "(X++(I..I)), XYDATA"]),
        ),
        optional("XUNITS", Allowed::Const(&["HZ", "SECONDS"])),
        optional("YUNITS", Allowed::Const(&["ARBITRARY UNITS"])),
        optional("XFACTOR", Allowed::Number),
        optional("YFACTOR", Allowed::Number),
        optional("FIRSTX", Allowed::Number),
        optional("LASTX", Allowed::Number),
        optional("DELTAX", Allowed::Number),
        optional("FIRSTY", Allowed::Number),
        optional("XYDATA", Allowed::Const(&["(X++(Y..Y))"])),
        optional("END NTUPLES", Allowed::Const(DATA_TYPES)),
        optional("END", Allowed::Empty),
    ],
};

/// Parses a written file again with the check every JCAMP-DX writer shares ([`jcamp`]), against this module's
/// labels: any order, any repeat, each value of the kind its label allows.
pub fn self_check(bytes: &[u8], id: &ExportId) -> Result<(), Withheld> {
    jcamp::self_check(bytes, id, &LABELS).map_err(Withheld::SelfCheck)
}
