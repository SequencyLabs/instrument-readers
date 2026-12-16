use crate::document::{Domain, Value};

pub(crate) const FINITE: Domain = Domain::Decimal {
    min: f64::MIN,
    max: f64::MAX,
};

#[must_use]
pub(crate) fn admits(domain: Domain, value: f64) -> bool {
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
pub(crate) struct Decimal {
    mantissa: i64,
    scale: u8,
}

impl Decimal {
    const MAX_DIGITS: usize = 15;

    pub(crate) fn parse(raw: &[u8], domain: Domain) -> Option<Self> {
        let re = crate::pattern!(regex::bytes::Regex, r"\A-?[0-9]+(?:\.[0-9]+)?\z");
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
    pub(crate) fn value(self) -> f64 {
        self.mantissa as f64 / 10f64.powi(i32::from(self.scale))
    }

    #[must_use]
    pub(crate) fn text(self) -> String {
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
