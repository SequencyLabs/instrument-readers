//! The files of an experiment folder the reader may drop whole, each with why.

use super::*;

pub(super) const PARAMETER_COPY: &str = "TopSpin's current, editable copy of a parameter file; the document reads the file as \
     acquired or processed (`acqus`, `procs`) instead";
pub(super) const SETUP: &str = "spectrometer configuration and state, not the measurement";
pub(super) const PROGRAM_COPY: &str = "a copy of a TopSpin pulse, decoupling, gradient, shape or AU program the experiment ran: \
     program text, not the measurement";
pub(super) const LIST_NOT_DECODED: &str = "a TopSpin list the experiment read (a non-uniform sampling schedule, frequency or counter list), not decoded yet";
pub(super) const AUDIT_TRAIL: &str =
    "TopSpin's audit trail of the dataset: users, times and commands, not the measurement";
pub(super) const DISPLAY: &str =
    "display, plot or output settings, or a preview image, not the measurement";
pub(super) const ANALYSIS_NOT_DECODED: &str = "peaks, integrals, multiplets, projections or a quantitative result derived from \
     the spectrum: measurement data the document does not decode yet";

/// The dropped region of a file the reader refused. [`ALLOWED_DROPPED`] does not name it, so it fails coverage.
pub const REFUSED_FILE: &str = "a file the reader refuses";

/// The dropped region of a file the reader does not decode and [`ALLOWED_DROPPED`] does not name, so it fails coverage.
pub const UNNAMED_FILE: &str = "a file no allowed pattern names";

pub(super) const fn allow(name: &'static str, reason: &'static str) -> AllowedDrop {
    AllowedDrop { name, reason }
}

/// Each file of an experiment folder the reader may drop whole, with its reason. A file's name is its path relative to the
/// experiment folder, lowercase and `/`-separated, and `<n>` stands for a run of digits. A file no entry names, and a
/// file the reader refuses, fail coverage ([`BrukerDocument::uncovered`]): there is no entry for any other file.
pub const ALLOWED_DROPPED: &[AllowedDrop] = &[
    allow("acqu", PARAMETER_COPY),
    allow("acqu2", PARAMETER_COPY),
    allow("acqu3", PARAMETER_COPY),
    allow("adcinfo_trx1.xml", SETUP),
    allow("adcinfo_trx2.xml", SETUP),
    allow("adcinfo_trx3.xml", SETUP),
    allow("au/src/au_assure", PROGRAM_COPY),
    allow("au/src/au_getlcosy", PROGRAM_COPY),
    allow("au/src/au_zg", PROGRAM_COPY),
    allow("au/src/au_zg135", PROGRAM_COPY),
    allow("au/src/au_zg_single_h2o", PROGRAM_COPY),
    allow("au/src/proc_1d", PROGRAM_COPY),
    allow("au/src/proc_1dapks", PROGRAM_COPY),
    allow("au/src/proc_2dhom", PROGRAM_COPY),
    allow("au/src/proc_2dphf2hetpl", PROGRAM_COPY),
    allow("au/src/proc_2dpl", PROGRAM_COPY),
    allow("au/src/proc_assureshim", PROGRAM_COPY),
    allow("au/src/proc_cpd135", PROGRAM_COPY),
    allow("audita.txt", AUDIT_TRAIL),
    allow("format.ased", SETUP),
    allow("format.temp", SETUP),
    allow("fq1list", LIST_NOT_DECODED),
    allow("lists/cpd/garp4", PROGRAM_COPY),
    allow("lists/cpd/garp4.p61", PROGRAM_COPY),
    allow("lists/cpd/waltz16", PROGRAM_COPY),
    allow("lists/cpd/waltz65", PROGRAM_COPY),
    allow("lists/form/plot_acqu.form", DISPLAY),
    allow("lists/gp/ea", PROGRAM_COPY),
    allow("lists/gp/smsq10.100", PROGRAM_COPY),
    allow("lists/pp/avance.incl", PROGRAM_COPY),
    allow("lists/pp/cosygpmfqf", PROGRAM_COPY),
    allow("lists/pp/delay.incl", PROGRAM_COPY),
    allow("lists/pp/deptsp135", PROGRAM_COPY),
    allow("lists/pp/deptsp45", PROGRAM_COPY),
    allow("lists/pp/deptsp90", PROGRAM_COPY),
    allow("lists/pp/grad.incl", PROGRAM_COPY),
    allow("lists/pp/hmbcgpndqf", PROGRAM_COPY),
    allow("lists/pp/hsqcedetgpsisp2.3", PROGRAM_COPY),
    allow("lists/pp/mlevphpp", PROGRAM_COPY),
    allow("lists/pp/noesygpphpp", PROGRAM_COPY),
    allow("lists/pp/noesyigld1d", PROGRAM_COPY),
    allow("lists/pp/roesyphpp.2", PROGRAM_COPY),
    allow("lists/pp/sysconf.incl", PROGRAM_COPY),
    allow("lists/pp/zg2h.2", PROGRAM_COPY),
    allow("lists/pp/zg30", PROGRAM_COPY),
    allow("lists/pp/zgesgp", PROGRAM_COPY),
    allow("lists/pp/zggd30", PROGRAM_COPY),
    allow("lists/pp/zgig", PROGRAM_COPY),
    allow("lists/pp/zgpg30", PROGRAM_COPY),
    allow("lists/vc/automatic", LIST_NOT_DECODED),
    allow("lists/wave/crp60,0.5,20.1", PROGRAM_COPY),
    allow("lists/wave/crp60_xfilt.2", PROGRAM_COPY),
    allow("lists/wave/crp60comp.4", PROGRAM_COPY),
    allow("lists/wave/sinc1.1000", PROGRAM_COPY),
    allow("nuslist", LIST_NOT_DECODED),
    allow("pdata/<n>/assocs", DISPLAY),
    allow("pdata/<n>/auditp.txt", AUDIT_TRAIL),
    allow("pdata/<n>/clevels", DISPLAY),
    allow("pdata/<n>/cmcq", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/curdat2", SETUP),
    allow("pdata/<n>/daisymultiplet.txt", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/daisymultiplethz.txt", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/f2projn", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/f2projp", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/int_labels.txt", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/integrals.txt", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/intrng", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/mol2ppm.txt", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/multiplet.txt", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/multiplet_options.prop", DISPLAY),
    allow("pdata/<n>/multiplethz.txt", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/outd", DISPLAY),
    allow("pdata/<n>/parm.txt", DISPLAY),
    allow("pdata/<n>/peaklist.xml", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/peakrng", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/peaks", ANALYSIS_NOT_DECODED),
    allow("pdata/<n>/portf", DISPLAY),
    allow("pdata/<n>/portfolio.por", DISPLAY),
    allow("pdata/<n>/proc", PARAMETER_COPY),
    allow("pdata/<n>/proc2", PARAMETER_COPY),
    allow("pdata/<n>/proc3", PARAMETER_COPY),
    allow("pdata/<n>/thumb.png", DISPLAY),
    allow("pdata/<n>/used_from", DISPLAY),
    allow("precom.output", PROGRAM_COPY),
    allow("priority", SETUP),
    allow("prosol_history", SETUP),
    allow("pulseprogram", PROGRAM_COPY),
    allow("pulseprogram.precomp", PROGRAM_COPY),
    allow("scon2", SETUP),
    allow("shimvalues", SETUP),
    allow("specpar", SETUP),
    allow("stanprogram<n>", PROGRAM_COPY),
    allow("topshimreport", SETUP),
    allow("uxnmr.info", SETUP),
    allow("uxnmr.par", SETUP),
    allow("vtc_pid_settings", SETUP),
];

/// Whether `path` (lowercase, `/`-separated) matches `pattern`, where `<n>` matches a run of one or more digits.
pub(super) fn matches_pattern(pattern: &str, path: &str) -> bool {
    match pattern.split_once("<n>") {
        None => pattern == path,
        Some((head, tail)) => path.strip_prefix(head).is_some_and(|rest| {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            digits > 0 && matches_pattern(tail, &rest[digits..])
        }),
    }
}

/// The [`ALLOWED_DROPPED`] entry that names the file at `path`, relative to the experiment folder, when one does.
pub(super) fn allowed_entry(path: &str) -> Option<&'static AllowedDrop> {
    let path = normalize(path);
    ALLOWED_DROPPED
        .iter()
        .find(|a| matches_pattern(a.name, &path))
}

/// The reason [`ALLOWED_DROPPED`] gives for dropping the file at `path`, relative to the experiment folder, when it
/// names the file.
#[must_use]
pub fn allowed_drop(path: &str) -> Option<&'static str> {
    allowed_entry(path).map(|a| a.reason)
}

pub(super) fn normalize(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
        .to_ascii_lowercase()
}
