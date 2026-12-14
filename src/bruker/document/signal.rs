use super::*;

pub(super) const ROW_BLOCK: usize = 1024;

pub(super) const fn width(kind: NumberType) -> usize {
    match kind {
        NumberType::Int32 => 4,
        NumberType::Float64 => 8,
    }
}

fn decode_samples(data: &[u8], storage: Storage) -> Vec<f64> {
    fn points<const N: usize>(data: &[u8], point: fn([u8; N]) -> f64) -> Vec<f64> {
        data.as_chunks::<N>().0.iter().map(|&b| point(b)).collect()
    }
    match (storage.number_type, storage.byte_order) {
        (NumberType::Int32, ByteOrder::LittleEndian) => {
            points(data, |b| f64::from(i32::from_le_bytes(b)))
        }
        (NumberType::Int32, ByteOrder::BigEndian) => {
            points(data, |b| f64::from(i32::from_be_bytes(b)))
        }
        (NumberType::Float64, ByteOrder::LittleEndian) => points(data, f64::from_le_bytes),
        (NumberType::Float64, ByteOrder::BigEndian) => points(data, f64::from_be_bytes),
    }
}

pub(super) fn check_scaling(stored: &[f64], factor: f64, file: &str) -> Result<()> {
    for &v in stored {
        let value = v * factor;
        if !(value.is_finite() && value / factor == v) {
            return Err(fault(
                file,
                "a point its scaling exponent does not keep exactly",
            ));
        }
    }
    Ok(())
}

pub(super) fn row_bytes(td: usize, w: usize, rows: usize, len: usize) -> Option<usize> {
    let row = td.checked_mul(w)?;
    let padded = row.div_ceil(ROW_BLOCK).checked_mul(ROW_BLOCK)?;
    [row, padded]
        .into_iter()
        .find(|&r| rows.checked_mul(r) == Some(len))
}

pub(super) fn decode_fid<'a>(
    kind: FidKind,
    file: File<'a>,
    acqus: Option<&mut Read<'_>>,
    indirect: &mut [&mut Read<'_>],
    acqu: Option<&[u8]>,
    mode: Option<AcquisitionMode>,
) -> Result<Fid> {
    let data = file.data;
    let name = match kind {
        FidKind::Fid => "fid",
        FidKind::Ser => "ser",
    };
    let acqus = &mut acqus
        .ok_or_else(|| fault(name, "an acquired signal with no acqus the reader reads"))?
        .params;
    let storage = acqus.storage("BYTORDA", "DTYPA", "NC")?;
    let mode = mode.ok_or_else(|| missing("acqus", "AQ_mod"))?;
    let mut rows = 1usize;
    if kind == FidKind::Ser {
        if indirect.is_empty() {
            return Err(fault("ser", "a ser with no acqu2s the reader reads"));
        }
        for p in indirect {
            rows = rows
                .checked_mul(p.params.required_count("TD")?)
                .ok_or_else(|| fault("ser", "a row count that overflows"))?;
        }
    }
    if rows == 0 {
        return Err(fault(name, "zero rows"));
    }
    let w = width(storage.number_type);
    let mut td = acqus.required_count("TD")?;
    let mut td_source = TdSource::Acqus;
    if td == 0 {
        let foreground = acqu
            .and_then(|b| Params::read("acqu", b).ok())
            .and_then(|mut p| p.count("TD").ok().flatten())
            .filter(|&n| n > 0 && row_bytes(n, w, rows, data.len()).is_some());
        match foreground {
            Some(n) => {
                td = n;
                td_source = TdSource::Acqu;
            }
            None => {
                let what = format!(
                    "a TD of 0, and no acqu TD that fits the {}-byte {name}",
                    data.len()
                );
                return Err(fault("acqus", what));
            }
        }
    }
    if mode.complex() && td % 2 != 0 {
        return Err(fault(
            "acqus",
            "an odd TD for complex points (AQ_mod 1 or 3)",
        ));
    }
    let row_bytes = row_bytes(td, w, rows, data.len()).ok_or_else(|| {
        let len = data.len();
        fault(
            name,
            format!("{len} bytes is not the {rows} rows of TD {td} acqus declares"),
        )
    })?;

    let stored = decode_samples(data, storage);
    let mut complex = Vec::new();
    let mut real = Vec::new();
    let row = td * w;
    for r in 0..rows {
        let start = r * row_bytes;
        let first = start / w;
        let values = &stored[first..first + td];
        check_scaling(values, storage.factor(), name)?;
        if mode.complex() {
            let (pairs, _) = values.as_chunks::<2>();
            complex.extend(pairs.iter().map(|&[re, im]| Complex { re, im }));
        } else {
            real.extend_from_slice(values);
        }
        if data[start + row..start + row_bytes].iter().any(|&b| b != 0) {
            return Err(fault(name, "bytes other than zero after a row's TD values"));
        }
    }
    let (points, points_per_row) = if mode.complex() {
        (Points::Complex(complex), td / 2)
    } else {
        (Points::Real(real), td)
    };
    Ok(Fid {
        kind,
        storage,
        td,
        td_source,
        rows,
        points_per_row,
        points,
    })
}

pub(super) fn spectrum_parts(name: &str) -> Option<Vec<Part>> {
    let dims = name.chars().next()?.to_digit(10)? as usize;
    let parts: Vec<Part> = name[1..]
        .chars()
        .map(|c| match c {
            'r' => Some(Part::Real),
            'i' => Some(Part::Imaginary),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (dims >= 1 && parts.len() == dims).then_some(parts)
}

pub(super) struct Pdata {
    pub(super) processing: Processing,
    pub(super) parameter_files: Vec<ParameterFile>,
}

pub(super) fn processing<'a>(
    mut folder: Folder<'a>,
    procno: u32,
) -> Result<(Folder<'a>, Option<Pdata>)> {
    let dir = format!("pdata/{procno}/");
    let spectrum_names: Vec<String> = folder
        .files
        .keys()
        .filter_map(|k| k.strip_prefix(&dir))
        .filter(|n| spectrum_parts(n).is_some())
        .map(ToOwned::to_owned)
        .collect();
    let no_procs = |folder: &mut Folder<'_>, what: &'static str| {
        for name in spectrum_names
            .iter()
            .map(String::as_str)
            .chain(["proc2s", "proc3s", "title"])
        {
            if let Some(file) = folder.take(&format!("{dir}{name}")) {
                folder.refuse(file, fault("pdata", what));
            }
        }
    };
    let procs_path = format!("{dir}procs");
    if !folder.files.contains_key(&procs_path) {
        if !spectrum_names.is_empty() {
            no_procs(&mut folder, "a processed spectrum with no procs");
        }
        return Ok((folder, None));
    }
    let checked = folder.read(&procs_path, "procs").map(|mut r| {
        let axis = r
            .params
            .storage("BYTORDP", "DTYPP", "NC_proc")
            .and_then(|s| Ok((s, processing_axis(&mut r)?)));
        (r, axis)
    });
    let (procs, storage, first) = match checked {
        Some((r, Ok((storage, axis)))) => (r, storage, axis),
        Some((r, Err(e))) => {
            folder.refuse(r.file, e);
            no_procs(
                &mut folder,
                "a processed spectrum whose procs the reader refuses",
            );
            return Ok((folder, None));
        }
        None => {
            no_procs(
                &mut folder,
                "a processed spectrum whose procs the reader refuses",
            );
            return Ok((folder, None));
        }
    };
    let mut reads = vec![("procs", procs)];
    let mut axes = vec![first];
    for name in ["proc2s", "proc3s"] {
        if axes.len() < 2 && name == "proc3s" {
            break;
        }
        let Some(mut r) = folder.read(&format!("{dir}{name}"), name) else {
            break;
        };
        match processing_axis(&mut r) {
            Ok(axis) => {
                axes.push(axis);
                reads.push((name, r));
            }
            Err(e) => {
                folder.refuse(r.file, e);
                break;
            }
        }
    }
    let title = folder
        .take(&format!("{dir}title"))
        .filter(|f| !f.data.is_empty())
        .map(|f| Encoding::detect(f.data).decode(f.data).into_owned());
    let mut spectra = Vec::new();
    for name in &spectrum_names {
        let Some(file) = folder.take(&format!("{dir}{name}")) else {
            continue;
        };
        let Some(parts) = spectrum_parts(name) else {
            continue;
        };
        let decoded = axes
            .get(..parts.len())
            .ok_or_else(|| {
                fault(
                    name,
                    "a processed spectrum with more dimensions than its proc files",
                )
            })
            .and_then(|a| decode_spectrum(name, file, storage, a, parts));
        match decoded {
            Ok(s) => spectra.push(s),
            Err(e) => folder.refuse(file, e),
        }
    }
    let parameter_files = reads
        .into_iter()
        .map(|(name, r)| r.finish(name, Some(procno)))
        .collect::<Result<Vec<_>>>()?;
    let pdata = Pdata {
        processing: Processing {
            procno,
            title,
            storage,
            axes,
            spectra,
        },
        parameter_files,
    };
    Ok((folder, Some(pdata)))
}

pub(super) fn decode_spectrum(
    name: &str,
    file: File<'_>,
    storage: Storage,
    axes: &[ProcessingAxis],
    parts: Vec<Part>,
) -> Result<Spectrum> {
    let data = file.data;
    for a in axes {
        let xdim = a.xdim.as_ref().and_then(as_int);
        if xdim.is_some_and(|x| usize::try_from(x).is_ok_and(|x| x > a.si)) {
            return Err(fault(name, "an XDIM above SI"));
        }
        if axes.len() > 1 && xdim == Some(0) {
            return Err(fault(
                name,
                "an XDIM of zero on a multidimensional spectrum",
            ));
        }
    }
    let shape: Vec<usize> = axes.iter().rev().map(|a| a.si).collect();
    let block: Vec<usize> = axes.iter().rev().map(|a| a.submatrix).collect();
    let total = shape
        .iter()
        .try_fold(1usize, |acc, &n| acc.checked_mul(n))
        .ok_or_else(|| fault(name, "a size that overflows"))?;
    if total.checked_mul(width(storage.number_type)) != Some(data.len()) {
        let len = data.len();
        let what = format!("{len} bytes is not the SI points {shape:?} its proc files declare");
        return Err(fault(name, what));
    }
    let stored = decode_samples(data, storage);
    check_scaling(&stored, storage.factor(), name)?;
    let values = untile(&stored, &shape, &block);
    Ok(Spectrum {
        parts,
        shape,
        values,
    })
}

pub(super) fn untile(file: &[f64], shape: &[usize], block: &[usize]) -> Vec<f64> {
    if block == shape {
        return file.to_vec();
    }
    let grid: Vec<usize> = shape.iter().zip(block).map(|(n, x)| n / x).collect();
    let block_size: usize = block.iter().product();
    let mut values = vec![0.0; file.len()];
    let mut coord = vec![0usize; shape.len()];
    for (f, &value) in file.iter().enumerate() {
        let (mut b, mut within) = (f / block_size, f % block_size);
        for d in (0..shape.len()).rev() {
            coord[d] = (b % grid[d]) * block[d] + within % block[d];
            b /= grid[d];
            within /= block[d];
        }
        values[coord.iter().zip(shape).fold(0, |acc, (c, n)| acc * n + c)] = value;
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_names() {
        assert_eq!(spectrum_parts("1r"), Some(vec![Part::Real]));
        assert_eq!(
            spectrum_parts("2ri"),
            Some(vec![Part::Real, Part::Imaginary])
        );
        assert_eq!(spectrum_parts("2r"), None);
        assert_eq!(spectrum_parts("1x"), None);
        assert_eq!(spectrum_parts("procs"), None);
    }
}
