//! Python adaptation of the byte-oriented cleaning API.
use crate::Extent;
use pyo3::{
    buffer::PyBuffer,
    exceptions::{PyKeyError, PyUnicodeEncodeError, PyValueError},
    prelude::*,
    types::{IntoPyDict, PyBytes, PyDict, PyInt, PyMemoryView, PyString, PyTuple},
};
use sequency_instruments::{
    openlab,
    written::{self as w, mnova_document as doc},
};

pyo3::create_exception!(sequency_instruments, WrittenRefused, PyValueError);
fn error(e: w::Error) -> PyErr {
    match e {
        w::Error::Refused(reason) => WrittenRefused::new_err(reason),
        w::Error::MissingMember(key) => PyKeyError::new_err(key),
        w::Error::Instrument(e) => crate::py_error(&e),
        _ => PyValueError::new_err(e.to_string()),
    }
}
type Format = (&'static str, &'static [&'static str], u32);
#[pyfunction]
fn written_formats() -> Vec<Format> {
    w::formats()
        .iter()
        .map(|f| (f.name, f.ends, f.version))
        .collect()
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
#[pyfunction]
fn written_names_pass(py: Python<'_>, path: &str, data: &[u8]) -> bool {
    py.detach(|| w::names_pass(path, data))
}
#[pyfunction]
fn written_kept(py: Python<'_>, path: &str, data: &[u8]) -> PyResult<Vec<Extent>> {
    py.detach(|| w::kept(path, data)).map_err(error)
}
#[pyfunction]
fn written_encodings<'py>(
    py: Python<'py>,
    path: &str,
    data: &[u8],
) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(py, py.detach(|| w::encodings(path, data)))
}
#[pyfunction]
fn written_place<'a, 'py>(
    py: Python<'py>,
    path: &'a str,
) -> PyResult<(&'a str, Bound<'py, PyAny>)> {
    let (parent, at) = w::place(path);
    Ok((parent, py.get_type::<PyInt>().call1((at,))?))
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
type EncodedWord = (Vec<u8>, &'static str);
type Finding = (usize, Vec<u8>, Option<EncodedWord>);
type Changed = (String, pyo3_bytes::PyBytes);
type Changes = Vec<(String, Option<Changed>, Vec<Finding>)>;

#[pyclass(frozen)]
struct FileCleaner {
    cleaner: w::Cleaner,
    encoding_errors: std::collections::HashMap<&'static str, PyErr>,
}

#[pymethods]
impl FileCleaner {
    #[new]
    fn new(py: Python<'_>, words: &Bound<'_, PyAny>) -> PyResult<Self> {
        let words: Vec<Bound<'_, PyString>> = words.extract()?;
        let mut codecs = std::collections::HashMap::new();
        let mut encoding_errors = std::collections::HashMap::new();
        for encoding in ["utf-8", "utf-16-le", "utf-16-be", "gbk"] {
            let mut patterns = Vec::with_capacity(words.len());
            for word in &words {
                match word.call_method1("encode", (encoding,)) {
                    Ok(bytes) => {
                        patterns.push((bytes.extract()?, word.to_str().is_ok_and(str::is_ascii)))
                    }
                    Err(err) if err.is_instance_of::<PyUnicodeEncodeError>(py) => {
                        encoding_errors.insert(encoding, err);
                        break;
                    }
                    Err(err) => return Err(err),
                }
            }
            if !encoding_errors.contains_key(encoding) {
                codecs.insert(encoding, w::Words::new(patterns));
            }
        }
        Ok(Self {
            cleaner: w::Cleaner(codecs),
            encoding_errors,
        })
    }

    /// Content-addressed copies of the parsed files that changed, with findings for each kept path.
    /// Read-only exporters must keep their backing storage immutable while the GIL is released.
    fn changes(&self, py: Python<'_>, files: &Bound<'_, PyAny>) -> PyResult<Changes> {
        use ring::digest::{SHA256, digest};
        let items: Vec<(String, Bound<'_, PyAny>)> = files.extract()?;
        let buffers = items
            .iter()
            .map(|(_, data)| {
                let view = PyMemoryView::from(data)?;
                let buffer = PyBuffer::<u8>::get(&view)?;
                if buffer.readonly()
                    && buffer.strides() == [1]
                    && !data.is_instance_of::<PyMemoryView>()
                {
                    view.extract::<pyo3_bytes::PyBytes>()
                } else {
                    Ok(buffer.to_vec(py)?.into())
                }
            })
            .collect::<PyResult<Vec<_>>>()?;
        let raw = items
            .iter()
            .zip(&buffers)
            .map(|((path, _), b)| (path.as_str(), b.as_slice()))
            .collect();
        let cleaned = self.clean(py, &raw)?;
        Ok(py.detach(|| {
            cleaned
                .into_iter()
                .map(|file| {
                    let (path, original) = raw[file.index];
                    let change = file.changed.filter(|v| v.as_slice() != original).map(|v| {
                        let sha = data_encoding::HEXLOWER.encode(digest(&SHA256, &v).as_ref());
                        (sha, v.into())
                    });
                    (path.to_owned(), change, findings(file.taken))
                })
                .collect()
        }))
    }
}

fn findings(taken: Vec<w::Found>) -> Vec<Finding> {
    taken.into_iter().map(|f| (f.at, f.value, f.word)).collect()
}

impl FileCleaner {
    fn clean(&self, py: Python<'_>, raw: &w::Files<'_>) -> PyResult<Vec<w::CleanFile>> {
        py.detach(|| self.cleaner.files(raw)).map_err(|err| {
            if let w::Error::MissingEncoding(e) = err
                && let Some(reason) = self.encoding_errors.get(e)
            {
                return reason.clone_ref(py);
            }
            error(err)
        })
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<FileCleaner>()?;
    m.add("BINARY_MIN", w::BINARY_MIN)?;
    m.add("SYSTEM_LOGINS", openlab::SYSTEM_LOGINS)?;
    m.add("WrittenRefused", m.py().get_type::<WrittenRefused>())?;
    for (name, value) in [
        ("CLEAN_UNPLACED", w::UNPLACED),
        ("CLEAN_UNMASKED", w::UNMASKED),
        ("WRITTEN_DAMAGED", w::DAMAGED),
        ("WRITTEN_UNREADABLE", w::UNREADABLE),
        ("WRITTEN_NO_READER", w::NO_READER),
        ("WRITTEN_PARSED", w::PARSED),
        ("WRITTEN_SIGNAL", w::SIGNAL),
        ("WRITTEN_REPORT", w::REPORT),
        ("WRITTEN_TEXT", w::TEXT),
        ("WRITTEN_BINARY", w::BINARY),
        ("WRITTEN_REPORTS", w::REPORTS),
        ("WRITTEN_UNCLASSIFIED", w::UNCLASSIFIED),
        ("WRITTEN_TOO_TIGHT", w::TOO_TIGHT),
        ("WRITTEN_UNKNOWN_FILE", doc::UNKNOWN_FILE),
        ("WRITTEN_UNPLACED", doc::UNPLACED),
    ] {
        m.add(name, value)?;
    }
    m.add_function(wrap_pyfunction!(written_formats, m)?)?;
    m.add_function(wrap_pyfunction!(written_format, m)?)?;
    m.add_function(wrap_pyfunction!(written_kinds, m)?)?;
    m.add_function(wrap_pyfunction!(written_contents, m)?)?;
    m.add_function(wrap_pyfunction!(written_names_pass, m)?)?;
    m.add_function(wrap_pyfunction!(written_kept, m)?)?;
    m.add_function(wrap_pyfunction!(written_encodings, m)?)?;
    m.add_function(wrap_pyfunction!(written_place, m)?)?;
    m.add_function(wrap_pyfunction!(written_values, m)?)?;
    m.add_function(wrap_pyfunction!(written_unpack, m)?)?;
    m.add_function(wrap_pyfunction!(written_pack, m)?)?;
    Ok(())
}
