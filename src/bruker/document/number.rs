use super::*;

macro_rules! quantity {
    ($(#[$doc:meta])* $name:ident, $label:literal, $domain:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy)]
        pub(crate) struct $name;

        impl Quantity for $name {
            const NAME: &'static str = $label;
            const DOMAIN: Domain = $domain;
        }
    };
}

quantity!(
    Count,
    "Bruker count",
    Domain::Int {
        min: 0,
        max: i32::MAX as i64
    }
);
quantity!(
    Frequency,
    "Bruker frequency",
    Domain::Decimal {
        min: 0.0,
        max: 10_000.0
    }
);
quantity!(
    WidthHz,
    "Bruker spectral width in Hz",
    Domain::Decimal {
        min: 0.0,
        max: 1.0e9
    }
);
quantity!(
    OffsetHz,
    "Bruker transmitter offset",
    Domain::Decimal {
        min: -1.0e9,
        max: 1.0e9
    }
);
quantity!(
    WidthPpm,
    "Bruker spectral width in ppm",
    Domain::Decimal {
        min: 0.0,
        max: 1.0e6
    }
);
quantity!(
    ShiftPpm,
    "Bruker shift of the first point",
    Domain::Decimal {
        min: -1.0e6,
        max: 1.0e6
    }
);
quantity!(FnMode, "Bruker FnMODE", Domain::Int { min: 0, max: 7 });
quantity!(
    Temperature,
    "Bruker temperature",
    Domain::Decimal {
        min: 0.0,
        max: 1000.0
    }
);
quantity!(
    ReceiverGain,
    "Bruker receiver gain",
    Domain::Decimal {
        min: 0.0,
        max: 1.0e9
    }
);
quantity!(
    AcquiredAt,
    "Bruker acquisition date",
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
    Domain::Decimal {
        min: -1.0,
        max: 1.0e6
    }
);
quantity!(
    Decimation,
    "Bruker decimation",
    Domain::Decimal {
        min: 0.0,
        max: 1.0e9
    }
);
quantity!(
    DspFirmware,
    "Bruker DSPFVS",
    Domain::Int { min: -1, max: 1000 }
);
quantity!(
    DigitizerMode,
    "Bruker DIGMOD",
    Domain::Int { min: 0, max: 3 }
);
quantity!(
    Delay,
    "Bruker delay",
    Domain::Decimal {
        min: f64::MIN,
        max: f64::MAX
    }
);
quantity!(
    Whole,
    "Bruker whole-number parameter",
    Domain::Int {
        min: i64::MIN,
        max: i64::MAX
    }
);
quantity!(
    Real,
    "Bruker parameter",
    Domain::Decimal {
        min: f64::MIN,
        max: f64::MAX
    }
);

#[must_use]
pub(crate) fn f64_of<Q: Quantity>(scalar: Option<Scalar<Q>>) -> Option<f64> {
    scalar.map(|s| s.as_f64())
}

#[must_use]
pub(crate) fn as_int<Q: Quantity>(scalar: &Scalar<Q>) -> Option<i64> {
    match scalar.value() {
        doc::Value::Int(v) => Some(v),
        doc::Value::Decimal(_) => None,
    }
}

pub(super) fn domain_value(value: doc::Value, domain: Domain) -> Option<doc::Value> {
    Some(match (domain, value) {
        (Domain::Decimal { .. }, doc::Value::Int(v)) => doc::Value::Decimal(v as f64),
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
pub(crate) struct Timestamp {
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
    pub(crate) const DOMAIN: Domain = Domain::Grammar(Grammar::Timestamp {
        epoch_unix: 0,
        ticks_per_second: 1_000_000_000,
        earliest_unix: 0,
        latest_unix: 7_258_118_400,
    });

    pub(super) fn parse(text: &str) -> Option<Self> {
        if timestamp_prefix_len(text)? != text.len() {
            return None;
        }
        let number = |r: std::ops::Range<usize>| text[r].parse::<u32>().ok();
        let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
        let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
        let zone = text.len() - 5;
        let fraction = text[19..zone].trim_end().strip_prefix('.').unwrap_or("");
        if fraction.len() > 9 {
            return None;
        }
        let nanosecond = fraction
            .bytes()
            .chain(std::iter::repeat(b'0'))
            .take(9)
            .fold(0, |n, d| n * 10 + u32::from(d - b'0'));
        let fraction_digits = fraction.len() as u8;
        let sign: i16 = if text.as_bytes()[zone] == b'-' { -1 } else { 1 };
        let (oh, om) = (number(zone + 1..zone + 3)?, number(zone + 3..zone + 5)?);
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
            && om < 60;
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
    pub(crate) fn unix_seconds(&self) -> i64 {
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
    pub(crate) fn unix_nanos(&self) -> Option<i64> {
        self.unix_seconds()
            .checked_mul(1_000_000_000)?
            .checked_add(i64::from(self.nanosecond))
    }

    #[must_use]
    pub(crate) fn to_seconds_string(self) -> String {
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
