//! The typed document an ANDI Chromatography (ASTM E1947) netCDF file decodes to (`read_document`): every value the
//! file holds, as a number or an array of numbers, a constant from a closed table, a slot of text the lab wrote, or the
//! structure that places them, with the bytes the document does not keep (`dropped`).
//!
//! Every dimension, attribute and variable name is looked up in the ANDI vocabulary (`DIMENSIONS`, `GLOBALS`,
//! `VARIABLES`, `VARIABLE_ATTRIBUTES`), and each name's value must have the type and kind its entry gives. An attribute
//! or a `CHAR` variable with any other name is dropped whole, as `DropKind::Unlisted`. A dimension or a numeric
//! variable with any other name is refused, since it may hold a channel or an axis of the measurement. A dimension no
//! kept variable uses is dropped, as `DropKind::UnusedDimension`.
//!
//! Each entry, and each spelling of a closed table, names where it comes from (a shared `Source`): a section of the
//! AIA standard's template, a test file a named vendor wrote (`VENDOR_FILES`), a Unit Ontology term, or a netCDF or
//! UDUNITS-2 convention. ASTM E1947 and its data dictionary are not public, so no entry cites them. Each unit spelling
//! maps to the shared `Unit` it names, and the document holds the entry itself.
//!
//! The document keeps each variable's stored numbers. `Variable::values` applies the scaling, fill and range
//! attributes, and an attribute that would change the values in a way it does not apply fails the read.
//!
//! A number written as text is parsed into a number with a domain, and a writer formats it back. A time unit outside
//! its table fails the read, since it scales the numbers. Any other text that misses its table or grammar is a text
//! slot: the document holds only where it is and how it is encoded, and `read_document` returns its bytes beside the
//! document in a `ReviewTexts` store, which no writer takes. A signal or amount unit only labels the values, so one
//! outside its table is a text slot and names no unit.
//!
//! The document implements the shared `Document`: every byte of the file is a field, a text slot or a dropped region.
//! The magic number and the vocabulary's names are constants. Counts, lengths, tags, type codes, dimension ids, sizes,
//! offsets and string terminators are structure. A numeric value is measured or a number by its vocabulary entry, and
//! so is a number, a timestamp or a revision written as text. A value from a closed table is a constant.

mod read;

pub use super::contract::drop_name;
use super::decimal::{Decimal, admits};
use super::grammar::{MONTHS, revision, timestamp};
pub use super::grammar::{OFFSET, Revision, STAMP, Timestamp, VERSION_PART, Zone};
pub use super::name::{Name, Scope, Spelling};
use super::values::{check_value_attributes, default_fill};
pub use super::vocabulary::{
    AIA_DISTRIBUTION, AIA_TEST_FILE, Closed, Meaning, NETCDF_BEST_PRACTICES, NETCDF_CONVENTIONS,
    OPENCHROM_TEST_DATA, PUBLIC_FILES, SPECIFICATION, Section, TEMPLATE, UDUNITS, UNIT_ONTOLOGY,
    VENDOR_FILES, constants, vocabulary,
};
use super::vocabulary::{Kind, Miss, Number, Shape, Term, Types};
use crate::document::file_free::{enum_file_free, struct_file_free};
use crate::document::{
    Decoded, Domain, Encoding, Field, FieldKind, Region, ReviewTexts, Text, Unit,
};
use crate::error::Result;
use crate::netcdf::{
    DropKind, DroppedRun, HeaderPart, NcType, NetCdfVersion, Walk, WalkedAttr, WalkedVar, invalid,
};
pub use read::read_document;

/// The text of a `CHAR` attribute or row, up to its terminator.
///
/// `PartialEq` compares what the value holds, and a text slot only as a text slot: not where it lies or what it says.
#[derive(Debug, Clone)]
pub enum CharValue {
    /// No text.
    Empty,
    /// Only spaces, where a closed table's spelling may stand: nothing given. A writer writes one space, so the lab's
    /// width does not show.
    Blank,
    /// A spelling of a closed table, whose entry gives what it means and its source.
    Constant(Spelling),
    /// A decimal number written as text, such as `1.00`, as the template writes `sample_injection_volume`.
    Number(Decimal),
    Timestamp(Timestamp),
    Revision(Revision),
    /// Text the lab or its software wrote: a slot whose bytes are in the `ReviewTexts` store.
    Lab(Text),
}

impl PartialEq for CharValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Empty, Self::Empty)
            | (Self::Blank, Self::Blank)
            | (Self::Lab(_), Self::Lab(_)) => true,
            (Self::Constant(a), Self::Constant(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            (Self::Timestamp(a), Self::Timestamp(b)) => a == b,
            (Self::Revision(a), Self::Revision(b)) => a == b,
            _ => false,
        }
    }
}

impl CharValue {
    /// The spelling of a closed table's entry, or None for any other value.
    #[must_use]
    pub fn constant(&self) -> Option<&'static str> {
        match self {
            Self::Constant(e) => Some(e.as_str()),
            _ => None,
        }
    }

    /// The text a writer writes for the value, formatted from its numbers and constants, and for the lab's text, the
    /// slot's value in `review`.
    #[must_use]
    pub fn text(&self, review: &ReviewTexts) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Blank => " ".to_owned(),
            Self::Constant(e) => e.as_str().to_owned(),
            Self::Number(d) => d.text(),
            Self::Revision(Revision::Version(parts)) => parts
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join("."),
            Self::Timestamp(t) => {
                let zone = match t.zone {
                    Zone::Local => String::new(),
                    Zone::Utc => "Z".to_owned(),
                    Zone::UnknownOffset => "-0000".to_owned(),
                    Zone::Offset(minutes) => {
                        let sign = if minutes < 0 { '-' } else { '+' };
                        let m = minutes.unsigned_abs();
                        format!("{sign}{:02}{:02}", m / 60, m % 60)
                    }
                };
                format!(
                    "{:04}{:02}{:02}{:02}{:02}{:02}{zone}",
                    t.year, t.month, t.day, t.hour, t.minute, t.second
                )
            }
            Self::Revision(Revision::Built {
                month,
                day,
                space_padded,
                year,
                hour,
                minute,
                second,
            }) => {
                let name = MONTHS
                    .get(usize::from(*month).saturating_sub(1))
                    .map_or("", |m| std::str::from_utf8(m).unwrap_or(""));
                let day = if *space_padded {
                    format!("{day:>2}")
                } else {
                    format!("{day:02}")
                };
                format!("VERSION of {name} {day} {year:04} {hour:02}:{minute:02}:{second:02} $")
            }
            Self::Lab(t) => review
                .value(t.region())
                .map(std::borrow::Cow::into_owned)
                .unwrap_or_default(),
        }
    }
}

/// A `CHAR` value and how it is laid out: its declared width, whether a NUL ends its text within it, and the text
/// after that NUL when any of it is not zero.
///
/// `PartialEq` compares the value, the width, the terminator, and whether text follows it.
#[derive(Debug, Clone)]
pub struct Chars {
    pub value: CharValue,
    pub width: usize,
    pub terminated: bool,
    /// The bytes between the terminator and the end of the width, when any is not zero: text an earlier, longer value
    /// left behind, or memory the writer left there. It is a text slot, so like every text slot a writer writes it
    /// blank: zero bytes after the terminator.
    pub after: Option<Text>,
}

impl PartialEq for Chars {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
            && self.width == other.width
            && self.terminated == other.terminated
            && self.after.is_some() == other.after.is_some()
    }
}

/// Whether two arrays hold the same floats, bit for bit: `-0.0` differs from `0.0`, and a NaN equals a NaN with the
/// same bits.
fn same_bits<T: Copy, B: Eq>(a: &[T], b: &[T], bits: impl Fn(T) -> B) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| bits(x) == bits(y))
}

/// An array of netCDF numbers, in its own type: the types an ANDI number may have. No ANDI number is a byte, so a
/// byte array cannot carry text into the document. `PartialEq` compares floats by their bits.
#[derive(Debug, Clone)]
pub enum Numbers {
    Shorts(Vec<i16>),
    Ints(Vec<i32>),
    Floats(Vec<f32>),
    Doubles(Vec<f64>),
}

/// Every element of a numeric array as `f64`, which holds each netCDF number exactly.
fn widen<T: Copy + Into<f64>>(values: &[T]) -> Vec<f64> {
    values.iter().map(|&x| x.into()).collect()
}

fn numbers<T, const N: usize>(raw: &[u8], read: fn([u8; N]) -> T) -> Vec<T> {
    raw.as_chunks::<N>().0.iter().map(|&c| read(c)).collect()
}

impl PartialEq for Numbers {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Shorts(a), Self::Shorts(b)) => a == b,
            (Self::Ints(a), Self::Ints(b)) => a == b,
            (Self::Floats(a), Self::Floats(b)) => same_bits(a, b, f32::to_bits),
            (Self::Doubles(a), Self::Doubles(b)) => same_bits(a, b, f64::to_bits),
            _ => false,
        }
    }
}

impl Numbers {
    /// The big-endian numbers of `raw` as `nc_type`, or None for `CHAR` and `BYTE`.
    #[must_use]
    pub fn read(nc_type: NcType, raw: &[u8]) -> Option<Self> {
        Some(match nc_type {
            NcType::Short => Self::Shorts(numbers(raw, i16::from_be_bytes)),
            NcType::Int => Self::Ints(numbers(raw, i32::from_be_bytes)),
            NcType::Float => Self::Floats(numbers(raw, f32::from_be_bytes)),
            NcType::Double => Self::Doubles(numbers(raw, f64::from_be_bytes)),
            NcType::Byte | NcType::Char => return None,
        })
    }

    /// The netCDF type of the numbers.
    #[must_use]
    pub const fn nc_type(&self) -> NcType {
        match self {
            Self::Shorts(_) => NcType::Short,
            Self::Ints(_) => NcType::Int,
            Self::Floats(_) => NcType::Float,
            Self::Doubles(_) => NcType::Double,
        }
    }

    /// The number of elements.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Shorts(v) => v.len(),
            Self::Ints(v) => v.len(),
            Self::Floats(v) => v.len(),
            Self::Doubles(v) => v.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every element as `f64`.
    #[must_use]
    pub fn to_f64(&self) -> Vec<f64> {
        match self {
            Self::Shorts(v) => widen(v),
            Self::Ints(v) => widen(v),
            Self::Floats(v) => widen(v),
            Self::Doubles(v) => v.clone(),
        }
    }
}

/// An attribute's values.
#[derive(Debug, Clone, PartialEq)]
pub enum Values {
    Numbers(Numbers),
    Chars(Chars),
}

impl Values {
    /// Every element as `f64`, or None for text.
    #[must_use]
    pub fn to_f64(&self) -> Option<Vec<f64>> {
        match self {
            Self::Numbers(n) => Some(n.to_f64()),
            Self::Chars(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub name: Name,
    pub values: Values,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dimension {
    pub name: Name,
    /// The length, or None for the record dimension.
    pub length: Option<u32>,
}

/// A variable's elements, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Numbers(Numbers),
    /// A `CHAR` variable, one fixed-width row per leading index.
    Rows(Vec<Chars>),
}

impl Data {
    /// The number of elements, or of rows for a `CHAR` variable.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Numbers(n) => n.len(),
            Self::Rows(v) => v.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every element as `f64`, or None for a `CHAR` variable.
    #[must_use]
    pub fn to_f64(&self) -> Option<Vec<f64>> {
        match self {
            Self::Numbers(n) => Some(n.to_f64()),
            Self::Rows(_) => None,
        }
    }
}

/// A variable. `PartialEq` compares its name, dimensions, shape, attributes, type and data, and not `vsize` or
/// `begin`, which say where its data lies.
#[derive(Debug, Clone)]
pub struct Variable {
    pub name: Name,
    /// Indices into the document's dimensions.
    pub dims: Vec<usize>,
    /// Each dimension's length, the record count for the record dimension.
    pub shape: Vec<usize>,
    pub attributes: Vec<Attribute>,
    pub nc_type: NcType,
    pub vsize: u32,
    pub begin: u64,
    pub data: Data,
}

impl PartialEq for Variable {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.dims == other.dims
            && self.shape == other.shape
            && self.attributes == other.attributes
            && self.nc_type == other.nc_type
            && self.data == other.data
    }
}

impl Variable {
    /// The attribute named `name`. A name written twice in one list fails the read.
    #[must_use]
    pub fn attribute(&self, name: &str) -> Option<&Values> {
        self.attributes
            .iter()
            .find(|a| a.name == name)
            .map(|a| &a.values)
    }
}

/// An ANDI netCDF file, decoded.
///
/// `PartialEq` compares what the document holds: its dimensions, its global attributes and its variables, floats by
/// their bits and each text slot only as a slot. It ignores the netCDF version, the record count as written, where
/// each value lies, and the bytes of every text slot. Read-back and the honesty check both judge by it.
#[derive(Debug, Clone)]
pub struct AndiDocument {
    pub version: NetCdfVersion,
    /// The record count as written, or None for a streaming file.
    pub declared_numrecs: Option<u32>,
    pub numrecs: usize,
    pub dimensions: Vec<Dimension>,
    pub globals: Vec<Attribute>,
    pub variables: Vec<Variable>,
    /// The bytes not kept, in file order.
    pub dropped: Vec<DroppedRun>,
    pub(super) fields: Vec<Field>,
    pub(super) texts: Vec<Text>,
}

impl PartialEq for AndiDocument {
    fn eq(&self, other: &Self) -> bool {
        self.dimensions == other.dimensions
            && self.globals == other.globals
            && self.variables == other.variables
    }
}

struct_file_free!(Dimension { name, length });
enum_file_free!(CharValue {
    Empty,
    Blank,
    Constant(e),
    Number(d),
    Timestamp(t),
    Revision(r),
    Lab(t),
});
enum_file_free!(Revision {
    Version(parts),
    Built {
        month,
        day,
        space_padded,
        year,
        hour,
        minute,
        second
    },
});
struct_file_free!(Chars {
    value,
    width,
    terminated,
    after,
});
enum_file_free!(Numbers {
    Shorts(v),
    Ints(v),
    Floats(v),
    Doubles(v),
});
enum_file_free!(Values { Numbers(n), Chars(c) });
struct_file_free!(Attribute { name, values });
enum_file_free!(Data { Numbers(n), Rows(r) });
struct_file_free!(Variable {
    name,
    dims,
    shape,
    attributes,
    nc_type,
    vsize,
    begin,
    data,
});
struct_file_free!(AndiDocument {
    version,
    declared_numrecs,
    numrecs,
    dimensions,
    globals,
    variables,
    dropped,
    fields,
    texts,
});
