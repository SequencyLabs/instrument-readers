//! Python adaptation of the byte-oriented cleaning API.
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
/// One file `written_changed` checks: its lab path and bytes, the path the cleaner read it under and what it read, its
/// clean copy, if any, and each text field the cleaner translated in it, as (offset in the masked copy, what it was,
/// its English).
type ShippedFile<'py> = (
    String,
    Bound<'py, PyAny>,
    String,
    Bound<'py, PyAny>,
    Option<Bound<'py, PyAny>>,
    Vec<(usize, Vec<u8>, Vec<u8>)>,
);
/// The lab paths of an artifact's files whose clean copy fails its check (`measure::changed`), given each as a
/// `ShippedFile`. Raises `WrittenRefused` when a reader cannot read a lab's file masking changed, or a translation is
/// not of a text field its reader locates.
#[pyfunction]
fn written_changed(py: Python<'_>, files: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let files: Vec<ShippedFile<'_>> = files.extract()?;
    let held = files
        .iter()
        .map(|(_, lab, _, input, copy, _)| {
            Ok((
                buffer(py, lab)?,
                buffer(py, input)?,
                copy.as_ref().map(|c| buffer(py, c)).transpose()?,
            ))
        })
        .collect::<PyResult<Vec<_>>>()?;
    let shipped: Vec<_> = files
        .iter()
        .zip(&held)
        .map(
            |((lab_path, _, path, _, _, translated), (lab, input, copy))| w::measure::Shipped {
                lab_path,
                lab: lab.as_slice(),
                path,
                input: input.as_slice(),
                copy: copy.as_ref().map(|c| c.as_slice()),
                translated: translated
                    .iter()
                    .map(|(at, was, english)| w::measure::Translated {
                        at: *at,
                        was,
                        english,
                    })
                    .collect(),
            },
        )
        .collect();
    py.detach(|| w::measure::changed(&shipped)).map_err(error)
}
/// Where each text field of a file sits that its reader locates and the cleaner keeps as written (`written::texts`),
/// as `(start, end, escape_depth)` byte offsets in `data`, the file in UTF-8.
#[pyfunction]
fn written_texts(
    py: Python<'_>,
    format: &str,
    path: &str,
    data: &Bound<'_, PyAny>,
) -> PyResult<Vec<(usize, usize, u8)>> {
    let data = buffer(py, data)?;
    py.detach(|| w::texts(format, path, data.as_slice()))
        .map_err(error)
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
/// What a file at `path` is to format `format`'s reader, whatever other files sit beside it.
#[pyfunction]
fn written_kind(format: &str, path: &str) -> PyResult<Option<&'static str>> {
    Ok(w::format_named(format)
        .map_err(error)?
        .kind(&path.to_lowercase()))
}
/// The encoding format `format` declares for a text file at `path`, or None when it declares none.
#[pyfunction]
fn written_text_encoding(format: &str, path: &str) -> PyResult<Option<&'static str>> {
    Ok(w::format_named(format).map_err(error)?.text_encoding(path))
}
/// A text file of format `format` at `path` as the cleaner reads it, in UTF-8 from the encoding the format declares
/// (`as_utf8`), or `data` itself when it is UTF-8 already or binary.
#[pyfunction]
fn written_utf8<'py>(
    py: Python<'py>,
    format: &str,
    path: &str,
    data: &[u8],
) -> PyResult<Bound<'py, PyBytes>> {
    let f = w::format_named(format).map_err(error)?;
    let decoded = py.detach(|| w::as_utf8(f, path, data)).map_err(error)?;
    Ok(PyBytes::new(
        py,
        decoded.as_ref().map_or(data, |d| d.utf8.as_slice()),
    ))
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
/// Why a cleaning run holds every artifact of format `format`, when it does (`Format::held`).
#[pyfunction]
fn written_held(format: &str) -> PyResult<Option<&'static str>> {
    Ok(w::format_named(format).map_err(error)?.held())
}
/// The lowercase paths of the files beside a signal file of `format` at `path` that its layout is checked against
/// (`signal::needs`).
#[pyfunction]
fn written_signal_needs(format: &str, path: &str) -> Vec<String> {
    w::signal::needs(format, path)
}
/// Where the signal file of `format` at `path`, holding `data`, first departs from its layout, as the cause a hold
/// gives, or None when every byte fits (`signal::misfit`). `files` are the files beside it that it needs, as (path,
/// bytes) pairs. The file is borrowed, not copied, when it is immutable bytes (`buffer`).
#[pyfunction]
fn written_signal_misfit(
    py: Python<'_>,
    format: &str,
    path: &str,
    data: &Bound<'_, PyAny>,
    files: &Bound<'_, PyAny>,
) -> PyResult<Option<String>> {
    let data = buffer(py, data)?;
    let files: Vec<(String, Vec<u8>)> = files.extract()?;
    Ok(py.detach(|| {
        let files: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(p, b)| (p.as_str(), b.as_slice()))
            .collect();
        w::signal::misfit(format, path, data.as_slice(), &files).map(|m| m.to_string())
    }))
}
#[pyfunction]
fn written_contents(py: Python<'_>, paths: Vec<String>) -> PyResult<Bound<'_, PyDict>> {
    let contents = py.detach(|| w::contents(&paths.iter().map(String::as_str).collect::<Vec<_>>()));
    paths.into_iter().zip(contents).into_py_dict(py)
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
/// Each path of an artifact a release can ship, by the lab's, under our own names (`own_names::own_paths`), or why
/// none can: (cause, paths).
type Unnamed = (&'static str, Vec<String>);
type OwnPaths = (Option<Vec<(String, String)>>, Option<Unnamed>);
#[pyfunction]
fn own_names_paths(py: Python<'_>, paths: Vec<String>) -> OwnPaths {
    let found = py
        .detach(move || {
            w::own_names::own_paths(&paths.iter().map(String::as_str).collect::<Vec<_>>())
        })
        .map_err(|e| (e.cause, e.paths));
    match found {
        Ok(names) => (Some(names), None),
        Err(e) => (None, Some(e)),
    }
}
/// Each of `files` under its own name (`own_names::renamed`): its new path, its new bytes or None when the names it
/// gives others are as they were, and each (at, old, new) where it changed.
type RenamedFile = (
    String,
    Option<pyo3_bytes::PyBytes>,
    Vec<(usize, usize, usize)>,
);
#[pyfunction]
fn own_names_renamed(
    py: Python<'_>,
    files: &Bound<'_, PyAny>,
    names: Vec<(String, String)>,
) -> PyResult<Vec<RenamedFile>> {
    let items: Vec<(String, Bound<'_, PyAny>)> = files.extract()?;
    let buffers = items
        .iter()
        .map(|(_, d)| buffer(py, d))
        .collect::<PyResult<Vec<_>>>()?;
    let raw: Vec<(&str, &[u8])> = items
        .iter()
        .zip(&buffers)
        .map(|((p, _), b)| (p.as_str(), b.as_slice()))
        .collect();
    Ok(py.detach(move || {
        w::own_names::renamed(&raw, &names)
            .into_iter()
            .map(|r| {
                let data = match r.data {
                    std::borrow::Cow::Owned(v) => Some(v.into()),
                    std::borrow::Cow::Borrowed(_) => None,
                };
                (
                    r.path,
                    data,
                    r.edits.into_iter().map(|e| (e.at, e.old, e.new)).collect(),
                )
            })
            .collect()
    }))
}
type Changed = (String, pyo3_bytes::PyBytes);
type Changes = Vec<(String, Option<Changed>, Vec<Finding>)>;

#[pyclass(frozen)]
struct FileCleaner {
    cleaner: w::Cleaner,
}

#[pymethods]
impl FileCleaner {
    #[new]
    fn new(py: Python<'_>, words: &Bound<'_, PyAny>) -> PyResult<Self> {
        let words: Vec<Bound<'_, PyString>> = words.extract()?;
        let mut codecs = std::collections::HashMap::new();
        for (codec, writers) in [
            ("utf-8", &["utf-8"][..]),
            ("utf-16-le", &["utf-16-le"]),
            ("utf-16-be", &["utf-16-be"]),
            ("gbk", &["gbk", "gb18030"]),
        ] {
            let mut patterns: Vec<w::Pattern> = Vec::with_capacity(words.len());
            for word in &words {
                let ascii = word.to_str().is_ok_and(str::is_ascii);
                let mut written = false;
                for &encoding in writers {
                    match word.call_method1("encode", (encoding,)) {
                        Ok(bytes) => {
                            let bytes: Vec<u8> = bytes.extract()?;
                            written = true;
                            if !patterns.iter().any(|(b, _)| *b == bytes) {
                                patterns.push((bytes, ascii));
                            }
                        }
                        Err(err) if err.is_instance_of::<PyUnicodeEncodeError>(py) => {}
                        Err(err) => return Err(err),
                    }
                }
                if !written && codec == "gbk" {
                    return Err(pyo3::exceptions::PyValueError::new_err(format!(
                        "neither GBK nor GB18030 writes the name {}",
                        word.repr()?
                    )));
                }
            }
            codecs.insert(codec, w::Words::new(patterns));
        }
        Ok(Self {
            cleaner: w::Cleaner(codecs),
        })
    }

    /// Content-addressed copies of the parsed files that changed, with findings for each kept path.
    /// Read-only exporters must keep their backing storage immutable while the GIL is released.
    fn changes(&self, py: Python<'_>, files: &Bound<'_, PyAny>) -> PyResult<Changes> {
        use ring::digest::{SHA256, digest};
        let items: Vec<(String, Bound<'_, PyAny>)> = files.extract()?;
        let buffers = items
            .iter()
            .map(|(_, data)| buffer(py, data))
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

    /// Each of `paths` a release would ship that holds a catalog number's shape or one of the words
    /// (`own_names::named`).
    fn named(&self, py: Python<'_>, paths: Vec<String>) -> Vec<String> {
        let none = w::Words::new(Vec::new());
        let words = self.cleaner.0.get("utf-8").unwrap_or(&none);
        py.detach(move || {
            w::own_names::named(&paths.iter().map(String::as_str).collect::<Vec<_>>(), words)
        })
    }
}

fn findings(taken: Vec<w::Found>) -> Vec<Finding> {
    taken.into_iter().map(|f| (f.at, f.value, f.word)).collect()
}

impl FileCleaner {
    fn clean(&self, py: Python<'_>, raw: &w::Files<'_>) -> PyResult<Vec<w::CleanFile>> {
        py.detach(|| self.cleaner.files(raw)).map_err(error)
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<FileCleaner>()?;
    m.add("RUN_MIN", w::RUN_MIN)?;
    m.add("WRITTEN_SOURCE", SOURCE)?;
    m.add("DEPLOYED", env!("SEQUENCY_DEPLOYED"))?;
    m.add("SYSTEM_LOGINS", openlab::SYSTEM_LOGINS)?;
    m.add("WrittenRefused", m.py().get_type::<WrittenRefused>())?;
    for (name, value) in [
        ("CLEAN_UNPLACED", w::UNPLACED),
        ("CLEAN_UNMASKED", w::UNMASKED),
        ("CLEAN_UNLOCATED", w::UNLOCATED),
        ("CLEAN_UNDECODED", w::UNDECODED),
        ("CLEAN_UNDECLARED", w::UNDECLARED),
        ("CLEAN_KEPT_NAME", w::KEPT_NAME),
        ("CLEAN_KEPT_CHINESE", w::KEPT_CHINESE),
        ("CLEAN_UNTYPED", w::UNTYPED),
        ("WRITTEN_DAMAGED", w::DAMAGED),
        ("WRITTEN_UNREADABLE", w::UNREADABLE),
        ("WRITTEN_UNMEASURED", w::measure::UNMEASURED),
        ("WRITTEN_MISTRANSLATED", w::measure::MISTRANSLATED),
        ("WRITTEN_NO_READER", w::NO_READER),
        ("WRITTEN_MNOVA_INCOMPLETE", w::MNOVA_INCOMPLETE),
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
    m.add_function(wrap_pyfunction!(own_names_paths, m)?)?;
    m.add_function(wrap_pyfunction!(own_names_renamed, m)?)?;
    m.add("OWN_NAMES_KIND_CHANGED", w::own_names::KIND_CHANGED)?;
    m.add("OWN_NAMES_SHARED", w::own_names::SHARED)?;
    m.add_function(wrap_pyfunction!(written_formats, m)?)?;
    m.add_function(wrap_pyfunction!(written_format, m)?)?;
    m.add_function(wrap_pyfunction!(written_kinds, m)?)?;
    m.add_function(wrap_pyfunction!(written_held, m)?)?;
    m.add_function(wrap_pyfunction!(written_signal_needs, m)?)?;
    m.add_function(wrap_pyfunction!(written_signal_misfit, m)?)?;
    m.add_function(wrap_pyfunction!(written_kind, m)?)?;
    m.add_function(wrap_pyfunction!(written_text_encoding, m)?)?;
    m.add_function(wrap_pyfunction!(written_contents, m)?)?;
    m.add_function(wrap_pyfunction!(written_changed, m)?)?;
    m.add_function(wrap_pyfunction!(written_texts, m)?)?;
    m.add_function(wrap_pyfunction!(written_measured, m)?)?;
    m.add_function(wrap_pyfunction!(written_measuring_formats, m)?)?;
    m.add_function(wrap_pyfunction!(written_utf8, m)?)?;
    m.add_function(wrap_pyfunction!(written_encodings, m)?)?;
    m.add_function(wrap_pyfunction!(written_place, m)?)?;
    m.add_function(wrap_pyfunction!(written_values, m)?)?;
    m.add_function(wrap_pyfunction!(written_unpack, m)?)?;
    m.add_function(wrap_pyfunction!(written_pack, m)?)?;
    Ok(())
}
