//! The acquired `fid` or `ser` and the processed spectra: their points, decoded and placed.

use super::*;

/// A row of acquired points is padded with zeros to a whole number of these bytes.
pub(super) const ROW_BLOCK: usize = 1024;

pub(super) const fn width(kind: PdataType) -> usize {
    match kind {
        PdataType::Int32 => 4,
        PdataType::Float64 => 8,
    }
}

/// Refuses a file when one of `stored` times `factor` is not a finite number that divides back to the stored value
/// exactly, so every point scales to the vendor's intensity and back without loss.
pub(super) fn check_scaling(stored: &[f64], factor: f64, file: &str) -> Result<()> {
    for &v in stored {
        let value = v * factor;
        if !(value.is_finite() && value / factor == v) {
            return Err(fault(
                file,
                "a point its scaling exponent does not keep exactly",
                "",
            ));
        }
    }
    Ok(())
}

/// The bytes each row takes: its `td` values of `w` bytes each, bare or padded to a whole number of [`ROW_BLOCK`]
/// bytes, whichever makes `rows` rows fill `len` bytes exactly.
pub(super) fn row_bytes(td: usize, w: usize, rows: usize, len: usize) -> Option<usize> {
    let row = td.checked_mul(w)?;
    let padded = row.div_ceil(ROW_BLOCK).checked_mul(ROW_BLOCK)?;
    [row, padded]
        .into_iter()
        .find(|&r| rows.checked_mul(r) == Some(len))
}

pub(super) fn decode_fid(
    kind: FidKind,
    file: File<'_>,
    acqus: Option<&Read<'_>>,
    indirect: &[&Read<'_>],
    acqu: Option<&[u8]>,
    mode: Option<AcquisitionMode>,
) -> Result<(Fid, Layout)> {
    let data = file.data;
    let name = match kind {
        FidKind::Fid => "fid",
        FidKind::Ser => "ser",
    };
    let acqus = &acqus
        .ok_or_else(|| {
            fault(
                name,
                "an acquired signal with no acqus the reader reads",
                "",
            )
        })?
        .params;
    let storage = acqus.storage("BYTORDA", "DTYPA", "NC")?;
    let mode = mode.ok_or_else(|| fault("acqus", "a missing parameter", "AQ_mod"))?;
    let mut rows = 1usize;
    if kind == FidKind::Ser {
        if indirect.is_empty() {
            return Err(fault("ser", "a ser with no acqu2s the reader reads", ""));
        }
        for p in indirect {
            rows = rows
                .checked_mul(p.params.required_count("TD")?)
                .ok_or_else(|| fault("ser", "a row count that overflows", ""))?;
        }
    }
    if rows == 0 {
        return Err(fault(name, "zero rows", ""));
    }
    let w = width(storage.number_type);
    let mut td = acqus.required_count("TD")?;
    let mut td_source = TdSource::Acqus;
    if td == 0 {
        let foreground = acqu
            .and_then(|b| Params::read("acqu", b).ok())
            .and_then(|p| p.count("TD").ok().flatten())
            .filter(|&n| n > 0 && row_bytes(n, w, rows, data.len()).is_some());
        match foreground {
            Some(n) => {
                td = n;
                td_source = TdSource::Acqu;
            }
            None => {
                return Err(fault(
                    "acqus",
                    "a TD of 0, and no acqu TD that fits the file",
                    &format!("{} bytes", data.len()),
                ));
            }
        }
    }
    if mode.complex() && td % 2 != 0 {
        return Err(fault(
            "acqus",
            "an odd TD for complex points (AQ_mod 1 or 3)",
            "",
        ));
    }
    let row_bytes = row_bytes(td, w, rows, data.len()).ok_or_else(|| {
        fault(
            name,
            "a size other than the rows and points acqus declares",
            &format!("{} bytes, {rows} rows of TD {td}", data.len()),
        )
    })?;

    let stored = decode_samples(data, storage.byte_order, storage.number_type)?;
    let mut complex = Vec::new();
    let mut real = Vec::new();
    let mut layout = Layout::new(file.index);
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
        layout.field(start, start + row, FieldKind::Measured);
        if data[start + row..start + row_bytes].iter().any(|&b| b != 0) {
            return Err(fault(
                name,
                "bytes other than zero after a row's TD values",
                "",
            ));
        }
        layout.field(start + row, start + row_bytes, FieldKind::Structure);
    }
    let (points, points_per_row) = if mode.complex() {
        (Points::Complex(complex), td / 2)
    } else {
        (Points::Real(real), td)
    };
    Ok((
        Fid {
            kind,
            storage,
            td,
            td_source,
            rows,
            points_per_row,
            row_bytes,
            points,
            file: file.index,
        },
        layout,
    ))
}

/// The part along each axis a processed spectrum's file name gives, such as `[Real, Imaginary]` for `2ri`, or None
/// when `name` is not one.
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

/// The processing in `pdata/<procno>`, or None when it has no `procs` the reader reads. Its spectra, `title` and
/// further proc files are taken from `folder`; those it cannot read are refused there. Fails for a parameter file
/// [`Read::finish`] fails for.
pub(super) fn processing(
    folder: &mut Folder<'_>,
    procno: u32,
    parameter_files: &mut Vec<ParameterFile>,
    map: &mut Map,
) -> Result<Option<Processing>> {
    let dir = format!("pdata/{procno}/");
    let names: Vec<String> = folder
        .files
        .keys()
        .filter_map(|k| k.strip_prefix(&dir))
        .filter(|n| !n.contains('/'))
        .map(ToOwned::to_owned)
        .collect();
    let spectrum_names: Vec<String> = names
        .iter()
        .filter(|n| spectrum_parts(n).is_some())
        .cloned()
        .collect();
    let no_procs = |folder: &mut Folder<'_>, reason: &str| {
        for name in spectrum_names
            .iter()
            .map(String::as_str)
            .chain(["proc2s", "proc3s", "title"])
        {
            if let Some(file) = folder.take(&format!("{dir}{name}")) {
                folder.refuse(file, &fault("pdata", reason, ""));
            }
        }
    };
    let procs_path = format!("{dir}procs");
    if !folder.files.contains_key(&procs_path) {
        if !spectrum_names.is_empty() {
            no_procs(folder, "a processed spectrum with no procs");
        }
        return Ok(None);
    }
    let checked = read_params_at(folder, &procs_path, "procs").map(|r| {
        let axis = r
            .params
            .storage("BYTORDP", "DTYPP", "NC_proc")
            .and_then(|s| Ok((s, processing_axis(&r)?)));
        (r, axis)
    });
    let (procs, storage, first) = match checked {
        Some((r, Ok((storage, axis)))) => (r, storage, axis),
        Some((r, Err(e))) => {
            folder.refuse(r.file, &e);
            no_procs(
                folder,
                "a processed spectrum whose procs the reader refuses",
            );
            return Ok(None);
        }
        None => {
            no_procs(
                folder,
                "a processed spectrum whose procs the reader refuses",
            );
            return Ok(None);
        }
    };
    let mut reads = vec![("procs", procs)];
    let mut axes = vec![first];
    for name in ["proc2s", "proc3s"] {
        if axes.len() < 2 && name == "proc3s" {
            break;
        }
        let Some(r) = read_params_at(folder, &format!("{dir}{name}"), name) else {
            break;
        };
        match processing_axis(&r) {
            Ok(axis) => {
                axes.push(axis);
                reads.push((name, r));
            }
            Err(e) => {
                folder.refuse(r.file, &e);
                break;
            }
        }
    }
    let title = folder.take(&format!("{dir}title")).and_then(|f| {
        let mut layout = Layout::new(f.index);
        let encoding = Encoding::detect(f.data);
        let slot = layout.text(f.data, 0, f.data.len(), encoding).map(TextSlot);
        map.commit(layout, f.data);
        slot
    });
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
                    "",
                )
            })
            .and_then(|a| decode_spectrum(name, file, storage, a, parts));
        match decoded {
            Ok(s) => {
                let mut layout = Layout::new(file.index);
                layout.field(0, file.data.len(), FieldKind::Measured);
                map.commit(layout, file.data);
                spectra.push(s);
            }
            Err(e) => folder.refuse(file, &e),
        }
    }
    let checked_axes = spectra.iter().map(|s| s.parts.len()).max().unwrap_or(0);
    for (i, (name, r)) in reads.into_iter().enumerate() {
        let checked: &[&str] = match (i < checked_axes, i) {
            (false, _) => &[],
            (true, 0) => &["SI", "BYTORDP", "DTYPP"],
            (true, _) => &["SI"],
        };
        parameter_files.push(r.finish(name, Some(procno), checked, map)?);
    }
    Ok(Some(Processing {
        procno,
        title,
        storage,
        axes,
        spectra,
    }))
}

/// Decodes a processed spectrum of `axes.len()` dimensions, stored as submatrices of `XDIM` points along each axis,
/// the submatrices in row-major order with F1 slowest, each submatrix's points in row-major order.
pub(super) fn decode_spectrum(
    name: &str,
    file: File<'_>,
    storage: Storage,
    axes: &[ProcessingAxis],
    parts: Vec<Part>,
) -> Result<Spectrum> {
    let data = file.data;
    let shape: Vec<usize> = axes.iter().rev().map(|a| a.si).collect();
    let block: Vec<usize> = axes.iter().rev().map(|a| a.submatrix).collect();
    let total = shape
        .iter()
        .try_fold(1usize, |acc, &n| acc.checked_mul(n))
        .ok_or_else(|| fault(name, "a size that overflows", ""))?;
    if total.checked_mul(width(storage.number_type)) != Some(data.len()) {
        return Err(fault(
            name,
            "a size other than the SI points its proc files declare",
            &format!("{} bytes, shape {shape:?}", data.len()),
        ));
    }
    let stored = decode_samples(data, storage.byte_order, storage.number_type)?;
    check_scaling(&stored, storage.factor(), name)?;
    let values = untile(&stored, &shape, &block);
    Ok(Spectrum {
        parts,
        shape,
        values,
        file: file.index,
    })
}

/// `file`, the points of submatrices of `block` points per axis, in row-major order of `shape` (slowest axis first).
/// The submatrices come in row-major order of the grid they tile, slowest axis first, as nmrglue's
/// `bruker.reorder_submatrix` reads them, and the points within each in row-major order.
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
