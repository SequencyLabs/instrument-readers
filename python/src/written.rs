//! Python adaptation of the byte-oriented cleaning API.
use pyo3::{
    buffer::PyBuffer,
    exceptions::{PyKeyError, PyValueError},
    prelude::*,
    types::{IntoPyDict, PyBytes, PyDict, PyMemoryView},
};
use sequency_instruments::{openlab, written as w};

/// A hash of what decides how the cleaner masks a file in Rust, which `build.rs` takes at build
/// time: the `sequency-instruments` crate and this bridge.
const SOURCE: &str = env!("SEQUENCY_INSTRUMENTS_SOURCE");

pyo3::create_exception!(sequency_instruments, WrittenRefused, PyValueError);
fn error(e: w::Error) -> PyErr {
    match e {
        w::Error::Refused(reason) => WrittenRefused::new_err(reason),
        w::Error::MissingMember(key) => PyKeyError::new_err(key),
        w::Error::Instrument(e) => crate::py_error(&e),
        _ => PyValueError::new_err(e.to_string()),
    }
}
/// The bytes of a Python buffer, borrowed when it is immutable bytes and copied otherwise.
fn buffer(py: Python<'_>, data: &Bound<'_, PyAny>) -> PyResult<pyo3_bytes::PyBytes> {
    let view = PyMemoryView::from(data)?;
    let buffer = PyBuffer::<u8>::get(&view)?;
    if buffer.readonly() && buffer.strides() == [1] && !data.is_instance_of::<PyMemoryView>() {
        view.extract::<pyo3_bytes::PyBytes>()
    } else {
        Ok(buffer.to_vec(py)?.into())
    }
}
/// One file `written_changed` checks: its lab path and bytes, and its clean copy, if any.
type ShippedFile<'py> = (String, Bound<'py, PyAny>, Option<Bound<'py, PyAny>>);
/// The lab paths of an artifact's files whose clean copy fails its check (`measure::changed`), given each as a
/// `ShippedFile`. Raises `WrittenRefused` when a reader cannot read a lab's file masking changed.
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
/// What the reader of `files`' format measures in the file at `path`, as `written_changed` compares a lab's file
/// with its copy, or None when it measures no file there.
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
/// Each format whose reader measures a file it parses.
#[pyfunction]
fn written_measuring_formats() -> Vec<&'static str> {
    w::formats()
        .iter()
        .filter(|f| f.measures())
        .map(|f| f.name)
        .collect()
}
type Format = (&'static str, &'static [&'static str]);
#[pyfunction]
fn written_formats() -> Vec<Format> {
    w::formats().iter().map(|f| (f.name, f.ends)).collect()
}
type Bundle = Vec<(String, Py<PyBytes>)>;
fn refs<'a>(py: Python<'a>, files: &'a Bundle) -> w::Files<'a> {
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
    Ok(py.detach(|| w::format_of(&files).map(|f| f.name)))
}
#[pyfunction]
fn written_kinds(py: Python<'_>, paths: Vec<String>) -> PyResult<Bound<'_, PyDict>> {
    let kinds = py.detach(|| w::kinds(&paths.iter().map(String::as_str).collect::<Vec<_>>()));
    paths.into_iter().zip(kinds).into_py_dict(py)
}
#[pyfunction]
fn written_contents(py: Python<'_>, paths: Vec<String>) -> PyResult<Bound<'_, PyDict>> {
    let contents = py.detach(|| w::contents(&paths.iter().map(String::as_str).collect::<Vec<_>>()));
    paths.into_iter().zip(contents).into_py_dict(py)
}
type Value<'a> = (&'a [u8], &'a [u8], &'a [u8], Option<usize>, bool);
#[pyfunction]
fn written_values<'a>(
    py: Python<'_>,
    format: &str,
    path: &str,
    data: &'a [u8],
) -> PyResult<Vec<Value<'a>>> {
    Ok(py
        .detach(|| w::read(format, path, data))
        .map_err(error)?
        .into_iter()
        .map(|v| (v.before, v.value, v.after, v.at, v.personal))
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

/// Each parsed file of an artifact, by its path, with the content address and bytes of its clean copy when masking its
/// person fields changed it (`written::clean`), and each person field it took out, as (offset, bytes). Read-only
/// exporters must keep their backing storage immutable while the GIL is released.
#[pyfunction]
fn written_clean(py: Python<'_>, files: &Bound<'_, PyAny>) -> PyResult<Changes> {
    use ring::digest::{SHA256, digest};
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
                    let sha = data_encoding::HEXLOWER.encode(digest(&SHA256, &v).as_ref());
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
    for (name, value) in [
        ("CLEAN_UNPLACED", w::UNPLACED),
        ("CLEAN_UNMASKED", w::UNMASKED),
        ("WRITTEN_DAMAGED", w::DAMAGED),
        ("WRITTEN_UNREADABLE", w::UNREADABLE),
        ("WRITTEN_UNMEASURED", w::measure::UNMEASURED),
        ("WRITTEN_NO_READER", w::NO_READER),
        ("WRITTEN_PARSED", w::PARSED),
        ("WRITTEN_SIGNAL", w::SIGNAL),
        ("WRITTEN_REPORT", w::REPORT),
        ("WRITTEN_TEXT", w::TEXT),
        ("WRITTEN_BINARY", w::BINARY),
        ("WRITTEN_REPORTS", w::REPORTS),
        ("WRITTEN_TOO_TIGHT", w::TOO_TIGHT),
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
