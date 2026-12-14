use std::marker::PhantomData;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Value {
    Int(i64),
    Decimal(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grammar {
    Timestamp {
        epoch_unix: i64,
        ticks_per_second: i64,
        earliest_unix: i64,
        latest_unix: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Domain {
    Int { min: i64, max: i64 },
    Decimal { min: f64, max: f64 },
    Grammar(Grammar),
}

impl Domain {
    #[must_use]
    pub(crate) fn contains(self, value: Value) -> bool {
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

pub(crate) trait Quantity {
    const NAME: &'static str;
    const DOMAIN: Domain;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{quantity} is outside its domain")]
pub(crate) struct OutOfDomain {
    pub quantity: &'static str,
}

pub(crate) struct Scalar<Q> {
    value: Value,
    quantity: PhantomData<fn() -> Q>,
}

impl<Q: Quantity> Scalar<Q> {
    pub(crate) fn new(value: Value) -> Result<Self, OutOfDomain> {
        if Q::DOMAIN.contains(value) {
            Ok(Self {
                value,
                quantity: PhantomData,
            })
        } else {
            Err(OutOfDomain { quantity: Q::NAME })
        }
    }

    #[cfg(test)]
    pub(crate) fn int(value: i64) -> Result<Self, OutOfDomain> {
        Self::new(Value::Int(value))
    }

    #[cfg(test)]
    pub(crate) fn decimal(value: f64) -> Result<Self, OutOfDomain> {
        Self::new(Value::Decimal(value))
    }

    #[must_use]
    pub(crate) const fn value(&self) -> Value {
        self.value
    }

    #[must_use]
    pub(crate) fn as_f64(&self) -> f64 {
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
