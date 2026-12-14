use std::collections::BTreeMap;

use super::{bad, malformed, truncated};
use crate::binary::decode_text_auto;
use crate::error::{Kind, Result};
use crate::xml::{elements, parse_xml, trimmed_text};

const MSMASSCAL_ROWS_AT: usize = 0x4C;
const MSMASSCAL_ROW_LEN: usize = 84;
const MAX_POLYNOMIAL_VALUES: usize = 8;
const MAX_POLYNOMIAL_TERMS: usize = 6;

pub(super) type Coefficients = [f64; 10];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Calibration {
    pub(super) coefficients: Coefficients,
    pub(super) use_flags: Option<u64>,
}

#[derive(Debug, Default)]
struct DefaultMassCal {
    rows: BTreeMap<i64, Coefficients>,
    use_flags: BTreeMap<i64, u64>,
}

pub(super) fn load_calibration(
    masscal_bin: Option<&[u8]>,
    default_masscal_xml: Option<&[u8]>,
    calibration_ids: &[Option<i64>],
) -> Result<Vec<Calibration>> {
    let defaults = default_masscal_xml
        .map(parse_default_masscal)
        .transpose()
        .map_err(|e| e.in_file("DefaultMassCal.xml"))?
        .unwrap_or_default();
    let rows = match masscal_bin {
        Some(bin) => (0..calibration_ids.len())
            .map(|i| masscal_row(bin, i))
            .collect::<Result<Vec<_>>>()?,
        None => {
            let Some((_, &fallback)) = defaults.rows.iter().next() else {
                return Err(bad(Kind::missing("MSMassCal.bin or DefaultMassCal.xml")));
            };
            calibration_ids
                .iter()
                .map(|cid| match cid {
                    None => Ok(fallback),
                    Some(id) => defaults.rows.get(id).copied().ok_or_else(|| {
                        bad(Kind::missing(format!("CalibrationID {id}")))
                            .in_file("DefaultMassCal.xml")
                    }),
                })
                .collect::<Result<_>>()?
        }
    };
    Ok(rows
        .into_iter()
        .zip(calibration_ids)
        .map(|(coefficients, cid)| Calibration {
            coefficients,
            use_flags: cid.and_then(|cid| defaults.use_flags.get(&cid).copied()),
        })
        .collect())
}

fn masscal_row(bin: &[u8], index: usize) -> Result<Coefficients> {
    let at = index
        .saturating_mul(MSMASSCAL_ROW_LEN)
        .saturating_add(MSMASSCAL_ROWS_AT);
    let row = bin
        .get(at..)
        .and_then(<[u8]>::first_chunk::<80>)
        .ok_or_else(|| truncated(80, bin.len(), at).in_file("MSMassCal.bin"))?;
    let values = row.as_chunks::<8>().0;
    Ok(std::array::from_fn(|j| f64::from_le_bytes(values[j])))
}

fn parse_default_masscal(xml: &[u8]) -> Result<DefaultMassCal> {
    let mut out = DefaultMassCal::default();
    let text = decode_text_auto(xml);
    let doc = parse_xml(&text, crate::VendorFormat::AgilentMassHunter)?;
    for cal in elements(doc.root(), "DefaultCalibration") {
        let raw_id = cal.attribute("DefaultCalibrationID").unwrap_or_default();
        let cid = raw_id
            .trim()
            .parse::<i64>()
            .map_err(|_| malformed(format!("calibration ID {raw_id:?} is not an integer")))?;
        let mut traditional = Vec::new();
        let mut polynomial = Vec::new();
        for step in elements(cal, "Step") {
            let formula = elements(step, "CalibrationFormula")
                .next()
                .and_then(trimmed_text);
            match formula.as_deref() {
                Some("Traditional") => traditional = step_values(step)?,
                Some("Polynomial") => {
                    polynomial = step_values(step)?;
                    let use_flags = match elements(step, "ValueUseFlags").next() {
                        None => 0,
                        Some(node) => {
                            let txt = trimmed_text(node).unwrap_or_default();
                            txt.parse::<u64>().map_err(|_| {
                                malformed(format!("ValueUseFlags {txt:?} is not an integer"))
                            })?
                        }
                    };
                    out.use_flags.insert(cid, use_flags);
                }
                other => {
                    let formula = other.unwrap_or("(none)");
                    return Err(bad(Kind::unsupported(format!(
                        "calibration formula {formula:?}"
                    ))));
                }
            }
        }
        let [coeff, base] = traditional[..] else {
            return Err(malformed(format!(
                "calibration {cid} has {} Traditional values, expected 2",
                traditional.len()
            )));
        };
        if polynomial.len() > MAX_POLYNOMIAL_VALUES {
            return Err(malformed(format!(
                "calibration {cid} has {} Polynomial values, at most {MAX_POLYNOMIAL_VALUES} fit",
                polynomial.len()
            )));
        }
        let mut row = [0.0f64; 10];
        row[0] = coeff;
        row[1] = base;
        row[2..2 + polynomial.len()].copy_from_slice(&polynomial);
        out.rows.insert(cid, row);
    }
    Ok(out)
}

fn step_values(step: roxmltree::Node<'_, '_>) -> Result<Vec<f64>> {
    elements(step, "Value")
        .map(|v| {
            let txt = trimmed_text(v).unwrap_or_default();
            txt.parse::<f64>()
                .map_err(|_| malformed(format!("value {txt:?} is not a number")))
        })
        .collect()
}

pub(super) struct TofCalibrator {
    coeff: f64,
    base: f64,
    lo: f64,
    hi: f64,
    poly: [f64; 64],
    max_order: Option<usize>,
}

impl TofCalibrator {
    pub(super) fn new(calib: &Coefficients, use_flags: Option<u64>) -> Result<Self> {
        if calib.iter().any(|v| !v.is_finite()) {
            return Err(malformed("non-finite mass calibration value"));
        }
        let mut poly = [0.0f64; 64];
        let mut max_order = None;
        if let Some(flags) = use_flags.filter(|&f| f != 0) {
            let mut n_terms = 0usize;
            for (bit, slot) in poly.iter_mut().enumerate() {
                if (flags >> bit) & 1 != 0 && n_terms < MAX_POLYNOMIAL_TERMS {
                    *slot = calib[4 + n_terms];
                    max_order = Some(bit);
                    n_terms += 1;
                }
            }
        }
        let (lo, hi) = if calib[2] <= calib[3] {
            (calib[2], calib[3])
        } else {
            (calib[3], calib[2])
        };
        Ok(Self {
            coeff: calib[0],
            base: calib[1],
            lo,
            hi,
            poly,
            max_order,
        })
    }

    pub(super) fn calibrate(&self, tof: f64) -> f64 {
        let traditional = (self.coeff * (tof - self.base)).powi(2);
        let Some(top) = self.max_order else {
            return traditional;
        };
        let clamped = tof.clamp(self.lo, self.hi);
        let correction = self.poly[..=top]
            .iter()
            .rev()
            .fold(0.0f64, |acc, &c| acc * clamped + c);
        traditional - correction
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal<T: std::fmt::Debug>(result: Result<T>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn default_mass_calibration_refuses_values_it_cannot_read() {
        let cal = |id: &str, traditional: &str, polynomial: &str| {
            format!(
                "<DefaultMassCalibration><DefaultCalibration DefaultCalibrationID=\"{id}\">\
                 <Step><CalibrationFormula>Traditional</CalibrationFormula>{traditional}</Step>\
                 <Step><CalibrationFormula>Polynomial</CalibrationFormula>{polynomial}</Step>\
                 </DefaultCalibration></DefaultMassCalibration>"
            )
            .into_bytes()
        };
        let values = |vs: &[&str]| {
            vs.iter()
                .map(|v| format!("<Value>{v}</Value>"))
                .collect::<String>()
        };
        let parsed = parse_default_masscal(&cal(
            "1",
            &values(&["0.001", "0"]),
            &(values(&["1", "2"]) + "<ValueUseFlags>3</ValueUseFlags>"),
        ))
        .unwrap();
        assert_eq!(parsed.rows[&1][..4], [0.001, 0.0, 1.0, 2.0]);
        assert_eq!(parsed.use_flags[&1], 3);

        let two = values(&["0.001", "0"]);
        assert!(refusal(parse_default_masscal(&cal("x", &two, ""))).contains("calibration ID"));
        assert!(
            refusal(parse_default_masscal(&cal(
                "1",
                &values(&["0.001", "y"]),
                ""
            )))
            .contains("not a number")
        );
        assert!(
            refusal(parse_default_masscal(&cal(
                "1",
                &values(&["0.001", "0", "1"]),
                ""
            )))
            .contains("expected 2")
        );
        assert!(
            refusal(parse_default_masscal(&cal("1", &values(&["0.001"]), "")))
                .contains("Traditional")
        );
        assert!(
            refusal(parse_default_masscal(&cal("1", &two, &values(&["1"; 9]))))
                .contains("Polynomial")
        );
        assert!(
            refusal(parse_default_masscal(&cal(
                "1",
                &two,
                "<ValueUseFlags>-1</ValueUseFlags>"
            )))
            .contains("ValueUseFlags")
        );
        assert!(parse_default_masscal(b"<cut").is_err());
        let other_formula = String::from_utf8(cal("1", &two, ""))
            .unwrap()
            .replace(">Polynomial<", ">Quadratic<");
        assert!(refusal(parse_default_masscal(other_formula.as_bytes())).contains("formula"));

        let known = cal("1", &two, "");
        let loaded = load_calibration(None, Some(&known), &[Some(1), None]).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].use_flags, Some(0));
        assert_eq!(loaded[1].use_flags, None);
        assert!(
            refusal(load_calibration(None, Some(&known), &[Some(2)])).contains("CalibrationID 2")
        );
    }
}
