use super::*;

pub(super) const PLACING_KEYS: &[&str] = &[
    "AQ_mod", "BF1", "BYTORDA", "BYTORDP", "DTYPA", "DTYPP", "FnMODE", "NC", "NC_proc", "O1",
    "OFFSET", "SF", "SFO1", "SI", "SW", "SW_h", "SW_p", "TD", "XDIM",
];

impl Params {
    fn typed<T>(
        &mut self,
        key: &str,
        view: impl Fn(&Param) -> Option<T>,
        what: &str,
    ) -> Result<Option<T>> {
        let Some(value) = self.get(key).map(view) else {
            return Ok(None);
        };
        value.map_or_else(|| self.mismatch(key, what), |v| Ok(Some(v)))
    }

    pub(super) fn mismatch<T>(&mut self, key: &str, what: &str) -> Result<Option<T>> {
        if PLACING_KEYS.contains(&key) {
            return Err(key_fault(&self.name, key, what));
        }
        self.release(key);
        Ok(None)
    }

    fn value_in(&mut self, key: &str, domain: Domain) -> Result<Option<doc::Value>> {
        let Some(value) = self.typed(key, Param::number, "is not one number")? else {
            return Ok(None);
        };
        domain_value(value, domain)
            .filter(|&v| domain.contains(v))
            .map(Some)
            .ok_or_else(|| key_fault(&self.name, key, "is outside its domain"))
    }

    pub(super) fn quantity<Q: Quantity>(&mut self, key: &str) -> Result<Option<Scalar<Q>>> {
        self.value_in(key, Q::DOMAIN)?
            .map(Scalar::new)
            .transpose()
            .map_err(|_| key_fault(&self.name, key, "is outside its domain"))
    }

    pub(super) fn integer(&mut self, key: &str, min: i64, max: i64) -> Result<Option<i64>> {
        Ok(match self.value_in(key, Domain::Int { min, max })? {
            Some(doc::Value::Int(v)) => Some(v),
            _ => None,
        })
    }

    pub(super) fn count(&mut self, key: &str) -> Result<Option<usize>> {
        Ok(self
            .quantity::<Count>(key)?
            .and_then(|q| as_int(&q))
            .and_then(|v| usize::try_from(v).ok()))
    }

    pub(super) fn required_count(&mut self, key: &str) -> Result<usize> {
        self.count(key)?.ok_or_else(|| missing(&self.name, key))
    }

    pub(super) fn string(&mut self, key: &str) -> Result<Option<(String, usize)>> {
        self.typed(key, Param::string, "is not one string")
    }

    pub(super) fn storage(&mut self, order: &str, kind: &str, exponent: &str) -> Result<Storage> {
        let byte_order = match self.integer(order, 0, 1)? {
            Some(0) => ByteOrder::LittleEndian,
            Some(_) => ByteOrder::BigEndian,
            None => return Err(missing(&self.name, order)),
        };
        let number_type = match self.integer(kind, 0, 2)? {
            Some(0) => NumberType::Int32,
            Some(2) => NumberType::Float64,
            Some(v) => {
                let what = format!("{kind} {v}");
                return Err(bad(Kind::unsupported(what)).in_file(self.name.clone()));
            }
            None => return Err(missing(&self.name, kind)),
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

pub(super) fn acquisition_axis(r: &mut Read<'_>) -> Result<AcquisitionAxis> {
    Ok(AcquisitionAxis {
        nucleus: r.named("NUC1", Some(NUCLEI))?,
        sfo1: r.params.quantity("SFO1")?,
        bf1: r.params.quantity("BF1")?,
        o1: r.params.quantity("O1")?,
        sw: r.params.quantity("SW")?,
        sw_h: r.params.quantity("SW_h")?,
        td: r.params.quantity("TD")?,
        fn_mode: r.params.quantity("FnMODE")?,
    })
}

pub(super) fn acquisition(r: &mut Read<'_>, indirect: &mut [&mut Read<'_>]) -> Result<Acquisition> {
    let mut axes = vec![acquisition_axis(r)?];
    for p in indirect {
        axes.push(acquisition_axis(p)?);
    }
    let delays = r
        .params
        .typed("D", Param::array, "is not an array")?
        .map(|delays| {
            delays
                .into_iter()
                .map(|value| {
                    domain_value(value, Delay::DOMAIN)
                        .and_then(|value| Scalar::new(value).ok())
                        .ok_or_else(|| key_fault("acqus", "D", "is not a number"))
                })
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let acquisition_mode = r
        .params
        .integer("AQ_mod", i64::MIN, i64::MAX)?
        .map(|code| {
            AcquisitionMode::from_code(code)
                .ok_or_else(|| bad(Kind::unsupported(format!("AQ_mod {code}"))).in_file("acqus"))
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
        data_path: r
            .params
            .comment(StringRole::Path, |s| acqus_dir(s).map(|_| ()))
            .and_then(|((), start)| r.slot(start)),
        stamped_at: r
            .params
            .comment(StringRole::Timestamp, Timestamp::parse)
            .map(|(t, _)| t),
        temperature: r.params.quantity("TE")?,
        scans: r.params.quantity("NS")?,
        dummy_scans: r.params.quantity("DS")?,
        receiver_gain: r.params.quantity("RG")?,
        delays,
        acquired_at: r.params.quantity("DATE")?,
        group_delay: r.params.quantity("GRPDLY")?,
        decimation: r.params.quantity("DECIM")?,
        dsp_firmware: r.params.quantity("DSPFVS")?,
        digitizer_mode: r.params.quantity("DIGMOD")?,
        acquisition_mode,
    })
}

pub(super) fn processing_axis(r: &mut Read<'_>) -> Result<ProcessingAxis> {
    let p = &mut r.params;
    let si = p.required_count("SI")?;
    if si == 0 {
        return Err(fault(&p.name, "an SI of zero"));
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
        Some(_) => return Err(fault(&p.name, "an XDIM that does not divide SI")),
    };
    Ok(ProcessingAxis {
        si,
        submatrix,
        xdim,
        sf: r.params.quantity("SF")?,
        offset: r.params.quantity("OFFSET")?,
        sw_p: r.params.quantity("SW_p")?,
        nucleus: r.named("AXNUC", Some(NUCLEI))?,
    })
}
