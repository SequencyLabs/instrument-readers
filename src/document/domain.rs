//! The allowed values of a scalar number, and a scalar that refuses any other.

use std::marker::PhantomData;

use super::Unit;

/// A scalar's value: an integer or a decimal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Int(i64),
    Decimal(f64),
}

/// A textual or encoded form a number takes, with the values it may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grammar {
    /// A count of `ticks_per_second` ticks since an epoch at `epoch_unix` Unix seconds, naming an instant from
    /// `earliest_unix` to `latest_unix` Unix seconds, inclusive. For example, OMNIC stores seconds since
    /// 1899-12-31T00:00:00Z, and Windows `FILETIME` stores 100-nanosecond ticks since 1601-01-01T00:00:00Z.
    Timestamp {
        epoch_unix: i64,
        ticks_per_second: i64,
        earliest_unix: i64,
        latest_unix: i64,
    },
}

/// The values a scalar number may hold. A value outside its domain fails the read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Domain {
    /// An integer from `min` to `max`, inclusive.
    Int { min: i64, max: i64 },
    /// A finite decimal from `min` to `max`, inclusive.
    Decimal { min: f64, max: f64 },
    /// An integer in a named grammar.
    Grammar(Grammar),
}

impl Domain {
    /// Whether `value` is in the domain. An integer domain takes only integers, and a decimal domain only decimals.
    #[must_use]
    pub fn contains(self, value: Value) -> bool {
        match (self, value) {
            (Self::Int { min, max }, Value::Int(v)) => (min..=max).contains(&v),
            (Self::Decimal { min, max }, Value::Decimal(v)) => {
                v.is_finite() && (min..=max).contains(&v)
            }
            (
                Self::Grammar(Grammar::Timestamp {
                    epoch_unix,
                    ticks_per_second,
                    earliest_unix,
                    latest_unix,
                }),
                Value::Int(ticks),
            ) => {
                ticks_per_second > 0
                    && (epoch_unix.checked_add(ticks.div_euclid(ticks_per_second)))
                        .is_some_and(|unix| (earliest_unix..=latest_unix).contains(&unix))
            }
            _ => false,
        }
    }
}

/// A named scalar quantity of a format: its domain and its unit. A format declares one zero-sized type per scalar
/// field it keeps by name and implements this for it. A reader that checks many words against a table of rules, as
/// the OMNIC header reader does, can keep a [`Domain`] per rule and call [`Domain::contains`] instead.
pub trait Quantity {
    /// The field's name, such as `"OMNIC acquisition time"`. A refusal names the field, never the value.
    const NAME: &'static str;
    const DOMAIN: Domain;
    /// The unit, or `None` for a count, a code or a timestamp.
    const UNIT: Option<Unit>;
}

/// Why a value was refused: the quantity it was read for. It never holds the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{quantity} is outside its domain")]
pub struct OutOfDomain {
    pub quantity: &'static str,
}

/// A scalar number of quantity `Q`, which can only hold a value in `Q::DOMAIN`.
pub struct Scalar<Q> {
    value: Value,
    quantity: PhantomData<fn() -> Q>,
}

impl<Q> super::file_free::sealed::Sealed for Scalar<Q> {}
impl<Q> super::FileFree for Scalar<Q> {}
const _: () = {
    #[allow(dead_code)]
    fn every_field<Q>(v: &Scalar<Q>) {
        let Scalar { value, quantity } = v;
        super::file_free::check(value);
        super::file_free::check(quantity);
    }
};

impl<Q: Quantity> Scalar<Q> {
    /// The scalar holding `value`, or why it is refused.
    pub fn new(value: Value) -> Result<Self, OutOfDomain> {
        if Q::DOMAIN.contains(value) {
            Ok(Self {
                value,
                quantity: PhantomData,
            })
        } else {
            Err(OutOfDomain { quantity: Q::NAME })
        }
    }

    /// The scalar holding the integer `value`, or why it is refused.
    pub fn int(value: i64) -> Result<Self, OutOfDomain> {
        Self::new(Value::Int(value))
    }

    /// The scalar holding the decimal `value`, or why it is refused.
    pub fn decimal(value: f64) -> Result<Self, OutOfDomain> {
        Self::new(Value::Decimal(value))
    }

    #[must_use]
    pub const fn value(&self) -> Value {
        self.value
    }

    /// The instant a timestamp names, in seconds since 1970-01-01T00:00:00Z, rounded down; `None` when `Q`'s domain is
    /// not a [`Grammar::Timestamp`].
    #[must_use]
    pub fn as_unix(&self) -> Option<i64> {
        match (Q::DOMAIN, self.value) {
            (
                Domain::Grammar(Grammar::Timestamp {
                    epoch_unix,
                    ticks_per_second,
                    ..
                }),
                Value::Int(ticks),
            ) => epoch_unix.checked_add(ticks.div_euclid(ticks_per_second)),
            _ => None,
        }
    }

    /// The value as an `f64`: exact for a decimal, and for an integer up to 2^53 in magnitude.
    #[must_use]
    pub fn as_f64(&self) -> f64 {
        match self.value {
            Value::Int(v) => v as f64,
            Value::Decimal(v) => v,
        }
    }
}

impl<Q> Clone for Scalar<Q> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Q> Copy for Scalar<Q> {}

/// Compares bits: a decimal `-0.0` differs from `0.0`.
impl<Q> PartialEq for Scalar<Q> {
    fn eq(&self, other: &Self) -> bool {
        match (self.value, other.value) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Decimal(a), Value::Decimal(b)) => a.to_bits() == b.to_bits(),
            _ => false,
        }
    }
}

impl<Q: Quantity> std::fmt::Debug for Scalar<Q> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}({:?})", Q::NAME, self.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temperature;
    impl Quantity for Temperature {
        const NAME: &'static str = "temperature";
        const DOMAIN: Domain = Domain::Decimal {
            min: 0.0,
            max: 500.0,
        };
        const UNIT: Option<Unit> = Some(Unit::Kelvin);
    }

    struct Acquired;
    impl Quantity for Acquired {
        const NAME: &'static str = "acquisition time";
        const DOMAIN: Domain = Domain::Grammar(Grammar::Timestamp {
            epoch_unix: -2_209_075_200,
            ticks_per_second: 1,
            earliest_unix: 946_684_800,
            latest_unix: 4_102_444_800,
        });
        const UNIT: Option<Unit> = None;
    }

    #[test]
    fn a_scalar_refuses_a_value_outside_its_domain_and_names_only_the_field() {
        assert_eq!(
            Scalar::<Temperature>::decimal(298.15).unwrap().as_f64(),
            298.15
        );
        for bad in [-1.0, 500.5, f64::NAN, f64::INFINITY] {
            assert_eq!(
                Scalar::<Temperature>::decimal(bad),
                Err(OutOfDomain {
                    quantity: "temperature"
                })
            );
        }
        assert!(Scalar::<Temperature>::int(300).is_err());
        assert!(Scalar::<Acquired>::int(3_950_000_000).is_ok());
        assert_eq!(
            Scalar::<Acquired>::int(3_918_717_296).unwrap().as_unix(),
            Some(1_709_642_096)
        );
        assert_eq!(Scalar::<Temperature>::decimal(1.0).unwrap().as_unix(), None);
        assert_ne!(
            Scalar::<Temperature>::decimal(0.0).unwrap(),
            Scalar::<Temperature>::decimal(-0.0).unwrap()
        );
        for bad in [0, 3_155_759_999, 6_400_000_000, i64::MAX] {
            assert!(Scalar::<Acquired>::int(bad).is_err(), "{bad}");
        }
        assert!(Scalar::<Acquired>::decimal(3_950_000_000.0).is_err());
    }
}
