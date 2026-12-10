use crate::binary::days_from_civil;
use crate::error::{InstrumentError, Result};
use crate::thermo::parser::parse_raw_document;
pub use crate::thermo::types::Domain;
use crate::thermo::types::{
    GdhType, GenericField, GenericValue, ParsedController, ParsedMethodFile, ParsedReaction,
    ParsedScan, ParsedScanEvent, ParsedSeqRow, ParsedThermo, RUN_HEADER_LEN, domain,
};
use crate::written::pattern;
use regex::Regex;

pub const INSTRUMENT_MODELS: &[(&str, &str)] = &[(
    "TSQ 9610",
    "Thermo Fisher Scientific TSQ 9610 brochure BR000161, \
     https://documents.thermofisher.com/TFS-Assets/CMD/brochures/br-000161-gc-ms-tsq-9610-br000161-en.pdf",
)];

pub const ALLOWED_DROPPED: &[(&str, &str)] = &[
    (
        "embedded method OLE2 container",
        "the instrument method's OLE2 streams are not decoded into the document",
    ),
    (
        "ScanEvent preamble bytes 0 to 3",
        "vendor bytes whose meaning no published table gives",
    ),
    (
        "ScanEvent preamble bytes 8 to 135",
        "vendor bytes whose meaning no published table gives",
    ),
    (
        "InstID header words",
        "three small vendor words whose meaning no published table gives",
    ),
    (
        "InjectionData unknown1",
        "a word the parser requires to be zero",
    ),
    (
        "InjectionData unknown2",
        "a word the parser requires to be zero",
    ),
    (
        "SeqRow word before string 16",
        "a word the parser requires to be zero",
    ),
];

pub const PACKET_LOW_RESOLUTION_TYPE_4: u32 = 24;

pub const PREAMBLE_POLARITY: usize = 4;
const PREAMBLE_DATA_MODE: usize = 5;
const PREAMBLE_MS_ORDER: usize = 6;
const PREAMBLE_SCAN_TYPE: usize = 7;
const POLARITY_POSITIVE: u8 = 1;
const DATA_MODE_CENTROID: u8 = 0;
const MS_ORDER_MS1: u8 = 1;
const MS_ORDER_MS2: u8 = 2;
const MS_ORDER_PARENT: u8 = (-1i8).cast_unsigned();
const SCAN_TYPE_FULL: u8 = 0;
const SCAN_TYPE_SIM: u8 = 2;
const SCAN_TYPE_SRM: u8 = 3;
const SCAN_SEGMENT_SHIFT: u32 = 16;
const SCAN_EVENT_MASK: u32 = 0xFFFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    Minute,
    MassToCharge,
    Count,
    Microliter,
    Dimensionless,
    Unstated,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Number {
    pub value: f64,
    pub unit: Unit,
    pub domain: Domain,
}

impl Number {
    fn new(value: f64, unit: Unit, domain: Domain, what: &str) -> Result<Self> {
        if domain.contains(value) {
            Ok(Self {
                value,
                unit,
                domain,
            })
        } else {
            Err(InstrumentError::InvalidThermo(format!(
                "{what} {value} lies outside its domain"
            )))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    pub utc_seconds: i64,
    pub offset_minutes: i32,
}

impl Timestamp {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let caps = pattern!(
            Regex,
            r"^([0-9]{1,2})/([0-9]{1,2})/([0-9]{4}) ([0-9]{1,2}):([0-9]{2}):([0-9]{2}) (AM|PM) ([+-])([0-9]{2}):([0-9]{2})$"
        )
        .captures(text)?;
        let n = |i: usize| caps.get(i)?.as_str().parse::<i64>().ok();
        let (month, day, year) = (n(1)?, n(2)?, n(3)?);
        let (hour12, minute, second) = (n(4)?, n(5)?, n(6)?);
        let (off_h, off_m) = (n(9)?, n(10)?);
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let month_days = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        let valid = (1990..=2100).contains(&year)
            && (1..=12).contains(&month)
            && usize::try_from(month - 1)
                .ok()
                .and_then(|m| month_days.get(m))
                .is_some_and(|&days| (1..=days).contains(&day))
            && (1..=12).contains(&hour12)
            && minute < 60
            && second < 60
            && off_h <= 14
            && off_m < 60;
        if !valid {
            return None;
        }
        let hour = hour12 % 12 + if &caps[7] == "PM" { 12 } else { 0 };
        let sign = if &caps[8] == "-" { -1 } else { 1 };
        let offset_minutes = sign * (off_h * 60 + off_m);
        let local = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
        Some(Self {
            utc_seconds: local - offset_minutes * 60,
            offset_minutes: i32::try_from(offset_minutes).ok()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Array<T> {
    pub values: Vec<T>,
    pub unit: Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Text {
    Vendor(String),
    Lab(String),
}

impl Text {
    fn model(text: String) -> Self {
        if INSTRUMENT_MODELS.iter().any(|&(m, _)| m == text) {
            Self::Vendor(text)
        } else {
            Self::Lab(text)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Vendor(t) | Self::Lab(t) => t,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedRegion {
    pub name: &'static str,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThermoRawDocument {
    pub version: u32,
    pub audit_filetimes: [u64; 2],
    pub audit_logins: Vec<Text>,
    pub sample: Sample,
    pub user_label_headings: [Text; 5],
    pub host: Text,
    pub autosampler_text: Text,
    pub creation_time: [u16; 8],
    pub method: Option<Method>,
    pub controllers: Vec<Controller>,
    pub dropped: Vec<DroppedRegion>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub row_number: Text,
    pub injection_volume: Number,
    pub sample_weight: Number,
    pub sample_volume: Number,
    pub istd_amount: Number,
    pub dilution_factor: Number,
    pub vial_slot: Text,
    pub sample_name: Text,
    pub sample_id: Text,
    pub comment: Text,
    pub user_labels: [Text; 5],
    pub instrument_method: Text,
    pub processing_method: Text,
    pub data_file: Text,
    pub path: Text,
    pub vial: Text,
    pub calibration_file: Text,
    pub reference_file: Text,
    pub extra: Vec<Text>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    pub path: Text,
    pub devices: Vec<(Text, Text)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControllerKind {
    MassSpectrometer,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Controller {
    pub kind: ControllerKind,
    pub number: u32,
    pub instrument: Instrument,
    pub channel_tag: Text,
    pub paths: Vec<Text>,
    pub timing: (Number, Number),
    pub first_scan: u32,
    pub last_scan: u32,
    pub run: Option<RunBounds>,
    pub status_fields: Vec<Field>,
    pub status_log: Vec<StatusRecord>,
    pub error_log: Vec<ErrorEntry>,
    pub ms: Option<MsData>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunBounds {
    pub start_time: Number,
    pub end_time: Number,
    pub low_mz: Number,
    pub high_mz: Number,
    pub max_ion_current: Number,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instrument {
    pub name: Text,
    pub model: Text,
    pub serial: Text,
    pub software_version: Text,
    pub hardware_version: Text,
    pub units: [Text; 2],
    pub y_axis_label: Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldType {
    Heading,
    Boolean,
    OnOff,
    YesNo,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
    Ascii(usize),
    Utf16(usize),
}

impl FieldType {
    fn of(field: &GenericField) -> Self {
        match field.dtype {
            GdhType::Heading => Self::Heading,
            GdhType::Boolean => Self::Boolean,
            GdhType::OnOff => Self::OnOff,
            GdhType::YesNo => Self::YesNo,
            GdhType::I8 => Self::I8,
            GdhType::U8 => Self::U8,
            GdhType::I16 => Self::I16,
            GdhType::U16 => Self::U16,
            GdhType::I32 => Self::I32,
            GdhType::U32 => Self::U32,
            GdhType::F32 => Self::F32,
            GdhType::F64 => Self::F64,
            GdhType::Ascii => Self::Ascii(field.length),
            GdhType::Utf16 => Self::Utf16(field.length),
        }
    }

    #[must_use]
    pub const fn is_numeric(self) -> bool {
        !matches!(self, Self::Heading | Self::Ascii(_) | Self::Utf16(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub label: Text,
    pub kind: FieldType,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Heading,
    Flag(bool),
    Integer(i64),
    Float(f64),
    Timestamp(Timestamp),
    Text(Text),
}

impl Value {
    fn of(value: GenericValue) -> Self {
        match value {
            GenericValue::Heading => Self::Heading,
            GenericValue::Flag(b) => Self::Flag(b),
            GenericValue::Integer(i) => Self::Integer(i),
            GenericValue::Float(f) => Self::Float(f),
            GenericValue::Text(_, text) => {
                Timestamp::parse(&text).map_or(Self::Text(Text::Lab(text)), Self::Timestamp)
            }
        }
    }

    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn number(&self) -> Option<f64> {
        match *self {
            Self::Flag(b) => Some(f64::from(u8::from(b))),
            Self::Integer(i) => Some(i as f64),
            Self::Float(f) => Some(f),
            Self::Heading | Self::Timestamp(_) | Self::Text(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusRecord {
    pub time_min: f32,
    pub values: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ErrorEntry {
    pub time_min: f32,
    pub message: Text,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MsData {
    pub events: Vec<ScanEvent>,
    pub trailer_fields: Vec<Field>,
    pub tune_fields: Vec<Field>,
    pub tune_records: Vec<Vec<Value>>,
    pub scans: Vec<Scan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Polarity {
    Positive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MsOrder {
    Ms1,
    Ms2,
    Parent,
}

impl MsOrder {
    #[must_use]
    pub const fn level(self) -> Option<u8> {
        match self {
            Self::Ms1 => Some(1),
            Self::Ms2 => Some(2),
            Self::Parent => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScanType {
    Full,
    Sim,
    Srm,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reaction {
    pub mass: Number,
    pub isolation_width: Number,
    pub collision_energy: Number,
    pub collision_energy_valid: bool,
}

impl Reaction {
    fn of(r: &ParsedReaction) -> Result<Self> {
        Ok(Self {
            mass: Number::new(
                r.precursor_mz,
                Unit::MassToCharge,
                domain::MZ,
                "reaction mass",
            )?,
            isolation_width: Number::new(
                r.isolation_width,
                Unit::MassToCharge,
                domain::ISOLATION_WIDTH,
                "isolation width",
            )?,
            collision_energy: Number::new(
                r.collision_energy,
                Unit::Unstated,
                domain::COLLISION_ENERGY,
                "collision energy",
            )?,
            collision_energy_valid: r.collision_energy_valid,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanEvent {
    pub segment: u32,
    pub polarity: Polarity,
    pub ms_order: MsOrder,
    pub scan_type: ScanType,
    pub reactions: Vec<Reaction>,
    pub mass_ranges: Vec<(Number, Number)>,
    pub name: Text,
}

impl ScanEvent {
    #[must_use]
    pub fn precursor(&self) -> Option<Reaction> {
        match self.ms_order {
            MsOrder::Ms2 => self.reactions.first().copied(),
            MsOrder::Ms1 | MsOrder::Parent => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    pub number: u32,
    pub event: usize,
    pub ms_order: MsOrder,
    pub polarity: Polarity,
    pub scan_type: ScanType,
    pub precursor: Option<Reaction>,
    pub start_time: Number,
    pub total_ion_current: Number,
    pub base_peak_intensity: Number,
    pub base_peak_mz: Number,
    pub low_mz: Number,
    pub high_mz: Number,
    pub packet_low_mz: Number,
    pub packet_high_mz: Number,
    pub packet_value_0c: Number,
    pub packet_type: u32,
    pub packet_count: u32,
    pub mz: Array<f32>,
    pub intensity: Array<f32>,
    pub params: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Channel<'a> {
    pub controller: usize,
    pub field: usize,
    pub label: &'a Text,
    pub times: Array<f32>,
    pub values: Array<f64>,
}

pub fn read_raw_document(data: &[u8]) -> Result<ThermoRawDocument> {
    ThermoRawDocument::from_parsed(parse_raw_document(data)?)
}

impl ThermoRawDocument {
    pub fn from_parsed(parsed: ParsedThermo) -> Result<Self> {
        let ParsedThermo {
            version,
            audit_first_ticks,
            audit_second_ticks,
            audit_logins,
            raw_file_info_host,
            autosampler_text,
            creation_time,
            user_label_headings,
            rows,
            method_file,
            controllers,
            ..
        } = parsed;
        let row = rows.into_iter().next().ok_or_else(|| {
            InstrumentError::InvalidThermo("a .raw run has no sample row".to_owned())
        })?;
        let mut dropped = Vec::new();
        let sample = sample(row, &mut dropped)?;
        let method = method_file.map(|m| method(m, &mut dropped));
        let controllers = controllers
            .into_iter()
            .map(|c| controller(c, &mut dropped))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            version,
            audit_filetimes: [audit_first_ticks, audit_second_ticks],
            audit_logins: audit_logins.into_iter().map(Text::Lab).collect(),
            sample,
            user_label_headings: user_label_headings.map(Text::Lab),
            host: Text::Lab(raw_file_info_host.unwrap_or_default()),
            autosampler_text: Text::Lab(autosampler_text.unwrap_or_default()),
            creation_time: creation_time.unwrap_or_default(),
            method,
            controllers,
            dropped,
        })
    }

    pub fn scans(&self) -> impl Iterator<Item = &Scan> {
        self.controllers
            .iter()
            .filter_map(|c| c.ms.as_ref())
            .flat_map(|ms| ms.scans.iter())
    }

    #[must_use]
    pub fn point_count(&self) -> usize {
        self.scans().map(|s| s.mz.values.len()).sum()
    }

    #[must_use]
    pub fn channels(&self) -> Vec<Channel<'_>> {
        let mut out = Vec::new();
        for (ci, c) in self.controllers.iter().enumerate() {
            for (fi, field) in c.status_fields.iter().enumerate() {
                if !field.kind.is_numeric() {
                    continue;
                }
                let mut times = Vec::with_capacity(c.status_log.len());
                let mut values = Vec::with_capacity(c.status_log.len());
                for record in &c.status_log {
                    if let Some(v) = record.values.get(fi).and_then(Value::number) {
                        times.push(record.time_min);
                        values.push(v);
                    }
                }
                out.push(Channel {
                    controller: ci,
                    field: fi,
                    label: &field.label,
                    times: Array {
                        values: times,
                        unit: Unit::Minute,
                    },
                    values: Array {
                        values,
                        unit: Unit::Unstated,
                    },
                });
            }
        }
        out
    }
}

fn sample(row: ParsedSeqRow, dropped: &mut Vec<DroppedRegion>) -> Result<Sample> {
    for (name, offset) in [
        ("InjectionData unknown1", row.start),
        ("InjectionData unknown2", row.start + 8),
        ("SeqRow word before string 16", row.mid_at),
    ] {
        dropped.push(DroppedRegion {
            name,
            offset,
            length: 4,
        });
    }
    let inj = row.injection;
    Ok(Sample {
        row_number: Text::Lab(inj.row_number.to_string()),
        injection_volume: Number::new(
            inj.injection_volume,
            Unit::Microliter,
            domain::INJECTION,
            "injection volume",
        )?,
        sample_weight: Number::new(
            inj.sample_weight,
            Unit::Unstated,
            domain::INJECTION,
            "sample weight",
        )?,
        sample_volume: Number::new(
            inj.sample_volume,
            Unit::Unstated,
            domain::INJECTION,
            "sample volume",
        )?,
        istd_amount: Number::new(
            inj.istd_amount,
            Unit::Unstated,
            domain::INJECTION,
            "internal standard amount",
        )?,
        dilution_factor: Number::new(
            inj.dilution_factor,
            Unit::Dimensionless,
            domain::INJECTION,
            "dilution factor",
        )?,
        vial_slot: Text::Lab(inj.vial),
        sample_name: Text::Lab(row.sample_name),
        sample_id: Text::Lab(row.sample_id),
        comment: Text::Lab(row.comment),
        user_labels: row.user_labels.map(Text::Lab),
        instrument_method: Text::Lab(row.instrument_method),
        processing_method: Text::Lab(row.processing_method),
        data_file: Text::Lab(row.data_file),
        path: Text::Lab(row.path),
        vial: Text::Lab(row.vial),
        calibration_file: Text::Lab(row.calibration_file),
        reference_file: Text::Lab(row.reference_file),
        extra: row.extra_strings.into_iter().map(Text::Lab).collect(),
    })
}

fn method(m: ParsedMethodFile, dropped: &mut Vec<DroppedRegion>) -> Method {
    dropped.push(DroppedRegion {
        name: "embedded method OLE2 container",
        offset: m.ole_start,
        length: m.ole_len,
    });
    Method {
        path: Text::Lab(m.orig_method_path),
        devices: m
            .devices
            .into_iter()
            .map(|(display, storage)| (Text::Lab(display), Text::Lab(storage)))
            .collect(),
    }
}

fn fields(fields: &[GenericField]) -> Vec<Field> {
    fields
        .iter()
        .map(|f| Field {
            label: Text::Lab(f.label.clone()),
            kind: FieldType::of(f),
        })
        .collect()
}

fn values(values: Vec<GenericValue>) -> Vec<Value> {
    values.into_iter().map(Value::of).collect()
}

fn controller(c: ParsedController, dropped: &mut Vec<DroppedRegion>) -> Result<Controller> {
    let kind = match c.kind {
        0 => ControllerKind::MassSpectrometer,
        5 => ControllerKind::Other,
        other => {
            return Err(InstrumentError::InvalidThermo(format!(
                "unsupported controller kind {other}"
            )));
        }
    };
    let [
        name,
        model,
        serial,
        software,
        hardware,
        units1,
        units2,
        y_axis,
    ] = c.inst_id;
    dropped.push(DroppedRegion {
        name: "InstID header words",
        offset: c.run_header_offset + RUN_HEADER_LEN,
        length: 12,
    });
    let instrument = Instrument {
        name: Text::Lab(name),
        model: Text::model(model),
        serial: Text::Lab(serial),
        software_version: Text::Lab(software),
        hardware_version: Text::Lab(hardware),
        units: [Text::Lab(units1), Text::Lab(units2)],
        y_axis_label: Text::Lab(y_axis),
    };
    let run = if kind == ControllerKind::MassSpectrometer {
        Some(RunBounds {
            start_time: Number::new(c.minutes.0, Unit::Minute, domain::MINUTES, "run start")?,
            end_time: Number::new(c.minutes.1, Unit::Minute, domain::MINUTES, "run end")?,
            low_mz: Number::new(c.low_mz, Unit::MassToCharge, domain::MZ, "run low m/z")?,
            high_mz: Number::new(c.high_mz, Unit::MassToCharge, domain::MZ, "run high m/z")?,
            max_ion_current: Number::new(
                c.max_ion_current,
                Unit::Count,
                domain::ION_CURRENT,
                "maximum ion current",
            )?,
        })
    } else {
        None
    };
    let ms = if kind == ControllerKind::MassSpectrometer {
        Some(ms_data(
            c.events,
            &c.trailer_fields,
            &c.tune_fields,
            c.tune_records,
            c.scan_records,
            c.scan_params,
            dropped,
        )?)
    } else {
        None
    };
    Ok(Controller {
        kind,
        number: c.number,
        instrument,
        channel_tag: Text::Lab(c.channel_tag),
        paths: c.run_header_paths.into_iter().map(Text::Lab).collect(),
        timing: (
            Number::new(
                c.timing.0,
                Unit::Unstated,
                domain::RUN_HEADER_PARAMETER,
                "RunHeader parameter",
            )?,
            Number::new(
                c.timing.1,
                Unit::Unstated,
                domain::RUN_HEADER_PARAMETER,
                "RunHeader parameter",
            )?,
        ),
        first_scan: c.first_scan,
        last_scan: c.last_scan,
        run,
        status_fields: fields(&c.status_fields),
        status_log: c
            .status_log
            .into_iter()
            .map(|(time_min, v)| StatusRecord {
                time_min,
                values: values(v),
            })
            .collect(),
        error_log: c
            .error_log
            .into_iter()
            .map(|(time_min, message)| ErrorEntry {
                time_min,
                message: Text::Lab(message),
            })
            .collect(),
        ms,
    })
}

fn ms_data(
    events: Vec<ParsedScanEvent>,
    trailer_fields: &[GenericField],
    tune_fields: &[GenericField],
    tune_records: Vec<Vec<GenericValue>>,
    scan_records: Vec<ParsedScan>,
    scan_params: Vec<Vec<GenericValue>>,
    dropped: &mut Vec<DroppedRegion>,
) -> Result<MsData> {
    let events = events
        .into_iter()
        .map(|e| scan_event(e, dropped))
        .collect::<Result<Vec<_>>>()?;
    if scan_params.len() != scan_records.len() {
        return Err(InstrumentError::InvalidThermo(format!(
            "{} ScanParams records for {} scans",
            scan_params.len(),
            scan_records.len()
        )));
    }
    let scans = scan_records
        .into_iter()
        .zip(scan_params)
        .map(|(s, p)| scan(s, p, &events))
        .collect::<Result<Vec<_>>>()?;
    Ok(MsData {
        events,
        trailer_fields: fields(trailer_fields),
        tune_fields: fields(tune_fields),
        tune_records: tune_records.into_iter().map(values).collect(),
        scans,
    })
}

fn scan_event(e: ParsedScanEvent, dropped: &mut Vec<DroppedRegion>) -> Result<ScanEvent> {
    let at = e.preamble_at;
    let byte = |i: usize| {
        e.preamble.get(i).copied().ok_or_else(|| {
            InstrumentError::InvalidThermo(format!("byte {at}: ScanEvent preamble too short"))
        })
    };
    let bad = |i: usize, what: &str, v: u8| {
        InstrumentError::InvalidThermo(format!(
            "byte {}: unknown ScanEvent {what} 0x{v:02x}",
            at + i
        ))
    };
    let polarity = match byte(PREAMBLE_POLARITY)? {
        POLARITY_POSITIVE => Polarity::Positive,
        v => return Err(bad(PREAMBLE_POLARITY, "polarity", v)),
    };
    match byte(PREAMBLE_DATA_MODE)? {
        DATA_MODE_CENTROID => {}
        v => return Err(bad(PREAMBLE_DATA_MODE, "data mode", v)),
    }
    let reactions = e.reactions.len();
    let ms_order = match (byte(PREAMBLE_MS_ORDER)?, reactions) {
        (MS_ORDER_MS1, 0) => MsOrder::Ms1,
        (MS_ORDER_MS2, 1) => MsOrder::Ms2,
        (MS_ORDER_PARENT, 1) => MsOrder::Parent,
        (v, _) => {
            let what = format!("MS order with {reactions} reactions");
            return Err(bad(PREAMBLE_MS_ORDER, &what, v));
        }
    };
    let scan_type = match (byte(PREAMBLE_SCAN_TYPE)?, reactions) {
        (SCAN_TYPE_FULL, _) => ScanType::Full,
        (SCAN_TYPE_SIM, 0) => ScanType::Sim,
        (SCAN_TYPE_SRM, 1) => ScanType::Srm,
        (v, _) => {
            let what = format!("scan type with {reactions} reactions");
            return Err(bad(PREAMBLE_SCAN_TYPE, &what, v));
        }
    };
    dropped.push(DroppedRegion {
        name: "ScanEvent preamble bytes 0 to 3",
        offset: at,
        length: PREAMBLE_POLARITY,
    });
    dropped.push(DroppedRegion {
        name: "ScanEvent preamble bytes 8 to 135",
        offset: at + PREAMBLE_SCAN_TYPE + 1,
        length: e.preamble.len().saturating_sub(PREAMBLE_SCAN_TYPE + 1),
    });
    Ok(ScanEvent {
        segment: e.segment,
        polarity,
        ms_order,
        scan_type,
        reactions: e
            .reactions
            .iter()
            .map(Reaction::of)
            .collect::<Result<Vec<_>>>()?,
        mass_ranges: e
            .mass_ranges
            .iter()
            .map(|&(lo, hi)| {
                Ok((
                    Number::new(lo, Unit::MassToCharge, domain::MZ, "mass range low")?,
                    Number::new(hi, Unit::MassToCharge, domain::MZ, "mass range high")?,
                ))
            })
            .collect::<Result<Vec<_>>>()?,
        name: Text::Lab(e.name),
    })
}

fn scan(s: ParsedScan, params: Vec<GenericValue>, events: &[ScanEvent]) -> Result<Scan> {
    if s.packet_type != PACKET_LOW_RESOLUTION_TYPE_4 {
        return Err(InstrumentError::InvalidThermo(format!(
            "scan {}: unsupported packet type {}",
            s.scan_number, s.packet_type
        )));
    }
    if s.scan_type >> SCAN_SEGMENT_SHIFT != 0 {
        return Err(InstrumentError::InvalidThermo(format!(
            "scan {}: segment {} is not the first; multi-segment runs are not decoded",
            s.scan_number,
            s.scan_type >> SCAN_SEGMENT_SHIFT
        )));
    }
    let event_index = (s.scan_type & SCAN_EVENT_MASK) as usize;
    let event = events.get(event_index).ok_or_else(|| {
        InstrumentError::InvalidThermo(format!(
            "scan {}: scan event {event_index} is not in the event table",
            s.scan_number
        ))
    })?;
    if event.segment != 0 {
        return Err(InstrumentError::InvalidThermo(format!(
            "scan {}: its event lies in segment {}",
            s.scan_number, event.segment
        )));
    }
    Ok(Scan {
        number: s.scan_number,
        event: event_index,
        ms_order: event.ms_order,
        polarity: event.polarity,
        scan_type: event.scan_type,
        precursor: event.precursor(),
        start_time: Number::new(
            s.start_time_min,
            Unit::Minute,
            domain::MINUTES,
            "scan start time",
        )?,
        total_ion_current: Number::new(
            s.total_ion_current,
            Unit::Count,
            domain::SIGNED_ION_CURRENT,
            "total ion current",
        )?,
        base_peak_intensity: Number::new(
            s.base_peak_intensity,
            Unit::Count,
            domain::SIGNED_ION_CURRENT,
            "base peak intensity",
        )?,
        base_peak_mz: Number::new(
            s.base_peak_mz,
            Unit::MassToCharge,
            domain::MZ,
            "base peak m/z",
        )?,
        low_mz: Number::new(s.low_mz, Unit::MassToCharge, domain::MZ, "scan low m/z")?,
        high_mz: Number::new(s.high_mz, Unit::MassToCharge, domain::MZ, "scan high m/z")?,
        packet_low_mz: Number::new(
            f64::from(s.packet_low_mz),
            Unit::MassToCharge,
            domain::MZ,
            "packet low m/z",
        )?,
        packet_high_mz: Number::new(
            f64::from(s.packet_high_mz),
            Unit::MassToCharge,
            domain::MZ,
            "packet high m/z",
        )?,
        packet_value_0c: Number::new(
            s.packet_value_0c,
            Unit::Unstated,
            domain::PACKET_VALUE,
            "packet value",
        )?,
        packet_type: s.packet_type,
        packet_count: s.packet_count,
        mz: Array {
            values: s.mz,
            unit: Unit::MassToCharge,
        },
        intensity: Array {
            values: s.intensity,
            unit: Unit::Count,
        },
        params: values(params),
    })
}
