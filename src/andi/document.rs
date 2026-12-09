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

#[derive(Debug, Clone)]
pub enum CharValue {
    Empty,
    Blank,
    Constant(Spelling),
    Number(Decimal),
    Timestamp(Timestamp),
    Revision(Revision),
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
    #[must_use]
    pub fn constant(&self) -> Option<&'static str> {
        match self {
            Self::Constant(e) => Some(e.as_str()),
            _ => None,
        }
    }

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
            Self::Timestamp(t) => t.text(),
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

#[derive(Debug, Clone)]
pub struct Chars {
    pub value: CharValue,
    pub width: usize,
    pub terminated: bool,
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

fn same_bits<T: Copy, B: Eq>(a: &[T], b: &[T], bits: impl Fn(T) -> B) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| bits(x) == bits(y))
}

#[derive(Debug, Clone)]
pub enum Numbers {
    Shorts(Vec<i16>),
    Ints(Vec<i32>),
    Floats(Vec<f32>),
    Doubles(Vec<f64>),
}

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

    #[must_use]
    pub const fn nc_type(&self) -> NcType {
        match self {
            Self::Shorts(_) => NcType::Short,
            Self::Ints(_) => NcType::Int,
            Self::Floats(_) => NcType::Float,
            Self::Doubles(_) => NcType::Double,
        }
    }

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

#[derive(Debug, Clone, PartialEq)]
pub enum Values {
    Numbers(Numbers),
    Chars(Chars),
}

impl Values {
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
    pub length: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Numbers(Numbers),
    Rows(Vec<Chars>),
}

impl Data {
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

    #[must_use]
    pub fn to_f64(&self) -> Option<Vec<f64>> {
        match self {
            Self::Numbers(n) => Some(n.to_f64()),
            Self::Rows(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Variable {
    pub name: Name,
    pub dims: Vec<usize>,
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
    #[must_use]
    pub fn attribute(&self, name: &str) -> Option<&Values> {
        self.attributes
            .iter()
            .find(|a| a.name == name)
            .map(|a| &a.values)
    }
}

#[derive(Debug, Clone)]
pub struct AndiDocument {
    pub version: NetCdfVersion,
    pub declared_numrecs: Option<u32>,
    pub numrecs: usize,
    pub dimensions: Vec<Dimension>,
    pub globals: Vec<Attribute>,
    pub variables: Vec<Variable>,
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
