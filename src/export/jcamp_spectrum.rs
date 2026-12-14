use crate::document::Points;
use crate::export::Stamp;
use crate::export::jcamp::{self, Allowed, Labels, Unwritten, Writer, optional, required};

pub(crate) const FILE_NAME: &str = "spectrum.jdx";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ordinate {
    Absorbance,
    TransmittancePercent,
    ReflectancePercent,
}

#[derive(Debug, Clone)]
pub(crate) struct Spectrum1D {
    pub ordinate: Ordinate,
    pub first_x: f64,
    pub last_x: f64,
    pub y: Points,
    pub acquired_unix: Option<i64>,
}

impl PartialEq for Spectrum1D {
    fn eq(&self, other: &Self) -> bool {
        self.ordinate == other.ordinate
            && self.first_x.to_bits() == other.first_x.to_bits()
            && self.last_x.to_bits() == other.last_x.to_bits()
            && self.y == other.y
            && self.acquired_unix == other.acquired_unix
    }
}

/// Why the JCAMP-DX writer refuses a spectrum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Withheld {
    /// Fewer than two points.
    #[error("the spectrum has fewer than two points")]
    TooFewPoints,
    /// A value is not finite, or the axis has no extent.
    #[error("a point or an axis value is not finite, or the axis has no extent")]
    NotFinite,
    /// The acquisition year is not in 1000 to 9999.
    #[error("the acquisition time falls outside the years 1000 to 9999")]
    DateOutOfRange,
    /// The written file failed the self-check.
    #[error("the written file failed the self-check: {0}")]
    SelfCheck(&'static str),
}

impl Ordinate {
    const fn y_units(self) -> (&'static str, f64) {
        match self {
            Self::Absorbance => ("ABSORBANCE", 1.0),
            Self::TransmittancePercent => ("TRANSMITTANCE", 0.01),
            Self::ReflectancePercent => ("REFLECTANCE", 0.01),
        }
    }
}

#[must_use]
pub(crate) fn longdate(unix: i64) -> Option<String> {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (1_000..=9_999).contains(&year).then(|| {
        format!(
            "{year:04}/{month:02}/{day:02} {:02}:{:02}:{:02} +0000",
            secs / 3_600,
            secs / 60 % 60,
            secs % 60
        )
    })
}

fn is_longdate(value: &str) -> bool {
    const PATTERN: &[u8] = b"dddd/dd/dd dd:dd:dd +0000";
    value.len() == PATTERN.len()
        && value.bytes().zip(PATTERN).all(|(b, &p)| match p {
            b'd' => b.is_ascii_digit(),
            _ => b == p,
        })
}

pub(crate) fn write(spectrum: &Spectrum1D, stamp: &Stamp) -> Result<Vec<u8>, Withheld> {
    let n = spectrum.y.len();
    if n < 2 {
        return Err(Withheld::TooFewPoints);
    }
    let (first, last) = (spectrum.first_x, spectrum.last_x);
    if !(first.is_finite() && last.is_finite() && first != last) || !spectrum.y.all_finite() {
        return Err(Withheld::NotFinite);
    }
    let delta = (last - first) / (n - 1) as f64;
    if !delta.is_finite() || delta == 0.0 {
        return Err(Withheld::NotFinite);
    }
    let date = spectrum
        .acquired_unix
        .map(|t| longdate(t).ok_or(Withheld::DateOutOfRange))
        .transpose()?;
    let (y_units, factor) = spectrum.ordinate.y_units();
    let first_y = jcamp::parse_number(&jcamp::point_text(&spectrum.y, 0))
        .ok_or(Withheld::NotFinite)?
        * factor;
    let mut w = Writer::new();
    w.label("TITLE", stamp.id.as_str());
    w.label("JCAMP-DX", "5.01");
    w.label("DATA TYPE", "INFRARED SPECTRUM");
    w.label("DATA CLASS", "XYDATA");
    w.label("ORIGIN", stamp.origin.as_str());
    w.label("OWNER", stamp.owner.as_str());
    if let Some(date) = &date {
        w.label("LONGDATE", date);
    }
    w.label("XUNITS", "1/CM");
    w.label("YUNITS", y_units);
    w.number("XFACTOR", 1.0);
    w.number("YFACTOR", factor);
    w.number("FIRSTX", first);
    w.number("LASTX", last);
    w.number("DELTAX", delta);
    w.number("FIRSTY", first_y);
    w.number("NPOINTS", n as f64);
    w.label("XYDATA", "(X++(Y..Y))");
    w.data(
        n,
        |i| {
            if i == n - 1 {
                last
            } else {
                first + i as f64 * delta
            }
        },
        |i| jcamp::point_text(&spectrum.y, i),
    );
    w.label("END", "");
    Ok(w.finish(stamp, &LABELS)?)
}

impl From<Unwritten> for Withheld {
    fn from(why: Unwritten) -> Self {
        match why {
            Unwritten::NotFinite => Self::NotFinite,
            Unwritten::SelfCheck(why) => Self::SelfCheck(why),
        }
    }
}

const LABELS: Labels = Labels {
    ordered: true,
    pages: jcamp::no_ntuples,
    list: &[
        required("TITLE", Allowed::Id),
        required("JCAMP-DX", Allowed::Const(&["5.01"])),
        required("DATA TYPE", Allowed::Const(&["INFRARED SPECTRUM"])),
        required("DATA CLASS", Allowed::Const(&["XYDATA"])),
        required("ORIGIN", Allowed::Origin),
        required("OWNER", Allowed::Owner),
        optional("LONGDATE", Allowed::Check(is_longdate)),
        required("XUNITS", Allowed::Const(&["1/CM"])),
        required(
            "YUNITS",
            Allowed::Const(&["ABSORBANCE", "TRANSMITTANCE", "REFLECTANCE"]),
        ),
        required("XFACTOR", Allowed::Number),
        required("YFACTOR", Allowed::Number),
        required("FIRSTX", Allowed::Number),
        required("LASTX", Allowed::Number),
        required("DELTAX", Allowed::Number),
        required("FIRSTY", Allowed::Number),
        required("NPOINTS", Allowed::Number),
        required("XYDATA", Allowed::Const(&["(X++(Y..Y))"])),
        required("END", Allowed::Empty),
    ],
};

#[cfg(test)]
pub(crate) fn self_check(bytes: &[u8], stamp: &Stamp) -> Result<(), Withheld> {
    jcamp::self_check(bytes, stamp, &LABELS).map_err(Withheld::SelfCheck)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::id::{ExportId, NameKind, NamePart};

    fn stamp() -> Stamp {
        Stamp::new(
            ExportId::release_name(NameKind::Product, 7, &[NamePart::Serial(2)]),
            "Sequency Labs",
            "Sequency Labs",
        )
        .unwrap()
    }

    fn spectrum(ordinate: Ordinate, y: Points) -> Spectrum1D {
        Spectrum1D {
            ordinate,
            first_x: 4000.0,
            last_x: 400.0,
            y,
            acquired_unix: Some(1_709_642_096),
        }
    }

    fn transmittance(n: usize) -> Spectrum1D {
        spectrum(
            Ordinate::TransmittancePercent,
            Points::F64((0..n).map(|i| 100.0 - (i as f64).sqrt()).collect()),
        )
    }

    #[test]
    fn writes_every_point_and_refuses_what_it_cannot_write() {
        let bytes = write(&transmittance(200), &stamp()).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(text.starts_with(&format!("##TITLE= {}\n", stamp().id.as_str())));
        assert!(text.contains("##YFACTOR= 0.01\n##FIRSTX= 4000\n##LASTX= 400\n"));
        assert!(text.contains("##LONGDATE= 2024/03/05 12:34:56 +0000\n"));
        assert!(text.ends_with("##END=\n"));
        assert_eq!(
            write(&transmittance(1), &stamp()),
            Err(Withheld::TooFewPoints)
        );
        let mut flat = transmittance(5);
        flat.last_x = flat.first_x;
        assert_eq!(write(&flat, &stamp()), Err(Withheld::NotFinite));
        let nan = spectrum(
            Ordinate::Absorbance,
            Points::F32(vec![1.0, 2.0, f32::NAN, 4.0]),
        );
        assert_eq!(write(&nan, &stamp()), Err(Withheld::NotFinite));
        let mut future = transmittance(5);
        future.acquired_unix = Some(i64::MAX);
        assert_eq!(write(&future, &stamp()), Err(Withheld::DateOutOfRange));
    }

    #[test]
    fn first_y_is_the_first_printed_value_scaled() {
        for (ordinate, y) in [
            (Ordinate::Absorbance, Points::F32(vec![1.0e-7, 0.5])),
            (
                Ordinate::TransmittancePercent,
                Points::F32(vec![98.7, 50.0]),
            ),
            (Ordinate::Absorbance, Points::F64(vec![1.0 / 3.0, 0.5])),
        ] {
            let text = String::from_utf8(write(&spectrum(ordinate, y), &stamp()).unwrap()).unwrap();
            let label = |name: &str| {
                text.lines()
                    .find_map(|l| l.strip_prefix(&format!("##{name}= ")))
                    .and_then(jcamp::parse_number)
                    .unwrap()
            };
            let data = text.split("##XYDATA= (X++(Y..Y))\n").nth(1).unwrap();
            let first = data
                .split([' ', '\n'])
                .nth(1)
                .and_then(jcamp::parse_number)
                .unwrap();
            assert_eq!(
                label("FIRSTY").to_bits(),
                (first * label("YFACTOR")).to_bits(),
                "{text}"
            );
        }
    }

    #[test]
    fn the_self_check_refuses_a_foreign_label_text_or_count() {
        let good = String::from_utf8(write(&transmittance(10), &stamp()).unwrap()).unwrap();
        for bad in [
            good.replacen("##OWNER= Sequency Labs", "##OWNER= Zhang Wei", 1),
            good.replacen("##XUNITS", "$$ NB-2401-A\n##XUNITS", 1),
            good.replacen("##XUNITS", "##SAMPLE DESCRIPTION= x\n##XUNITS", 1),
            good.replacen("##NPOINTS= 10", "##NPOINTS= 11", 1),
            good.replacen("##END=", "NB-2401-A\n##END=", 1),
            good.replacen("##END=\n", "##END=\n##END=\n", 1),
            good.replacen(stamp().id.as_str(), "prod_0", 1),
            good.replacen("##YFACTOR= 0.01", "##YFACTOR= 1e-2", 1),
            good.replacen("##LONGDATE= 2024/03/05", "##LONGDATE= Zhang Wei!!", 1),
            good.replacen("##TITLE", "##OWNER= Sequency Labs\n##TITLE", 1),
            good.replacen("##DELTAX", "##YFACTOR= 0.01\n##DELTAX", 1),
            good.replacen("##DATA CLASS= XYDATA\n", "", 1),
        ] {
            assert!(self_check(bad.as_bytes(), &stamp()).is_err(), "{bad}");
        }
        assert!(self_check(good.as_bytes(), &stamp()).is_ok());
    }

    #[test]
    fn longdate_writes_the_utc_date_and_refuses_one_it_cannot() {
        for (unix, date) in [
            (0, "1970/01/01 00:00:00 +0000"),
            (951_782_400, "2000/02/29 00:00:00 +0000"),
            (4_102_444_799, "2099/12/31 23:59:59 +0000"),
            (-2_209_075_200, "1899/12/31 00:00:00 +0000"),
        ] {
            assert_eq!(longdate(unix).as_deref(), Some(date));
            assert!(is_longdate(date));
        }
        assert_eq!(longdate(i64::MAX), None);
        assert_eq!(longdate(-62_000_000_000), None);
        assert!(!is_longdate("2024/03/05 12:34:56 +0800"));
        assert!(!is_longdate("2024-03-05 12:34:56 +0000"));
    }
}
