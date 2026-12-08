//! The fidelity check's ANDI part: a channel's ANDI file holds the channel's detector, units, time axis, run length and
//! injection volume, and no extremes or injection time, read back with the crate's ANDI reader rather than the crate
//! that writes the file.

use sequency_instruments::andi::document::{AndiDocument, Data, Numbers, Values, read_document};
use sequency_instruments::document::Unit;
use sequency_instruments::document::{Decoded, ReviewTexts};
use sequency_instruments::export::andi::{Channel, StoredUnit};
use sequency_instruments::netcdf::NetCdfVersion;

/// netCDF's default fill for `float`, `NC_FILL_FLOAT` in `netcdf.h`, written here apart from the writer's. A channel's
/// NaN point, a missing one, is this value in its ANDI file.
pub const NC_FILL_FLOAT: f32 = f32::from_bits(0x7cf0_0000);

/// `retention_unit` as the file must spell `unit`, written here apart from the writer's table: the template's own
/// spelling for seconds, and Shimadzu's for minutes. Any other unit, or none, has none.
pub fn retention_unit(unit: StoredUnit) -> Option<&'static str> {
    match unit {
        StoredUnit::Named(Unit::Second) => Some("time in seconds"),
        StoredUnit::Named(Unit::Minute) => Some("Minutes"),
        _ => None,
    }
}

/// `v` as a `float`, when it is exactly one: what the file must hold for `v`.
fn exact(v: f64) -> Result<f32, String> {
    #[allow(clippy::cast_possible_truncation)]
    let f = v as f32;
    if f64::from(f).to_bits() == v.to_bits() {
        Ok(f)
    } else {
        Err(format!(
            "{v} is not exactly a float, so no ANDI file can hold it"
        ))
    }
}

/// The `float`s of variable `name`.
fn floats<'a>(doc: &'a AndiDocument, name: &str) -> Option<&'a [f32]> {
    match &doc.variable(name)?.data {
        Data::Numbers(Numbers::Floats(v)) => Some(v),
        _ => None,
    }
}

/// The bits of scalar `float` variable `name`.
fn scalar_bits(doc: &AndiDocument, name: &str) -> Option<u32> {
    floats(doc, name)
        .filter(|v| v.len() == 1)
        .map(|v| v[0].to_bits())
}

/// The text of global attribute `name`.
fn text(doc: &AndiDocument, review: &ReviewTexts, name: &str) -> Option<String> {
    match doc.global(name)? {
        Values::Chars(c) => Some(c.value.text(review)),
        Values::Numbers(_) => None,
    }
}

/// A channel's ANDI file holds its detector, units, time axis, run length and injection volume as the measurement
/// does: each time variable as stored, the times in the unit [`retention_unit`] names, each number by its bits as a
/// `float`, and the volume as its decimal text. It holds no extremes and no injection time, since neither is a point
/// or an allowed acquisition setting.
pub fn channel_fidelity(c: &Channel, bytes: &[u8]) -> Result<(), String> {
    let Decoded {
        document: doc,
        review,
    } = read_document(bytes).map_err(|e| e.to_string())?;
    let text = |name: &str| text(&doc, &review, name);
    if doc.version != NetCdfVersion::Classic
        || doc.detector() != c.detector
        || doc.signal_unit() != c.unit
        || (c.unit.is_none() && text("detector_unit").as_deref() != Some(""))
        || (c.detector.is_none() && doc.global("detector_name").is_some())
        || text("retention_unit").as_deref() != retention_unit(c.times.unit)
    {
        return Err(
            "an ANDI file's version, detector or units differ from the channel's".to_owned(),
        );
    }
    let ordinate = doc.signal().ok_or("an ANDI file without ordinate_values")?;
    if ordinate.attribute("_FillValue")
        != Some(&Values::Numbers(Numbers::Floats(vec![NC_FILL_FLOAT])))
    {
        return Err("an ANDI file does not declare netCDF's default fill as _FillValue".to_owned());
    }
    let s = |t: Option<f64>| -> Result<Option<u32>, String> {
        t.map(|t| exact(t).map(f32::to_bits)).transpose()
    };
    if doc.variable("detector_minimum_value").is_some()
        || doc.variable("detector_maximum_value").is_some()
        || doc.global("injection_date_time_stamp").is_some()
    {
        return Err("an ANDI file carries extremes or an injection time".to_owned());
    }
    if doc.injection_volume() != c.injection_volume
        || text("sample_injection_volume") != c.injection_volume.map(|d| d.text())
    {
        return Err("an ANDI file's injection volume differs from the channel's".to_owned());
    }
    if scalar_bits(&doc, "actual_run_time_length") != s(c.times.run_length)? {
        return Err("an ANDI file's run length differs from the channel's".to_owned());
    }
    let flag = match ordinate.attribute("uniform_sampling_flag") {
        Some(Values::Chars(f)) => f.value.text(&review),
        _ => String::new(),
    };
    let axis_ok = flag == if c.times.listed.is_some() { "N" } else { "Y" }
        && scalar_bits(&doc, "actual_delay_time") == s(c.times.delay)?
        && scalar_bits(&doc, "actual_sampling_interval") == s(c.times.interval)?;
    let listed = c
        .times
        .listed
        .as_ref()
        .map(|t| t.iter().map(|&v| s(Some(v))).collect::<Result<Vec<_>, _>>())
        .transpose()?;
    let written = floats(&doc, "raw_data_retention")
        .map(|t| t.iter().map(|v| Some(v.to_bits())).collect::<Vec<_>>());
    if !axis_ok || written != listed {
        return Err("an ANDI file's time axis differs from the channel's".to_owned());
    }
    Ok(())
}
