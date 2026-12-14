use crate::document::{
    Fid, FrequencyAxis, NmrExperiment, NmrParams, Nucleus, Points, PulseProgram, Solvent, Spectrum,
};
use crate::export::OpenFile;
use crate::export::Stamp;
use crate::export::jcamp::{self, Allowed, Labels, Pages, Unwritten, Writer, optional, point_text};

pub(crate) const FID_NAME: &str = "fid.jdx";
#[must_use]
pub(crate) fn spectrum_name(n: usize) -> String {
    format!("spectrum-{n}.jdx")
}

/// Why the JCAMP-DX NMR writer refuses an experiment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Withheld {
    /// No FID and no processed spectrum.
    #[error("the experiment has neither a FID nor a processed spectrum")]
    NoData,
    /// An array has no points.
    #[error("an array has no points")]
    EmptyArray,
    /// Real and imaginary arrays differ in length.
    #[error("a real array and its imaginary array differ in length")]
    LengthMismatch,
    /// A value is not finite, or a factor is zero.
    #[error("a data value, factor or axis value is not finite, or a factor is zero")]
    NotFinite,
    /// The dwell time or the spectral width is not positive.
    #[error("the FID dwell time or the spectral width is not positive")]
    InvalidAxis,
    /// The writer does not write this count of dimensions.
    #[error("the experiment has a count of dimensions this writer does not write yet")]
    Dimensions,
    /// The indirect acquisition mode has no known row timing.
    #[error("the indirect dimension's acquisition mode has no sourced row timing yet")]
    UnsourcedTiming,
    /// A processed spectrum holds a part more than once.
    #[error("a processed spectrum holds the same part more than once")]
    DuplicatePart,
    /// The written file failed the self-check.
    #[error("the written file failed the self-check: {0}")]
    SelfCheck(&'static str),
}

pub(crate) fn write(experiment: &NmrExperiment, stamp: &Stamp) -> Result<Vec<OpenFile>, Withheld> {
    let mut out = Vec::new();
    if let Some(fid) = &experiment.fid {
        out.push(OpenFile {
            name: FID_NAME.to_owned(),
            bytes: write_fid(fid, &experiment.params, stamp)?,
        });
    }
    for (i, spectrum) in experiment.spectra.iter().enumerate() {
        out.push(OpenFile {
            name: spectrum_name(i + 1),
            bytes: write_spectrum(spectrum, &experiment.params, stamp)?,
        });
    }
    if out.is_empty() {
        return Err(Withheld::NoData);
    }
    Ok(out)
}

pub(crate) fn write_fid(fid: &Fid, params: &NmrParams, stamp: &Stamp) -> Result<Vec<u8>, Withheld> {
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
        write_header(&mut w, stamp, "NMR FID", "XYDATA");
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
        return Ok(w.finish(stamp, &LABELS)?);
    };
    let first = [scaled(&fid.real, 0, f)?, scaled(imag, 0, f)?];
    let last = [scaled(&fid.real, n - 1, f)?, scaled(imag, n - 1, f)?];
    write_header(&mut w, stamp, "NMR FID", "NTUPLES");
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
    Ok(w.finish(stamp, &LABELS)?)
}

pub(crate) fn write_spectrum(
    spectrum: &Spectrum,
    params: &NmrParams,
    stamp: &Stamp,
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
            write_header(&mut w, stamp, "NMR SPECTRUM", "XYDATA");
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
            write_header(&mut w, stamp, "NMR SPECTRUM", "NTUPLES");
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
    Ok(w.finish(stamp, &LABELS)?)
}

impl From<Unwritten> for Withheld {
    fn from(why: Unwritten) -> Self {
        match why {
            Unwritten::NotFinite => Self::NotFinite,
            Unwritten::SelfCheck(why) => Self::SelfCheck(why),
        }
    }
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

pub(crate) fn scaled(values: &Points, i: usize, factor: f64) -> Result<f64, Withheld> {
    jcamp::scaled_first(values, i, factor).ok_or(Withheld::NotFinite)
}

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

pub(crate) fn write_header(w: &mut Writer, stamp: &Stamp, data_type: &str, class: &str) {
    w.label("TITLE", stamp.id.as_str());
    w.label("JCAMP-DX", "6.00");
    w.label("DATA TYPE", data_type);
    w.label("DATA CLASS", class);
    w.label("ORIGIN", stamp.origin.as_str());
    w.label("OWNER", stamp.owner.as_str());
}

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

pub(crate) fn write_axis(w: &mut Writer, prefix: &str, a: &FrequencyAxis) {
    w.number(&format!("{prefix}SF"), a.reference_mhz);
    w.number(&format!("{prefix}OFFSET"), a.first_hz / a.reference_mhz);
    w.number(&format!("{prefix}SW_p"), a.spectral_width_hz);
    w.number(&format!("{prefix}SI"), a.size as f64);
}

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

fn pages_1d(dims: &[usize]) -> Option<Pages> {
    match *dims {
        [x, r, i, 2] if x == r && r == i => Some(Pages {
            blocks: 2,
            points: x,
        }),
        _ => None,
    }
}

const LABELS: Labels = Labels {
    ordered: false,
    pages: pages_1d,
    list: &[
        optional("TITLE", Allowed::Id),
        optional("JCAMP-DX", Allowed::Const(&["6.00"])),
        optional("DATA TYPE", Allowed::Const(DATA_TYPES)),
        optional("DATA CLASS", Allowed::Const(&["NTUPLES", "XYDATA"])),
        optional("ORIGIN", Allowed::Origin),
        optional("OWNER", Allowed::Owner),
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

#[cfg(test)]
pub(crate) fn self_check(bytes: &[u8], stamp: &Stamp) -> Result<(), Withheld> {
    jcamp::self_check(bytes, stamp, &LABELS).map_err(Withheld::SelfCheck)
}
