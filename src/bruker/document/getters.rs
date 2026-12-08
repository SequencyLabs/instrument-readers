//! Typed getters over the parameter files, each checking its value's domain, and the acquisition and processing
//! parameters they give.

use super::*;

/// Keys whose value a writer needs to place or scale the points or their axis: how many there are, how they are
/// stored, and the frequencies, widths and offsets of each axis.
pub(super) const PLACING_KEYS: &[&str] = &[
    "AQ_mod", "BF1", "BYTORDA", "BYTORDP", "DTYPA", "DTYPP", "FnMODE", "NC", "NC_proc", "O1",
    "OFFSET", "SF", "SFO1", "SI", "SW", "SW_h", "SW_p", "TD", "XDIM",
];

/// Typed getters over [`Params`], each checking its value's domain.
impl Params {
    pub(super) fn token(&self, key: &str) -> Result<Option<String>> {
        match self.get(key) {
            None | Some(Raw0::Empty) => Ok(None),
            Some(Raw0::Number(s)) => Ok(Some(s.clone())),
            Some(_) => self.mismatch(key, "a parameter that is not one number"),
        }
    }

    /// A value of `key` other than the kind its dedicated field holds. Refused for a key a writer needs to place or
    /// scale the points; any other stays a parameter, typed by what it holds.
    pub(super) fn mismatch<T>(&self, key: &str, reason: &str) -> Result<Option<T>> {
        if PLACING_KEYS.contains(&key) {
            return Err(fault(&self.name, reason, key));
        }
        self.release(key);
        Ok(None)
    }

    /// The value of `key` in `domain`, refused when it is outside it.
    fn value_in(&self, key: &str, domain: Domain) -> Result<Option<doc::Value>> {
        let Some(text) = self.token(key)? else {
            return Ok(None);
        };
        domain_value(&text, domain)
            .filter(|&v| domain.contains(v))
            .map(Some)
            .ok_or_else(|| fault(&self.name, "a parameter outside its domain", key))
    }

    /// The value of `key` as a scalar of quantity `Q`, refused when it is outside `Q`'s domain.
    pub(super) fn quantity<Q: Quantity>(&self, key: &str) -> Result<Option<Scalar<Q>>> {
        self.value_in(key, Q::DOMAIN)?
            .map(Scalar::new)
            .transpose()
            .map_err(|_| fault(&self.name, "a parameter outside its domain", key))
    }

    pub(super) fn integer(&self, key: &str, min: i64, max: i64) -> Result<Option<i64>> {
        Ok(match self.value_in(key, Domain::Int { min, max })? {
            Some(doc::Value::Int(v)) => Some(v),
            _ => None,
        })
    }

    pub(super) fn count(&self, key: &str) -> Result<Option<usize>> {
        Ok(self
            .quantity::<Count>(key)?
            .and_then(|q| as_int(&q))
            .and_then(|v| usize::try_from(v).ok()))
    }

    pub(super) fn required_count(&self, key: &str) -> Result<usize> {
        self.count(key)?
            .ok_or_else(|| fault(&self.name, "a missing parameter", key))
    }

    /// The one string of `key`, with its first byte.
    pub(super) fn string(&self, key: &str) -> Result<Option<(String, usize)>> {
        match self.get(key) {
            None | Some(Raw0::Empty) => Ok(None),
            Some(Raw0::Strings(s)) if s.len() == 1 => Ok(Some((s[0].0.clone(), s[0].2))),
            Some(_) => self.mismatch(key, "a parameter that is not one string"),
        }
    }

    pub(super) fn storage(&self, order: &str, kind: &str, exponent: &str) -> Result<Storage> {
        let byte_order = match self.integer(order, 0, 1)? {
            Some(0) => ByteOrder::LittleEndian,
            Some(_) => ByteOrder::BigEndian,
            None => return Err(fault(&self.name, "a missing parameter", order)),
        };
        let number_type = match self.integer(kind, 0, 2)? {
            Some(0) => PdataType::Int32,
            Some(2) => PdataType::Float64,
            Some(_) => return Err(fault(&self.name, "a point type other than 0 or 2", kind)),
            None => return Err(fault(&self.name, "a missing parameter", kind)),
        };
        let exponent = self
            .integer(exponent, -1000, 1000)?
            .map(|v| i32::try_from(v).unwrap_or(0));
        Ok(Storage {
            byte_order,
            number_type,
            exponent,
        })
    }
}

pub(super) fn acquisition_axis(r: &Read<'_>) -> Result<AcquisitionAxis> {
    let p = &r.params;
    Ok(AcquisitionAxis {
        nucleus: r.named("NUC1", Some(NUCLEI))?,
        sfo1: p.quantity("SFO1")?,
        bf1: p.quantity("BF1")?,
        o1: p.quantity("O1")?,
        sw: p.quantity("SW")?,
        sw_h: p.quantity("SW_h")?,
        td: p.quantity("TD")?,
        fn_mode: p.quantity("FnMODE")?,
    })
}

/// Whether a `$$` comment is the `<path>/acqus` of the dataset's folder: an absolute path, with no whitespace.
pub(super) fn is_acqus_path(path: &str) -> bool {
    let Some(prefix) = path.trim().strip_suffix("/acqus") else {
        return false;
    };
    let b = prefix.as_bytes();
    let absolute = prefix.starts_with('/')
        || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/');
    absolute && !prefix.contains(char::is_whitespace)
}

pub(super) fn acquisition(r: &Read<'_>, indirect: &[&Read<'_>]) -> Result<Acquisition> {
    let acqus = &r.params;
    let mut axes = vec![acquisition_axis(r)?];
    for p in indirect {
        axes.push(acquisition_axis(p)?);
    }
    let delays = match acqus.get("D") {
        None | Some(Raw0::Empty) => None,
        Some(Raw0::Numbers(ns)) => Some(
            ns.iter()
                .map(|s| {
                    domain_value(s, Delay::DOMAIN)
                        .and_then(|value| Scalar::new(value).ok())
                        .ok_or_else(|| fault("acqus", "a parameter that is not a number", "D"))
                })
                .collect::<Result<Vec<_>>>()?,
        ),
        Some(_) => acqus.mismatch("D", "a parameter that is not an array")?,
    };
    let acquisition_mode = acqus
        .integer("AQ_mod", i64::MIN, i64::MAX)?
        .map(|code| {
            AcquisitionMode::from_code(code)
                .ok_or_else(|| fault("acqus", "an AQ_mod outside its table", ""))
        })
        .transpose()?;
    Ok(Acquisition {
        axes,
        pulse_program: r.named("PULPROG", Some(PULSE_PROGRAMS))?,
        solvent: r.named("SOLVENT", Some(SOLVENTS))?,
        instrument: r.named("INSTRUM", None)?.and_then(|n| match n {
            Named::Text(t) => Some(t),
            Named::Constant(_) => None,
        }),
        data_path: acqus
            .comment(StringRole::Path, |s| is_acqus_path(s).then_some(()))
            .and_then(|((), start)| r.layout.slot(start)),
        stamped_at: acqus
            .comment(StringRole::Timestamp, Timestamp::parse)
            .map(|(t, _)| t),
        temperature: acqus.quantity("TE")?,
        scans: acqus.quantity("NS")?,
        dummy_scans: acqus.quantity("DS")?,
        receiver_gain: acqus.quantity("RG")?,
        delays,
        acquired_at: acqus.quantity("DATE")?,
        group_delay: acqus.quantity("GRPDLY")?,
        decimation: acqus.quantity("DECIM")?,
        dsp_firmware: acqus.quantity("DSPFVS")?,
        digitizer_mode: acqus.quantity("DIGMOD")?,
        acquisition_mode,
    })
}

pub(super) fn processing_axis(r: &Read<'_>) -> Result<ProcessingAxis> {
    let p = &r.params;
    let si = p.required_count("SI")?;
    if si == 0 {
        return Err(fault(&p.name, "an SI of zero", ""));
    }
    let xdim = p.quantity::<Count>("XDIM")?;
    let submatrix = match xdim
        .as_ref()
        .and_then(as_int)
        .and_then(|v| usize::try_from(v).ok())
    {
        None | Some(0) => si,
        Some(x) if x >= si => si,
        Some(x) if si % x == 0 => x,
        Some(_) => return Err(fault(&p.name, "an XDIM that does not divide SI", "")),
    };
    Ok(ProcessingAxis {
        si,
        submatrix,
        xdim,
        sf: p.quantity("SF")?,
        offset: p.quantity("OFFSET")?,
        sw_p: p.quantity("SW_p")?,
        nucleus: r.named("AXNUC", Some(NUCLEI))?,
    })
}
