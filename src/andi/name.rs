use super::vocabulary::{
    Closed, DIMENSIONS, GLOBALS, Kind, Meaning, Term, VARIABLE_ATTRIBUTES, VARIABLES,
};
use crate::document::file_free::{enum_file_free, struct_file_free};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Dimension,
    Global,
    Variable,
    VariableAttribute,
}

impl Scope {
    const fn terms(self) -> &'static [Term] {
        match self {
            Self::Dimension => &[],
            Self::Global => GLOBALS,
            Self::Variable => VARIABLES,
            Self::VariableAttribute => VARIABLE_ATTRIBUTES,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    scope: Scope,
    index: u16,
}

impl Name {
    pub(super) fn find(scope: Scope, name: &[u8]) -> Option<Self> {
        let index = match scope {
            Scope::Dimension => DIMENSIONS.iter().position(|e| e.value.as_bytes() == name),
            _ => scope.terms().iter().position(|t| t.name.as_bytes() == name),
        }?;
        Some(Self {
            scope,
            index: u16::try_from(index).ok()?,
        })
    }

    #[must_use]
    pub const fn scope(self) -> Scope {
        self.scope
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self.scope {
            Scope::Dimension => DIMENSIONS.get(usize::from(self.index)).map(|e| e.value),
            _ => self.term().map(|t| t.name),
        }
        .unwrap_or_else(|| unreachable!("a name is made only by `find`"))
    }

    pub(super) fn term(self) -> Option<&'static Term> {
        self.scope.terms().get(usize::from(self.index))
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

#[derive(Clone, Copy)]
pub struct Spelling {
    name: Name,
    index: u8,
}

impl Spelling {
    pub(super) fn find(name: Name, text: &[u8]) -> Option<Self> {
        let index = Self::table(name)?
            .iter()
            .position(|e| e.value.0.as_bytes() == text)?;
        Some(Self {
            name,
            index: u8::try_from(index).ok()?,
        })
    }

    fn table(name: Name) -> Option<&'static [Closed]> {
        match name.term()?.text? {
            Kind::Closed { table, .. } => Some(table),
            _ => None,
        }
    }

    #[must_use]
    pub fn entry(self) -> &'static Closed {
        Self::table(self.name)
            .and_then(|t| t.get(usize::from(self.index)))
            .unwrap_or_else(|| unreachable!("a spelling is made only by `find`"))
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.entry().value.0
    }

    #[must_use]
    pub fn meaning(self) -> Meaning {
        self.entry().value.1
    }
}

impl std::fmt::Debug for Spelling {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.entry())
    }
}

impl PartialEq for Spelling {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

enum_file_free!(Scope {
    Dimension,
    Global,
    Variable,
    VariableAttribute
});
struct_file_free!(Name { scope, index });
struct_file_free!(Spelling { name, index });
