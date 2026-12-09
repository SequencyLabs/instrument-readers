use super::document::{CharValue, Chars, Values, Variable};
use super::vocabulary::{Term, UNAPPLIED_ATTRIBUTES, VARIABLE_ATTRIBUTES, entry};
use crate::error::Result;
use crate::netcdf::{NcType, WalkedAttr, invalid};

fn applied() -> impl Iterator<Item = &'static Term> {
    VARIABLE_ATTRIBUTES.iter().filter(|t| t.applies)
}

const LOOKALIKE_PREFIXES: &[&str] = &["valid_", "ordinate_", "abscissa_"];

fn scaling_lookalike(name: &[u8]) -> bool {
    let name = name.to_ascii_lowercase();
    applied().any(|t| t.name.as_bytes().eq_ignore_ascii_case(&name))
        || LOOKALIKE_PREFIXES
            .iter()
            .any(|p| name.starts_with(p.as_bytes()))
}

pub(super) fn check_value_attributes(
    name: &str,
    nc_type: NcType,
    attrs: &[WalkedAttr<'_>],
) -> Result<()> {
    let has = |n: &str| attrs.iter().any(|a| a.name == n.as_bytes());
    let refuse = |why: String| Err(invalid(format!("variable {name} {why}")));
    if nc_type != NcType::Char
        && let Some(lookalike) = attrs
            .iter()
            .find(|a| entry(VARIABLE_ATTRIBUTES, a.name).is_none() && scaling_lookalike(a.name))
    {
        return refuse(format!(
            "holds {:?}, which is not in the ANDI vocabulary but names a scaling or fill attribute in another case",
            String::from_utf8_lossy(lookalike.name)
        ));
    }
    if let Some((unapplied, _)) = UNAPPLIED_ATTRIBUTES.iter().find(|(n, _)| has(n)) {
        return refuse(format!(
            "holds {unapplied}, which changes its values and which this reader does not apply"
        ));
    }
    if has("_Unsigned") && !matches!(nc_type, NcType::Short | NcType::Int) {
        return refuse(format!(
            "holds _Unsigned, but its type {nc_type:?} has no unsigned reading"
        ));
    }
    if has("valid_range") && (has("valid_min") || has("valid_max")) {
        return refuse("holds valid_range beside valid_min or valid_max".to_owned());
    }
    Ok(())
}

pub(super) fn default_fill(nc_type: NcType) -> Option<f64> {
    match nc_type {
        NcType::Short => Some(-32767.0),
        NcType::Int => Some(-2_147_483_647.0),
        NcType::Float => Some(f64::from(f32::from_bits(0x7cf0_0000))),
        _ => None,
    }
}

const FLOAT_FILL_MAGNITUDE: f64 = 9.9e36;

fn read_unsigned(numbers: &mut [f64], span: f64) {
    for v in numbers {
        if *v < 0.0 {
            *v += span;
        }
    }
}

impl Variable {
    fn number(&self, name: &str) -> Option<f64> {
        self.attribute(name)?.to_f64()?.first().copied()
    }

    fn stored(&self, name: &str, unsigned: Option<f64>) -> Option<Vec<f64>> {
        let mut numbers = self.attribute(name)?.to_f64()?;
        if let Some(span) = unsigned {
            read_unsigned(&mut numbers, span);
        }
        Some(numbers)
    }

    #[must_use]
    pub fn values(&self) -> Option<Vec<Option<f64>>> {
        let written = self.data.to_f64()?;
        let mut stored = written.clone();
        let marked = matches!(
            self.attribute("_Unsigned"),
            Some(Values::Chars(Chars {
                value: CharValue::Constant(e),
                ..
            })) if e.as_str() == "true"
        );
        let unsigned = match self.nc_type {
            NcType::Short => Some(65_536.0),
            NcType::Int => Some(4_294_967_296.0),
            _ => None,
        }
        .filter(|_| marked);
        if let Some(span) = unsigned {
            read_unsigned(&mut stored, span);
        }
        let first = |name: &str| self.stored(name, unsigned)?.first().copied();
        let fill = first("_FillValue");
        let missing = self.stored("missing_value", unsigned).unwrap_or_default();
        let (low, high) = match self.stored("valid_range", unsigned) {
            Some(range) => (range.first().copied(), range.get(1).copied()),
            None => (first("valid_min"), first("valid_max")),
        };
        let float = self.nc_type == NcType::Float;
        let default = default_fill(self.nc_type);
        let scale = self.number("scale_factor");
        let offset = self.number("add_offset");
        Some(
            stored
                .into_iter()
                .zip(written)
                .map(|(v, w)| {
                    let unfilled = fill.is_none_or(|f| v != f)
                        && if float {
                            v.abs() < FLOAT_FILL_MAGNITUDE
                        } else {
                            fill.is_some() || default.is_none_or(|d| w != d)
                        };
                    let held = v.is_finite()
                        && unfilled
                        && !missing.contains(&v)
                        && low.is_none_or(|l| v >= l)
                        && high.is_none_or(|h| v <= h);
                    let scaled = scale.map_or(v, |s| v * s);
                    held.then_some(offset.map_or(scaled, |o| scaled + o))
                })
                .collect(),
        )
    }
}
