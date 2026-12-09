use std::marker::PhantomData;

use super::Unit;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Int(i64),
    Decimal(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grammar {
    Timestamp {
        epoch_unix: i64,
        ticks_per_second: i64,
        earliest_unix: i64,
        latest_unix: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Domain {
    Int { min: i64, max: i64 },
    Decimal { min: f64, max: f64 },
    Grammar(Grammar),
}

impl Domain {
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

pub trait Quantity {
    const NAME: &'static str;
    const DOMAIN: Domain;
    const UNIT: Option<Unit>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{quantity} is outside its domain")]
pub struct OutOfDomain {
    pub quantity: &'static str,
}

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

    pub fn int(value: i64) -> Result<Self, OutOfDomain> {
        Self::new(Value::Int(value))
    }

    pub fn decimal(value: f64) -> Result<Self, OutOfDomain> {
        Self::new(Value::Decimal(value))
    }

    #[must_use]
    pub const fn value(&self) -> Value {
        self.value
    }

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
