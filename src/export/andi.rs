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

#[must_use]
pub fn file_name(id: &ExportId) -> String {
    format!("{}.cdf", id.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Detector {
    Absorbance {
        wavelength_nm: Option<f64>,
    },
    Fluorescence {
        excitation_nm: Option<f64>,
        emission_nm: Option<f64>,
    },
    RefractiveIndex,
    LightScattering,
    ChargedAerosol,
    Conductivity,
    Analog,
    Pressure,
    Temperature,
    FlowRate,
    SolventComposition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredUnit {
    Named(Unit),
    Unnamed,
    Disagreeing,
    Scaled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Times {
    pub unit: StoredUnit,
    pub delay: Option<f64>,
    pub interval: Option<f64>,
    pub run_length: Option<f64>,
    pub listed: Option<Vec<f64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub detector: Option<Detector>,
    pub unit: Option<Unit>,
    pub times: Times,
    pub values: Vec<f64>,
    pub injection_volume: Option<Decimal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Withheld {
    #[error("the channel has no points")]
    NoPoints,
    #[error("the channel lists {times} times for {points} points")]
    TimesMismatch { times: usize, points: usize },
    #[error("the channel's times do not increase")]
    TimesNotIncreasing,
    #[error("a value is not finite")]
    NotFinite,
    #[error("a point's magnitude is at or above the netCDF fill limit")]
    PointAtFill,
    #[error("a value is not exactly a 32-bit float")]
    NotF32Exact,
    #[error("the channel holds a value the ANDI template has no slot for")]
    NoTemplateSlot,
    #[error("the stored times do not place every point")]
    TimeAbsent,
    #[error("netCDF classic cannot hold the channel")]
    Container,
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
pub const DATASET_DATE_TIME_STAMP: &str = "19700101000000+0000";

pub const FILL_F32: f32 = f32::from_bits(0x7cf0_0000);

pub const FILL_LIMIT: f64 = 9.9e36;

const UNIFORM: &str = "Y";
const LISTED: &str = "N";

fn exact_f32(v: f64) -> Result<f32, Withheld> {
    #[allow(clippy::cast_possible_truncation)]
    let f = v as f32;
    if f64::from(f).to_bits() == v.to_bits() {
        Ok(f)
    } else {
        Err(Withheld::NotF32Exact)
    }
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
    fn scalar(&self, name: &str) -> Option<f32> {
        match name {
            "actual_delay_time" => self.delay,
            "actual_sampling_interval" => self.interval,
            "actual_run_time_length" => self.run_length,
            _ => None,
        }
    }

    fn holds(&self, name: &str) -> bool {
        match name {
            "ordinate_values" => true,
            "raw_data_retention" => self.listed.is_some(),
            _ => self.scalar(name).is_some(),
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

struct Header<'a> {
    id: &'a ExportId,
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
    Detector,
    Unit,
    TimeUnit,
    InjectionVolume,
}

impl Source {
    const fn required(self) -> bool {
        matches!(self, Self::Const(_) | Self::Id | Self::Unit)
    }
}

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

struct Variable {
    name: &'static str,
    required: bool,
    over_points: bool,
}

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

fn is_text(attr: &WalkedAttr<'_>, text: &str) -> bool {
    attr.nc_type == NcType::Char && attr.value == text.as_bytes()
}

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
