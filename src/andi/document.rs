mod read;

use super::decimal::{Decimal, admits};
use super::malformed;
pub(crate) use super::name::{Name, Scope, Spelling};
use super::values::{check_value_attributes, default_fill};
use super::vocabulary::{Kind, Miss, Number, Term, Types};
pub(crate) use super::vocabulary::{Meaning, Shape};
use crate::document::{Domain, Encoding, Unit};
use crate::error::{Error, Result};
use crate::netcdf::{NcType, NetCdfVersion, Walk, WalkedAttr, WalkedVar};
pub(crate) use read::parse;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CharValue {
    Empty,
    Blank,
    Constant(Spelling),
    Number(Decimal),
    Lab(String),
}

impl CharValue {
    #[cfg(test)]
    #[must_use]
    pub(crate) fn constant(&self) -> Option<&'static str> {
        match self {
            Self::Constant(e) => Some(e.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Blank => " ".to_owned(),
            Self::Constant(e) => e.as_str().to_owned(),
            Self::Number(d) => d.text(),
            Self::Lab(t) => t.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Chars {
    pub value: CharValue,
    pub width: usize,
    pub terminated: bool,
}

fn same_bits<T: Copy, B: Eq>(a: &[T], b: &[T], bits: impl Fn(T) -> B) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| bits(x) == bits(y))
}

#[derive(Debug, Clone)]
pub(crate) enum Numbers {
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
    pub(crate) fn read(nc_type: NcType, raw: &[u8]) -> Option<Self> {
        Some(match nc_type {
            NcType::Short => Self::Shorts(numbers(raw, i16::from_be_bytes)),
            NcType::Int => Self::Ints(numbers(raw, i32::from_be_bytes)),
            NcType::Float => Self::Floats(numbers(raw, f32::from_be_bytes)),
            NcType::Double => Self::Doubles(numbers(raw, f64::from_be_bytes)),
            NcType::Byte | NcType::Char => return None,
        })
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Shorts(v) => v.len(),
            Self::Ints(v) => v.len(),
            Self::Floats(v) => v.len(),
            Self::Doubles(v) => v.len(),
        }
    }

    #[must_use]
    pub(crate) fn to_f64(&self) -> Vec<f64> {
        match self {
            Self::Shorts(v) => widen(v),
            Self::Ints(v) => widen(v),
            Self::Floats(v) => widen(v),
            Self::Doubles(v) => v.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Values {
    Numbers(Numbers),
    Chars(Chars),
}

impl Values {
    #[must_use]
    pub(crate) fn to_f64(&self) -> Option<Vec<f64>> {
        match self {
            Self::Numbers(n) => Some(n.to_f64()),
            Self::Chars(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Attribute {
    pub name: Name,
    pub values: Values,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dimension {
    pub name_len: usize,
    pub length: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Data {
    Numbers(Numbers),
    Rows(Vec<Chars>),
}

impl Data {
    #[must_use]
    pub(crate) fn to_f64(&self) -> Option<Vec<f64>> {
        match self {
            Self::Numbers(n) => Some(n.to_f64()),
            Self::Rows(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Variable {
    pub name: Name,
    pub dims: Vec<usize>,
    pub shape: Vec<usize>,
    pub attributes: Vec<Attribute>,
    pub nc_type: NcType,
    pub vsize: u32,
    pub begin: u64,
    pub data: Data,
}

impl Variable {
    #[must_use]
    pub(crate) fn attribute(&self, name: &str) -> Option<&Values> {
        self.attributes
            .iter()
            .find(|a| a.name == name)
            .map(|a| &a.values)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AndiDocument {
    pub(crate) version: NetCdfVersion,
    pub(crate) dimensions: Vec<Dimension>,
    pub(crate) globals: Vec<Attribute>,
    pub(crate) variables: Vec<Variable>,
}
