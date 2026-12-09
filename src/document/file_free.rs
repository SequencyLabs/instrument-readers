use super::{Field, FieldKind, FileIndex, Region};
use crate::document::{Encoding, Value};
use std::marker::PhantomData;

pub(crate) mod sealed {
    pub trait Sealed {}
}

pub trait FileFree: sealed::Sealed {}

pub const fn check<T: FileFree + ?Sized>(_: &T) {}

impl<T: FileFree> sealed::Sealed for Vec<T> {}
impl<T: FileFree> FileFree for Vec<T> {}
impl<T: FileFree> sealed::Sealed for Option<T> {}
impl<T: FileFree> FileFree for Option<T> {}
impl<T: ?Sized> sealed::Sealed for PhantomData<T> {}
impl<T: ?Sized> FileFree for PhantomData<T> {}

macro_rules! primitive_file_free {
    ($($t:ty),* $(,)?) => {
        $(
            impl sealed::Sealed for $t {}
            impl FileFree for $t {}
        )*
    };
}
primitive_file_free!(bool, u8, u16, u32, u64, usize, i8, i16, i32, i64, f32, f64);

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
