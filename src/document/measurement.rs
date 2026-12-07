//! The neutral measurements a document builds, one kind per open format.

use crate::document::{NmrExperiment, NmrNd};
use crate::export::andi::Channel;
use crate::export::jcamp_spectrum::Spectrum1D;
use crate::export::mzml::MsRun;

/// One neutral measurement: numbers, closed enums and nothing a lab wrote.
#[derive(Debug, Clone, PartialEq)]
pub enum Measurement {
    /// A mass spectrometry run, with any diode-array data as absorption spectra; or a diode-array run alone. mzML.
    MsRun(MsRun),
    /// One detector channel that is not mass spectrometry, such as a single UV wavelength, a pump pressure or an oven
    /// temperature. netCDF in the ANDI chromatography layout.
    Channel(Channel),
    /// An NMR experiment: its FID and every processed spectrum. JCAMP-DX.
    Nmr(Box<NmrExperiment>),
    /// A multidimensional NMR experiment: its `ser` and every part of every processed spectrum. JCAMP-DX, which is
    /// written for 2D only so far.
    NmrNd(Box<NmrNd>),
    /// An infrared or ultraviolet spectrum. JCAMP-DX.
    Spectrum(Spectrum1D),
}

/// How much a measurement, or a file's own headers, hold. The fidelity check compares the counts the source file
/// declares with the measurements' and the open files'.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Spectra: mass spectra, absorption spectra, processed NMR spectra and 1D spectra. Each part of a
    /// multidimensional processed spectrum, such as a `2ri`, counts as a spectrum, since each has a file of its own.
    pub spectra: usize,
    /// Chromatograms and detector channels.
    pub chromatograms: usize,
    /// NMR FIDs.
    pub fids: usize,
    /// Points across all of them: one per x value, so a complex point counts once. A multidimensional array counts
    /// every point of every row.
    pub points: usize,
}

impl std::ops::Add for Counts {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            spectra: self.spectra + other.spectra,
            chromatograms: self.chromatograms + other.chromatograms,
            fids: self.fids + other.fids,
            points: self.points + other.points,
        }
    }
}

impl std::iter::Sum for Counts {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::default(), |a, b| a + b)
    }
}

impl Measurement {
    /// What the measurement holds.
    #[must_use]
    pub fn counts(&self) -> Counts {
        match self {
            Self::MsRun(run) => Counts {
                spectra: run.scans.len() + run.absorption.len(),
                chromatograms: run.chromatograms.len(),
                fids: 0,
                points: run.scans.iter().map(|s| s.mz.len()).sum::<usize>()
                    + run
                        .absorption
                        .iter()
                        .map(|s| s.wavelength_nm.len())
                        .sum::<usize>()
                    + run
                        .chromatograms
                        .iter()
                        .map(|c| c.time_minutes.len())
                        .sum::<usize>(),
            },
            Self::Channel(c) => Counts {
                chromatograms: 1,
                points: c.values.len(),
                ..Counts::default()
            },
            Self::Nmr(e) => Counts {
                spectra: e.spectra.len(),
                chromatograms: 0,
                fids: usize::from(e.fid.is_some()),
                points: e.fid.as_ref().map_or(0, |f| f.real.len())
                    + e.spectra.iter().map(|s| s.real.len()).sum::<usize>(),
            },
            Self::NmrNd(e) => Counts {
                spectra: e.spectra.iter().map(|s| s.quadrants.len()).sum(),
                chromatograms: 0,
                fids: usize::from(e.ser.is_some()),
                points: e.ser.as_ref().map_or(0, |s| s.real.len())
                    + e.spectra
                        .iter()
                        .flat_map(|s| &s.quadrants)
                        .map(|q| q.values.len())
                        .sum::<usize>(),
            },
            Self::Spectrum(s) => Counts {
                spectra: 1,
                points: s.y.len(),
                ..Counts::default()
            },
        }
    }
}
