use super::decimal::admits;
use crate::document::Domain;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Local,
    Utc,
    Offset(i16),
    UnknownOffset,
}

pub const OFFSET: Domain = Domain::Int {
    min: -720,
    max: 840,
};

pub const STAMP: &str = "YYYYMMDDhhmmss, then nothing, Z, or +hhmm or -hhmm";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub zone: Zone,
}

impl Timestamp {
    #[must_use]
    pub fn text(&self) -> String {
        let zone = match self.zone {
            Zone::Local => String::new(),
            Zone::Utc => "Z".to_owned(),
            Zone::UnknownOffset => "-0000".to_owned(),
            Zone::Offset(minutes) => {
                let sign = if minutes < 0 { '-' } else { '+' };
                let m = minutes.unsigned_abs();
                format!("{sign}{:02}{:02}", m / 60, m % 60)
            }
        };
        format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}{zone}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revision {
    Version(Vec<u16>),
    Built {
        month: u8,
        day: u8,
        space_padded: bool,
        year: u16,
        hour: u8,
        minute: u8,
        second: u8,
    },
}

pub const VERSION_PART: Domain = Domain::Int { min: 0, max: 9999 };

pub(super) fn digits<T: std::str::FromStr>(raw: &[u8]) -> Option<T> {
    raw.iter()
        .all(u8::is_ascii_digit)
        .then(|| std::str::from_utf8(raw).ok()?.parse().ok())?
}

pub(super) fn timestamp(raw: &[u8]) -> Option<Timestamp> {
    let (clock, zone) = raw.split_at_checked(14)?;
    let zone = match zone {
        b"" => Zone::Local,
        b"Z" => Zone::Utc,
        b"-0000" => Zone::UnknownOffset,
        [sign @ (b'+' | b'-'), rest @ ..] if rest.len() == 4 => {
            let (hours, minutes) = (digits::<i16>(&rest[..2])?, digits::<i16>(&rest[2..])?);
            if minutes > 59 {
                return None;
            }
            let east = hours * 60 + minutes;
            let offset = if *sign == b'-' { -east } else { east };
            Zone::Offset(admits(OFFSET, f64::from(offset)).then_some(offset)?)
        }
        _ => return None,
    };
    let stamp = Timestamp {
        year: digits(&clock[..4])?,
        month: digits(&clock[4..6])?,
        day: digits(&clock[6..8])?,
        hour: digits(&clock[8..10])?,
        minute: digits(&clock[10..12])?,
        second: digits(&clock[12..14])?,
        zone,
    };
    on_clock(
        stamp.year,
        stamp.month,
        stamp.day,
        stamp.hour,
        stamp.minute,
        stamp.second,
    )
    .then_some(stamp)
}

pub(super) fn on_clock(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> bool {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day) && hour < 24 && minute < 60 && second < 61
}

pub(super) const MONTHS: [&[u8]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];

pub(super) fn revision(raw: &[u8]) -> Option<Revision> {
    let re = crate::written::pattern!(
        regex::bytes::Regex,
        r"\AVERSION of ([A-Z][a-z]{2}) ( [1-9]|[0-3][0-9]) ([0-9]{4}) ([0-9]{2}):([0-9]{2}):([0-9]{2}) \$\z"
    );
    if let Some(c) = re.captures(raw) {
        let month = MONTHS.iter().position(|m| *m == &c[1])?;
        let month = u8::try_from(month + 1).ok()?;
        let day = digits(c[2].trim_ascii_start())?;
        let year = digits(&c[3])?;
        let (hour, minute, second) = (digits(&c[4])?, digits(&c[5])?, digits(&c[6])?);
        return on_clock(year, month, day, hour, minute, second).then_some(Revision::Built {
            month,
            day,
            space_padded: c[2][0] == b' ',
            year,
            hour,
            minute,
            second,
        });
    }
    let re = crate::written::pattern!(
        regex::bytes::Regex,
        r"\A(?:0|[1-9][0-9]{0,3})(?:\.(?:0|[1-9][0-9]{0,3})){0,3}\z"
    );
    if !re.is_match(raw) {
        return None;
    }
    raw.split(|&b| b == b'.')
        .map(|part| digits::<u16>(part).filter(|&p| admits(VERSION_PART, f64::from(p))))
        .collect::<Option<Vec<_>>>()
        .map(Revision::Version)
}

crate::document::file_free::enum_file_free!(Zone {
    Local,
    Utc,
    Offset(minutes),
    UnknownOffset,
});
crate::document::file_free::struct_file_free!(Timestamp {
    year,
    month,
    day,
    hour,
    minute,
    second,
    zone,
});
