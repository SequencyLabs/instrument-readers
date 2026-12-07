//! Where a closed-table entry comes from.
//!
//! A closed table holds only values from a source outside the lab's files. A value seen only in a lab's files does
//! not enter a table: it reads as a text slot. There is no variant for "seen in a lab's file" or "our reader's tests",
//! on purpose.

/// The source of a closed-table entry, recorded in the code next to the value. Each names the document, program or
/// file set it was taken from, specifically enough to find it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A published standard, such as ASTM E1947, the AIA chromatography template, a JCAMP-DX specification, a PSI-MS
    /// or Unit Ontology term, or the SI Brochure.
    Standard(&'static str),
    /// The vendor's documentation, such as a file format manual.
    VendorDoc(&'static str),
    /// The vendor's software: a value it writes or shows, or a table it ships.
    VendorSoftware(&'static str),
    /// Example or test files the vendor or a standards body published.
    VendorExample(&'static str),
    /// A published description of a vendor format by someone else, such as an open-source reader's documentation,
    /// named with its version or commit. Many vendor formats have no public specification, and this is the only
    /// source outside the lab's files for some of their codes.
    Published(&'static str),
    /// A value this crate defines, such as a name the release makes.
    Ours(&'static str),
}

/// One entry of a closed table: a value and its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<T: 'static> {
    pub value: T,
    pub source: Source,
}

impl<T> Entry<T> {
    #[must_use]
    pub const fn new(value: T, source: Source) -> Self {
        Self { value, source }
    }
}
