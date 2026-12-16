use super::vocabulary::{Closed, GLOBALS, Kind, Meaning, Term, VARIABLE_ATTRIBUTES, VARIABLES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Global,
    Variable,
    VariableAttribute,
}

impl std::fmt::Display for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Global => "global attribute",
            Self::Variable => "variable",
            Self::VariableAttribute => "variable attribute",
        })
    }
}

impl Scope {
    const fn terms(self) -> &'static [Term] {
        match self {
            Self::Global => GLOBALS,
            Self::Variable => VARIABLES,
            Self::VariableAttribute => VARIABLE_ATTRIBUTES,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Name {
    scope: Scope,
    index: u16,
}

impl Name {
    pub(super) fn find(scope: Scope, name: &[u8]) -> Option<Self> {
        let index = scope
            .terms()
            .iter()
            .position(|t| t.name.as_bytes() == name)?;
        Some(Self {
            scope,
            index: u16::try_from(index).ok()?,
        })
    }

    #[must_use]
    pub(crate) const fn scope(self) -> Scope {
        self.scope
    }

    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        self.term()
            .map(|t| t.name)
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
pub(crate) struct Spelling {
    name: Name,
    index: u8,
}

impl Spelling {
    pub(super) fn find(name: Name, text: &[u8]) -> Option<Self> {
        let index = Self::table(name)?
            .iter()
            .position(|e| e.0.as_bytes() == text)?;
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
    pub(crate) fn entry(self) -> &'static Closed {
        Self::table(self.name)
            .and_then(|t| t.get(usize::from(self.index)))
            .unwrap_or_else(|| unreachable!("a spelling is made only by `find`"))
    }

    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        self.entry().0
    }

    #[must_use]
    pub(crate) fn meaning(self) -> Meaning {
        self.entry().1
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
