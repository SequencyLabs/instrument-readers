/// Id of an export, such as `prod_01h455vb4pex5vsknk084sn02q-S2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportId(String);

/// Kind of an export id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// A product. The id starts with `prod_`.
    Product,
    /// A result set. The id starts with `rset_`.
    ResultSet,
}

/// A suffix of an export id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamePart {
    /// Step number, written `-S<n>`.
    Step(u32),
    /// Lot number, written `-<n>`.
    Lot(u32),
    /// Serial number, written with at least two digits.
    Serial(u32),
}

impl NamePart {
    fn spell(self) -> String {
        match self {
            Self::Step(n) => format!("-S{n}"),
            Self::Lot(n) => format!("-{n}"),
            Self::Serial(n) => format!("-{n:02}"),
        }
    }
}

const TYPEID_ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

impl ExportId {
    /// Makes an id from a kind, a UUID and suffixes. The UUID is in base 32.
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
            name.push_str(&part.spell());
        }
        Self(name)
    }

    /// Returns the id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The text is not a valid export id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the id is not a release name")]
pub struct BadExportId;

impl std::str::FromStr for ExportId {
    type Err = BadExportId;

    fn from_str(name: &str) -> Result<Self, BadExportId> {
        crate::pattern!(
            regex::Regex,
            r"\A(?:prod|rset)_[0-7][0-9a-hjkmnp-tv-z]{25}(?:-S[0-9]{1,10}|-[0-9]{1,10})*\z"
        )
        .is_match(name)
        .then(|| Self(name.to_owned()))
        .ok_or(BadExportId)
    }
}
