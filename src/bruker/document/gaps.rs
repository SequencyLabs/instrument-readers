//! Each reason the document may withhold a FID or spectrum it holds from the open writers: the reader's named gaps,
//! the format's [`Document::ALLOWED_WITHHELD`](crate::document::Document::ALLOWED_WITHHELD).
//!
//! An experiment the neutral types hold but an open writer does not write, such as a 2D experiment whose `FnMODE`
//! is undefined or echo-antiecho, is not a gap here: the reader builds its measurement and the writer withholds it.

use crate::document::AllowedWithheldMeasurement;

/// A `fid` or `ser` whose `acqus` has no `SW_h` above zero, which times its points.
pub const UNTIMED_FID: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "untimed FID",
    reason: "no SW_h above zero in acqus to time its points",
};

/// A processed spectrum with an axis whose `procs`, `proc2s` or `proc3s` has no `SF` and `SW_p` above zero and no
/// `OFFSET`, which place its points.
pub const UNPLACED_SPECTRUM: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "unplaced spectrum",
    reason: "an axis with no SF and SW_p above zero and OFFSET to place its points",
};

/// The `ser` or a multidimensional spectrum of an experiment whose indirect dimensions the reader cannot describe:
/// no `acqu2s`, or an indirect dimension with no `TD` or no `SW_h` above zero to give its spectral width.
///
/// The width is `SW_h` of the dimension's own file, the spectral width in Hz: "Acquisition Commands and Parameters"
/// (H9775SA4_018, p. 36, `SWH`) gives `SWH = SW * SFO1` and says `SWH` is stored as `SW_h`, and nmrglue
/// (`f4a2c1f3cbb499e6b9d91d38cb5355776fe0b047`, `nmrglue/fileio/bruker.py` lines 125 to 128) takes an indirect
/// dimension's width as `SW * SFO1` of its `acqu2s`. The same page gives `SWH(F1) = 1 / (ND0 * IN0)`, but TopSpin
/// writes no `ND0` in the files, so the reader does not derive the width from it.
pub const UNTIMED_INDIRECT: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "untimed indirect dimension",
    reason: "an indirect dimension with no acqu2s, no TD, or no SW_h above zero",
};

/// The `ser` and spectra of an experiment of three or more dimensions: the neutral type holds them, but no test or
/// snapshot experiment checks the 3D row and axis order, and no open writer writes them.
pub const THREE_D: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "3D experiment",
    reason: "no checked 3D measurement yet",
};

/// The `ser` or a multidimensional spectrum of an experiment whose `FnMODE` is a code the table lacks.
pub const UNKNOWN_FN_MODE: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "unknown FnMODE",
    reason: "an FnMODE code the table lacks",
};

/// A 1D processing with a `1i` and no `1r`: the neutral 1D spectrum holds its real part, and may hold an imaginary
/// one beside it.
pub const NO_REAL_PART: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "1D spectrum with no real part",
    reason: "a 1D processing with a 1i and no 1r",
};

/// A `ser` sampled as real points (`AQ_mod` `qf` or `qseq`): the neutral `ser` holds complex points only.
pub const REAL_SER: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "ser of real points",
    reason: "the neutral ser holds complex points only",
};

/// An acquired signal or a processed spectrum whose count of dimensions differs from the acquisition's, such as a
/// `fid` beside an `acqu2s`, or a 1D spectrum of a 2D experiment.
pub const OTHER_DIMENSIONS: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "other dimension count",
    reason: "a count of dimensions that differs from the acquisition's",
};

/// Every gap the reader may name.
pub const ALLOWED_WITHHELD: &[AllowedWithheldMeasurement] = &[
    UNTIMED_FID,
    UNPLACED_SPECTRUM,
    UNTIMED_INDIRECT,
    THREE_D,
    UNKNOWN_FN_MODE,
    NO_REAL_PART,
    REAL_SER,
    OTHER_DIMENSIONS,
];
