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
    Channel(u32),
}

impl NamePart {
    fn spell(self) -> String {
        match self {
            Self::Step(n) => format!("-S{n}"),
            Self::Lot(n) => format!("-{n}"),
            Self::Serial(n) => format!("-{n:02}"),
            Self::Channel(n) => format!("-C{n}"),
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
    pub fn with_part(&self, part: NamePart) -> Self {
        Self(self.0.clone() + &part.spell())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
