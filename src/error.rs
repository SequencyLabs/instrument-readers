use std::borrow::Cow;
use std::fmt;

use thiserror::Error;

use crate::VendorFormat;

/// Error from a reader.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    #[error(
        "invalid {} data{}{}: {kind}",
        format.name(),
        Labeled(" in ", file.as_deref()),
        Labeled(" at byte ", *at)
    )]
    /// The file is damaged, incomplete or not supported.
    Invalid {
        /// Format of the file.
        format: VendorFormat,
        /// Name of the file in a run. `None` for a single file.
        file: Option<Cow<'static, str>>,
        /// Byte offset of the problem, when known.
        at: Option<usize>,
        /// What is wrong.
        kind: Kind,
    },

    /// No reader knows the file.
    #[error("no reader recognizes this file")]
    Unrecognized,

    /// The input has no files.
    #[error("no files to read")]
    NoFiles,

    /// A [`ReadAt`](crate::ReadAt) source failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Result with [`Error`](enum@Error).
pub type Result<T> = std::result::Result<T, Error>;

/// What is wrong with an invalid file.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Kind {
    /// The file ends too early.
    #[error("truncated: needs {need} bytes, has {have}")]
    Truncated {
        /// Bytes that the reader needs.
        need: usize,
        /// Bytes that the file has.
        have: usize,
    },
    /// A required part is missing.
    #[error("missing {0}")]
    Missing(Cow<'static, str>),
    /// The file uses a feature that no reader supports.
    #[error("unsupported {0}")]
    Unsupported(Cow<'static, str>),
    /// A compressed stream is damaged.
    #[error("corrupt compressed stream")]
    Corrupt,
    /// A value or structure is wrong.
    #[error("{0}")]
    Malformed(Cow<'static, str>),
}

impl Error {
    /// Makes an [`Error::Invalid`] with no file and no offset.
    pub fn invalid(format: VendorFormat, kind: Kind) -> Self {
        Self::Invalid {
            format,
            file: None,
            at: None,
            kind,
        }
    }

    /// Sets the byte offset of an [`Error::Invalid`].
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
