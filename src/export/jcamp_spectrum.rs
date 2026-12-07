//! JCAMP-DX 5.01 writer for an infrared or ultraviolet spectrum, written as `XYDATA` from a neutral [`Spectrum1D`].
//!
//! The writer is clean by construction, as [`crate::export::jcamp_nmr`] is. Every label value it writes is a finite
//! number from the spectrum or a count of its points, the acquisition time as a date, a constant of this module, or
//! the [`ExportId`] as `##TITLE`. It writes no `$$` comment and no sample name, path or instrument name.
//!
//! Every point is written as stored, with `##YFACTOR` scaling it to the label's unit: 1, or 0.01 for a spectrum
//! stored in percent, whose `##YUNITS` is a fraction. A point stored as `f32` prints in its shortest round-trip form as
//! an `f32`, and one stored as `f64` in its form as an `f64`, each as a positional decimal ([`jcamp`]), so parsing the
//! text as the stored type gives back the stored bits.
//!
//! `##FIRSTY` is the first data value as printed, parsed and scaled by `##YFACTOR`, as a reader computes it: for an
//! `f32` point, its shortest decimal, not the longer decimal of the same value widened to `f64`.
//!
//! The acquisition time, when the spectrum has one, is `##LONGDATE`, the JCAMP-DX 5 label for a date and time, in
//! UTC: `YYYY/MM/DD HH:MM:SS +0000`.
//!
//! [`self_check`] parses the file again before it is returned, with the check every JCAMP-DX writer shares. It accepts
//! only this module's labels, in this module's order, each with a value of the kind its label allows, and data lines
//! of numbers alone whose count matches `##NPOINTS`.

use crate::document::Points;
use crate::export::id::ExportId;
use crate::export::jcamp::{self, Allowed, Labels, ORIGIN, OWNER, Writer, optional, required};

/// File name of the spectrum this module writes.
pub const FILE_NAME: &str = "spectrum.jdx";

/// What the spectrum measures, which sets its x axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Technique {
    /// Infrared: x in wavenumbers, cm⁻¹.
    Infrared,
    /// Ultraviolet and visible: x in nanometers.
    UvVis,
}

/// What each y value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ordinate {
    Absorbance,
    /// Transmittance, stored in percent.
    TransmittancePercent,
    /// Reflectance, stored in percent.
    ReflectancePercent,
    /// A signal the format gives no unit for.
    Arbitrary,
}

/// An evenly spaced 1D spectrum: its points as stored, from `first_x` to `last_x`, and when it was acquired.
///
/// `PartialEq` compares bits, as [`Points`] does, `first_x` and `last_x` included.
#[derive(Debug, Clone)]
pub struct Spectrum1D {
    pub technique: Technique,
    pub ordinate: Ordinate,
    /// The x value of the first point, in the technique's unit.
    pub first_x: f64,
    /// The x value of the last point.
    pub last_x: f64,
    /// Every point as stored.
    pub y: Points,
    /// When the spectrum was acquired, in seconds since 1970-01-01T00:00:00Z, when the vendor file records it.
    pub acquired_unix: Option<i64>,
}

impl PartialEq for Spectrum1D {
    fn eq(&self, other: &Self) -> bool {
        self.technique == other.technique
            && self.ordinate == other.ordinate
            && self.first_x.to_bits() == other.first_x.to_bits()
            && self.last_x.to_bits() == other.last_x.to_bits()
            && self.y == other.y
            && self.acquired_unix == other.acquired_unix
    }
}

/// Why a spectrum is withheld. Each reason is this module's own text and names no lab value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Withheld {
    /// The spectrum has fewer than two points, so it has no x spacing.
    #[error("the spectrum has fewer than two points")]
    TooFewPoints,
    /// A point or an axis value is not finite, or the axis has no extent.
    #[error("a point or an axis value is not finite, or the axis has no extent")]
    NotFinite,
    /// The acquisition time falls outside the years 1000 to 9999, which `##LONGDATE` cannot write.
    #[error("the acquisition time falls outside the years 1000 to 9999")]
    DateOutOfRange,
    /// The written file failed the self-check.
    #[error("the written file failed the self-check: {0}")]
    SelfCheck(&'static str),
}

impl Technique {
    const fn data_type(self) -> &'static str {
        match self {
            Self::Infrared => "INFRARED SPECTRUM",
            Self::UvVis => "UV/VIS SPECTRUM",
        }
    }

    const fn x_units(self) -> &'static str {
        match self {
            Self::Infrared => "1/CM",
            Self::UvVis => "NANOMETERS",
        }
    }
}

impl Ordinate {
    /// `##YUNITS` and the factor that scales a stored value to it.
    const fn y_units(self) -> (&'static str, f64) {
        match self {
            Self::Absorbance => ("ABSORBANCE", 1.0),
            Self::TransmittancePercent => ("TRANSMITTANCE", 0.01),
            Self::ReflectancePercent => ("REFLECTANCE", 0.01),
            Self::Arbitrary => ("ARBITRARY UNITS", 1.0),
        }
    }
}

/// `unix` as `YYYY/MM/DD HH:MM:SS +0000`, or `None` outside the years 1000 to 9999. The date is the proleptic
/// Gregorian calendar's, by Howard Hinnant's `civil_from_days`.
#[must_use]
pub fn longdate(unix: i64) -> Option<String> {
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

/// Whether `value` is a date as [`longdate`] writes it: `YYYY/MM/DD HH:MM:SS +0000`, digits where the pattern has
/// letters.
fn is_longdate(value: &str) -> bool {
    const PATTERN: &[u8] = b"dddd/dd/dd dd:dd:dd +0000";
    value.len() == PATTERN.len()
        && value.bytes().zip(PATTERN).all(|(b, &p)| match p {
            b'd' => b.is_ascii_digit(),
            _ => b == p,
        })
}

/// Writes the spectrum as JCAMP-DX `XYDATA` titled `id`, and checks it.
pub fn write(spectrum: &Spectrum1D, id: &ExportId) -> Result<Vec<u8>, Withheld> {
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
    w.label("TITLE", id.as_str());
    w.label("JCAMP-DX", "5.01");
    w.label("DATA TYPE", spectrum.technique.data_type());
    w.label("DATA CLASS", "XYDATA");
    w.label("ORIGIN", ORIGIN);
    w.label("OWNER", OWNER);
    if let Some(date) = &date {
        w.label("LONGDATE", date);
    }
    w.label("XUNITS", spectrum.technique.x_units());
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
    let bytes = w.finish().ok_or(Withheld::NotFinite)?;
    self_check(&bytes, id)?;
    Ok(bytes)
}

/// Every label this module writes, in order, and what its value may be.
const LABELS: Labels = Labels {
    ordered: true,
    pages: jcamp::no_ntuples,
    list: &[
        required("TITLE", Allowed::Id),
        required("JCAMP-DX", Allowed::Const(&["5.01"])),
        required(
            "DATA TYPE",
            Allowed::Const(&["INFRARED SPECTRUM", "UV/VIS SPECTRUM"]),
        ),
        required("DATA CLASS", Allowed::Const(&["XYDATA"])),
        required("ORIGIN", Allowed::Const(&[ORIGIN])),
        required("OWNER", Allowed::Const(&[OWNER])),
        optional("LONGDATE", Allowed::Check(is_longdate)),
        required("XUNITS", Allowed::Const(&["1/CM", "NANOMETERS"])),
        required(
            "YUNITS",
            Allowed::Const(&[
                "ABSORBANCE",
                "TRANSMITTANCE",
                "REFLECTANCE",
                "ARBITRARY UNITS",
            ]),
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

/// Parses a written file again with the check every JCAMP-DX writer shares ([`jcamp`]), against this module's
/// labels: each at most once, in this module's order, every one but `##LONGDATE` present.
pub fn self_check(bytes: &[u8], id: &ExportId) -> Result<(), Withheld> {
    jcamp::self_check(bytes, id, &LABELS).map_err(Withheld::SelfCheck)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::id::{NameKind, NamePart};

    fn id() -> ExportId {
        ExportId::release_name(NameKind::Product, 7, &[NamePart::Serial(2)])
    }

    fn spectrum(n: usize) -> Spectrum1D {
        Spectrum1D {
            technique: Technique::Infrared,
            ordinate: Ordinate::TransmittancePercent,
            first_x: 4000.0,
            last_x: 400.0,
            y: Points::F64((0..n).map(|i| 100.0 - (i as f64).sqrt()).collect()),
            acquired_unix: Some(1_709_642_096),
        }
    }

    #[test]
    fn writes_every_point_and_refuses_what_it_cannot_write() {
        let bytes = write(&spectrum(200), &id()).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(text.starts_with(&format!("##TITLE= {}\n", id().as_str())));
        assert!(text.contains("##YFACTOR= 0.01\n##FIRSTX= 4000\n##LASTX= 400\n"));
        assert!(text.contains("##LONGDATE= 2024/03/05 12:34:56 +0000\n"));
        assert!(text.ends_with("##END=\n"));
        assert_eq!(write(&spectrum(1), &id()), Err(Withheld::TooFewPoints));
        let mut flat = spectrum(5);
        flat.last_x = flat.first_x;
        assert_eq!(write(&flat, &id()), Err(Withheld::NotFinite));
        let mut nan = spectrum(5);
        nan.y = Points::F32(vec![1.0, 2.0, f32::NAN, 4.0]);
        assert_eq!(write(&nan, &id()), Err(Withheld::NotFinite));
    }

    #[test]
    fn the_self_check_refuses_a_foreign_label_text_or_count() {
        let good = String::from_utf8(write(&spectrum(10), &id()).unwrap()).unwrap();
        for bad in [
            good.replacen("##OWNER= Sequency Labs", "##OWNER= Zhang Wei", 1),
            good.replacen("##XUNITS", "$$ NB-2401-A\n##XUNITS", 1),
            good.replacen("##XUNITS", "##SAMPLE DESCRIPTION= x\n##XUNITS", 1),
            good.replacen("##NPOINTS= 10", "##NPOINTS= 11", 1),
            good.replacen("##END=", "NB-2401-A\n##END=", 1),
            good.replacen("##END=\n", "##END=\n##END=\n", 1),
            good.replacen(id().as_str(), "prod_0", 1),
            good.replacen("##YFACTOR= 0.01", "##YFACTOR= 1e-2", 1),
            good.replacen("##LONGDATE= 2024/03/05", "##LONGDATE= Zhang Wei!!", 1),
            good.replacen("##LONGDATE= 2024/03/05 12:34:56 +0000\n", "", 1)
                .replacen(
                    "##XUNITS",
                    "##LONGDATE= 2024/03/05 12:34:56 +0000\n##XUNITS",
                    1,
                )
                .replacen("##ORIGIN", "##XUNITS= 1/CM\n##ORIGIN", 1),
            good.replacen("##TITLE", "##OWNER= Sequency Labs\n##TITLE", 1),
            good.replacen("##DELTAX", "##YFACTOR= 0.01\n##DELTAX", 1),
            good.replacen("##DATA CLASS= XYDATA\n", "", 1),
        ] {
            assert!(self_check(bad.as_bytes(), &id()).is_err(), "{bad}");
        }
        assert!(self_check(good.as_bytes(), &id()).is_ok());
    }
}

#[cfg(test)]
mod first_y_tests {
    use super::*;
    use crate::export::id::{NameKind, NamePart};

    /// `##FIRSTY` equals the first data value as printed, times `##YFACTOR`, for an `f32` and an `f64` first point, in
    /// absorbance and in percent.
    #[test]
    fn first_y_is_the_first_printed_value_scaled() {
        let id = ExportId::release_name(NameKind::Product, 7, &[NamePart::Serial(1)]);
        for (ordinate, y) in [
            (Ordinate::Absorbance, Points::F32(vec![1.0e-7, 0.5])),
            (
                Ordinate::TransmittancePercent,
                Points::F32(vec![98.7, 50.0]),
            ),
            (Ordinate::Absorbance, Points::F64(vec![1.0 / 3.0, 0.5])),
        ] {
            let spectrum = Spectrum1D {
                technique: Technique::Infrared,
                ordinate,
                first_x: 4000.0,
                last_x: 400.0,
                y,
                acquired_unix: None,
            };
            let text = String::from_utf8(write(&spectrum, &id).unwrap()).unwrap();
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
}

#[cfg(test)]
mod date_tests {
    use super::*;

    #[test]
    fn longdate_writes_the_utc_date_and_refuses_one_it_cannot() {
        assert_eq!(longdate(0).as_deref(), Some("1970/01/01 00:00:00 +0000"));
        assert_eq!(
            longdate(951_782_400).as_deref(),
            Some("2000/02/29 00:00:00 +0000")
        );
        assert_eq!(
            longdate(4_102_444_799).as_deref(),
            Some("2099/12/31 23:59:59 +0000")
        );
        assert_eq!(
            longdate(-2_209_075_200).as_deref(),
            Some("1899/12/31 00:00:00 +0000")
        );
        assert_eq!(longdate(i64::MAX), None);
        assert_eq!(longdate(-62_000_000_000), None);
        assert!(is_longdate("2024/03/05 12:34:56 +0000"));
        assert!(!is_longdate("2024/03/05 12:34:56 +0800"));
        assert!(!is_longdate("2024-03-05 12:34:56 +0000"));
    }
}

crate::document::file_free::enum_file_free!(Ordinate {
    Absorbance,
    TransmittancePercent,
    ReflectancePercent,
    Arbitrary
});
