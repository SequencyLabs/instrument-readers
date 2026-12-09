use crate::document::{NmrExperiment, NmrNd};
use crate::export::andi::Channel;
use crate::export::jcamp_spectrum::Spectrum1D;
use crate::export::mzml::AbsorbanceRun;

#[derive(Debug, Clone, PartialEq)]
pub enum Measurement {
    AbsorbanceRun(AbsorbanceRun),
    Channel(Channel),
    Nmr(Box<NmrExperiment>),
    NmrNd(Box<NmrNd>),
    Spectrum(Spectrum1D),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub spectra: usize,
    pub chromatograms: usize,
    pub fids: usize,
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
    #[must_use]
    pub fn counts(&self) -> Counts {
        match self {
            Self::AbsorbanceRun(run) => Counts {
                spectra: run.absorption.len(),
                chromatograms: run.chromatograms.len(),
                fids: 0,
                points: run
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
