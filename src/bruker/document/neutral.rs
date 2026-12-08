//! The neutral NMR measurement the document builds for the open writers, and each FID or spectrum it withholds by a
//! named gap ([`super::gaps`]). An experiment with one acquired dimension, or with no `acqus` the reader reads, builds
//! a 1D [`doc::NmrExperiment`]; a 2D one builds a [`doc::NmrNd`]; one of three or more dimensions builds none.

use super::*;

/// The measurement and the withheld data, built from the document.
#[derive(Debug, Clone, Default)]
pub(super) struct Neutral {
    pub(super) measurement: Option<Measurement>,
    pub(super) withheld: Vec<WithheldMeasurement>,
}

/// A processing whose every axis is placed, with its frequency axes.
type Placed<'a> = (&'a Processing, Vec<doc::FrequencyAxis>);

impl BrukerDocument {
    /// The measurement and the withheld data, built from the document as it is now.
    pub(super) fn neutral(&self) -> Neutral {
        let mut withheld = Vec::new();
        let dims = self.acquisition.as_ref().map_or(1, |a| a.axes.len().max(1));
        let placed = self.placed(dims, &mut withheld);
        let measurement = if dims == 1 {
            self.one_d(placed, &mut withheld)
        } else {
            self.multidimensional(dims, placed, &mut withheld)
        };
        Neutral {
            measurement,
            withheld,
        }
    }

    /// The regions of the measured fields of `file`: the points of a signal file.
    fn measured(&self, file: FileIndex) -> Vec<Region> {
        self.fields
            .iter()
            .filter(|f| f.kind == FieldKind::Measured && f.region.file == file)
            .map(|f| f.region)
            .collect()
    }

    /// The acquired `fid` or `ser` withheld for `gap`.
    fn withheld_fid(&self, gap: AllowedWithheldMeasurement, f: &Fid) -> WithheldMeasurement {
        WithheldMeasurement {
            regions: self.measured(f.file),
            name: gap.name,
            counts: Counts {
                fids: 1,
                points: f.points.len(),
                ..Counts::default()
            },
        }
    }

    /// The spectra of a processing withheld for `gap`, as the measurements count them: a 1D processing once, its
    /// `1r` (or its `1i` when it has no `1r`) with its other part, and each part of a multidimensional one apiece.
    fn withheld_spectra(
        &self,
        gap: AllowedWithheldMeasurement,
        p: &Processing,
    ) -> Vec<WithheldMeasurement> {
        let one = |regions: Vec<Region>, points: usize| WithheldMeasurement {
            regions,
            name: gap.name,
            counts: Counts {
                spectra: 1,
                points,
                ..Counts::default()
            },
        };
        if p.axes.len() == 1 {
            let first = p
                .spectra
                .iter()
                .find(|s| s.parts == [Part::Real])
                .or_else(|| p.spectra.first());
            first
                .map(|s| {
                    let regions = p
                        .spectra
                        .iter()
                        .flat_map(|s| self.measured(s.file))
                        .collect();
                    one(regions, s.values.len())
                })
                .into_iter()
                .collect()
        } else {
            p.spectra
                .iter()
                .map(|s| one(self.measured(s.file), s.values.len()))
                .collect()
        }
    }

    /// Each processing with a spectrum whose axes the measurement can hold, placed; the others are withheld: a 1D one
    /// with no `1r`, one whose dimension count differs from the acquisition's, and one with an axis not placed.
    fn placed(&self, dims: usize, withheld: &mut Vec<WithheldMeasurement>) -> Vec<Placed<'_>> {
        let mut out = Vec::new();
        for p in self.processings.iter().filter(|p| !p.spectra.is_empty()) {
            let gap = if p.axes.len() == 1 && !p.spectra.iter().any(|s| s.parts == [Part::Real]) {
                Some(NO_REAL_PART)
            } else if p.axes.len() != dims {
                Some(if self.acquisition.is_none() {
                    UNTIMED_INDIRECT
                } else {
                    OTHER_DIMENSIONS
                })
            } else {
                None
            };
            if let Some(gap) = gap {
                withheld.extend(self.withheld_spectra(gap, p));
                continue;
            }
            match p
                .axes
                .iter()
                .map(frequency_axis)
                .collect::<Option<Vec<_>>>()
            {
                Some(axes) => out.push((p, axes)),
                None => withheld.extend(self.withheld_spectra(UNPLACED_SPECTRUM, p)),
            }
        }
        out
    }

    /// The 1D experiment: the `fid`, complex or real, and each 1D processing with its `1r` and, when present, `1i`.
    fn one_d(
        &self,
        placed: Vec<Placed<'_>>,
        withheld: &mut Vec<WithheldMeasurement>,
    ) -> Option<Measurement> {
        let fid = self.fid.as_ref().and_then(|f| {
            let mode = self.acquisition.as_ref().and_then(|a| a.acquisition_mode);
            let (Some(sw_h), Some(mode)) = (self.direct_sw_h(), mode) else {
                withheld.push(self.withheld_fid(UNTIMED_FID, f));
                return None;
            };
            let factor = f.storage.factor();
            let mode = detection_mode(mode);
            Some(match &f.points {
                Points::Complex(points) => doc::Fid {
                    real: doc::Points::F64(points.iter().map(|c| c.re).collect()),
                    imag: Some(doc::Points::F64(points.iter().map(|c| c.im).collect())),
                    factor,
                    dwell_s: 1.0 / sw_h,
                    mode,
                },
                Points::Real(points) => doc::Fid {
                    real: doc::Points::F64(points.clone()),
                    imag: None,
                    factor,
                    dwell_s: 1.0 / (2.0 * sw_h),
                    mode,
                },
            })
        });
        let spectra: Vec<doc::Spectrum> = placed
            .into_iter()
            .filter_map(|(p, mut axes)| {
                let part = |part: Part| {
                    p.spectra
                        .iter()
                        .find(|s| s.parts == [part])
                        .map(|s| doc::Points::F64(s.values.clone()))
                };
                let procs = self.parameter_file("procs", Some(p.procno));
                let phase = |key: &str| procs.and_then(|f| f.number(key));
                Some(doc::Spectrum {
                    real: part(Part::Real)?,
                    imag: part(Part::Imaginary),
                    factor: p.storage.factor(),
                    axis: axes.remove(0),
                    phc0_deg: phase("$PHC0"),
                    phc1_deg: phase("$PHC1"),
                })
            })
            .collect();
        if fid.is_none() && spectra.is_empty() {
            return None;
        }
        Some(Measurement::Nmr(Box::new(doc::NmrExperiment {
            fid,
            spectra,
            params: self.params(),
        })))
    }

    /// The 2D experiment: the `ser` and each 2D processing, every part a quadrant. A `fid` beside `acqu2s` is withheld,
    /// and a 3D experiment withholds all.
    fn multidimensional(
        &self,
        dims: usize,
        placed: Vec<Placed<'_>>,
        withheld: &mut Vec<WithheldMeasurement>,
    ) -> Option<Measurement> {
        let axes = self.acquisition.as_ref().map_or(&[][..], |a| &a.axes);
        let ser = self.fid.as_ref().filter(|f| f.kind == FidKind::Ser);
        if let Some(f) = self.fid.as_ref().filter(|f| f.kind == FidKind::Fid) {
            withheld.push(self.withheld_fid(OTHER_DIMENSIONS, f));
        }
        let indirect = if dims > 2 {
            Err(THREE_D)
        } else {
            indirect_axes(&axes[1..])
        };
        let indirect = match indirect {
            Ok(indirect) => indirect,
            Err(gap) => {
                withheld.extend(ser.map(|f| self.withheld_fid(gap, f)));
                for (p, _) in &placed {
                    withheld.extend(self.withheld_spectra(gap, p));
                }
                return None;
            }
        };
        let ser = ser.and_then(|f| {
            let Some(sw_h) = self.direct_sw_h() else {
                withheld.push(self.withheld_fid(UNTIMED_FID, f));
                return None;
            };
            let Points::Complex(points) = &f.points else {
                withheld.push(self.withheld_fid(REAL_SER, f));
                return None;
            };
            Some(doc::Ser {
                real: doc::Points::F64(points.iter().map(|c| c.re).collect()),
                imag: doc::Points::F64(points.iter().map(|c| c.im).collect()),
                factor: f.storage.factor(),
                dwell_s: 1.0 / sw_h,
            })
        });
        let spectra: Vec<doc::SpectrumNd> = placed
            .into_iter()
            .map(|(p, axes)| doc::SpectrumNd {
                axes,
                factor: p.storage.factor(),
                quadrants: p
                    .spectra
                    .iter()
                    .map(|s| doc::Quadrant {
                        parts: s
                            .parts
                            .iter()
                            .map(|part| match part {
                                Part::Real => doc::Part::Real,
                                Part::Imaginary => doc::Part::Imaginary,
                            })
                            .collect(),
                        values: doc::Points::F64(s.values.clone()),
                    })
                    .collect(),
            })
            .collect();
        if ser.is_none() && spectra.is_empty() {
            return None;
        }
        Some(Measurement::NmrNd(Box::new(doc::NmrNd {
            ser,
            spectra,
            params: self.params(),
            indirect,
        })))
    }

    /// `SW_h` of `acqus` when above zero: it times the `fid` or `ser`.
    fn direct_sw_h(&self) -> Option<f64> {
        self.acquisition
            .as_ref()
            .and_then(|a| a.axes.first())
            .and_then(|d| f64_of(d.sw_h))
            .filter(|&w| w > 0.0)
    }

    /// The neutral parameters of the experiment, from `acqus`: its direct dimension's, and the experiment's own.
    fn params(&self) -> doc::NmrParams {
        let Some(a) = self.acquisition.as_ref() else {
            return doc::NmrParams::default();
        };
        let direct = a.axes.first();
        let constant = |n: Option<&Named>| n.and_then(Named::constant);
        let count = |n: Option<Scalar<Count>>| {
            n.as_ref()
                .and_then(as_int)
                .and_then(|v| u64::try_from(v).ok())
        };
        doc::NmrParams {
            nucleus: constant(direct.and_then(|d| d.nucleus.as_ref()))
                .and_then(Nucleus::from_table),
            observe_mhz: f64_of(direct.and_then(|d| d.sfo1)),
            base_mhz: f64_of(direct.and_then(|d| d.bf1)),
            spectral_width_hz: f64_of(direct.and_then(|d| d.sw_h)),
            transmitter_offset_hz: f64_of(direct.and_then(|d| d.o1)),
            solvent: constant(a.solvent.as_ref()).and_then(Solvent::from_table),
            temperature_k: f64_of(a.temperature),
            pulse_program: constant(a.pulse_program.as_ref()).and_then(PulseProgram::from_table),
            group_delay: f64_of(a.group_delay),
            decim: f64_of(a.decimation),
            dspfvs: a.dsp_firmware.as_ref().and_then(as_int),
            scans: count(a.scans),
            dummy_scans: count(a.dummy_scans),
            receiver_gain: f64_of(a.receiver_gain),
            relaxation_delay_s: a.relaxation_delay(),
        }
    }
}

/// How `AQ_mod` detects the points, as JCAMP-DX names it. "Processing Commands and Parameters" (v007, pp. 62 and 63,
/// `ft`) gives the Fourier transform mode `ft` takes for each, by "the acquisition mode; single, sequential or
/// simultaneous": `qf` single channel, `qseq` quadrature real (sequential), `qsim` and `DQD` quadrature complex.
/// "Acquisition Commands and Parameters" (H9775SA4_018, p. 16, `AQ_mod`) calls `DQD` a "simultaneous mode".
const fn detection_mode(mode: AcquisitionMode) -> doc::DetectionMode {
    match mode {
        AcquisitionMode::Qf => doc::DetectionMode::Single,
        AcquisitionMode::Qseq => doc::DetectionMode::Sequential,
        AcquisitionMode::Qsim | AcquisitionMode::Dqd => doc::DetectionMode::Simultaneous,
    }
}

/// The frequency axis of a processing axis: `SI` points, the first at `OFFSET * SF` Hz, spanning `SW_p` Hz, referenced
/// to `SF` MHz. `None` without `SF` and `SW_p` above zero and `OFFSET`.
fn frequency_axis(axis: &ProcessingAxis) -> Option<doc::FrequencyAxis> {
    let sf = f64_of(axis.sf).filter(|&v| v > 0.0)?;
    let sw_p = f64_of(axis.sw_p).filter(|&v| v > 0.0)?;
    let offset = f64_of(axis.offset)?;
    Some(doc::FrequencyAxis {
        size: axis.si,
        first_hz: offset * sf,
        spectral_width_hz: sw_p,
        reference_mhz: sf,
    })
}

/// Each indirect dimension as the neutral type holds it, or the gap that withholds the experiment. Its width is
/// `SW_h` of its own file ([`UNTIMED_INDIRECT`] gives the sources). A missing `FnMODE` is
/// [`doc::FnMode::Undefined`]. The signal decoder has already checked that a `ser` holds the product of their `TD`
/// rows.
fn indirect_axes(
    axes: &[AcquisitionAxis],
) -> std::result::Result<Vec<doc::IndirectAxis>, AllowedWithheldMeasurement> {
    let positive = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
    axes.iter()
        .map(|a| {
            let size =
                a.td.as_ref()
                    .and_then(as_int)
                    .and_then(|v| usize::try_from(v).ok())
                    .filter(|&v| v > 0)
                    .ok_or(UNTIMED_INDIRECT)?;
            let spectral_width_hz = positive(f64_of(a.sw_h)).ok_or(UNTIMED_INDIRECT)?;
            let fn_mode = match a.fn_mode.as_ref() {
                None => doc::FnMode::Undefined,
                Some(code) => as_int(code)
                    .and_then(doc::FnMode::from_code)
                    .ok_or(UNKNOWN_FN_MODE)?,
            };
            Ok(doc::IndirectAxis {
                nucleus: a
                    .nucleus
                    .as_ref()
                    .and_then(Named::constant)
                    .and_then(Nucleus::from_table),
                observe_mhz: f64_of(a.sfo1),
                spectral_width_hz,
                transmitter_offset_hz: f64_of(a.o1),
                fn_mode,
                size,
            })
        })
        .collect()
}
