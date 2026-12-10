use crate::binary::{read_f32_le, read_u16_le, read_u32_le};
use crate::document::file_free::{enum_file_free, struct_file_free};
use crate::document::{
    AllowedDrop, Decoded, Document, Domain, Dropped, Encoding, Entry, Field, FieldKind, Grammar,
    Measurement, Points, Quantity, Region, ReviewTexts, Scalar, Source, Text, Unit,
};
use crate::error::{InstrumentError, Result};
use crate::export::jcamp_spectrum::{Ordinate, Spectrum1D, Technique};

use super::parser::parse_document;
use super::types::{FieldKind as SpanKind, Number, NumberRole, NumberType};

const KEY_SPECTRUM_HEADER: u8 = 2;
const KEY_SPECTRUM_DATA: u8 = 3;
const KEY_SAMPLE_INTERFEROGRAM: u8 = 102;
const KEY_BACKGROUND_INTERFEROGRAM: u8 = 103;

const SPECTROCHEMPY: Source = Source::Published(
    "SpectroChemPy src/spectrochempy/core/readers/read_omnic.py at commit 1db4e352, key 0x02 header notes",
);

pub const Y_UNITS: &[Entry<(u32, Ordinate)>] = &[
    Entry::new((0x0B, Ordinate::ReflectancePercent), SPECTROCHEMPY),
    Entry::new((0x10, Ordinate::TransmittancePercent), SPECTROCHEMPY),
    Entry::new((0x11, Ordinate::Absorbance), SPECTROCHEMPY),
];

pub const X_UNIT_WAVENUMBER: Entry<u32> = Entry::new(0x01, SPECTROCHEMPY);

pub const Y_SINGLE_BEAM: Entry<u32> = Entry::new(0x0F, SPECTROCHEMPY);
pub const Y_DETECTOR_VOLTS: Entry<u32> = Entry::new(0x16, SPECTROCHEMPY);

pub struct Wavenumber;
impl Quantity for Wavenumber {
    const NAME: &'static str = "OMNIC spectrum x bound";
    const DOMAIN: Domain = Domain::Decimal {
        min: 0.0,
        max: 100_000.0,
    };
    const UNIT: Option<Unit> = Some(Unit::ReciprocalCentimeter);
}

pub struct AcquiredAt;
impl Quantity for AcquiredAt {
    const NAME: &'static str = "OMNIC acquisition time";
    const DOMAIN: Domain = Domain::Grammar(Grammar::Timestamp {
        epoch_unix: -2_209_075_200,
        ticks_per_second: 1,
        earliest_unix: 946_684_800,
        latest_unix: 4_102_444_800,
    });
    const UNIT: Option<Unit> = None;
}

#[derive(Debug, Clone, Copy)]
pub enum Word {
    U16(u16),
    U32(u32),
    F32(f32),
}

impl PartialEq for Word {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::U16(a), Self::U16(b)) => a == b,
            (Self::U32(a), Self::U32(b)) => a == b,
            (Self::F32(a), Self::F32(b)) => a.to_bits() == b.to_bits(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VendorNumber {
    pub role: NumberRole,
    pub value: Word,
}

#[derive(Debug, Clone)]
pub struct SpaDocument {
    fields: Vec<Field>,
    texts: Vec<Text>,
    pub ordinate: Ordinate,
    pub first_x: Scalar<Wavenumber>,
    pub last_x: Scalar<Wavenumber>,
    pub acquired_at: Option<Scalar<AcquiredAt>>,
    pub points: Vec<f32>,
    pub sample_interferogram: Option<Vec<f32>>,
    pub background_interferogram: Option<Vec<f32>>,
    pub vendor_numbers: Vec<VendorNumber>,
}

enum_file_free!(Word {
    U16(v),
    U32(v),
    F32(v)
});
struct_file_free!(VendorNumber { role, value });
struct_file_free!(SpaDocument {
    fields,
    texts,
    ordinate,
    first_x,
    last_x,
    acquired_at,
    points,
    sample_interferogram,
    background_interferogram,
    vendor_numbers,
});

impl SpaDocument {
    pub fn vendor_values(&self, role: NumberRole) -> impl Iterator<Item = Word> + '_ {
        self.vendor_numbers
            .iter()
            .filter(move |n| n.role == role)
            .map(|n| n.value)
    }
}

fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn same_array(a: Option<&Vec<f32>>, b: Option<&Vec<f32>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_bits(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl PartialEq for SpaDocument {
    fn eq(&self, other: &Self) -> bool {
        self.ordinate == other.ordinate
            && self.first_x == other.first_x
            && self.last_x == other.last_x
            && self.acquired_at == other.acquired_at
            && same_bits(&self.points, &other.points)
            && same_array(
                self.sample_interferogram.as_ref(),
                other.sample_interferogram.as_ref(),
            )
            && same_array(
                self.background_interferogram.as_ref(),
                other.background_interferogram.as_ref(),
            )
            && self.vendor_numbers == other.vendor_numbers
    }
}

fn refuse(offset: usize, why: &str) -> InstrumentError {
    InstrumentError::InvalidOmnic(format!("{why} at byte {offset}"))
}

fn f32_array(data: &[u8]) -> Vec<f32> {
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect()
}

fn word(data: &[u8], at: usize, number: Number) -> Result<Word> {
    let truncated = || refuse(at, "a truncated number");
    Ok(match number.ty {
        NumberType::U16 => Word::U16(read_u16_le(data, at).ok_or_else(truncated)?),
        NumberType::U32 => Word::U32(read_u32_le(data, at).ok_or_else(truncated)?),
        NumberType::F32 => Word::F32(read_f32_le(data, at).ok_or_else(truncated)?),
    })
}

pub fn read_document(data: &[u8]) -> Result<Decoded<SpaDocument>> {
    let parsed = parse_document(data)?;
    let block = |key: u8| parsed.blocks.iter().find(|b| b.key == key);
    let spectrum_block =
        |key: u8| block(key).ok_or_else(|| refuse(0, "an OMNIC file without a spectrum"));
    let header = spectrum_block(KEY_SPECTRUM_HEADER)?.offset;
    let data_block = spectrum_block(KEY_SPECTRUM_DATA)?;
    let u32_at = |at: usize| read_u32_le(data, at).ok_or_else(|| refuse(at, "a truncated word"));

    let x_code = u32_at(header + 8)?;
    if x_code != X_UNIT_WAVENUMBER.value {
        return Err(refuse(
            header + 8,
            "an OMNIC x-axis unit code no writer can place",
        ));
    }
    let y_code = u32_at(header + 12)?;
    let ordinate = Y_UNITS
        .iter()
        .find(|e| e.value.0 == y_code)
        .map(|e| e.value.1)
        .ok_or_else(|| refuse(header + 12, "an OMNIC y-axis unit code no writer can scale"))?;
    let bound = |at: usize| -> Result<Scalar<Wavenumber>> {
        let v = read_f32_le(data, at).ok_or_else(|| refuse(at, "a truncated x bound"))?;
        Scalar::decimal(f64::from(v)).map_err(|e| refuse(at, &e.to_string()))
    };
    let first_x = bound(header + 16)?;
    let last_x = bound(header + 20)?;
    let acquired_at = match u32_at(296)? {
        0 => None,
        secs => Some(Scalar::int(i64::from(secs)).map_err(|e| refuse(296, &e.to_string()))?),
    };
    let array_of =
        |key: u8| block(key).map(|b| (b.offset, f32_array(&data[b.offset..b.offset + b.length])));
    let points = f32_array(&data[data_block.offset..data_block.offset + data_block.length]);
    let sample = array_of(KEY_SAMPLE_INTERFEROGRAM);
    let background = array_of(KEY_BACKGROUND_INTERFEROGRAM);

    let mut fields = Vec::new();
    let mut texts = Vec::new();
    let mut review = ReviewTexts::new();
    let mut vendor_numbers = Vec::new();
    for span in &parsed.spans {
        let region = Region::single(span.start, span.end - span.start);
        let kind = match span.kind {
            SpanKind::String(..) => {
                let raw = &data[span.start..span.end];
                let encoding = Encoding::detect(raw);
                texts.push(review.slot(region, raw, encoding));
                continue;
            }
            SpanKind::Fixed => FieldKind::Structure,
            SpanKind::NumericArray => {
                let held = [
                    Some(data_block.offset),
                    sample.as_ref().map(|s| s.0),
                    background.as_ref().map(|b| b.0),
                ];
                if !held.contains(&Some(span.start)) {
                    return Err(refuse(
                        span.start,
                        "an OMNIC array the document does not hold",
                    ));
                }
                FieldKind::Measured
            }
            SpanKind::Number(number) => match number.role {
                NumberRole::DirectoryEntryCount
                | NumberRole::BlockOffset
                | NumberRole::BlockLength
                | NumberRole::PointCount
                | NumberRole::InterferogramPointCount
                | NumberRole::PeakCount
                | NumberRole::SubblockLength
                | NumberRole::StringCount
                | NumberRole::StringLength
                | NumberRole::BodyLength => FieldKind::Structure,
                NumberRole::XUnit | NumberRole::YUnit => FieldKind::Constant,
                NumberRole::FirstX | NumberRole::LastX | NumberRole::AcquiredAt => {
                    FieldKind::Measured
                }
                NumberRole::HeaderFlags
                | NumberRole::EditCount
                | NumberRole::SubblockSequence
                | NumberRole::SpectrumHeader
                | NumberRole::SampleInterferogramHeader
                | NumberRole::BackgroundInterferogramHeader
                | NumberRole::PeakPosition
                | NumberRole::AuxVersion
                | NumberRole::AuxFlags
                | NumberRole::AuxMode
                | NumberRole::Bench
                | NumberRole::ExperimentVersion
                | NumberRole::AccessoryCode
                | NumberRole::Optical
                | NumberRole::ReportHandle => {
                    vendor_numbers.push(VendorNumber {
                        role: number.role,
                        value: word(data, span.start, number)?,
                    });
                    FieldKind::Number
                }
            },
        };
        fields.push(Field { region, kind });
    }
    let document = SpaDocument {
        fields,
        texts,
        ordinate,
        first_x,
        last_x,
        acquired_at,
        points,
        sample_interferogram: sample.map(|s| s.1),
        background_interferogram: background.map(|b| b.1),
        vendor_numbers,
    };
    Ok(Decoded { document, review })
}

impl Document for SpaDocument {
    const ALLOWED_DROPPED: &'static [AllowedDrop] = &[];

    fn fields(&self) -> Vec<Field> {
        self.fields.clone()
    }

    fn text_slots(&self) -> Vec<Text> {
        self.texts.clone()
    }

    fn dropped(&self) -> Vec<Dropped> {
        Vec::new()
    }

    fn measurements(&self) -> Vec<Measurement> {
        vec![Measurement::Spectrum(Spectrum1D {
            technique: Technique::Infrared,
            ordinate: self.ordinate,
            first_x: self.first_x.as_f64(),
            last_x: self.last_x.as_f64(),
            y: Points::F32(self.points.clone()),
            acquired_unix: self.acquired_at.and_then(|t| t.as_unix()),
        })]
    }
}
