use std::cell::RefCell;
use std::io::{Cursor, Seek, SeekFrom, Write};
use std::rc::Rc;

use netcdf3::{DataSet, FileWriter, Version};

pub(crate) use crate::andi::decimal::Decimal;
use crate::andi::vocabulary::{
    DETECTORS, Meaning, SIGNAL_UNITS, TIME_UNITS, injection_volume, spelling, writes,
};
use crate::document::Unit;
use crate::export::Stamp;
use crate::export::id::ExportId;
use crate::netcdf::{DropKind, NcType, NetCdfVersion, Walk, WalkedAttr};

#[must_use]
pub(crate) fn file_name(id: &ExportId) -> String {
    format!("{}.cdf", id.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Detector {
    Absorbance { wavelength_nm: Option<f64> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoredUnit {
    Named(Unit),
    Unnamed,
    Disagreeing,
    Scaled,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Times {
    pub unit: StoredUnit,
    pub delay: Option<f64>,
    pub interval: Option<f64>,
    pub run_length: Option<f64>,
    pub listed: Option<Vec<f64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Channel {
    pub detector: Option<Detector>,
    pub unit: Option<Unit>,
    pub times: Times,
    pub values: Vec<f64>,
    pub injection_volume: Option<Decimal>,
}

/// Why the ANDI writer refuses a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Withheld {
    /// No points.
    #[error("the channel has no points")]
    NoPoints,
    /// Times and points differ in count.
    #[error("the channel lists {times} times for {points} points")]
    TimesMismatch {
        /// Count of times.
        times: usize,
        /// Count of points.
        points: usize,
    },
    /// Times do not increase.
    #[error("the channel's times do not increase")]
    TimesNotIncreasing,
    /// A value is not finite.
    #[error("a value is not finite")]
    NotFinite,
    /// A value is at or above the netCDF fill value.
    #[error("a point's magnitude is at or above the netCDF fill limit")]
    PointAtFill,
    /// A value is not exactly a 32-bit float.
    #[error("a value is not exactly a 32-bit float")]
    NotF32Exact,
    /// The ANDI template has no slot for a value.
    #[error("the channel holds a value the ANDI template has no slot for")]
    NoTemplateSlot,
    /// A point has no time.
    #[error("the stored times do not place every point")]
    TimeAbsent,
    /// netCDF classic cannot hold the channel.
    #[error("netCDF classic cannot hold the channel")]
    Container,
    /// The written file failed the self-check.
    #[error("self-check: {0}")]
    SelfCheck(&'static str),
}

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
const POINT_NUMBER: &str = "point_number";

const DATASET_COMPLETENESS: &str = "C1";
const AIA_TEMPLATE_REVISION: &str = "1.0";
const NETCDF_REVISION: &str = "2.0";
const DATASET_DATE_TIME_STAMP: &str = "19700101000000+0000";

pub(crate) use crate::netcdf::{FILL_FLOAT as FILL_F32, FILL_LIMIT};

const UNIFORM: &str = "Y";
const LISTED: &str = "N";

fn exact_f32(v: f64) -> Result<f32, Withheld> {
    super::as_f32(v).ok_or(Withheld::NotF32Exact)
}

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

#[derive(Debug, PartialEq)]
struct Axis {
    delay: Option<f32>,
    interval: Option<f32>,
    run_length: Option<f32>,
    listed: Option<Vec<f32>>,
}

impl Axis {
    const fn scalar(&self, var: Var) -> Option<f32> {
        match var {
            Var::Delay => self.delay,
            Var::Interval => self.interval,
            Var::RunLength => self.run_length,
            Var::Ordinate | Var::Retention => None,
        }
    }

    const fn holds(&self, var: Var) -> bool {
        match var {
            Var::Ordinate => true,
            Var::Retention => self.listed.is_some(),
            Var::Delay | Var::Interval | Var::RunLength => self.scalar(var).is_some(),
        }
    }
}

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

pub(crate) fn write(channel: &Channel, stamp: &Stamp) -> Result<Vec<u8>, Withheld> {
    let n = channel.values.len();
    if n == 0 {
        return Err(Withheld::NoPoints);
    }
    let points = ordinate(&channel.values)?;
    let detector_name = match channel.detector {
        None => None,
        Some(Detector::Absorbance {
            wavelength_nm: Some(_),
        }) => return Err(Withheld::NoTemplateSlot),
        Some(d) => Some(spelling(DETECTORS, Meaning::Detector(d)).ok_or(Withheld::NoTemplateSlot)?),
    };
    let detector_unit = match channel.unit {
        None => "",
        Some(u) => spelling(SIGNAL_UNITS, Meaning::Unit(u)).ok_or(Withheld::NoTemplateSlot)?,
    };
    let axis = axis(&channel.times, n)?;
    let retention_unit = match channel.times.unit {
        StoredUnit::Named(u) => {
            Some(spelling(TIME_UNITS, Meaning::Unit(u)).ok_or(Withheld::NoTemplateSlot)?)
        }
        StoredUnit::Disagreeing | StoredUnit::Scaled => return Err(Withheld::NoTemplateSlot),
        StoredUnit::Unnamed => None,
    };
    let header = Header {
        stamp,
        n,
        axis: &axis,
        detector_name,
        detector_unit,
        retention_unit,
        injection_volume: channel.injection_volume.map(Decimal::text),
    };
    let data_set = data_set(&header).map_err(|_| Withheld::Container)?;
    let buffer = Buffer::default();
    let mut writer = FileWriter::open_seek_write(&file_name(&stamp.id), Box::new(buffer.clone()))
        .map_err(|_| Withheld::Container)?;
    let written = (|| -> Result<(), netcdf3::WriteError> {
        writer.set_def(&data_set, Version::Classic, 0)?;
        for var in Var::ALL {
            match (var, &axis.listed, axis.scalar(var)) {
                (Var::Ordinate, ..) => writer.write_var_f32(var.name(), &points)?,
                (Var::Retention, Some(times), _) => writer.write_var_f32(var.name(), times)?,
                (_, _, Some(v)) => writer.write_var_f32(var.name(), &[v])?,
                _ => {}
            }
        }
        writer.close()
    })();
    written.map_err(|_| Withheld::Container)?;
    let bytes = Rc::try_unwrap(buffer.0)
        .map_err(|_| Withheld::Container)?
        .into_inner()
        .into_inner();
    self_check(&bytes, stamp)?;
    Ok(bytes)
}

struct Header<'a> {
    stamp: &'a Stamp,
    n: usize,
    axis: &'a Axis,
    detector_name: Option<&'static str>,
    detector_unit: &'static str,
    retention_unit: Option<&'static str>,
    injection_volume: Option<String>,
}

#[derive(Clone, Copy)]
enum Source {
    Const(&'static str),
    Id,
    Origin,
    Owner,
    Detector,
    Unit,
    TimeUnit,
    InjectionVolume,
}

impl Source {
    const fn required(self) -> bool {
        matches!(
            self,
            Self::Const(_) | Self::Id | Self::Origin | Self::Owner | Self::Unit
        )
    }
}

const GLOBALS: &[(&str, Source)] = &[
    ("dataset_completeness", Source::Const(DATASET_COMPLETENESS)),
    (
        "aia_template_revision",
        Source::Const(AIA_TEMPLATE_REVISION),
    ),
    ("netcdf_revision", Source::Const(NETCDF_REVISION)),
    ("dataset_origin", Source::Origin),
    ("dataset_owner", Source::Owner),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Var {
    RunLength,
    Interval,
    Delay,
    Ordinate,
    Retention,
}

impl Var {
    const ALL: [Self; 5] = [
        Self::RunLength,
        Self::Interval,
        Self::Delay,
        Self::Ordinate,
        Self::Retention,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::RunLength => "actual_run_time_length",
            Self::Interval => "actual_sampling_interval",
            Self::Delay => "actual_delay_time",
            Self::Ordinate => "ordinate_values",
            Self::Retention => "raw_data_retention",
        }
    }

    fn named(name: &[u8]) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name().as_bytes() == name)
    }

    const fn over_points(self) -> bool {
        matches!(self, Self::Ordinate | Self::Retention)
    }
}

#[derive(Clone, Copy)]
enum OrdinateAttr {
    UniformSamplingFlag,
    FillValue,
}

const ORDINATE_ATTRS: &[(&str, OrdinateAttr)] = &[
    ("uniform_sampling_flag", OrdinateAttr::UniformSamplingFlag),
    ("_FillValue", OrdinateAttr::FillValue),
];

fn data_set(h: &Header<'_>) -> Result<DataSet, netcdf3::InvalidDataSet> {
    let mut ds = DataSet::new();
    for (name, len) in STRING_DIMENSIONS {
        ds.add_fixed_dim(name, *len)?;
    }
    ds.add_fixed_dim(POINT_NUMBER, h.n)?;

    for &(name, source) in GLOBALS {
        let text = match source {
            Source::Const(value) => Some(value),
            Source::Id => Some(h.stamp.id.as_str()),
            Source::Origin => Some(h.stamp.origin.as_str()),
            Source::Owner => Some(h.stamp.owner.as_str()),
            Source::Detector => h.detector_name,
            Source::Unit => Some(h.detector_unit),
            Source::TimeUnit => h.retention_unit,
            Source::InjectionVolume => h.injection_volume.as_deref(),
        };
        if let Some(text) = text {
            ds.add_global_attr_string(name, text)?;
        }
    }

    for var in Var::ALL {
        if !h.axis.holds(var) {
            continue;
        }
        let dims: &[&str] = if var.over_points() {
            &[POINT_NUMBER]
        } else {
            &[]
        };
        ds.add_var_f32(var.name(), dims)?;
        if var == Var::Ordinate {
            for &(attr, kind) in ORDINATE_ATTRS {
                match kind {
                    OrdinateAttr::UniformSamplingFlag => ds.add_var_attr_string(
                        var.name(),
                        attr,
                        if h.axis.listed.is_some() {
                            LISTED
                        } else {
                            UNIFORM
                        },
                    )?,
                    OrdinateAttr::FillValue => {
                        ds.add_var_attr_f32(var.name(), attr, vec![FILL_F32])?;
                    }
                }
            }
        }
    }
    Ok(ds)
}

fn is_text(attr: &WalkedAttr<'_>, text: &str) -> bool {
    attr.nc_type == NcType::Char && attr.value == text.as_bytes()
}

pub(crate) fn self_check(bytes: &[u8], stamp: &Stamp) -> Result<(), Withheld> {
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
            .any(|(dim, (want, want_len))| {
                dim.name != want.as_bytes() || dim.length != u32::try_from(*want_len).ok()
            })
    {
        return Err(SelfCheck("a dimension is not the template's"));
    }
    let points = dims
        .last()
        .filter(|dim| dim.name == POINT_NUMBER.as_bytes())
        .and_then(|dim| dim.length)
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
                Source::Unit => text.is_empty() || writes(SIGNAL_UNITS, text),
                Source::TimeUnit => writes(TIME_UNITS, text),
                Source::Id => text == stamp.id.as_str().as_bytes(),
                Source::Origin => text == stamp.origin.as_str().as_bytes(),
                Source::Owner => text == stamp.owner.as_str().as_bytes(),
                Source::Detector => writes(DETECTORS, text),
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
    let has = |want: Var| vars.iter().any(|v| v.name == want.name().as_bytes());
    let listed = has(Var::Retention);
    let mut end = walk.header_end;
    for var in vars {
        let Some(spec) = Var::named(var.name) else {
            return Err(SelfCheck("a variable this module does not write"));
        };
        let want_dims: &[usize] = if spec.over_points() {
            &[point_dim]
        } else {
            &[]
        };
        if var.nc_type != NcType::Float || var.dim_ids != want_dims {
            return Err(SelfCheck("a variable's type or shape is not this module's"));
        }
        let attrs_ok = if spec == Var::Ordinate {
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
        let elements = if spec.over_points() {
            points as usize
        } else {
            1
        };
        let begin = usize::try_from(var.begin).map_err(|_| SelfCheck("a variable's offset"))?;
        if var.vsize as usize != elements * 4 || begin != end {
            return Err(SelfCheck(
                "a variable's bytes are not where its shape puts them",
            ));
        }
        end = begin + elements * 4;
    }
    if !has(Var::Ordinate) {
        return Err(SelfCheck("a required variable is missing"));
    }
    if !listed && !(has(Var::Delay) && has(Var::Interval)) {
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
