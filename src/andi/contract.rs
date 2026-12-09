use super::decimal::Decimal;
use super::document::{AndiDocument, CharValue, Chars, Meaning, Values, Variable};
use super::vocabulary::{SIGNAL_UNITS, VARIABLES, entry, injection_volume, lookup};
use crate::document::{AllowedDrop, Document, Dropped, Field, Measurement, Region, Text, Unit};
use crate::export::andi::{Channel, Detector, StoredUnit, Times};
use crate::netcdf::DropKind;

#[must_use]
pub const fn drop_name(kind: DropKind) -> &'static str {
    match kind {
        DropKind::Padding => "alignment padding",
        DropKind::Gap => "gap",
        DropKind::DosEofFiller => "dos eof filler",
        DropKind::TrailingBytes => "trailing bytes",
        DropKind::Unlisted => "unlisted",
        DropKind::UnusedDimension => "unused dimension",
    }
}

impl AndiDocument {
    #[must_use]
    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|v| v.name == name)
    }

    #[must_use]
    pub fn global(&self, name: &str) -> Option<&Values> {
        self.globals
            .iter()
            .find(|a| a.name == name)
            .map(|a| &a.values)
    }

    #[must_use]
    pub fn signal(&self) -> Option<&Variable> {
        self.variable("ordinate_values")
    }

    #[must_use]
    pub fn detector(&self) -> Option<Detector> {
        match meaning(self.global("detector_name"))? {
            Meaning::Detector(d) => Some(d),
            _ => None,
        }
    }

    #[must_use]
    pub fn signal_unit(&self) -> Option<Unit> {
        let given = self
            .global("detector_unit")
            .filter(|v| {
                !matches!(
                    v,
                    Values::Chars(Chars {
                        value: CharValue::Empty | CharValue::Blank,
                        ..
                    })
                )
            })
            .or_else(|| self.signal()?.attribute("units"));
        let Some(Values::Chars(Chars {
            value: CharValue::Constant(e),
            ..
        })) = given
        else {
            return None;
        };
        match lookup(SIGNAL_UNITS, e.as_str().as_bytes())?.value.1 {
            Meaning::Unit(u) => Some(u),
            _ => None,
        }
    }

    fn named_unit(&self, var: &Variable) -> Option<Option<Unit>> {
        fn given(v: Option<&Values>) -> Option<&Values> {
            v.filter(|v| {
                !matches!(
                    v,
                    Values::Chars(Chars {
                        value: CharValue::Empty | CharValue::Blank,
                        ..
                    })
                )
            })
        }
        let named =
            given(var.attribute("units")).or_else(|| given(self.global("retention_unit")))?;
        Some(match meaning(Some(named)) {
            Some(Meaning::Unit(u)) => Some(u),
            _ => None,
        })
    }

    #[must_use]
    pub fn time_unit(&self, var: &Variable) -> Unit {
        self.named_unit(var).flatten().unwrap_or(Unit::Second)
    }

    fn times_in(&self, name: &str, unit: Unit) -> Option<Vec<Option<f64>>> {
        entry(VARIABLES, name.as_bytes())?
            .numbers
            .filter(|n| n.time)?;
        let var = self.variable(name)?;
        let convert: fn(f64) -> f64 = match (self.time_unit(var), unit) {
            (Unit::Minute, Unit::Second) => |v| v * 60.0,
            (Unit::Second, Unit::Minute) => |v| v / 60.0,
            _ => |v| v,
        };
        Some(var.values()?.into_iter().map(|v| v.map(convert)).collect())
    }

    #[must_use]
    pub fn minutes(&self, name: &str) -> Option<Vec<Option<f64>>> {
        self.times_in(name, Unit::Minute)
    }

    #[must_use]
    pub fn seconds(&self, name: &str) -> Option<f64> {
        self.times_in(name, Unit::Second)?
            .into_iter()
            .next()
            .flatten()
    }

    #[must_use]
    pub fn stored_times(&self) -> Times {
        const NAMES: [&str; 4] = [
            "actual_delay_time",
            "actual_sampling_interval",
            "actual_run_time_length",
            "raw_data_retention",
        ];
        let vars: Vec<&Variable> = NAMES
            .iter()
            .filter(|n| {
                entry(VARIABLES, n.as_bytes())
                    .and_then(|e| e.numbers)
                    .is_some_and(|n| n.time)
            })
            .filter_map(|n| self.variable(n))
            .filter(|v| v.values().is_some())
            .collect();
        let units: Vec<Option<Option<Unit>>> = vars.iter().map(|v| self.named_unit(v)).collect();
        let unit = if vars
            .iter()
            .any(|v| v.attribute("scale_factor").is_some() || v.attribute("add_offset").is_some())
        {
            StoredUnit::Scaled
        } else {
            match units.split_first() {
                None => StoredUnit::Unnamed,
                Some((&first, rest)) if rest.iter().all(|&r| r == first) => match first {
                    None => StoredUnit::Unnamed,
                    Some(Some(u)) => StoredUnit::Named(u),
                    Some(None) => StoredUnit::Disagreeing,
                },
                Some(_) => StoredUnit::Disagreeing,
            }
        };
        let values = |name: &str| self.variable(name).and_then(Variable::values);
        let first = |name: &str| values(name)?.into_iter().next().flatten();
        Times {
            unit,
            delay: first("actual_delay_time"),
            interval: first("actual_sampling_interval"),
            run_length: first("actual_run_time_length"),
            listed: values("raw_data_retention")
                .map(|t| t.into_iter().map(|t| t.unwrap_or(f64::NAN)).collect()),
        }
    }

    #[must_use]
    pub fn injection_volume(&self) -> Option<Decimal> {
        match self.global("sample_injection_volume")? {
            Values::Chars(Chars {
                value: CharValue::Number(d),
                ..
            }) => Some(*d),
            Values::Numbers(n) => {
                let [v] = n.to_f64()[..] else {
                    return None;
                };
                injection_volume(format!("{v}").as_bytes())
                    .filter(|d| d.value().to_bits() == v.to_bits())
            }
            Values::Chars(_) => None,
        }
    }

    #[must_use]
    pub fn uniform_minutes(&self) -> Option<(f64, f64)> {
        let first = |name: &str| self.minutes(name)?.into_iter().next().flatten();
        Some((
            first("actual_delay_time")?,
            first("actual_sampling_interval")?,
        ))
    }
}

fn meaning(values: Option<&Values>) -> Option<Meaning> {
    match values? {
        Values::Chars(Chars {
            value: CharValue::Constant(e),
            ..
        }) => Some(e.meaning()),
        _ => None,
    }
}

impl Document for AndiDocument {
    const ALLOWED_DROPPED: &'static [AllowedDrop] = &[
        AllowedDrop {
            name: drop_name(DropKind::Padding),
            reason: "the at most 3 bytes netCDF reserves to pad a name, a value or a variable to 4 bytes, whatever \
                     their values",
        },
        AllowedDrop {
            name: drop_name(DropKind::DosEofFiller),
            reason: "0x1A bytes after the last variable that end at or before the next 128-byte boundary, as DOS \
                     tools filled a file to whole 128-byte records",
        },
        AllowedDrop {
            name: drop_name(DropKind::TrailingBytes),
            reason: "any other bytes after the last variable the header declares; the region gives their length",
        },
        AllowedDrop {
            name: drop_name(DropKind::Unlisted),
            reason: "an attribute or a CHAR variable whose name is not in the ANDI vocabulary, which may hold lab \
                     text",
        },
        AllowedDrop {
            name: drop_name(DropKind::UnusedDimension),
            reason: "the header entry of a dimension no variable uses, which a writer does not write",
        },
    ];

    fn fields(&self) -> Vec<Field> {
        self.fields.clone()
    }

    fn text_slots(&self) -> Vec<Text> {
        self.texts.clone()
    }

    fn dropped(&self) -> Vec<Dropped> {
        self.dropped
            .iter()
            .map(|d| Dropped {
                region: Region::single(d.start, d.end - d.start),
                name: drop_name(d.kind),
            })
            .collect()
    }

    fn measurements(&self) -> Vec<Measurement> {
        let Some(values) = self.signal().and_then(Variable::values) else {
            return Vec::new();
        };
        vec![Measurement::Channel(Channel {
            detector: self.detector(),
            unit: self.signal_unit(),
            times: self.stored_times(),
            values: values.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect(),
            injection_volume: self.injection_volume(),
        })]
    }
}
