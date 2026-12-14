use super::document::{Name, Variable};
use super::vocabulary::{Term, UNAPPLIED_ATTRIBUTES, VARIABLE_ATTRIBUTES, entry};
use super::{Kind, bad, malformed};
use crate::error::Result;
use crate::netcdf::{FILL_FLOAT, FILL_LIMIT};
use crate::netcdf::{NcType, WalkedAttr};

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
    variable: Name,
    nc_type: NcType,
    attrs: &[WalkedAttr<'_>],
) -> Result<()> {
    let has = |n: &str| attrs.iter().any(|a| a.name == n.as_bytes());
    if nc_type != NcType::Char
        && let Some(lookalike) = attrs
            .iter()
            .find(|a| entry(VARIABLE_ATTRIBUTES, a.name).is_none() && scaling_lookalike(a.name))
    {
        let lookalike = String::from_utf8_lossy(lookalike.name).into_owned();
        return Err(malformed(format!(
            "variable {variable} holds {lookalike:?}, which is not in the ANDI vocabulary but names a scaling or fill attribute in another case"
        )));
    }
    if let Some(attribute) = UNAPPLIED_ATTRIBUTES.iter().find(|n| has(n)) {
        return Err(bad(Kind::unsupported(format!(
            "{attribute} on variable {variable}, which changes its values and this reader does not apply"
        ))));
    }
    if has("valid_range") && (has("valid_min") || has("valid_max")) {
        return Err(malformed(format!(
            "variable {variable} holds valid_range beside valid_min or valid_max"
        )));
    }
    Ok(())
}

pub(super) fn default_fill(nc_type: NcType) -> Option<f64> {
    match nc_type {
        NcType::Short => Some(-32767.0),
        NcType::Int => Some(-2_147_483_647.0),
        NcType::Float => Some(f64::from(FILL_FLOAT)),
        _ => None,
    }
}

impl Variable {
    fn number(&self, name: &str) -> Option<f64> {
        self.attribute(name)?.to_f64()?.first().copied()
    }

    fn stored(&self, name: &str) -> Option<Vec<f64>> {
        self.attribute(name)?.to_f64()
    }

    #[must_use]
    pub(crate) fn values(&self) -> Option<Vec<Option<f64>>> {
        let stored = self.data.to_f64()?;
        let first = |name: &str| self.stored(name)?.first().copied();
        let fill = first("_FillValue");
        let missing = self.stored("missing_value").unwrap_or_default();
        let (low, high) = match self.stored("valid_range") {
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
                .map(|v| {
                    let unfilled = fill.is_none_or(|f| v != f)
                        && if float {
                            v.abs() < FILL_LIMIT
                        } else {
                            fill.is_some() || default.is_none_or(|d| v != d)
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
