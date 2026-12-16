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
