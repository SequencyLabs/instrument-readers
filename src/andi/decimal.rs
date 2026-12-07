//! A decimal number an ANDI file writes as text (`Decimal`), and how a domain admits a number read as `f64`.
//!
//! A number a file stores as digits in text is parsed into a `Decimal`; its digit string is never kept, and a writer
//! formats the text from the number.

use crate::document::{Domain, Value};

/// Any finite number.
pub const FINITE: Domain = Domain::Decimal {
    min: f64::MIN,
    max: f64::MAX,
};

/// Whether `domain` admits `value`, a netCDF number of any type widened to `f64`: an integer domain admits a whole
/// number within its bounds, and a decimal domain a finite number within its bounds. A grammar's values are text,
/// which its own parser checks, so a grammar admits no `f64`.
#[must_use]
pub fn admits(domain: Domain, value: f64) -> bool {
    match domain {
        Domain::Int { .. } => {
            value.fract() == 0.0
                && (-9.007_199_254_740_992e15..=9.007_199_254_740_992e15).contains(&value)
                && domain.contains(Value::Int(value as i64))
        }
        Domain::Decimal { .. } => domain.contains(Value::Decimal(value)),
        Domain::Grammar(_) => false,
    }
}

/// A decimal number written in text: `mantissa` × 10^-`scale`. `1734.50` is mantissa 173450 at scale 2, so a writer
/// gives back the same digits. Only `Decimal::parse` makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    mantissa: i64,
    scale: u8,
}

impl Decimal {
    /// The most significant digits a decimal holds, so its `f64` value is exact to the last digit.
    pub const MAX_DIGITS: usize = 15;

    /// The decimal `raw` writes, `-?[0-9]+(\.[0-9]+)?` with at most 15 digits, when `domain` admits it and `raw` is
    /// in canonical form: the text `Decimal::text` gives back. None when `raw` is not one, so `007`, `-0` and `00.5`,
    /// whose digits a writer would not give back, stay text.
    pub fn parse(raw: &[u8], domain: Domain) -> Option<Self> {
        let re = crate::written::pattern!(regex::bytes::Regex, r"\A-?[0-9]+(?:\.[0-9]+)?\z");
        if !re.is_match(raw) {
            return None;
        }
        let text = std::str::from_utf8(raw).ok()?;
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let digits: String = whole
            .trim_start_matches('-')
            .chars()
            .chain(fraction.chars())
            .collect();
        if digits.trim_start_matches('0').len() > Self::MAX_DIGITS || digits.len() > 18 {
            return None;
        }
        let magnitude: i64 = digits.parse().ok()?;
        let decimal = Self {
            mantissa: if whole.starts_with('-') {
                -magnitude
            } else {
                magnitude
            },
            scale: u8::try_from(fraction.len()).ok()?,
        };
        (decimal.text().as_bytes() == raw && admits(domain, decimal.value())).then_some(decimal)
    }

    /// The number, as the nearest `f64`.
    #[must_use]
    pub fn value(self) -> f64 {
        self.mantissa as f64 / 10f64.powi(i32::from(self.scale))
    }

    /// The digits after the point.
    #[must_use]
    pub const fn scale(self) -> u8 {
        self.scale
    }

    /// The decimal formatted as text, with `scale` digits after the point.
    #[must_use]
    pub fn text(self) -> String {
        let sign = if self.mantissa < 0 { "-" } else { "" };
        let digits = format!(
            "{:0width$}",
            self.mantissa.unsigned_abs(),
            width = usize::from(self.scale) + 1
        );
        let (whole, fraction) = digits.split_at(digits.len() - usize::from(self.scale));
        if fraction.is_empty() {
            format!("{sign}{whole}")
        } else {
            format!("{sign}{whole}.{fraction}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Decimal, Domain, FINITE};

    #[test]
    fn decimals_format_back_to_their_digits() {
        let any = FINITE;
        for text in [
            "0",
            "1.00",
            "34.0",
            "1734.50",
            "-2.5",
            "0.05",
            "-0.05",
            "123456789012345",
        ] {
            let d = Decimal::parse(text.as_bytes(), any).unwrap();
            assert_eq!(d.text(), text);
        }
        for text in [
            "",
            " 1",
            "1.",
            ".5",
            "+1",
            "1e3",
            "1234567890123456",
            "1,5",
            "-0",
            "-0.0",
            "007",
            "00.5",
            "01",
        ] {
            assert_eq!(Decimal::parse(text.as_bytes(), any), None, "{text:?}");
        }
        let positive = Domain::Decimal {
            min: 0.0,
            max: 10.0,
        };
        assert_eq!(Decimal::parse(b"-1", positive), None);
        assert_eq!(Decimal::parse(b"10.5", positive), None);
    }
}

crate::document::file_free::struct_file_free!(Decimal { mantissa, scale });
