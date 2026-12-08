//! The shared types of the one-reader, two-writers contract (`WRITERS.md`).
//!
//! A format's reader returns one document per measurement. The document implements [`Document`], which the `contract`
//! integration test drives for every format:
//!
//! - [`Document::fields`], [`Document::text_slots`] and [`Document::dropped`] together map every byte of every file the
//!   reader was given, so the harness can check coverage;
//! - [`Document::ALLOWED_DROPPED`] names each dropped region that may hold bytes other than zero, with its reason;
//! - [`Document::measurements`] builds the neutral measurements the open writers in [`crate::export`] take.
//!
//! A field's type is one of:
//!
//! - a number: a [`Scalar`] whose [`Domain`] refuses a value outside it, or a measured array, each with a [`Unit`];
//! - a constant from a closed table whose every [`Entry`] records its [`Source`];
//! - a [`Text`] slot, which holds only where the slot is and how it is encoded. Its bytes are in a [`ReviewTexts`]
//!   store, which a reader returns beside the document in a [`Decoded`] and no writer takes;
//! - structure: counts, offsets, lengths, checksums and layout, which the writers recompute.

mod domain;
pub(crate) mod file_free;
mod measurement;
mod nmr;
mod source;
mod text;
mod unit;

pub use domain::{Domain, Grammar, OutOfDomain, Quantity, Scalar, Value};
pub use file_free::FileFree;
pub use measurement::{Counts, Measurement};
pub use nmr::{
    DetectionMode, Fid, FnMode, FrequencyAxis, IndirectAxis, NmrExperiment, NmrNd, NmrParams,
    Nucleus, Part, Points, PulseProgram, Quadrant, Ser, Solvent, Spectrum, SpectrumNd,
};
pub use source::{Entry, Source};
pub use text::{Decoded, Encoding, ReviewTexts, Text, contains_han};
pub use unit::Unit;

/// A file of a measurement, by its position in the list of files its reader was given, counting from 0. A
/// single-file format has only file 0.
///
/// A file is named by position, not by name, because a file name in a lab's folder or archive can be lab text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileIndex(pub u32);

/// A run of bytes in one file: its file, its offset in that file and its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Region {
    pub file: FileIndex,
    pub offset: usize,
    pub length: usize,
}

impl Region {
    /// A region of file 0, the only file of a single-file format.
    #[must_use]
    pub const fn single(offset: usize, length: usize) -> Self {
        Self {
            file: FileIndex(0),
            offset,
            length,
        }
    }

    /// The offset one past the region's last byte.
    #[must_use]
    pub const fn end(self) -> usize {
        self.offset + self.length
    }
}

/// What a decoded field is, for the harness's coverage, injection and honesty checks.
///
/// This is the one statement of what the honesty check requires of each kind. It flips each bit of every field byte,
/// and the read must refuse, or the flip must do what the byte's kind says below. "The document changes" means its
/// `PartialEq`, which ignores text slots; only a [`FieldKind::Structure`] flip may instead change the document's text
/// slots, compared by region and encoding. A byte whose flip does neither is one the reader does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// A measured value, an array element or a measured scalar, which the document holds. Both writers carry it
    /// exactly, as a number, or the vendor writer alone does, as for an interferogram. A flipped bit changes the
    /// value the document holds, or the read refuses it.
    Measured,
    /// A scalar the instrument measured or set, such as a bench parameter, which the document holds with its
    /// [`Domain`] and the vendor writer carries exactly. Its domain is the only guard on it: a probe whose bytes read as
    /// a value inside the domain is carried as that value. A flipped bit changes the value the document holds, or the
    /// read refuses it.
    Number,
    /// A value from a closed table, or a fixed byte run the format requires, such as a magic number. The reader checks
    /// it: a flipped bit misses the table, which refuses, or reads as another entry, which changes the document.
    Constant,
    /// A count, offset, length, checksum, tag, terminator or reserved zero, which the writers recompute. The reader
    /// checks it or places data by it: a flipped bit refuses, or resizes or misplaces what it counts or points to,
    /// which may be a text slot: the slots then differ. A string's terminator is structure because flipping it resizes
    /// its slot. Padding is
    /// structure only when the reader requires it to be zero or a fixed value. Bytes the reader does not hold are a
    /// [`Dropped`] region, whether or not it checks them.
    Structure,
    /// At most the last two bytes of an arithmetic-coded segment of measured data, directly after the segment's
    /// [`FieldKind::Measured`] field, such as an MQ coder's termination bytes in JPEG 2000 (T.800 Annex C). A flipped
    /// bit changes the measured values, refuses, or leaves the document and its text slots equal, because the coder may
    /// not use every bit of its final bytes. A flip that changes only the text slots fails. The harness counts the
    /// equal flips as coder slack, and its injection check still searches these bytes, since the document does not
    /// hold them. A format tags bytes this kind only when its README cites the coder's standard.
    CoderTail,
}

/// A decoded field's bytes and what they are. Text slots and dropped regions are not fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub region: Region,
    pub kind: FieldKind,
}

/// Bytes the reader could not type and does not carry. No writer writes them.
///
/// A dropped byte is never read into the document. The reader may check it and refuse the file, but nothing it
/// decodes may depend on it. The harness's dropped-flip check flips each bit of every dropped byte: the read must
/// refuse, or give a document and text slots equal to the unflipped read's. A dropped byte that changes the document is
/// a channel no writer is told about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dropped {
    pub region: Region,
    /// What the region is. A region whose bytes are not all zero must have a name listed in the format's
    /// [`Document::ALLOWED_DROPPED`].
    pub name: &'static str,
}

/// A dropped region a format allows to hold bytes other than zero, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllowedDrop {
    pub name: &'static str,
    pub reason: &'static str,
}

/// Data a document holds that its open writers are not given, and why: the regions of the files that hold it, a name
/// the format's [`Document::ALLOWED_WITHHELD`] lists, and how much it is. The fidelity check counts it with the
/// measurements, so data is withheld only by name, never by omission. Each region must lie wholly in
/// [`FieldKind::Measured`] fields, so the honesty check proves the document holds the data: a reader cannot balance its
/// counts with data it never read.
///
/// It is a set of regions, not one, because a measurement's values are often split by headers: a diode-array cube
/// stores each scan's values after that scan's own header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithheldMeasurement {
    pub regions: Vec<Region>,
    pub name: &'static str,
    pub counts: Counts,
}

/// A reason a format may withhold data from its open writers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllowedWithheldMeasurement {
    pub name: &'static str,
    pub reason: &'static str,
}

/// One measurement as a reader decoded it.
///
/// `PartialEq` compares what the document holds: every measurement and every typed value, floats by their bits, so
/// `-0.0` differs from `0.0`. It ignores where a value lies in the files and the bytes of every text slot. The harness
/// judges read-back by it, and its honesty check too: flipping a bit of any field's byte must make the read refuse or
/// the document differ, or, for a [`FieldKind::Structure`] byte, may instead change the text slots, as [`FieldKind`]
/// says.
pub trait Document: PartialEq {
    /// Each dropped region this format allows to hold bytes other than zero, with its reason. The format's README
    /// quotes it.
    const ALLOWED_DROPPED: &'static [AllowedDrop];

    /// Every decoded field, in any order.
    fn fields(&self) -> Vec<Field>;

    /// Every text slot, in any order.
    fn text_slots(&self) -> Vec<Text>;

    /// Every dropped region, in any order.
    fn dropped(&self) -> Vec<Dropped>;

    /// The neutral measurements the open writers write, built from the document alone.
    fn measurements(&self) -> Vec<Measurement>;

    /// Each reason this format may withhold data from the open writers, with why. The format's README quotes it.
    const ALLOWED_WITHHELD: &'static [AllowedWithheldMeasurement] = &[];

    /// The data the document holds that [`Document::measurements`] leaves out, each with a name
    /// [`Document::ALLOWED_WITHHELD`] lists.
    fn withheld(&self) -> Vec<WithheldMeasurement> {
        Vec::new()
    }
}
