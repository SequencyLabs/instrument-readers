//! ANDI chromatography writer: one detector channel that is not mass spectrometry, as netCDF classic in the AIA
//! chromatography layout (ASTM E1947), one file per channel.
//!
//! The layout is the AIA template `CHROM12.CDL` ("AIA Specification Version 1.0", 1-26-92), the CDL template of the
//! ASTM E1947 chromatography data standard. The ASTM E1947 text was not available: ASTM sells it, and no public copy
//! was found. The template is public as `andichrom/distribution/CHROM12.CDL` in the AIA legacy distribution,
//! `AIA_MS10.zip` (<https://downloads.sourceforge.net/project/andi/andi/AIA%20MS10%20Distribution/AIA_MS10.zip>),
//! SHA-256 `89e2e37e341d15a1ab98406f9f6dd5573cc3c2323915f47e20c49c97578e2f70`, the file [`crate::andi`] reads by.
//! Each item below cites its information class, the template's lines, and its `M` marks, which name the categories
//! that require it.
//!
//! The file holds Category 1 only, raw data with no peak table, so `dataset_completeness` is `C1` and the template's
//! `peak_number` dimension, peak variables and `error_log` are left out. A fixed dimension of length 0 would read as
//! netCDF's unlimited dimension. The writer writes no character variable, and no attribute that holds a sample,
//! operator, method or instrument name.
//!
//! An open file carries only trainable data: the detector's points with their time axis and units. Every number is
//! `float`, as `CHROM12.CDL` declares `actual_run_time_length`, `actual_sampling_interval` and `actual_delay_time`
//! (lines 95 to 97), `ordinate_values` (line 98) and `raw_data_retention` (line 102). netCDF's `float` is a 32-bit IEEE
//! 754 number. The writer never rounds: a channel holding a value, a point or a time, that is not exactly a `float`, is
//! withheld as [`Withheld::NotF32Exact`].
//!
//! `detector_minimum_value` and `detector_maximum_value` (M1, lines 87 and 88) are left out: they summarize the points,
//! which the file holds whole, and the writer neither carries nor computes them.
//!
//! A NaN point is a missing point. It is written as netCDF's default fill value for `float`, which
//! `ordinate_values:_FillValue` declares, since the template sets none. An infinite point refuses the channel, and so
//! does a point whose magnitude is at or above [`FILL_LIMIT`], 9.9e36, which readers take for a missing one.
//!
//! The time variables are written as the channel's source stores them: the writer derives none from another, and
//! [`axis`] alone decides which are written. A channel is written when its stored times place every point: either
//! listed times, one per point, written as `raw_data_retention` with `uniform_sampling_flag` `N` (line 103: "M1 only
//! if uniform_sampling_flag = N"), or a stored `actual_delay_time` and `actual_sampling_interval`, which place point
//! `i` at delay + i × interval. Without either it is withheld as [`Withheld::TimeAbsent`]. A time variable the source
//! does not store is left out, though the template marks `actual_run_time_length`, `actual_sampling_interval` and
//! `actual_delay_time` M12 (lines 95 to 97), as `retention_unit` is when no unit is named:
//! - `actual_run_time_length` has no definition in the template, and the sources that define or read it disagree. The
//!   ANDI/MS specification (`andims/disk1/ANDI_1.ZIP`, `DOC/ANDI_S10.PS`, sections 4.6.22 and 4.6.23, in the same AIA
//!   distribution) reads it as "the time between the injection and the acquisition of the last scan" and as "actual
//!   delay time plus sampling period". OpenChrom at commit `fd4a9354259df3c7c7eab66c0d4d2d42c208d73c` reads it as the
//!   last point's time, (run length − delay) / (n − 1) per point (`AbstractCDFChromatogramArrayReader.java`, lines 99
//!   to 105), and uses the stored interval when it is absent (lines 93 to 98). chromConverter at commit
//!   `2e039c76ac61f0a6927f7f12ed7ea6b4f7dfe068` reads it as n × interval, and only when the interval is not positive
//!   (`R/read_cdf.R`, lines 106 to 111). A computed run length would be one of these readings, and one that OpenChrom
//!   would read as a stretched axis, so the writer computes none.
//! - With listed times, the template defines neither a delay nor an interval from them, so none is computed. OpenChrom
//!   at that commit refuses a file without `actual_delay_time` or `actual_sampling_interval` (lines 69 to 79), so it
//!   does not read a channel whose source lists its times and stores neither; chromConverter reads its listed times
//!   (lines 97 to 100).
//!
//! Times must increase: listed times that go back, or, with no listed times, a sampling interval that is not positive,
//! refuse the channel as [`Withheld::TimesNotIncreasing`]. Equal neighbouring listed times are written, as stored. A
//! channel of one point has no interval to check. A stored run length is written as stored, and is not checked against
//! the other times: the public files store it by several readings.
//!
//! The writer writes only names the template lists, and spells `detector_name` and `detector_unit` with the closed
//! tables [`crate::andi`] reads them by, so a file this module writes reads back to the channel's detector and unit. A
//! channel holding what neither the template nor those tables has a place for, such as a detector's wavelength, or a
//! detector or a unit no table spells, is withheld whole as [`Withheld::NoTemplateSlot`], not written with it left
//! out. With no detector, `detector_name`, which no category requires, is left out. With no unit, `detector_unit`,
//! which the template marks M1 (line 89), is written as the empty string, which names no unit; the template's own
//! example writes one attribute with no value, `detection_method_name`, as a single space (line 82).
//!
//! No value is rescaled or converted. Times are written in the unit the channel holds them in, the unit its source file
//! stores them in, bit for bit, and `retention_unit` (M12, line 94) names that unit with a spelling of the time unit
//! table [`crate::andi`] reads it by: `time in seconds`, the template's own, for seconds, and `Minutes`, which
//! Shimadzu's `CLASSVP.CDF` writes, for minutes. A unit the table does not spell, such as milliseconds, times that do
//! not share one named unit ([`StoredUnit::Disagreeing`]), since the template has one `retention_unit`, and a time the
//! source scales ([`StoredUnit::Scaled`]), since the template has no slot for a scale, each withhold the channel as
//! [`Withheld::NoTemplateSlot`]. When no time variable names a unit, `retention_unit` is left out, though the template
//! marks it M12: the template's example spells seconds (line 94), but it states no default, so the writer assumes none
//! and writes no unit it does not have. Readers that read `retention_unit` read the axis right: [`crate::andi`], and
//! chromConverter's `read_cdf` at commit `2e039c76ac61f0a6927f7f12ed7ea6b4f7dfe068`, which divides minutes from seconds
//! by `retention_unit` (`R/read_cdf.R`, `andi_retention_divisor`, lines 82 to 90). A reader that assumes seconds
//! misreads a minutes file by a factor of 60.
//!
//! The container is ours (`WRITERS.md`). `dataset_date_time_stamp`, the time the file was made, is a fixed value. Of
//! the acquisition settings a model needs, the template has a slot for one, `sample_injection_volume` (line 75), which
//! is written as the decimal text its source stores, as the template writes it (`"2.0"`), with no unit, since the
//! template has no slot for one. No other text is written: not `injection_date_time_stamp`, though the template marks
//! it M12345, nor any sample, operator, method or instrument name. The software version, `appl_sw_revision`, has no
//! template slot, and is left out.
//!
//! The bytes come from the `netcdf3` crate. [`self_check`] walks them again with this crate's own netCDF walker,
//! [`crate::netcdf::Walk`], before they are returned. It accepts only this module's dimensions, attributes and
//! variables, each string attribute one of this module's constants, a closed table's spelling, the [`ExportId`] or a
//! decimal, and it requires the file's header to be byte for byte the one the walk's values encode to.

use std::cell::RefCell;
use std::io::{Cursor, Seek, SeekFrom, Write};
use std::rc::Rc;

use netcdf3::{DataSet, FileWriter, Version};

use crate::andi::decimal::Decimal;
use crate::andi::vocabulary::{
    detector_spelling, injection_volume, signal_unit_spelling, time_unit_spelling, writes_detector,
    writes_signal_unit, writes_time_unit,
};
use crate::document::Unit;
use crate::export::id::ExportId;
use crate::export::jcamp::{ORIGIN, OWNER};
use crate::netcdf::{DropKind, NcType, NetCdfVersion, Walk, WalkedAttr};

/// File name of a channel written as `id`: the ID's text and `.cdf`. Each channel of a run takes its own ID, which
/// [`crate::export::ids`] numbers, so each file name differs.
#[must_use]
pub fn file_name(id: &ExportId) -> String {
    format!("{}.cdf", id.as_str())
}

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

/// The unit a channel's times are stored in, as its source names it, or why the file cannot name it. `CHROM12.CDL`
/// gives the time variables in one unit, `retention_unit` (lines 94 to 97), with no scale, so a channel whose time
/// variables do not share one named unit, or that scales a time, is withheld as [`Withheld::NoTemplateSlot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredUnit {
    /// Every time variable is stored in this unit.
    Named(Unit),
    /// No time variable names a unit, so the unit is unknown: the file leaves `retention_unit` out.
    Unnamed,
    /// The time variables do not share one named unit: they name different units, one names a unit beside one that
    /// names none, or one names a unit the vocabulary does not read. The writer converts nothing and assumes no unit,
    /// so the channel is withheld.
    Disagreeing,
    /// The source scales a time variable with `scale_factor` or `add_offset`. The template has no slot for a scale,
    /// and the writer applies none, so the channel is withheld.
    Scaled,
}

/// A channel's time variables, each as its source stores it, in [`Times::unit`]: `None` where the source has no such
/// variable, or it holds no value. Nothing here is derived from anything else.
#[derive(Debug, Clone, PartialEq)]
pub struct Times {
    /// The unit the source stores the times in.
    pub unit: StoredUnit,
    /// `actual_delay_time`: when the first point was taken.
    pub delay: Option<f64>,
    /// `actual_sampling_interval`.
    pub interval: Option<f64>,
    /// `actual_run_time_length`.
    pub run_length: Option<f64>,
    /// `raw_data_retention`, each point's time, when the source lists them: NaN where a time holds no value. With
    /// none, the points are evenly spaced, from `delay` by `interval`.
    pub listed: Option<Vec<f64>>,
}

/// One detector channel that is not mass spectrometry.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    /// What the channel measures, or `None` when no sourced field names it.
    pub detector: Option<Detector>,
    /// The unit of `values`, or `None` when the file names none that a table sources.
    pub unit: Option<Unit>,
    pub times: Times,
    /// Every point as stored, widened to `f64` exactly: NaN where a point holds no value.
    pub values: Vec<f64>,
    /// The volume injected, as its source stores it, with no unit: the template's `sample_injection_volume` has none.
    pub injection_volume: Option<Decimal>,
}

/// Why a channel was not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Withheld {
    /// A channel with no points has no `point_number`, since a dimension of length 0 is netCDF's unlimited dimension.
    #[error("the channel has no points")]
    NoPoints,
    /// `Times::listed` holds a different number of times than there are points.
    #[error("the channel lists {times} times for {points} points")]
    TimesMismatch { times: usize, points: usize },
    /// Listed times go back, or, with no listed times, the sampling interval is not positive, so the points have no
    /// time axis a reader can lay out. A channel of one point has no interval to check, and is written.
    #[error("the channel's times do not increase")]
    TimesNotIncreasing,
    /// A point is infinite, or a time is not finite. A NaN point is a missing one, written as the fill value.
    #[error("a value is not finite")]
    NotFinite,
    /// A point's magnitude is at or above [`FILL_LIMIT`], so a reader would take it for a missing point.
    #[error("a point's magnitude is at or above the netCDF fill limit")]
    PointAtFill,
    /// A point, or a time, is not exactly a `float`, the type the template declares. The writer does not
    /// round.
    #[error("a value is not exactly a 32-bit float")]
    NotF32Exact,
    /// The channel holds something neither the template nor [`crate::andi`]'s closed tables has a place for: a
    /// detector's wavelength; a detector, a unit or a time unit no table spells; times in disagreeing units; or a
    /// scaled time. Writing the channel without it would describe it in part, so it is withheld whole.
    #[error("the channel holds a value the ANDI template has no slot for")]
    NoTemplateSlot,
    /// The channel's stored times do not place every point: it lists no times, and lacks `actual_delay_time` or
    /// `actual_sampling_interval`. The writer does not compute one from the others.
    #[error("the stored times do not place every point")]
    TimeAbsent,
    /// The `netcdf3` crate refused the data set, such as one too large for netCDF classic.
    #[error("netCDF classic cannot hold the channel")]
    Container,
    /// The written file failed [`self_check`].
    #[error("self-check: {0}")]
    SelfCheck(&'static str),
}

/// The template's `dimensions` section (lines 14 to 38): the predefined string lengths, which "should not be changed
/// by your data source program". No variable here uses them.
const STRING_DIMENSIONS: &[(&str, usize)] = &[
    ("_2_byte_string", 2),
    ("_4_byte_string", 4),
    ("_8_byte_string", 8),
    ("_16_byte_string", 16),
    ("_32_byte_string", 32),
    ("_64_byte_string", 64),
    ("_128_byte_string", 128),
    ("_255_byte_string", 255),
];
/// The template's `dimensions` section, M1: "point number dimension for raw data" (line 38).
const POINT_NUMBER: &str = "point_number";

/// Administrative Information Class, M12345. Category 1 only: raw data, no peak table.
const DATASET_COMPLETENESS: &str = "C1";
/// Administrative Information Class, M12345. The template's own revision.
const AIA_TEMPLATE_REVISION: &str = "1.0";
/// Administrative Information Class, M12345. The template's value: "It requires Version 2.0 of netCDF".
const NETCDF_REVISION: &str = "2.0";
/// Administrative Information Class. The file's own creation time, container metadata: a fixed value, in the template's
/// `YYYYMMDDhhmmss±hhmm`.
pub const DATASET_DATE_TIME_STAMP: &str = "19700101000000+0000";

/// netCDF's default fill for `float`, `NC_FILL_FLOAT`, 9.9692099683868690e+36, which marks a missing point. The
/// template sets no fill value, so the writer uses netCDF's default, from `netcdf.h` and the netCDF classic format
/// specification (<https://docs.unidata.ucar.edu/netcdf-c/current/file_format_specifications.html>), and declares it
/// as `ordinate_values:_FillValue`.
pub const FILL_F32: f32 = f32::from_bits(0x7cf0_0000);

/// The least magnitude the writer refuses in a point: 9.9e36, which readers take for a missing point at and above,
/// since each treats more than the fill itself as missing:
/// - the netCDF Users Guide, Appendix A, "Attribute Conventions"
///   (<https://docs.unidata.ucar.edu/netcdf-c/current/attribute_conventions.html>): "If neither valid_min, valid_max
///   nor valid_range is defined then generic applications should define a valid range as follows. ... If the
///   _FillValue is positive then it defines a valid maximum, otherwise it defines a valid minimum. ... For floating
///   point types, the difference should be twice the minimum possible (1 in the least significant bit) to allow for
///   rounding error." So the valid maximum is two units in the last place below the fill.
/// - netcdf-java 5.5.3, in its enhanced mode, takes any value within a relative 1e-5 of the fill for the fill:
///   `EnhanceScaleMissingUnsignedImpl.isFillValue`, line 469 of `cdm/core/src/main/java/ucar/nc2/dataset/`, with
///   `Misc.defaultMaxRelativeDiffFloat`, `1.0e-5f`, line 25 of `cdm/core/src/main/java/ucar/nc2/util/Misc.java`.
/// - R's ncdf4 1.24 reads a value within `|_FillValue| * 1e-5` of the fill as `NA` (`src/ncdf.c`, line 518; the fill
///   comes from `_FillValue` when there is no `missing_value`, `R/ncdf4.R`, lines 997 to 1001).
///
/// A point below 9.9e36 in magnitude is more than a relative 1e-5 from the fill, so none of these readers takes it
/// for missing. The Users Guide bounds only the positive side; refusing the negative side too is the writer's choice.
/// A reader that compares a point with the fill by other means is not covered.
pub const FILL_LIMIT: f64 = 9.9e36;

/// Raw-Data Information Class, M1 (line 99): `ordinate_values:uniform_sampling_flag` for evenly spaced times.
const UNIFORM: &str = "Y";
/// Raw-Data Information Class, M1: `ordinate_values:uniform_sampling_flag` for listed times.
const LISTED: &str = "N";

/// `v` as a `float`, when it is exactly one.
fn exact_f32(v: f64) -> Result<f32, Withheld> {
    #[allow(clippy::cast_possible_truncation)]
    let f = v as f32;
    if f64::from(f).to_bits() == v.to_bits() {
        Ok(f)
    } else {
        Err(Withheld::NotF32Exact)
    }
}

/// `ordinate_values` as written: each NaN, a missing point, as the fill value, every other point as stored.
fn ordinate(v: &[f64]) -> Result<Vec<f32>, Withheld> {
    if v.iter().any(|p| p.is_infinite()) {
        return Err(Withheld::NotFinite);
    }
    if v.iter().any(|p| p.abs() >= FILL_LIMIT) {
        return Err(Withheld::PointAtFill);
    }
    v.iter()
        .map(|&p| {
            if p.is_nan() {
                Ok(FILL_F32)
            } else {
                exact_f32(p)
            }
        })
        .collect()
}

/// The netCDF output the `netcdf3` crate writes into, shared so its bytes can be taken back after the writer closes.
#[derive(Clone, Default)]
struct Buffer(Rc<RefCell<Cursor<Vec<u8>>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Seek for Buffer {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.0.borrow_mut().seek(to)
    }
}

/// The time variables as written, as `float`s: the delay, the sampling interval and the run length, each `None` when
/// the source does not store it and so the file leaves it out, and each point's time when the times are listed, each
/// in [`Times::unit`], as its source stores it, converted not at all.
#[derive(Debug, PartialEq)]
struct Axis {
    delay: Option<f32>,
    interval: Option<f32>,
    run_length: Option<f32>,
    listed: Option<Vec<f32>>,
}

impl Axis {
    /// The value of scalar time variable `name`, when the file holds it.
    fn scalar(&self, name: &str) -> Option<f32> {
        match name {
            "actual_delay_time" => self.delay,
            "actual_sampling_interval" => self.interval,
            "actual_run_time_length" => self.run_length,
            _ => None,
        }
    }

    /// Whether the file holds variable `name` of [`VARIABLES`].
    fn holds(&self, name: &str) -> bool {
        match name {
            "ordinate_values" => true,
            "raw_data_retention" => self.listed.is_some(),
            _ => self.scalar(name).is_some(),
        }
    }
}

/// The one decision on a channel's times, for `n` points: which time variables the file holds, and their values, or
/// why the channel is withheld. The stored times must place every point: listed times, one per point, that do not go
/// back; or, with none, a delay and a positive interval. Otherwise the channel is withheld as
/// [`Withheld::TimeAbsent`]. Each stored scalar is written as stored, and one not stored is left out: nothing is
/// derived. Every value must be finite, or the channel is withheld as [`Withheld::NotFinite`], and exactly a `float`,
/// or it is withheld as [`Withheld::NotF32Exact`].
fn axis(times: &Times, n: usize) -> Result<Axis, Withheld> {
    let finite = |v: f64| -> Result<f64, Withheld> {
        if v.is_finite() {
            Ok(v)
        } else {
            Err(Withheld::NotFinite)
        }
    };
    let (delay, interval, run_length) = (
        times.delay.map(finite).transpose()?,
        times.interval.map(finite).transpose()?,
        times.run_length.map(finite).transpose()?,
    );
    let listed = match &times.listed {
        None => {
            let interval = interval.ok_or(Withheld::TimeAbsent)?;
            delay.ok_or(Withheld::TimeAbsent)?;
            if n > 1 && interval <= 0.0 {
                return Err(Withheld::TimesNotIncreasing);
            }
            None
        }
        Some(t) if t.len() != n => {
            return Err(Withheld::TimesMismatch {
                times: t.len(),
                points: n,
            });
        }
        Some(t) => {
            let t = t
                .iter()
                .map(|&v| finite(v))
                .collect::<Result<Vec<f64>, Withheld>>()?;
            if t.windows(2).any(|w| w[1] < w[0]) {
                return Err(Withheld::TimesNotIncreasing);
            }
            Some(
                t.into_iter()
                    .map(exact_f32)
                    .collect::<Result<Vec<f32>, Withheld>>()?,
            )
        }
    };
    Ok(Axis {
        delay: delay.map(exact_f32).transpose()?,
        interval: interval.map(exact_f32).transpose()?,
        run_length: run_length.map(exact_f32).transpose()?,
        listed,
    })
}

/// Writes the channel as an ANDI chromatography netCDF classic file titled `id`, and checks it.
pub fn write(channel: &Channel, id: &ExportId) -> Result<Vec<u8>, Withheld> {
    let n = channel.values.len();
    if n == 0 {
        return Err(Withheld::NoPoints);
    }
    let points = ordinate(&channel.values)?;
    let detector_name = match channel.detector {
        None => None,
        Some(Detector::Absorbance {
            wavelength_nm: Some(_),
        })
        | Some(Detector::Fluorescence {
            excitation_nm: Some(_),
            ..
        })
        | Some(Detector::Fluorescence {
            emission_nm: Some(_),
            ..
        }) => return Err(Withheld::NoTemplateSlot),
        Some(d) => Some(detector_spelling(d).ok_or(Withheld::NoTemplateSlot)?),
    };
    let detector_unit = match channel.unit {
        None => "",
        Some(u) => signal_unit_spelling(u).ok_or(Withheld::NoTemplateSlot)?,
    };
    let axis = axis(&channel.times, n)?;
    let retention_unit = match channel.times.unit {
        StoredUnit::Named(u) => Some(time_unit_spelling(u).ok_or(Withheld::NoTemplateSlot)?),
        StoredUnit::Disagreeing | StoredUnit::Scaled => return Err(Withheld::NoTemplateSlot),
        StoredUnit::Unnamed => None,
    };
    let header = Header {
        id,
        n,
        axis: &axis,
        detector_name,
        detector_unit,
        retention_unit,
        injection_volume: channel.injection_volume.map(Decimal::text),
    };
    let data_set = data_set(&header).map_err(|_| Withheld::Container)?;
    let buffer = Buffer::default();
    let mut writer = FileWriter::open_seek_write(&file_name(id), Box::new(buffer.clone()))
        .map_err(|_| Withheld::Container)?;
    let written = (|| -> Result<(), netcdf3::WriteError> {
        writer.set_def(&data_set, Version::Classic, 0)?;
        writer.write_var_f32("ordinate_values", &points)?;
        for name in [
            "actual_run_time_length",
            "actual_sampling_interval",
            "actual_delay_time",
        ] {
            if let Some(v) = axis.scalar(name) {
                writer.write_var_f32(name, &[v])?;
            }
        }
        if let Some(t) = &axis.listed {
            writer.write_var_f32("raw_data_retention", t)?;
        }
        writer.close()
    })();
    written.map_err(|_| Withheld::Container)?;
    let bytes = Rc::try_unwrap(buffer.0)
        .map_err(|_| Withheld::Container)?
        .into_inner()
        .into_inner();
    self_check(&bytes, id)?;
    Ok(bytes)
}

/// What the header holds beyond the template's constants.
struct Header<'a> {
    id: &'a ExportId,
    n: usize,
    axis: &'a Axis,
    detector_name: Option<&'static str>,
    detector_unit: &'static str,
    retention_unit: Option<&'static str>,
    injection_volume: Option<String>,
}

/// Where a global attribute's value comes from. [`data_set`] writes it from there, and [`self_check`] accepts only a
/// value it could have come from.
#[derive(Clone, Copy)]
enum Source {
    /// A constant of this module.
    Const(&'static str),
    /// The [`ExportId`].
    Id,
    /// A spelling of [`crate::andi`]'s detector table, left out with no detector.
    Detector,
    /// A spelling of [`crate::andi`]'s signal unit table, or empty with no unit.
    Unit,
    /// A spelling of [`crate::andi`]'s time unit table: the unit the times are stored in, left out when it is unknown.
    TimeUnit,
    /// The injection volume's canonical decimal text, left out when the channel has none.
    InjectionVolume,
}

impl Source {
    /// Whether every file has the attribute.
    const fn required(self) -> bool {
        matches!(self, Self::Const(_) | Self::Id | Self::Unit)
    }
}

/// Every global attribute this module writes, in the order it writes them, the template's. Each, by its `CHROM12.CDL`
/// section, line and requirement mark:
///
/// | Item | Section | Line | Mark |
/// |---|---|---|---|
/// | `dataset_completeness`, `aia_template_revision`, `netcdf_revision` | Administrative Information Class | 49, 51, 52 | M12345 |
/// | `dataset_origin`, `dataset_owner`: the release's own name, as the JCAMP-DX `##ORIGIN` and `##OWNER` | Administrative Information Class | 55, 56 | `dataset_origin` M5 |
/// | `dataset_date_time_stamp`, a fixed value | Administrative Information Class | 57 | |
/// | `experiment_title`, the [`ExportId`] | Administrative Information Class | 59 | |
/// | `sample_injection_volume`, the decimal as stored, left out with none | Sample-Description Information Class | 75 | |
/// | `detector_name`, a spelling of the detector table, left out with no detector | Detection-Method Information Class | 83 | |
/// | `detector_unit`, a spelling of the signal unit table, empty with no unit | Detection-Method Information Class | 89 | M1 |
/// | `retention_unit`, a spelling of the time unit table: the unit the times are stored in, left out when unknown | Raw-Data Information Class | 94 | M12 |
const GLOBALS: &[(&str, Source)] = &[
    ("dataset_completeness", Source::Const(DATASET_COMPLETENESS)),
    (
        "aia_template_revision",
        Source::Const(AIA_TEMPLATE_REVISION),
    ),
    ("netcdf_revision", Source::Const(NETCDF_REVISION)),
    ("dataset_origin", Source::Const(ORIGIN)),
    ("dataset_owner", Source::Const(OWNER)),
    (
        "dataset_date_time_stamp",
        Source::Const(DATASET_DATE_TIME_STAMP),
    ),
    ("experiment_title", Source::Id),
    ("sample_injection_volume", Source::InjectionVolume),
    ("detector_name", Source::Detector),
    ("detector_unit", Source::Unit),
    ("retention_unit", Source::TimeUnit),
];

/// A variable this module writes. Every one is `float`.
struct Variable {
    name: &'static str,
    /// Whether every file has it. The time variables are written only as [`axis`] decides.
    required: bool,
    /// Whether it runs over `point_number` rather than being a scalar.
    over_points: bool,
}

/// Every variable this module writes, in the order it writes them. Each, by its `CHROM12.CDL` section, line and mark:
///
/// | Item | Section | Line | Mark |
/// |---|---|---|---|
/// | `actual_run_time_length`, `actual_sampling_interval`, `actual_delay_time`, each as stored, left out when not stored | Raw-Data Information Class | 95 to 97 | M12 |
/// | `ordinate_values(point_number)`, with [`ORDINATE_ATTRS`] | Raw-Data Information Class | 98 | M1 |
/// | `raw_data_retention(point_number)`, for listed times | Raw-Data Information Class | 102 | "M1 only if uniform_sampling_flag = N" |
const VARIABLES: &[Variable] = &[
    Variable {
        name: "actual_run_time_length",
        required: false,
        over_points: false,
    },
    Variable {
        name: "actual_sampling_interval",
        required: false,
        over_points: false,
    },
    Variable {
        name: "actual_delay_time",
        required: false,
        over_points: false,
    },
    Variable {
        name: "ordinate_values",
        required: true,
        over_points: true,
    },
    Variable {
        name: "raw_data_retention",
        required: false,
        over_points: true,
    },
];

/// An attribute of `ordinate_values`.
#[derive(Clone, Copy)]
enum OrdinateAttr {
    /// Raw-Data Information Class, M1 (line 99): [`UNIFORM`] or [`LISTED`].
    UniformSamplingFlag,
    /// netCDF's default fill for `float`, for a missing point; the template sets none.
    FillValue,
}

/// The attributes of `ordinate_values`, in the order this module writes them. No other variable has one.
const ORDINATE_ATTRS: &[(&str, OrdinateAttr)] = &[
    ("uniform_sampling_flag", OrdinateAttr::UniformSamplingFlag),
    ("_FillValue", OrdinateAttr::FillValue),
];

/// The data set's header, in the template's order: the template's `dimensions` section, `_2_byte_string` to
/// `_255_byte_string` and `point_number` (M1), then [`GLOBALS`], then [`VARIABLES`].
fn data_set(h: &Header<'_>) -> Result<DataSet, netcdf3::InvalidDataSet> {
    let mut ds = DataSet::new();
    for (name, len) in STRING_DIMENSIONS {
        ds.add_fixed_dim(name, *len)?;
    }
    ds.add_fixed_dim(POINT_NUMBER, h.n)?;

    for &(name, source) in GLOBALS {
        let text = match source {
            Source::Const(value) => Some(value),
            Source::Id => Some(h.id.as_str()),
            Source::Detector => h.detector_name,
            Source::Unit => Some(h.detector_unit),
            Source::TimeUnit => h.retention_unit,
            Source::InjectionVolume => h.injection_volume.as_deref(),
        };
        if let Some(text) = text {
            ds.add_global_attr_string(name, text)?;
        }
    }

    for v in VARIABLES {
        if !h.axis.holds(v.name) {
            continue;
        }
        let dims: &[&str] = if v.over_points { &[POINT_NUMBER] } else { &[] };
        ds.add_var_f32(v.name, dims)?;
        if v.name == "ordinate_values" {
            for &(attr, kind) in ORDINATE_ATTRS {
                match kind {
                    OrdinateAttr::UniformSamplingFlag => ds.add_var_attr_string(
                        v.name,
                        attr,
                        if h.axis.listed.is_some() {
                            LISTED
                        } else {
                            UNIFORM
                        },
                    )?,
                    OrdinateAttr::FillValue => {
                        ds.add_var_attr_f32(v.name, attr, vec![FILL_F32])?;
                    }
                }
            }
        }
    }
    Ok(ds)
}

/// Whether `attr` is text equal to `text`.
fn is_text(attr: &WalkedAttr<'_>, text: &str) -> bool {
    attr.nc_type == NcType::Char && attr.value == text.as_bytes()
}

/// Walks a written file again with [`crate::netcdf::Walk`], not the crate that wrote it, and refuses anything this
/// module does not write: another dimension, attribute or variable, a name written twice, a type other than `float`,
/// a string attribute that is not one of this module's constants, a closed table's spelling or `id`, or a byte the
/// walk does not place.
///
/// The check encodes the header again from what the walk read, with [`Walk::encode_header`], and requires every byte up
/// to [`Walk::header_end`] to match it. So `numrecs`, every name's and value's padding, and every list's tag must be
/// the ones the format's grammar writes. The first variable must begin at the header's end, each next one where the
/// last ends, and the last must end the file.
pub fn self_check(bytes: &[u8], id: &ExportId) -> Result<(), Withheld> {
    use Withheld::SelfCheck;
    let walk = Walk::new(bytes).map_err(|_| SelfCheck("not netCDF"))?;
    if walk.version != NetCdfVersion::Classic {
        return Err(SelfCheck("not netCDF classic"));
    }
    if bytes.get(..walk.header_end) != Some(walk.encode_header().as_slice()) {
        return Err(SelfCheck(
            "the header is not the one its walked values encode to",
        ));
    }
    if walk.dropped.iter().any(|d| d.kind != DropKind::Padding) {
        return Err(SelfCheck("bytes the walk does not place"));
    }

    let dims = &walk.dims;
    if dims.len() != STRING_DIMENSIONS.len() + 1
        || dims
            .iter()
            .zip(STRING_DIMENSIONS)
            .any(|((name, len), (want, want_len))| {
                *name != want.as_bytes() || *len != u32::try_from(*want_len).ok()
            })
    {
        return Err(SelfCheck("a dimension is not the template's"));
    }
    let points = dims
        .last()
        .filter(|(name, _)| *name == POINT_NUMBER.as_bytes())
        .and_then(|(_, len)| *len)
        .filter(|&n| n > 0)
        .ok_or(SelfCheck("no point_number"))?;
    let point_dim = dims.len() - 1;

    for (i, attr) in walk.globals.iter().enumerate() {
        if walk.globals[..i].iter().any(|a| a.name == attr.name) {
            return Err(SelfCheck("a global attribute is repeated"));
        }
        let Some(&(_, source)) = GLOBALS.iter().find(|(g, _)| g.as_bytes() == attr.name) else {
            return Err(SelfCheck("a global attribute this module does not write"));
        };
        let text = attr.value;
        let ok = attr.nc_type == NcType::Char
            && match source {
                Source::Const(c) => text == c.as_bytes(),
                Source::Unit => text.is_empty() || writes_signal_unit(text),
                Source::TimeUnit => writes_time_unit(text),
                Source::Id => text == id.as_str().as_bytes(),
                Source::Detector => writes_detector(text),
                Source::InjectionVolume => injection_volume(text).is_some(),
            };
        if !ok {
            return Err(SelfCheck(
                "a global attribute's value is not one this module writes",
            ));
        }
    }
    if GLOBALS.iter().any(|(name, source)| {
        source.required() && !walk.globals.iter().any(|a| a.name == name.as_bytes())
    }) {
        return Err(SelfCheck("a required global attribute is missing"));
    }

    let vars = &walk.vars;
    if vars
        .iter()
        .enumerate()
        .any(|(i, v)| vars[..i].iter().any(|w| w.name == v.name))
    {
        return Err(SelfCheck("a variable is repeated"));
    }
    let listed = vars.iter().any(|v| v.name == b"raw_data_retention");
    let mut end = walk.header_end;
    for var in vars {
        let Some(spec) = VARIABLES.iter().find(|v| v.name.as_bytes() == var.name) else {
            return Err(SelfCheck("a variable this module does not write"));
        };
        let want_dims: &[usize] = if spec.over_points { &[point_dim] } else { &[] };
        if var.nc_type != NcType::Float || var.dim_ids != want_dims {
            return Err(SelfCheck("a variable's type or shape is not this module's"));
        }
        let attrs_ok = if var.name == b"ordinate_values" {
            var.attrs.len() == ORDINATE_ATTRS.len()
                && var
                    .attrs
                    .iter()
                    .zip(ORDINATE_ATTRS)
                    .all(|(a, &(name, kind))| {
                        a.name == name.as_bytes()
                            && match kind {
                                OrdinateAttr::UniformSamplingFlag => {
                                    is_text(a, if listed { LISTED } else { UNIFORM })
                                }
                                OrdinateAttr::FillValue => {
                                    a.nc_type == NcType::Float && a.value == FILL_F32.to_be_bytes()
                                }
                            }
                    })
        } else {
            var.attrs.is_empty()
        };
        if !attrs_ok {
            return Err(SelfCheck("a variable's attributes are not this module's"));
        }
        let elements = if spec.over_points { points as usize } else { 1 };
        let begin = usize::try_from(var.begin).map_err(|_| SelfCheck("a variable's offset"))?;
        if var.vsize as usize != elements * 4 || begin != end {
            return Err(SelfCheck(
                "a variable's bytes are not where its shape puts them",
            ));
        }
        end = begin + elements * 4;
    }
    if VARIABLES
        .iter()
        .any(|spec| spec.required && !vars.iter().any(|v| v.name == spec.name.as_bytes()))
    {
        return Err(SelfCheck("a required variable is missing"));
    }
    let has = |name: &str| vars.iter().any(|v| v.name == name.as_bytes());
    if !listed && !(has("actual_delay_time") && has("actual_sampling_interval")) {
        return Err(SelfCheck(
            "evenly spaced points without a delay and a sampling interval",
        ));
    }
    if end != bytes.len() {
        return Err(SelfCheck("bytes past the last variable"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
