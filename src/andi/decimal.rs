use crate::document::{Domain, Value};

pub const FINITE: Domain = Domain::Decimal {
    min: f64::MIN,
    max: f64::MAX,
};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    mantissa: i64,
    scale: u8,
}

impl Decimal {
    pub const MAX_DIGITS: usize = 15;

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

    #[must_use]
    pub fn value(self) -> f64 {
        self.mantissa as f64 / 10f64.powi(i32::from(self.scale))
    }

    #[must_use]
    pub const fn scale(self) -> u8 {
        self.scale
    }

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
