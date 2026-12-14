use pyo3::{
    buffer::PyBuffer,
    exceptions::{PyKeyError, PyValueError},
    prelude::*,
    types::{IntoPyDict, PyBytes, PyDict, PyMemoryView},
};
use sequency_instruments::{openlab, written as w};

const SOURCE: &str = env!("SEQUENCY_INSTRUMENTS_SOURCE");

pyo3::create_exception!(sequency_instruments, WrittenRefused, PyValueError);
fn error(e: w::Error) -> PyErr {
    match e {
        w::Error::Refused(reason) => WrittenRefused::new_err(reason.to_string()),
        w::Error::MissingMember(key) => PyKeyError::new_err(key),
        w::Error::Instrument(e) => crate::py_error(&e),
        _ => PyValueError::new_err(e.to_string()),
    }
}
fn buffer(py: Python<'_>, data: &Bound<'_, PyAny>) -> PyResult<pyo3_bytes::PyBytes> {
    let view = PyMemoryView::from(data)?;
    let buffer = PyBuffer::<u8>::get(&view)?;
    if buffer.readonly() && buffer.strides() == [1] && !data.is_instance_of::<PyMemoryView>() {
        view.extract::<pyo3_bytes::PyBytes>()
    } else {
        Ok(buffer.to_vec(py)?.into())
    }
}
type ShippedFile<'py> = (String, Bound<'py, PyAny>, Option<Bound<'py, PyAny>>);
#[pyfunction]
fn written_changed(py: Python<'_>, files: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let files: Vec<ShippedFile<'_>> = files.extract()?;
    let held = files
        .iter()
        .map(|(_, lab, copy)| {
            Ok((
                buffer(py, lab)?,
                copy.as_ref().map(|c| buffer(py, c)).transpose()?,
            ))
        })
        .collect::<PyResult<Vec<_>>>()?;
    let shipped: Vec<_> = files
        .iter()
        .zip(&held)
        .map(|((path, _, _), (lab, copy))| w::measure::Shipped {
            path,
            lab: lab.as_slice(),
            copy: copy.as_ref().map(|c| c.as_slice()),
        })
        .collect();
    py.detach(|| w::measure::changed(&shipped)).map_err(error)
}
#[pyfunction]
fn written_measured(
    py: Python<'_>,
    files: &Bound<'_, PyAny>,
    path: &str,
) -> PyResult<Option<Vec<u8>>> {
    let files: Vec<(String, Vec<u8>)> = files.extract()?;
    let held: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(p, d)| (p.as_str(), d.as_slice()))
        .collect();
    py.detach(|| w::measure::measured(&held, path))
        .map(|m| m.map(|d| d.to_vec()))
        .map_err(error)
}
#[pyfunction]
fn written_measuring_formats() -> Vec<&'static str> {
    w::Format::ALL
        .into_iter()
        .filter(|f| f.measures())
        .map(w::Format::name)
        .collect()
}
#[pyfunction]
fn written_formats() -> Vec<(&'static str, &'static [&'static str])> {
    w::Format::ALL.map(|f| (f.name(), f.ends())).to_vec()
}
type Bundle = Vec<(String, Py<PyBytes>)>;
fn refs<'a>(py: Python<'a>, files: &'a Bundle) -> Vec<(&'a str, &'a [u8])> {
    files
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_bytes(py)))
        .collect()
}
#[pyfunction]
fn written_format(paths: &Bound<'_, PyAny>) -> PyResult<Option<&'static str>> {
    let py = paths.py();
    let paths: Vec<(String, Option<Py<PyBytes>>)> = paths.extract()?;
    let files: Vec<_> = paths
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_ref().map(|b| b.as_bytes(py))))
        .collect();
    Ok(py.detach(|| w::format_of(&files).map(w::Format::name)))
}
fn by_path<T: Send>(
    py: Python<'_>,
    paths: Vec<String>,
    classify: fn(&[&str]) -> Vec<Option<T>>,
    name: fn(T) -> &'static str,
) -> PyResult<Bound<'_, PyDict>> {
    let found = py.detach(|| classify(&paths.iter().map(String::as_str).collect::<Vec<_>>()));
    paths
        .into_iter()
        .zip(found.into_iter().map(|k| k.map(name)))
        .into_py_dict(py)
}
#[pyfunction]
fn written_kinds(py: Python<'_>, paths: Vec<String>) -> PyResult<Bound<'_, PyDict>> {
    by_path(py, paths, w::roles, w::Role::as_str)
}
#[pyfunction]
fn written_contents(py: Python<'_>, paths: Vec<String>) -> PyResult<Bound<'_, PyDict>> {
    by_path(py, paths, w::contents, w::Content::as_str)
}
type Value<'a> = (&'a [u8], &'a [u8], &'a [u8], Option<usize>);
#[pyfunction]
fn written_values<'a>(
    py: Python<'_>,
    format: &str,
    path: &str,
    data: &'a [u8],
) -> PyResult<Vec<Value<'a>>> {
    let format = format.parse().map_err(error)?;
    Ok(py
        .detach(|| w::read(format, path, data))
        .map_err(error)?
        .into_iter()
        .map(|v| (v.before, v.value, v.after, v.at))
        .collect())
}

#[pyfunction]
fn written_unpack(files: &Bound<'_, PyAny>) -> PyResult<Vec<(String, Vec<u8>)>> {
    let py = files.py();
    let files = files.extract()?;
    let bundle = refs(py, &files);
    py.detach(|| w::unpack(&bundle)).map_err(error)
}
#[pyfunction]
fn written_pack<'py>(py: Python<'py>, files: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let files = files.extract()?;
    let bundle = refs(py, &files);
    let packed = py.detach(|| w::pack(&bundle)).map_err(error)?;
    let out = PyDict::new(py);
    for (p, data) in packed {
        out.set_item(p, PyBytes::new(py, &data))?;
    }
    Ok(out)
}
type Finding = (usize, Vec<u8>);
type Changed = (String, pyo3_bytes::PyBytes);
type Changes = Vec<(String, Option<Changed>, Vec<Finding>)>;

#[pyfunction]
fn written_clean(py: Python<'_>, files: &Bound<'_, PyAny>) -> PyResult<Changes> {
    use sha2::{Digest, Sha256};
    let items: Vec<(String, Bound<'_, PyAny>)> = files.extract()?;
    let buffers = items
        .iter()
        .map(|(_, data)| buffer(py, data))
        .collect::<PyResult<Vec<_>>>()?;
    let raw: Vec<(&str, &[u8])> = items
        .iter()
        .zip(&buffers)
        .map(|((path, _), b)| (path.as_str(), b.as_slice()))
        .collect();
    py.detach(|| {
        Ok(w::clean(&raw)?
            .into_iter()
            .map(|file| {
                let (path, original) = raw[file.index];
                let change = file.changed.filter(|v| v.as_slice() != original).map(|v| {
                    let sha = Sha256::digest(&v)
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    (sha, v.into())
                });
                let taken = file.taken.into_iter().map(|f| (f.at, f.value)).collect();
                (path.to_owned(), change, taken)
            })
            .collect())
    })
    .map_err(error)
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("WRITTEN_SOURCE", SOURCE)?;
    m.add("DEPLOYED", env!("SEQUENCY_DEPLOYED"))?;
    m.add("SYSTEM_LOGINS", openlab::SYSTEM_LOGINS)?;
    m.add("WrittenRefused", m.py().get_type::<WrittenRefused>())?;
    for (name, refusal) in [
        ("WRITTEN_DAMAGED", w::Refusal::Damaged),
        ("WRITTEN_UNREADABLE", w::Refusal::Unreadable),
        ("WRITTEN_UNMEASURED", w::Refusal::Unmeasured),
        ("WRITTEN_NO_READER", w::Refusal::NoReader),
        ("WRITTEN_TOO_TIGHT", w::Refusal::TooTight),
    ] {
        m.add(name, refusal.to_string())?;
    }
    for (name, value) in [
        ("WRITTEN_PARSED", w::Role::Parsed.as_str()),
        ("WRITTEN_SIGNAL", w::Role::Signal.as_str()),
        ("WRITTEN_REPORT", w::Role::Report.as_str()),
        ("WRITTEN_TEXT", w::Content::Text.as_str()),
        ("WRITTEN_BINARY", w::Content::Binary.as_str()),
        ("WRITTEN_REPORTS", w::REPORTS),
    ] {
        m.add(name, value)?;
    }
    m.add_function(wrap_pyfunction!(written_formats, m)?)?;
    m.add_function(wrap_pyfunction!(written_format, m)?)?;
    m.add_function(wrap_pyfunction!(written_kinds, m)?)?;
    m.add_function(wrap_pyfunction!(written_contents, m)?)?;
    m.add_function(wrap_pyfunction!(written_changed, m)?)?;
    m.add_function(wrap_pyfunction!(written_clean, m)?)?;
    m.add_function(wrap_pyfunction!(written_measured, m)?)?;
    m.add_function(wrap_pyfunction!(written_measuring_formats, m)?)?;
    m.add_function(wrap_pyfunction!(written_values, m)?)?;
    m.add_function(wrap_pyfunction!(written_unpack, m)?)?;
    m.add_function(wrap_pyfunction!(written_pack, m)?)?;
    Ok(())
}
