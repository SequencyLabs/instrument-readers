macro_rules! parsers {
    ($($name:ident($arg:ident: $ty:ty $(, $opt:ident: $opt_ty:ty = $default:literal)?) -> $out:ty = $parse:path;)*) => {
        $(
            #[pyfunction]
            #[pyo3(signature = ($arg $(, $opt = $default)?))]
            fn $name(py: Python<'_>, $arg: $ty $(, $opt: $opt_ty)?) -> PyResult<$out> {
                py_result(py.detach(|| $parse($arg $(, $opt)?)))
            }
        )*

        fn add_parsers(m: &Bound<'_, PyModule>) -> PyResult<()> {
            $(m.add_function(wrap_pyfunction!($name, m)?)?;)*
            Ok(())
        }
    };
}

mod formats;
mod masshunter;
mod mnova;
mod written;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::PyBytes;
use sequency_instruments::{
    Error, GradientStep, InstrumentMethod, InstrumentReading, Kind, Peak, Trace, VendorFormat,
    bruker, ole, openlab, shimadzu,
};

pub(crate) fn py_result<T>(res: sequency_instruments::Result<T>) -> PyResult<T> {
    res.map_err(|e| py_error(&e))
}

pub(crate) fn py_error(err: &Error) -> PyErr {
    if !matches!(
        err,
        Error::Invalid {
            format: VendorFormat::MestReNova,
            kind: Kind::Corrupt,
            ..
        }
    ) {
        return PyValueError::new_err(err.to_string());
    }
    Python::attach(|py| {
        match py
            .import("zlib")
            .and_then(|m| m.getattr("error"))
            .and_then(|cls| cls.call1((err.to_string(),)))
        {
            Ok(exc) => PyErr::from_value(exc),
            Err(e) => e,
        }
    })
}

pub(crate) fn packed<'py, T: Copy + Sync, const N: usize>(
    py: Python<'py>,
    values: &[T],
    encode: fn(T) -> [u8; N],
) -> PyResult<Bound<'py, PyBytes>> {
    PyBytes::new_with(py, values.len() * N, |buf| {
        py.detach(|| {
            for (chunk, &value) in buf.as_chunks_mut::<N>().0.iter_mut().zip(values) {
                *chunk = encode(value);
            }
        });
        Ok(())
    })
}

pub(crate) fn f64_bytes<'py>(py: Python<'py>, values: &[f64]) -> PyResult<Bound<'py, PyBytes>> {
    packed(py, values, f64::to_le_bytes)
}

#[pyfunction]
fn detect(filename: Option<&str>, data: &[u8]) -> &'static str {
    sequency_instruments::detect(filename, data).as_str()
}

#[pyfunction]
fn read(py: Python<'_>, filename: Option<&str>, data: &[u8]) -> PyResult<InstrumentReading> {
    py_result(py.detach(|| sequency_instruments::read(filename, data)))
}

#[pyfunction]
fn read_files(files: &Bound<'_, PyAny>) -> PyResult<InstrumentReading> {
    let held: Vec<(String, PyBackedBytes)> = files.extract()?;
    let refs: Vec<(&str, &[u8])> = held.iter().map(|(p, d)| (p.as_str(), &**d)).collect();
    py_result(
        files
            .py()
            .detach(|| sequency_instruments::read_files(&refs)),
    )
}

#[pyfunction]
fn export<'py>(
    reading: &Bound<'py, InstrumentReading>,
    stamp_id: &str,
    origin: &str,
    owner: &str,
) -> PyResult<Vec<(String, Bound<'py, PyBytes>)>> {
    let bad = |e: &dyn std::fmt::Display| PyValueError::new_err(e.to_string());
    let id = stamp_id.parse().map_err(|e| bad(&e))?;
    let stamp = sequency_instruments::export::Stamp::new(id, origin, owner).map_err(|e| bad(&e))?;
    let py = reading.py();
    let reading = reading.get();
    let files = py
        .detach(|| sequency_instruments::export::write(reading, &stamp))
        .map_err(|e| bad(&e))?;
    Ok(files
        .into_iter()
        .map(|f| (f.name, PyBytes::new(py, &f.bytes)))
        .collect())
}

parsers! {
    shimadzu_parse_run(data: &[u8]) -> shimadzu::ShimadzuRun = shimadzu::parse_run;
    bruker_parse_acqus(text: &str) -> bruker::AcqusParams = bruker::parse_acqus;
    openlab_parse_acaml(acaml: &[u8]) -> openlab::AcamlResultSet = openlab::parse_acaml;
}

#[pyfunction(signature = (size, read, prefetch=None))]
fn shimadzu_chromatograms_ranged(
    py: Python<'_>,
    size: usize,
    read: &Bound<'_, PyAny>,
    prefetch: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<Trace>> {
    let mut ranges = PyRanges::new(VendorFormat::Ole2, size, read, prefetch);
    let traces = py.detach(|| shimadzu::chromatograms_ranged(&mut ranges));
    ranges.result(traces)
}

pub(crate) struct PyRanges<'a> {
    format: VendorFormat,
    size: usize,
    read: &'a Py<PyAny>,
    prefetch: Option<&'a Py<PyAny>>,
    error: Option<PyErr>,
}

impl<'a> PyRanges<'a> {
    pub(crate) fn new(
        format: VendorFormat,
        size: usize,
        read: &'a Bound<'_, PyAny>,
        prefetch: Option<&'a Bound<'_, PyAny>>,
    ) -> Self {
        Self {
            format,
            size,
            read: read.as_unbound(),
            prefetch: prefetch.map(Bound::as_unbound),
            error: None,
        }
    }

    pub(crate) fn result<T>(self, res: sequency_instruments::Result<T>) -> PyResult<T> {
        match self.error {
            Some(error) => Err(error),
            None => py_result(res),
        }
    }

    fn call<T>(
        &mut self,
        f: impl FnOnce(Python<'_>) -> PyResult<T>,
    ) -> sequency_instruments::Result<T> {
        Python::attach(f).map_err(|e| {
            self.error = Some(e);
            std::io::Error::other("range read failed").into()
        })
    }
}

impl ole::ReadAt for PyRanges<'_> {
    type Bytes = PyBackedBytes;

    fn file_len(&self) -> usize {
        self.size
    }

    fn read_at(&mut self, start: usize, len: usize) -> sequency_instruments::Result<PyBackedBytes> {
        let read = self.read;
        let bytes: PyBackedBytes =
            self.call(|py| Ok(read.call1(py, (start, len))?.extract(py)?))?;
        if bytes.len() == len {
            return Ok(bytes);
        }
        Err(Error::invalid(
            self.format,
            Kind::Truncated {
                need: len,
                have: bytes.len(),
            },
        )
        .at(start))
    }

    fn prefetch(&mut self, extents: &[(usize, usize)]) -> sequency_instruments::Result<()> {
        let Some(prefetch) = self.prefetch else {
            return Ok(());
        };
        self.call(|py| prefetch.call1(py, (extents.to_vec(),)).map(drop))
    }
}

#[pymodule(name = "sequency_instruments")]
fn sequency_instruments_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<GradientStep>()?;
    m.add_class::<InstrumentMethod>()?;
    m.add_class::<Peak>()?;
    m.add_class::<Trace>()?;
    m.add_class::<InstrumentReading>()?;
    m.add_class::<shimadzu::ShimadzuRun>()?;
    m.add_class::<bruker::AcqusParams>()?;
    m.add_class::<openlab::OpenLabInjection>()?;
    m.add_class::<openlab::AcamlResultSet>()?;
    m.add_function(wrap_pyfunction!(detect, m)?)?;
    m.add_function(wrap_pyfunction!(read, m)?)?;
    m.add_function(wrap_pyfunction!(read_files, m)?)?;
    m.add_function(wrap_pyfunction!(export, m)?)?;
    m.add_function(wrap_pyfunction!(shimadzu_chromatograms_ranged, m)?)?;
    add_parsers(m)?;
    written::register(m)?;
    formats::register(m)?;
    Ok(())
}
