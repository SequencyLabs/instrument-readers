//! A numeric variable's values: the checks that refuse a variable whose attributes `Variable::values` could not apply
//! as written, and `Variable::values` itself. The attributes it applies are the entries of `VARIABLE_ATTRIBUTES`
//! marked `applies`, each with its type and count of values.

use super::document::{CharValue, Chars, Values, Variable};
use super::vocabulary::{Term, UNAPPLIED_ATTRIBUTES, VARIABLE_ATTRIBUTES, entry};
use crate::error::Result;
use crate::netcdf::{NcType, WalkedAttr, invalid};

/// The attributes `Variable::values` applies.
fn applied() -> impl Iterator<Item = &'static Term> {
    VARIABLE_ATTRIBUTES.iter().filter(|t| t.applies)
}

/// Prefixes of attribute names that scale or bound a variable's values in some convention: the netCDF conventions'
/// `valid_` attributes, and the AIA draft template's `ordinate_` and `abscissa_` scaling.
const LOOKALIKE_PREFIXES: &[&str] = &["valid_", "ordinate_", "abscissa_"];

/// Whether `name`, in any case, names an attribute that changes a variable's values: one `applied` gives, or any name
/// that starts with one of `LOOKALIKE_PREFIXES`. A netCDF library matches names exactly, so a reader that drops
/// `Scale_Factor` as unlisted would read the values unscaled, while the software that wrote it may have meant it to
/// apply.
fn scaling_lookalike(name: &[u8]) -> bool {
    let name = name.to_ascii_lowercase();
    applied().any(|t| t.name.as_bytes().eq_ignore_ascii_case(&name))
        || LOOKALIKE_PREFIXES
            .iter()
            .any(|p| name.starts_with(p.as_bytes()))
}

/// Refuses attributes on variable `name` of `nc_type` that `Variable::values` could not apply as written: an attribute outside the
/// vocabulary that
/// `scaling_lookalike` matches on a numeric variable, one that `UNAPPLIED_ATTRIBUTES` lists, `_Unsigned` on a type
/// with no unsigned reading, or a `valid_range` beside `valid_min` or `valid_max`, which the conventions forbid. Each
/// attribute's type and count of values are checked where it is read, against its entry.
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

/// The netCDF default fill value of a variable of `nc_type`, which marks an element never written. An ANDI variable
/// is a short, an int or a float, so no other type has one here.
pub(super) fn default_fill(nc_type: NcType) -> Option<f64> {
    match nc_type {
        NcType::Short => Some(-32767.0),
        NcType::Int => Some(-2_147_483_647.0),
        NcType::Float => Some(f64::from(f32::from_bits(0x7cf0_0000))),
        _ => None,
    }
}

/// The magnitude from which a float with no `_FillValue` holds no value: just under the netCDF default
/// fill, 9.969 × 10^36.
const FLOAT_FILL_MAGNITUDE: f64 = 9.9e36;

/// Reads each negative stored number as unsigned, by adding `span`, the count of values its type holds.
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

    /// The numbers of attribute `name` as stored numbers: read as unsigned, as the variable's are, when the variable
    /// is unsigned. Its entry gives it the variable's type.
    fn stored(&self, name: &str, unsigned: Option<f64>) -> Option<Vec<f64>> {
        let mut numbers = self.attribute(name)?.to_f64()?;
        if let Some(span) = unsigned {
            read_unsigned(&mut numbers, span);
        }
        Some(numbers)
    }

    /// Each element's value, or None for an element that holds no value, read as the netCDF conventions give, in this
    /// order:
    ///
    /// 1. `_Unsigned = "true"` reads a short or int as unsigned, and its fill, missing and valid values of the
    ///    same type with it.
    /// 2. An element that is not finite, equals `_FillValue` (or, with none, a short's or int's default fill as
    ///    written), is a float of the default fill's magnitude or more, equals a `missing_value`, or lies outside `valid_range` or `valid_min` and `valid_max`
    ///    holds no value. These attributes are in the stored numbers.
    /// 3. Every other element is multiplied by `scale_factor`, then `add_offset` is added, each only when the
    ///    variable has it, so with neither an element is its stored value, `-0.0` too.
    ///
    /// None for a `CHAR` variable.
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
