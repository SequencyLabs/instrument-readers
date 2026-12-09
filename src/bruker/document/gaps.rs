use crate::document::AllowedWithheldMeasurement;

pub const UNTIMED_FID: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "untimed FID",
    reason: "no SW_h above zero in acqus to time its points",
};

pub const UNPLACED_SPECTRUM: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "unplaced spectrum",
    reason: "an axis with no SF and SW_p above zero and OFFSET to place its points",
};

pub const UNTIMED_INDIRECT: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "untimed indirect dimension",
    reason: "an indirect dimension with no acqu2s, no TD, or no SW_h above zero",
};

pub const THREE_D: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "3D experiment",
    reason: "no checked 3D measurement yet",
};

pub const UNKNOWN_FN_MODE: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "unknown FnMODE",
    reason: "an FnMODE code the table lacks",
};

pub const NO_REAL_PART: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "1D spectrum with no real part",
    reason: "a 1D processing with a 1i and no 1r",
};

pub const REAL_SER: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "ser of real points",
    reason: "the neutral ser holds complex points only",
};

pub const OTHER_DIMENSIONS: AllowedWithheldMeasurement = AllowedWithheldMeasurement {
    name: "other dimension count",
    reason: "a count of dimensions that differs from the acquisition's",
};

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
