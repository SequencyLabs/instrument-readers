#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportId(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    Product,
    ResultSet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamePart {
    Step(u32),
    Lot(u32),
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

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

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
