//! The ANDI document on the shared contract: its dropped regions' names, the signal and its times, and its
//! `Document` implementation, which builds one channel for the open writer.

use super::document::{AndiDocument, CharValue, Chars, Meaning, Values, Variable};
use super::vocabulary::{SIGNAL_UNITS, VARIABLES, entry, lookup};
use crate::document::{AllowedDrop, Document, Dropped, Field, Measurement, Region, Text, Unit};
use crate::export::andi::{Channel, Detector, Times};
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

    /// The unit of time variable `var`: its `units` when it names one, else the global `retention_unit` when it names
    /// one, as the template gives for `actual_run_time_length`, `actual_sampling_interval`, `actual_delay_time` and
    /// the peak times, else seconds, the template's example. Each is seconds or minutes.
    #[must_use]
    pub fn time_unit(&self, var: &Variable) -> Unit {
        [var.attribute("units"), self.global("retention_unit")]
            .into_iter()
            .find_map(|v| match meaning(v)? {
                Meaning::Unit(u) => Some(u),
                _ => None,
            })
            .unwrap_or(Unit::Second)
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

    /// The first point's time and the interval between points, in minutes, for a signal of `points` points with no
    /// listed times: the delay, or 0, and the sampling interval; or, without one, the run time spread over the points;
    /// or else one second.
    #[must_use]
    pub fn uniform_minutes(&self, points: usize) -> (f64, f64) {
        let first = |name: &str| self.minutes(name)?.into_iter().next().flatten();
        let delay = first("actual_delay_time").unwrap_or(0.0);
        let step = if let Some(interval) = first("actual_sampling_interval").filter(|&v| v > 0.0) {
            interval
        } else if let Some(run) = first("actual_run_time_length").filter(|&v| v > 0.0) {
            if points > 1 {
                run / ((points - 1) as f64)
            } else {
                0.0
            }
        } else {
            1.0 / 60.0
        };
        (delay, step)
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
    /// NaN where a point holds no value; its unit from `signal_unit`; its detector from `detector`; and its times from
    /// `raw_data_retention` when the file lists them, or else evenly spaced by `uniform_minutes`.
    fn measurements(&self) -> Vec<Measurement> {
        let Some(values) = self.signal().and_then(Variable::values) else {
            return Vec::new();
        };
        let listed = self
            .minutes("raw_data_retention")
            .map(|t| t.into_iter().map(|t| t.unwrap_or(f64::NAN)).collect());
        let times = listed.map_or_else(
            || {
                let (start_minutes, interval_minutes) = self.uniform_minutes(values.len());
                Times::Uniform {
                    start_minutes,
                    interval_minutes,
                }
            },
            Times::Listed,
        );
        vec![Measurement::Channel(Channel {
            detector: self.detector(),
            unit: self.signal_unit(),
            times,
            values: values.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect(),
        })]
    }
}
