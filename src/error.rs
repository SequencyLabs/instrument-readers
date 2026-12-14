use std::borrow::Cow;
use std::fmt;

use thiserror::Error;

use crate::VendorFormat;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    #[error(
        "invalid {} data{}{}: {kind}",
        format.name(),
        Labeled(" in ", file.as_deref()),
        Labeled(" at byte ", *at)
    )]
    Invalid {
        format: VendorFormat,
        file: Option<Cow<'static, str>>,
        at: Option<usize>,
        kind: Kind,
    },

    #[error("no reader recognizes this file")]
    Unrecognized,

    #[error("no files to read")]
    NoFiles,

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Kind {
    #[error("truncated: needs {need} bytes, has {have}")]
    Truncated { need: usize, have: usize },
    #[error("missing {0}")]
    Missing(Cow<'static, str>),
    #[error("unsupported {0}")]
    Unsupported(Cow<'static, str>),
    #[error("corrupt compressed stream")]
    Corrupt,
    #[error("{0}")]
    Malformed(Cow<'static, str>),
}

impl Error {
    pub fn invalid(format: VendorFormat, kind: Kind) -> Self {
        Self::Invalid {
            format,
            file: None,
            at: None,
            kind,
        }
    }

    #[must_use]
    pub fn at(mut self, offset: usize) -> Self {
        if let Self::Invalid { at, .. } = &mut self {
            *at = Some(offset);
        }
        self
    }

    #[must_use]
    pub(crate) fn offset_by(mut self, base: usize) -> Self {
        if let Self::Invalid { at: Some(at), .. } = &mut self {
            *at += base;
        }
        self
    }

    #[must_use]
    pub(crate) fn in_file(mut self, name: impl Into<Cow<'static, str>>) -> Self {
        if let Self::Invalid { file, .. } = &mut self {
            *file = Some(name.into());
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn kind(&self) -> Option<&Kind> {
        match self {
            Self::Invalid { kind, .. } => Some(kind),
            _ => None,
        }
    }
}

impl Kind {
    pub(crate) fn malformed(text: impl Into<Cow<'static, str>>) -> Self {
        Self::Malformed(text.into())
    }

    pub(crate) fn missing(what: impl Into<Cow<'static, str>>) -> Self {
        Self::Missing(what.into())
    }

    pub(crate) fn unsupported(what: impl Into<Cow<'static, str>>) -> Self {
        Self::Unsupported(what.into())
    }
}

struct Labeled<T>(&'static str, Option<T>);

impl<T: fmt::Display> fmt::Display for Labeled<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.1 {
            Some(value) => write!(f, "{}{value}", self.0),
            None => Ok(()),
        }
    }
}
