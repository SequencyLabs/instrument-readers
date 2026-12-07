//! The neutral detector channel the ANDI chromatography writer will take.
//!
//! The writer, netCDF in the ANDI chromatography layout (ASTM E1947), one file per channel, is not built yet. This
//! module holds the type every reader builds now, so readers and the `contract` harness need no change when it lands.

use crate::document::Unit;

/// What a channel measures. The wavelengths are measured values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Detector {
    /// UV/Vis absorbance, at one wavelength in nanometers when known.
    Absorbance {
        wavelength_nm: Option<f64>,
    },
    /// Fluorescence, at its excitation and emission wavelengths in nanometers when known.
    Fluorescence {
        excitation_nm: Option<f64>,
        emission_nm: Option<f64>,
    },
    RefractiveIndex,
    /// An evaporative light scattering detector.
    LightScattering,
    /// A charged aerosol detector.
    ChargedAerosol,
    Conductivity,
    /// An analog signal the format names no detector for.
    Analog,
    Pressure,
    Temperature,
    FlowRate,
    /// The share of one solvent in the mobile phase.
    SolventComposition,
}

/// When a channel's points were taken.
#[derive(Debug, Clone, PartialEq)]
pub enum Times {
    /// Evenly spaced: the first point's time and the interval, in minutes.
    Uniform {
        start_minutes: f64,
        interval_minutes: f64,
    },
    /// Each point's time in minutes, one per point: the stored times converted from the file's time unit, so a time
    /// stored in seconds is divided by 60 and may not multiply back to the same bits. NaN where a time holds no value.
    Listed(Vec<f64>),
}

/// One detector channel that is not mass spectrometry.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    /// What the channel measures, or `None` when no sourced field names it.
    pub detector: Option<Detector>,
    /// The unit of `values`, or `None` when the file names none that a table sources.
    pub unit: Option<Unit>,
    pub times: Times,
    /// Every point as stored.
    pub values: Vec<f64>,
}
