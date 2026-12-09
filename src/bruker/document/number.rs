use super::*;

macro_rules! quantity {
    ($(#[$doc:meta])* $name:ident, $label:literal, $unit:expr, $domain:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy)]
        pub struct $name;

        impl Quantity for $name {
            const NAME: &'static str = $label;
            const DOMAIN: Domain = $domain;
            const UNIT: Option<Unit> = $unit;
        }
    };
}

quantity!(
    Count,
    "Bruker count",
    None,
    Domain::Int {
        min: 0,
        max: i32::MAX as i64
    }
);
quantity!(
    Frequency,
    "Bruker frequency",
    Some(Unit::Megahertz),
    Domain::Decimal {
        min: 0.0,
        max: 10_000.0
    }
);
quantity!(
    WidthHz,
    "Bruker spectral width in Hz",
    Some(Unit::Hertz),
    Domain::Decimal {
        min: 0.0,
        max: 1.0e9
    }
);
quantity!(
    OffsetHz,
    "Bruker transmitter offset",
    Some(Unit::Hertz),
    Domain::Decimal {
        min: -1.0e9,
        max: 1.0e9
    }
);
quantity!(
    WidthPpm,
    "Bruker spectral width in ppm",
    Some(Unit::PartsPerMillion),
    Domain::Decimal {
        min: 0.0,
        max: 1.0e6
    }
);
quantity!(
    ShiftPpm,
    "Bruker shift of the first point",
    Some(Unit::PartsPerMillion),
    Domain::Decimal {
        min: -1.0e6,
        max: 1.0e6
    }
);
quantity!(
    FnMode,
    "Bruker FnMODE",
    None,
    Domain::Int { min: 0, max: 7 }
);
quantity!(
    Temperature,
    "Bruker temperature",
    Some(Unit::Kelvin),
    Domain::Decimal {
        min: 0.0,
        max: 1000.0
    }
);
quantity!(
    ReceiverGain,
    "Bruker receiver gain",
    Some(Unit::Dimensionless),
    Domain::Decimal {
        min: 0.0,
        max: 1.0e9
    }
);
quantity!(
    AcquiredAt,
    "Bruker acquisition date",
    None,
    Domain::Grammar(Grammar::Timestamp {
        epoch_unix: 0,
        ticks_per_second: 1,
        earliest_unix: 0,
        latest_unix: u32::MAX as i64,
    })
);
quantity!(
    GroupDelay,
    "Bruker group delay",
    None,
    Domain::Decimal {
        min: -1.0,
        max: 1.0e6
    }
);
quantity!(
    Decimation,
    "Bruker decimation",
    None,
    Domain::Decimal {
        min: 0.0,
        max: 1.0e9
    }
);
quantity!(
    DspFirmware,
    "Bruker DSPFVS",
    None,
    Domain::Int { min: -1, max: 1000 }
);
quantity!(
    DigitizerMode,
    "Bruker DIGMOD",
    None,
    Domain::Int { min: 0, max: 3 }
);
quantity!(
    Delay,
    "Bruker delay",
    Some(Unit::Second),
    Domain::Decimal {
        min: f64::MIN,
        max: f64::MAX
    }
);
quantity!(
    Whole,
    "Bruker whole-number parameter",
    None,
    Domain::Int {
        min: i64::MIN,
        max: i64::MAX
    }
);
quantity!(
    Real,
    "Bruker parameter",
    None,
    Domain::Decimal {
        min: f64::MIN,
        max: f64::MAX
    }
);

#[must_use]
pub fn f64_of<Q: Quantity>(scalar: Option<Scalar<Q>>) -> Option<f64> {
    scalar.map(|s| s.as_f64())
}

#[must_use]
pub fn as_int<Q: Quantity>(scalar: &Scalar<Q>) -> Option<i64> {
    match scalar.value() {
        doc::Value::Int(v) => Some(v),
        doc::Value::Decimal(_) => None,
    }
}

pub(super) fn domain_value(text: &str, domain: Domain) -> Option<doc::Value> {
    let value = grammar_value(text)?;
    Some(match (domain, value) {
        (Domain::Decimal { .. }, doc::Value::Int(_)) => doc::Value::Decimal(text.parse().ok()?),
        (Domain::Int { .. } | Domain::Grammar(_), doc::Value::Decimal(v)) => {
            if v.fract() != 0.0 || v.abs() > 9_007_199_254_740_992.0 {
                return None;
            }
            doc::Value::Int(v as i64)
        }
        (_, value) => value,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub nanosecond: u32,
    pub fraction_digits: u8,
    pub utc_offset_minutes: i16,
}

impl Timestamp {
    pub const DOMAIN: Domain = Domain::Grammar(Grammar::Timestamp {
        epoch_unix: 0,
        ticks_per_second: 1_000_000_000,
        earliest_unix: 0,
        latest_unix: 7_258_118_400,
    });

    pub(super) fn parse(text: &str) -> Option<Self> {
        let b = text.as_bytes();
        let digits = |r: std::ops::Range<usize>| -> Option<u32> {
            let s = text.get(r)?;
            s.bytes()
                .all(|c| c.is_ascii_digit())
                .then(|| s.parse().ok())
                .flatten()
        };
        if b.len() < 25 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b' ' | b'T') {
            return None;
        }
        if b[13] != b':' || b[16] != b':' {
            return None;
        }
        let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
        let (hour, minute, second) = (digits(11..13)?, digits(14..16)?, digits(17..19)?);
        let mut i = 19;
        let mut nanosecond = 0u32;
        let mut fraction_digits = 0u8;
        if b.get(i) == Some(&b'.') {
            let n = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            if n == 0 || n > 9 {
                return None;
            }
            nanosecond = digits(i + 1..i + 1 + n)? * 10u32.pow(9 - n as u32);
            fraction_digits = n as u8;
            i += 1 + n;
        }
        if b.get(i) == Some(&b' ') {
            i += 1;
        }
        let sign: i16 = match b.get(i)? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let (oh, om) = (digits(i + 1..i + 3)?, digits(i + 3..i + 5)?);
        let year = i32::try_from(year).ok()?;
        let days_in_month = match month {
            4 | 6 | 9 | 11 => 30,
            2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
            2 => 28,
            _ => 31,
        };
        let valid = (1..=12).contains(&month)
            && (1..=days_in_month).contains(&day)
            && hour < 24
            && minute < 60
            && second <= 60
            && oh <= 14
            && om < 60
            && i + 5 == b.len();
        let stamp = valid.then(|| Self {
            year,
            month: month as u8,
            day: day as u8,
            hour: hour as u8,
            minute: minute as u8,
            second: second as u8,
            nanosecond,
            fraction_digits,
            utc_offset_minutes: sign * (oh * 60 + om) as i16,
        })?;
        Self::DOMAIN
            .contains(doc::Value::Int(stamp.unix_nanos()?))
            .then_some(stamp)
    }

    #[must_use]
    pub fn unix_seconds(&self) -> i64 {
        let (m, d) = (i64::from(self.month), i64::from(self.day));
        let y = i64::from(self.year) - i64::from(m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        days * 86_400
            + i64::from(self.hour) * 3_600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
            - i64::from(self.utc_offset_minutes) * 60
    }

    #[must_use]
    pub fn unix_nanos(&self) -> Option<i64> {
        self.unix_seconds()
            .checked_mul(1_000_000_000)?
            .checked_add(i64::from(self.nanosecond))
    }

    #[must_use]
    pub fn to_seconds_string(&self) -> String {
        let sign = if self.utc_offset_minutes < 0 {
            '-'
        } else {
            '+'
        };
        let off = self.utc_offset_minutes.unsigned_abs();
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {sign}{:02}{:02}",
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
            off / 60,
            off % 60
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_parse_in_their_domain() {
        let t = Timestamp::parse("2026-05-29 14:52:03.540 +0800").unwrap();
        assert_eq!((t.year, t.month, t.day, t.second), (2026, 5, 29, 3));
        assert_eq!(t.nanosecond, 540_000_000);
        assert_eq!(t.utc_offset_minutes, 480);
        assert_eq!(t.to_seconds_string(), "2026-05-29 14:52:03 +0800");
        assert_eq!(t.unix_seconds(), 1_780_037_523);
        assert_eq!(
            Timestamp::parse("2026-05-29 14:52:03 -0330").map(|t| t.utc_offset_minutes),
            Some(-210)
        );
        assert!(Timestamp::parse("2026-13-29 14:52:03 +0800").is_none());
        assert!(Timestamp::parse("2026-02-30 14:52:03 +0800").is_none());
        assert!(Timestamp::parse("2026-05-29 24:52:03 +0800").is_none());
        assert!(Timestamp::parse("2026-05-29 14:52:03 +0800 extra").is_none());
        assert!(Timestamp::parse("1969-12-31 23:59:59 +0000").is_none());
    }

    #[test]
    fn numbers_take_the_type_their_grammar_or_domain_gives() {
        assert_eq!(grammar_value("16"), Some(doc::Value::Int(16)));
        assert_eq!(grammar_value("-3"), Some(doc::Value::Int(-3)));
        assert_eq!(grammar_value("1.5"), Some(doc::Value::Decimal(1.5)));
        assert_eq!(grammar_value("1e-05"), Some(doc::Value::Decimal(1e-5)));
        assert_eq!(
            domain_value("400", Frequency::DOMAIN),
            Some(doc::Value::Decimal(400.0))
        );
        assert_eq!(
            domain_value("16.0", Count::DOMAIN),
            Some(doc::Value::Int(16))
        );
        assert_eq!(domain_value("16.5", Count::DOMAIN), None);
        assert!(Scalar::<Count>::int(-1).is_err());
        assert!(Scalar::<Frequency>::decimal(f64::NAN).is_err());
    }
}
