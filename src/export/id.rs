//! The one ID scheme every writer in [`crate::export`] takes.
//!
//! An [`ExportId`] is spelled by this module from the release's own type, a UUID and part numbers, never from a string
//! a caller passes, so no lab text can reach a file through an ID. Its text is ASCII letters, digits, `_` and `-`
//! and starts with a letter, so it is also a valid XML `NCName`, as mzML's `xs:ID` attributes need.

/// A release name, such as a JCAMP-DX `##TITLE` or an mzML `run` ID: the TypeID the release mints from a product's or
/// result set's UUID, then the numbered parts it adds, such as `prod_01h2e8kqvbfwea724h75qc655w-S1-01-03`. This module
/// spells it from the UUID and the numbers, so no caller text can reach the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportId(String);

/// What a release name names, which sets its TypeID prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// `prod`, a product.
    Product,
    /// `rset`, a result set.
    ResultSet,
}

/// A numbered part the release adds after the TypeID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamePart {
    /// `-S{n}`, a synthesis step's position.
    Step(u32),
    /// `-{n}`, a lot's number.
    Lot(u32),
    /// `-{n:02}`, an experiment's or analysis's number.
    Serial(u32),
}

const TYPEID_ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

impl ExportId {
    /// The release name of `uuid`, a UUID as a big-endian integer, with `parts` after it.
    #[must_use]
    pub fn release_name(kind: NameKind, uuid: u128, parts: &[NamePart]) -> Self {
        let mut name = String::from(match kind {
            NameKind::Product => "prod_",
            NameKind::ResultSet => "rset_",
        });
        for i in 0..26 {
            let digit = (uuid >> (125 - 5 * i)) & 31;
            name.push(char::from(TYPEID_ALPHABET[digit as usize]));
        }
        for part in parts {
            name.push_str(&match part {
                NamePart::Step(n) => format!("-S{n}"),
                NamePart::Lot(n) => format!("-{n}"),
                NamePart::Serial(n) => format!("-{n:02}"),
            });
        }
        Self(name)
    }

    /// The ID's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
