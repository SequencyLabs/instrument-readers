//! The ANDI document on the shared contract: its dropped regions' names, the signal and its times, and its
//! `Document` implementation, which builds one channel for the open writer.

use super::decimal::Decimal;
use super::document::{AndiDocument, CharValue, Chars, Meaning, Values, Variable};
use super::vocabulary::{SIGNAL_UNITS, VARIABLES, entry, injection_volume, lookup};
use crate::document::{AllowedDrop, Document, Dropped, Field, Measurement, Region, Text, Unit};
use crate::export::andi::{Channel, Detector, StoredUnit, Times};
use crate::netcdf::DropKind;

/// The name a dropped run of `kind` carries in the shared [`Dropped`], as [`AndiDocument::ALLOWED_DROPPED`] lists it.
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
    /// The first variable named `name`.
    #[must_use]
    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|v| v.name == name)
    }

    /// The global attribute named `name`. A name written twice fails the read.
    #[must_use]
    pub fn global(&self, name: &str) -> Option<&Values> {
        self.globals
            .iter()
            .find(|a| a.name == name)
            .map(|a| &a.values)
    }

    /// The detector's signal, `ordinate_values`.
    #[must_use]
    pub fn signal(&self) -> Option<&Variable> {
        self.variable("ordinate_values")
    }

    /// What the detector measures, when the global `detector_name` is a name the vocabulary's detector table holds.
    #[must_use]
    pub fn detector(&self) -> Option<Detector> {
        match meaning(self.global("detector_name"))? {
            Meaning::Detector(d) => Some(d),
            _ => None,
        }
    }

    /// The signal's unit: the global `detector_unit` when it gives one, else the signal's `units`. None when the one
    /// given is the lab's text, which names no unit, a spelling outside `SIGNAL_UNITS`, such as a time unit, or when
    /// none is given.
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

    /// The unit time variable `var` is stored in, as the file names it, the one rule both the plot path and
    /// [`Self::stored_times`] read by: its own `units` when that is given, else the global `retention_unit`, as the
    /// template gives for the time variables ("in retention_unit", lines 95 to 97) and the peak times. Empty or blank
    /// text is not given, so an empty `units` falls back to `retention_unit`. `Some(None)` when the one that applies
    /// names no unit the vocabulary reads, and `None` when neither is given: the template states no default.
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

    /// The unit of time variable `var` for a plot, by [`Self::named_unit`]: seconds when the file names none the
    /// vocabulary reads, the template's example. The writer never takes this default: it reads [`Self::stored_times`].
    #[must_use]
    pub fn time_unit(&self, var: &Variable) -> Unit {
        self.named_unit(var).flatten().unwrap_or(Unit::Second)
    }

    /// Each value of time variable `name` in `unit`, seconds or minutes, through `Variable::values` and `time_unit`:
    /// None where it holds no value. None when there is no such numeric variable, or its entry is not a time.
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

    /// Each value of time variable `name`, in minutes: None where it holds no value. None when there is no such
    /// numeric variable, or its entry is not a time.
    #[must_use]
    pub fn minutes(&self, name: &str) -> Option<Vec<Option<f64>>> {
        self.times_in(name, Unit::Minute)
    }

    /// The first value of the scalar time variable `name`, in seconds.
    #[must_use]
    pub fn seconds(&self, name: &str) -> Option<f64> {
        self.times_in(name, Unit::Second)?
            .into_iter()
            .next()
            .flatten()
    }

    /// The signal's time variables, each as the file stores it, so no value is rounded, converted or derived:
    /// `actual_delay_time`, `actual_sampling_interval` and `actual_run_time_length`, each `None` when the file has no
    /// such variable or it holds no value, and `raw_data_retention` when the file lists the times, NaN where a time
    /// holds no value. The unit, by [`Self::named_unit`] for each time variable present: [`StoredUnit::Scaled`] when
    /// one has `scale_factor` or `add_offset`, [`StoredUnit::Named`] when every one names the same unit the vocabulary
    /// reads, [`StoredUnit::Unnamed`] when none names a unit, and [`StoredUnit::Disagreeing`] otherwise: units that
    /// differ, a unit beside none, or a unit the vocabulary does not read.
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

    /// `sample_injection_volume` (line 75) as the file stores it: the decimal its text writes, or the one number it
    /// stores when that number is exactly a decimal of at most 15 digits, as the template writes text (`"2.0"`). None
    /// when the file has none, its text is empty or not a decimal, or its number is not exactly such a decimal. The
    /// template has no unit for it, so the channel carries none.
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

    /// The first point's time and the interval between points, in minutes, for a signal with no listed times: the
    /// stored delay and sampling interval. None when the file lacks either: nothing is derived in their place.
    #[must_use]
    pub fn uniform_minutes(&self) -> Option<(f64, f64)> {
        let first = |name: &str| self.minutes(name)?.into_iter().next().flatten();
        Some((
            first("actual_delay_time")?,
            first("actual_sampling_interval")?,
        ))
    }
}

/// What the closed-table spelling `values` holds means, or None when it holds no such spelling.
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

    /// One channel for the detector's signal, when the file has one: every point through `Variable::values`, with
    /// NaN where a point holds no value; its unit from `signal_unit`; its detector from `detector`; its times from
    /// `stored_times`, in the unit the file stores them in; and its injection volume from `injection_volume`.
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
