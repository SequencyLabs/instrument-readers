//! [`FileFree`]: a type that holds nothing the file wrote that a writer could pass on as text.
//!
//! A document is `FileFree` when every type it holds is. The trait is sealed, so only the impls this crate lists
//! exist:
//!
//! - the integer, float and `bool` primitives, which hold one number
//! - a struct, by [`struct_file_free`], and an enum, by [`enum_file_free`]: each matches every variant and field, all
//!   listed, so a variant or field added later fails to compile until it is listed, and each field must be `FileFree`.
//!   An alias of another type cannot pass, since only a struct or enum with exactly those fields matches.
//! - `Vec`, `Option` and `PhantomData` of a `FileFree` type
//!
//! No reference is `FileFree`, so a document cannot hold a `&'static str` leaked from a `String`. A name or a constant
//! is held by its place in a static table instead. `String` is not `FileFree`, so a document that holds one, even
//! inside a `Vec`, does not compile.

use super::{Field, FieldKind, FileIndex, Region};
use crate::document::{Encoding, Value};
use std::marker::PhantomData;

pub(crate) mod sealed {
    /// Only this crate implements it, so no other `FileFree` impl can exist.
    pub trait Sealed {}
}

/// A type that holds no text from the file a reader read: no `String`, no reference, and no bytes of the file.
pub trait FileFree: sealed::Sealed {}

/// Compiles only for a `FileFree` value.
pub const fn check<T: FileFree + ?Sized>(_: &T) {}

impl<T: FileFree> sealed::Sealed for Vec<T> {}
impl<T: FileFree> FileFree for Vec<T> {}
impl<T: FileFree> sealed::Sealed for Option<T> {}
impl<T: FileFree> FileFree for Option<T> {}
impl<T: ?Sized> sealed::Sealed for PhantomData<T> {}
impl<T: ?Sized> FileFree for PhantomData<T> {}

/// Implements [`FileFree`] for each primitive listed.
macro_rules! primitive_file_free {
    ($($t:ty),* $(,)?) => {
        $(
            impl sealed::Sealed for $t {}
            impl FileFree for $t {}
        )*
    };
}
primitive_file_free!(bool, u8, u16, u32, u64, usize, i8, i16, i32, i64, f32, f64);

/// Implements [`FileFree`] for a struct, checking that each of its fields, all listed, is `FileFree`. A tuple struct
/// names its fields in order, as `T(first, second)`.
macro_rules! struct_file_free {
    ($t:ident { $($f:ident),* $(,)? }) => {
        impl $crate::document::file_free::sealed::Sealed for $t {}
        impl $crate::document::FileFree for $t {}
        const _: () = {
            #[allow(dead_code)]
            fn every_field(v: &$t) {
                let $t { $($f),* } = v;
                $($crate::document::file_free::check($f);)*
            }
        };
    };
    ($t:ident ( $($f:ident),* $(,)? )) => {
        impl $crate::document::file_free::sealed::Sealed for $t {}
        impl $crate::document::FileFree for $t {}
        const _: () = {
            #[allow(dead_code)]
            fn every_field(v: &$t) {
                let $t ( $($f),* ) = v;
                $($crate::document::file_free::check($f);)*
            }
        };
    };
}
pub(crate) use struct_file_free;

/// Implements [`FileFree`] for an enum, checking that each field of each of its variants, all listed, is `FileFree`.
macro_rules! enum_file_free {
    ($t:ident { $($v:ident $(($($x:ident),*))? $({$($y:ident),*})?),* $(,)? }) => {
        impl $crate::document::file_free::sealed::Sealed for $t {}
        impl $crate::document::FileFree for $t {}
        const _: () = {
            #[allow(dead_code)]
            fn every_field(v: &$t) {
                match v {
                    $(
                        $t::$v $(($($x),*))? $({$($y),*})? => {
                            $($($crate::document::file_free::check($x);)*)?
                            $($($crate::document::file_free::check($y);)*)?
                        }
                    )*
                }
            }
        };
    };
}
pub(crate) use enum_file_free;

enum_file_free!(FieldKind {
    Measured,
    Number,
    Constant,
    Structure,
    CoderTail
});
enum_file_free!(Encoding {
    Ascii,
    Utf8,
    Utf16Le,
    Utf16Be,
    Gbk,
    Windows1252,
    Latin1,
    Bytes
});
struct_file_free!(FileIndex(index));
struct_file_free!(Region {
    file,
    offset,
    length
});
struct_file_free!(Field { region, kind });
enum_file_free!(Value {
    Int(v),
    Decimal(v)
});
