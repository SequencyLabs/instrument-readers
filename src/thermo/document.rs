//! The typed document of one Thermo Finnigan v66 `.raw` measurement (`WRITERS.md`).
//!
//! [`read_raw_document`] runs the byte-complete parser and keeps what it walked: every MS scan
//! with its MS order, polarity, scan type, precursor and full centroid m/z and intensity arrays,
//! every controller's status log as numeric channels over time, the error log, the tune and
//! per-scan parameter records, the instrument identity, and the run's text slots. Each field is a
//! number with its unit, a closed constant, a text slot, or structure.
//!
//! Every string is a text slot except an instrument model found in [`INSTRUMENT_MODELS`], a
//! closed table whose entries each cite a vendor source. A status value written as a date is a
//! typed [`Timestamp`]. Every scalar number declares the [`Domain`] the parser checks it against,
//! and the document refuses a value outside it.
//!
//! [`ThermoRawDocument::dropped`] lists the regions the reader walks but does not decode, each
//! named in [`ALLOWED_DROPPED`] with its reason. The document does not yet carry the parser's
//! other framing words, small vendor flags and reserved zeros, which the coverage check in
//! `WRITERS.md` will list.
//!
//! It decodes what the lab's files hold: centroid scans of packet type 24 from MS controllers,
//! and status controllers. The parser refuses profile scans and UV, PDA and analog controllers,
//! since no file of those kinds has been seen to fix their layout, so this reader refuses them
//! too. It also refuses any scan event constant the lab's files do not show. Chromeleon stores
//! Thermo runs as standalone Finnigan `.raw` files, which this reads as is.

use crate::error::{InstrumentError, Result};
use crate::thermo::parser::parse_raw_document;
pub use crate::thermo::types::Domain;
use crate::thermo::types::{
    GenericField, GenericValue, ParsedController, ParsedMethodFile, ParsedReaction, ParsedScan,
    ParsedScanEvent, ParsedSeqRow, ParsedThermo, RUN_HEADER_LEN, domain,
};
use crate::written::pattern;
use regex::Regex;

/// Instrument models, from the vendor's own product naming, each with its source. A model not
/// in this table is a text slot.
pub const INSTRUMENT_MODELS: &[(&str, &str)] = &[(
    "TSQ 9610",
    "Thermo Fisher Scientific TSQ 9610 brochure BR000161, \
     https://documents.thermofisher.com/TFS-Assets/CMD/brochures/br-000161-gc-ms-tsq-9610-br000161-en.pdf",
)];

/// Each region the reader may record as dropped, with its reason.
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

/// The `ScanIndex` packet type of a low-resolution centroid spectrum (Thermo's
/// `LowResolutionSpectrumType4`), the only packet layout the parser walks.
pub const PACKET_LOW_RESOLUTION_TYPE_4: u32 = 24;

/// A unit from the closed table a document's numbers use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// Retention time in minutes.
    Minute,
    /// Mass-to-charge ratio (thomson).
    MassToCharge,
    /// Detector counts: intensities and total ion current.
    Count,
    /// Volume in microliters.
    Microliter,
    /// A ratio with no unit, such as a dilution factor.
    Dimensionless,
    /// A number whose unit the file does not state, such as a status log value (its label may name
    /// one) or a collision energy.
    Unstated,
}

/// A scalar with its unit and the domain it must lie in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Number {
    pub value: f64,
    pub unit: Unit,
    pub domain: Domain,
}

impl Number {
    /// The number, or an error when `value` lies outside `domain`.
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

/// A time with its UTC offset, as a status log writes it (`M/D/YYYY h:mm:ss AM +HH:MM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    /// Seconds since 1970-01-01 UTC.
    pub utc_seconds: i64,
    pub offset_minutes: i32,
}

impl Timestamp {
    /// The timestamp `text` writes, when it matches the status log's date grammar and names a
    /// real time from 1990 to 2100.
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

/// Days from 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// An array of numbers as stored, with their unit.
#[derive(Debug, Clone, PartialEq)]
pub struct Array<T> {
    pub values: Vec<T>,
    pub unit: Unit,
}

/// A string: a value from a closed, sourced vendor table, or a slot where the lab or the
/// instrument wrote something. A lab slot holds its value only for review; no writer writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Text {
    Vendor(String),
    Lab(String),
}

impl Text {
    /// An instrument model: a vendor constant when [`INSTRUMENT_MODELS`] holds it, else a slot.
    fn model(text: String) -> Self {
        if INSTRUMENT_MODELS.iter().any(|&(m, _)| m == text) {
            Self::Vendor(text)
        } else {
            Self::Lab(text)
        }
    }

    /// The text, whichever kind it is.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Vendor(t) | Self::Lab(t) => t,
        }
    }
}

/// Bytes the reader walks but does not decode, by a name from [`ALLOWED_DROPPED`], outer-file
/// offset and length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedRegion {
    pub name: &'static str,
    pub offset: usize,
    pub length: usize,
}

/// One decoded Thermo `.raw` measurement.
#[derive(Debug, Clone, PartialEq)]
pub struct ThermoRawDocument {
    /// The Finnigan format version (always 66).
    pub version: u32,
    /// The two audit entries' times, as FILETIME ticks (100 ns since 1601-01-01 UTC).
    pub audit_filetimes: [u64; 2],
    /// The four audit login slots.
    pub audit_logins: Vec<Text>,
    pub sample: Sample,
    /// The five user-label headings and the workstation host.
    pub user_label_headings: [Text; 5],
    pub host: Text,
    /// The `AutoSamplerInfo` text.
    pub autosampler_text: Text,
    /// When the file was made, as `RawFileInfo` stores it: year, month, day of week, day, hour,
    /// minute, second and millisecond, on the instrument PC's clock.
    pub creation_time: [u16; 8],
    pub method: Option<Method>,
    pub controllers: Vec<Controller>,
    pub dropped: Vec<DroppedRegion>,
}

/// The run's sample row: its injection numbers and the lab's text slots.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    /// The row's place in its sequence, which names the injection, so it is a text slot.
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
    /// The 16 unnamed row strings (index 0 and 16 to 30).
    pub extra: Vec<Text>,
}

/// The embedded instrument method: its original path and device names. Its OLE2 container is a
/// dropped region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    pub path: Text,
    /// Each device's display name and storage name.
    pub devices: Vec<(Text, Text)>,
}

/// A controller kind from the closed table the parser accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControllerKind {
    /// Kind 0: a mass spectrometer, with scans.
    MassSpectrometer,
    /// Kind 5: a status device, such as an autosampler or GC, with a status log only.
    Other,
}

/// One controller: its identity, run bounds, logs and, for a mass spectrometer, its scans.
#[derive(Debug, Clone, PartialEq)]
pub struct Controller {
    pub kind: ControllerKind,
    pub number: u32,
    pub instrument: Instrument,
    /// The `RunHeader` channel tag and its 13 path slots.
    pub channel_tag: Text,
    pub paths: Vec<Text>,
    /// The `RunHeader` f64 pair at +0xE80, whose meaning is not known.
    pub timing: (Number, Number),
    pub first_scan: u32,
    pub last_scan: u32,
    /// A mass spectrometer's run bounds. A status controller stores fixed sentinels there
    /// instead, which the parser checks and the writers recompute.
    pub run: Option<RunBounds>,
    pub status_fields: Vec<Field>,
    pub status_log: Vec<StatusRecord>,
    pub error_log: Vec<ErrorEntry>,
    pub ms: Option<MsData>,
}

/// A mass spectrometer's retention time and m/z bounds and its maximum ion current.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunBounds {
    pub start_time: Number,
    pub end_time: Number,
    pub low_mz: Number,
    pub high_mz: Number,
    pub max_ion_current: Number,
}

/// A controller's `InstID`.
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

/// The wire type of a generic record field.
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
    /// Fixed-width 8-bit text of this many bytes.
    Ascii(usize),
    /// Fixed-width UTF-16LE text of this many code units.
    Utf16(usize),
}

impl FieldType {
    fn of(field: &GenericField) -> Result<Self> {
        Ok(match field.dtype {
            0 => Self::Heading,
            1 => Self::Boolean,
            2 => Self::OnOff,
            3 => Self::YesNo,
            4 => Self::I8,
            5 => Self::U8,
            6 => Self::I16,
            7 => Self::U16,
            8 => Self::I32,
            9 => Self::U32,
            10 => Self::F32,
            11 => Self::F64,
            12 => Self::Ascii(field.length),
            13 => Self::Utf16(field.length),
            other => {
                return Err(InstrumentError::InvalidThermo(format!(
                    "unsupported GenericDataDescriptor type {other}"
                )));
            }
        })
    }

    /// Whether the field holds a number a channel can plot.
    #[must_use]
    pub const fn is_numeric(self) -> bool {
        !matches!(self, Self::Heading | Self::Ascii(_) | Self::Utf16(_))
    }
}

/// One generic record field: its label and wire type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub label: Text,
    pub kind: FieldType,
}

/// One value of a generic record, in its field's order.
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

    /// The value as a number, for a flag, integer or float.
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

/// One status log record: its retention time in minutes and its values.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusRecord {
    pub time_min: f32,
    pub values: Vec<Value>,
}

/// One error log entry: its retention time in minutes and message.
#[derive(Debug, Clone, PartialEq)]
pub struct ErrorEntry {
    pub time_min: f32,
    pub message: Text,
}

/// A mass spectrometer's scan events, tune data and scans.
#[derive(Debug, Clone, PartialEq)]
pub struct MsData {
    pub events: Vec<ScanEvent>,
    pub trailer_fields: Vec<Field>,
    pub tune_fields: Vec<Field>,
    pub tune_records: Vec<Vec<Value>>,
    pub scans: Vec<Scan>,
}

/// Ion polarity, from scan event preamble byte 4. Every event in the lab's files holds 1, which
/// Thermo's `PolarityType` table names positive; no file shows another value to confirm the byte
/// discriminates, so the reader refuses any other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Polarity {
    Positive,
}

/// The MS order of a scan event, from preamble byte 6 read as a signed byte. The lab's files show
/// 1 with no reaction, and 2 or -1 with one, as Thermo's `MSOrderType` table has it; the reader
/// refuses any other value or reaction count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MsOrder {
    Ms1,
    Ms2,
    /// Parent (precursor ion) scan (-1): its reaction holds the product mass.
    Parent,
}

impl MsOrder {
    /// The MS level of an MS^n scan.
    #[must_use]
    pub const fn level(self) -> Option<u8> {
        match self {
            Self::Ms1 => Some(1),
            Self::Ms2 => Some(2),
            Self::Parent => None,
        }
    }
}

/// The scan type of a scan event, from preamble byte 7. The lab's files show 0 and 2 with no
/// reaction and 0 and 3 with one, as Thermo's `ScanType` table has it; the reader refuses others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScanType {
    Full,
    /// Selected ion monitoring.
    Sim,
    /// Selected reaction monitoring.
    Srm,
}

/// One activation reaction of a scan event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reaction {
    /// The precursor m/z, or for a parent scan the product m/z.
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

/// One scan event: what its scans acquire.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanEvent {
    pub segment: u32,
    pub polarity: Polarity,
    pub ms_order: MsOrder,
    pub scan_type: ScanType,
    pub reactions: Vec<Reaction>,
    /// Each scanned m/z range, low and high.
    pub mass_ranges: Vec<(Number, Number)>,
    pub name: Text,
}

impl ScanEvent {
    /// The precursor of an MS2 scan: its one reaction.
    #[must_use]
    pub fn precursor(&self) -> Option<Reaction> {
        match self.ms_order {
            MsOrder::Ms2 => self.reactions.first().copied(),
            MsOrder::Ms1 | MsOrder::Parent => None,
        }
    }
}

/// One scan, with its full centroid arrays as stored. Preamble byte 5, the data mode, is 0
/// (centroid) in every event the reader accepts.
#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    pub number: u32,
    /// Index into [`MsData::events`].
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
    /// The packet header's own m/z range.
    pub packet_low_mz: Number,
    pub packet_high_mz: Number,
    /// The packet header's f64 at +0x0C, whose meaning is not known.
    pub packet_value_0c: Number,
    /// The `ScanIndex` packet type and packet count.
    pub packet_type: u32,
    pub packet_count: u32,
    pub mz: Array<f32>,
    pub intensity: Array<f32>,
    /// This scan's `ScanParams` record, matching [`MsData::trailer_fields`].
    pub params: Vec<Value>,
}

/// One status log field over time, for plotting or an open writer.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel<'a> {
    /// Index into [`ThermoRawDocument::controllers`] and into its status fields.
    pub controller: usize,
    pub field: usize,
    pub label: &'a Text,
    pub times: Array<f32>,
    pub values: Array<f64>,
}

/// Parses a complete Thermo `.raw` file into its typed document.
pub fn read_raw_document(data: &[u8]) -> Result<ThermoRawDocument> {
    ThermoRawDocument::from_parsed(parse_raw_document(data)?)
}

impl ThermoRawDocument {
    /// Builds the document from a byte-complete parse, refusing what it cannot type.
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

    /// Every scan of every mass spectrometer controller.
    pub fn scans(&self) -> impl Iterator<Item = &Scan> {
        self.controllers
            .iter()
            .filter_map(|c| c.ms.as_ref())
            .flat_map(|ms| ms.scans.iter())
    }

    /// The number of points across every scan.
    #[must_use]
    pub fn point_count(&self) -> usize {
        self.scans().map(|s| s.mz.values.len()).sum()
    }

    /// Every numeric status log field of every controller, as a channel over time.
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

fn fields(fields: &[GenericField]) -> Result<Vec<Field>> {
    fields
        .iter()
        .map(|f| {
            Ok(Field {
                label: Text::Lab(f.label.clone()),
                kind: FieldType::of(f)?,
            })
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
        status_fields: fields(&c.status_fields)?,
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
        trailer_fields: fields(trailer_fields)?,
        tune_fields: fields(tune_fields)?,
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
    let polarity = match byte(4)? {
        1 => Polarity::Positive,
        v => return Err(bad(4, "polarity", v)),
    };
    match byte(5)? {
        0 => {}
        v => return Err(bad(5, "data mode", v)),
    }
    let reactions = e.reactions.len();
    let ms_order = match (byte(6)?, reactions) {
        (1, 0) => MsOrder::Ms1,
        (2, 1) => MsOrder::Ms2,
        (0xFF, 1) => MsOrder::Parent,
        (v, _) => return Err(bad(6, &format!("MS order with {reactions} reactions"), v)),
    };
    let scan_type = match (byte(7)?, reactions) {
        (0, _) => ScanType::Full,
        (2, 0) => ScanType::Sim,
        (3, 1) => ScanType::Srm,
        (v, _) => return Err(bad(7, &format!("scan type with {reactions} reactions"), v)),
    };
    dropped.push(DroppedRegion {
        name: "ScanEvent preamble bytes 0 to 3",
        offset: at,
        length: 4,
    });
    dropped.push(DroppedRegion {
        name: "ScanEvent preamble bytes 8 to 135",
        offset: at + 8,
        length: e.preamble.len().saturating_sub(8),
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
    if s.scan_type >> 16 != 0 {
        return Err(InstrumentError::InvalidThermo(format!(
            "scan {}: segment {} is not the first; multi-segment runs are not decoded",
            s.scan_number,
            s.scan_type >> 16
        )));
    }
    let event_index = (s.scan_type & 0xFFFF) as usize;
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
