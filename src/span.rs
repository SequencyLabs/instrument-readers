use std::fmt;

use crate::document::Encoding;
use crate::error::{Error, Kind};
use crate::types::VendorFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ByteSpan<K> {
    pub start: usize,
    pub end: usize,
    pub kind: K,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKind<R> {
    Fixed,
    Number,
    NumericArray,
    String(Encoding, R),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StringField<R> {
    pub start: usize,
    pub end: usize,
    pub encoding: Encoding,
    pub role: R,
}

impl<R: Copy> ByteSpan<FieldKind<R>> {
    #[must_use]
    pub(crate) const fn string(&self) -> Option<StringField<R>> {
        match self.kind {
            FieldKind::String(encoding, role) => Some(StringField {
                start: self.start,
                end: self.end,
                encoding,
                role,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MaskedField {
    pub start: usize,
    pub end: usize,
    pub encoding: Encoding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoverageGap {
    Gap {
        cursor: usize,
        start: usize,
        end: usize,
    },
    Overlap {
        start: usize,
        end: usize,
        cursor: usize,
    },
    Inverted {
        start: usize,
        end: usize,
    },
    Trailing {
        cursor: usize,
        len: usize,
    },
}

impl CoverageGap {
    const fn at(self) -> usize {
        match self {
            Self::Gap { cursor, .. } | Self::Trailing { cursor, .. } => cursor,
            Self::Overlap { start, .. } | Self::Inverted { start, .. } => start,
        }
    }

    fn what(self) -> String {
        match self {
            Self::Gap { cursor, start, .. } => format!(
                "unaccounted gap of {} bytes before offset {start}",
                start - cursor
            ),
            Self::Overlap { start, end, cursor } => {
                format!("overlapping typed span ({start}..{end} overlaps cursor {cursor})")
            }
            Self::Inverted { start, end } => format!("inverted span {start}..{end}"),
            Self::Trailing { cursor, len } => format!(
                "unaccounted trailing {} bytes before EOF ({len})",
                len.saturating_sub(cursor)
            ),
        }
    }

    pub(crate) fn invalid(self, format: VendorFormat) -> Error {
        Error::invalid(format, Kind::malformed(self.what())).at(self.at())
    }
}

impl fmt::Display for CoverageGap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "byte {}: {}", self.at(), self.what())
    }
}

pub(crate) fn coverage_gap(
    ranges: impl IntoIterator<Item = (usize, usize)>,
    len: usize,
) -> Option<CoverageGap> {
    let mut sorted: Vec<_> = ranges.into_iter().collect();
    sorted.sort_unstable();
    let mut cursor = 0usize;
    for (start, end) in sorted {
        if start > cursor {
            return Some(CoverageGap::Gap { cursor, start, end });
        }
        if start < cursor {
            return Some(CoverageGap::Overlap { start, end, cursor });
        }
        if end < start {
            return Some(CoverageGap::Inverted { start, end });
        }
        cursor = end;
    }
    (cursor != len).then_some(CoverageGap::Trailing { cursor, len })
}

pub(crate) fn verify_coverage<K>(spans: &[ByteSpan<K>], len: usize) -> Result<(), CoverageGap> {
    coverage_gap(spans.iter().map(|s| (s.start, s.end)), len).map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: usize, end: usize) -> ByteSpan<()> {
        ByteSpan {
            start,
            end,
            kind: (),
        }
    }

    #[test]
    fn spans_that_tile_the_file_pass_and_a_gap_is_invalid_at_its_first_unaccounted_byte() {
        assert_eq!(verify_coverage(&[span(4, 9), span(0, 4)], 9), Ok(()));
        assert_eq!(verify_coverage::<()>(&[], 0), Ok(()));
        let gap = verify_coverage(&[span(0, 2), span(5, 9)], 9).unwrap_err();
        assert_eq!(
            gap,
            CoverageGap::Gap {
                cursor: 2,
                start: 5,
                end: 9
            }
        );
        let err = gap.invalid(VendorFormat::UvText);
        assert!(matches!(
            err,
            Error::Invalid {
                at: Some(2),
                kind: Kind::Malformed(_),
                ..
            }
        ));
        assert!(matches!(
            verify_coverage(&[span(0, 5), span(3, 9)], 9),
            Err(CoverageGap::Overlap { .. })
        ));
        assert!(matches!(
            verify_coverage(&[span(0, 4), span(4, 2)], 9),
            Err(CoverageGap::Inverted { .. })
        ));
        assert!(matches!(
            verify_coverage(&[span(0, 4)], 9),
            Err(CoverageGap::Trailing { cursor: 4, len: 9 })
        ));
    }
}
