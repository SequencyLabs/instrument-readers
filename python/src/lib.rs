//! PyO3 bindings exposing `sequency-instruments` binary parsers to Python.

mod formats;
mod masshunter;
mod mnova;
mod written;

use std::path::Path;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use sequency_instruments::{
    GradientStep, InstrumentMethod, InstrumentReading as RustInstrumentReading, Peak,
    Trace as RustTrace, bruker, ole, openlab, shimadzu,
};

type Extent = (usize, usize);

pub(crate) fn py_result<T>(res: sequency_instruments::Result<T>) -> PyResult<T> {
    res.map_err(|e| py_error(&e))
}

/// A file table stream that does not inflate as `zlib.error`, as zlib raises it, and any other error as `ValueError`.
pub(crate) fn py_error(err: &sequency_instruments::InstrumentError) -> PyErr {
    if !matches!(err, sequency_instruments::InstrumentError::CorruptStream(_)) {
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

/// `values` as one `bytes` of their little-endian encodings, which `np.frombuffer` reads without boxing a number.
pub(crate) fn packed<'py, T: Copy, const N: usize>(
    py: Python<'py>,
    values: &[T],
    encode: fn(T) -> [u8; N],
) -> PyResult<Bound<'py, PyBytes>> {
    PyBytes::new_with(py, values.len() * N, |buf| {
        for (chunk, &value) in buf.as_chunks_mut::<N>().0.iter_mut().zip(values) {
            *chunk = encode(value);
        }
        Ok(())
    })
}

pub(crate) fn f64_bytes<'py>(py: Python<'py>, values: &[f64]) -> PyResult<Bound<'py, PyBytes>> {
    packed(py, values, f64::to_le_bytes)
}

/// Continuous 1D chromatogram or spectrum trace ready for plotting.
#[pyclass(get_all)]
#[derive(Clone)]
pub struct Trace {
    pub label: String,
    pub x_unit: String,
    pub y_unit: String,
    pub points: Vec<(f64, f64)>,
}

#[pymethods]
impl Trace {
    /// The points as little-endian `f64` `(x, y)` pairs.
    #[getter]
    fn points_bytes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        PyBytes::new_with(py, self.points.len() * 16, |buf| {
            for (chunk, &(x, y)) in buf.as_chunks_mut::<16>().0.iter_mut().zip(&self.points) {
                let (left, right) = chunk.split_at_mut(8);
                left.copy_from_slice(&x.to_le_bytes());
                right.copy_from_slice(&y.to_le_bytes());
            }
            Ok(())
        })
    }
}

impl From<RustTrace> for Trace {
    fn from(trace: RustTrace) -> Self {
        let RustTrace {
            label,
            x_unit,
            y_unit,
            points,
        } = trace;
        Self {
            label,
            x_unit,
            y_unit,
            points,
        }
    }
}

/// Unified reading parsed from an analytical instrument run.
#[pyclass(get_all)]
#[derive(Clone)]
pub struct InstrumentReading {
    pub technique: String,
    pub vendor_format: String,
    pub acquired_at: Option<String>,
    pub sample_name: Option<String>,
    pub instrument: Option<String>,
    pub method: InstrumentMethod,
    pub peaks: Vec<Peak>,
    pub traces: Vec<Trace>,
}

impl From<RustInstrumentReading> for InstrumentReading {
    fn from(reading: RustInstrumentReading) -> Self {
        let RustInstrumentReading {
            technique,
            vendor_format,
            acquired_at,
            sample_name,
            instrument,
            method,
            peaks,
            traces,
        } = reading;
        Self {
            technique: technique.as_str().to_owned(),
            vendor_format: vendor_format.as_str().to_owned(),
            acquired_at,
            sample_name,
            instrument,
            method,
            peaks,
            traces: traces.into_iter().map(Into::into).collect(),
        }
    }
}

/// One stream inside an OLE2 compound file and its byte extents.
#[pyclass]
#[derive(Clone)]
pub struct OleStream {
    #[pyo3(get)]
    pub name: String,
    data: Vec<u8>,
    #[pyo3(get)]
    pub extents: Vec<Extent>,
}

#[pymethods]
impl OleStream {
    /// Raw bytes of the OLE2 stream.
    #[getter]
    fn data<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.data)
    }
}

/// Parsed OLE2 compound file layout with all streams and unallocated byte extents.
#[pyclass(get_all)]
#[derive(Clone)]
pub struct OleLayout {
    pub streams: Vec<OleStream>,
    pub unallocated: Vec<Extent>,
}

/// Parses an OLE2 compound file and returns all streams with their byte extents.
#[pyfunction]
fn ole_layout(data: &[u8]) -> PyResult<OleLayout> {
    let parsed = py_result(ole::OleFile::parse(data))?;
    let mut streams = Vec::with_capacity(parsed.streams().len());
    for info in parsed.streams() {
        let bytes = parsed.stream(&info.name).unwrap_or_default().into_owned();
        streams.push(OleStream {
            name: info.name.clone(),
            data: bytes,
            extents: info.extents.clone(),
        });
    }
    Ok(OleLayout {
        streams,
        unallocated: parsed.unallocated().to_vec(),
    })
}

/// Reads a Shimadzu `.lcd` file's run summary without decoding its chromatograms, so a damaged trace does not hide
/// the sample, files, injection time and peaks.
#[pyfunction]
fn shimadzu_read_run(data: &[u8]) -> PyResult<shimadzu::ShimadzuRun> {
    py_result(shimadzu::read_run(data))
}

/// Parses a Shimadzu `.lcm` method file into a unified `InstrumentReading`.
#[pyfunction]
fn shimadzu_read_lcm(data: &[u8]) -> PyResult<InstrumentReading> {
    py_result(shimadzu::read_lcm(data)).map(Into::into)
}

/// Decodes a delta-encoded Shimadzu chromatogram sub-block into little-endian `i64` values.
#[pyfunction]
fn shimadzu_deltas<'py>(py: Python<'py>, sub_block: &[u8]) -> PyResult<Bound<'py, PyBytes>> {
    packed(
        py,
        &py_result(shimadzu::decode_deltas(sub_block))?,
        i64::to_le_bytes,
    )
}

/// Extracts all chromatogram traces from a Shimadzu `.lcd` file.
#[pyfunction]
fn shimadzu_chromatograms(data: &[u8]) -> PyResult<Vec<Trace>> {
    let traces = py_result(shimadzu::chromatograms(data))?;
    Ok(traces.into_iter().map(Into::into).collect())
}

/// Parses Bruker TopSpin `acqus` JCAMP-DX parameters.
#[pyfunction]
fn bruker_parse_acqus(text: &str) -> bruker::AcqusParams {
    bruker::parse_acqus_fields(text)
}

/// Parses Bruker processed `procs` and `1r` files (with optional `acqus`) into an `InstrumentReading`.
#[pyfunction]
#[pyo3(signature = (procs, data_1r, acqus=None))]
fn bruker_read_pdata(
    procs: &[u8],
    data_1r: &[u8],
    acqus: Option<&[u8]>,
) -> PyResult<InstrumentReading> {
    py_result(bruker::read_pdata(acqus, procs, data_1r)).map(Into::into)
}

/// Reads a Bruker TopSpin experiment directory from disk into an `InstrumentReading`.
#[pyfunction]
fn bruker_read_dir(exp_dir: &str) -> PyResult<InstrumentReading> {
    py_result(bruker::read_dir(Path::new(exp_dir))).map(Into::into)
}

/// Parses an Agilent OpenLab `.acaml` XML document into injections and operator logins.
#[pyfunction]
fn openlab_parse_acaml(acaml: &[u8]) -> PyResult<openlab::AcamlResultSet> {
    py_result(openlab::parse_acaml(acaml))
}

/// Reads an Agilent OpenLab `.dx` zipped signal archive into an `InstrumentReading`.
#[pyfunction]
fn openlab_read_dx(dx: &[u8]) -> PyResult<InstrumentReading> {
    py_result(openlab::read_dx(dx)).map(Into::into)
}

/// Extracts integrated peaks from an Agilent OpenLab `.rx` archive.
#[pyfunction]
fn openlab_parse_rx_peaks(rx: &[u8]) -> PyResult<Vec<Peak>> {
    py_result(openlab::parse_rx_peaks(rx))
}

#[pymodule(name = "sequency_instruments")]
fn sequency_instruments_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<GradientStep>()?;
    m.add_class::<InstrumentMethod>()?;
    m.add_class::<Peak>()?;
    m.add_class::<Trace>()?;
    m.add_class::<InstrumentReading>()?;
    m.add_class::<shimadzu::ShimadzuRun>()?;
    m.add_class::<OleStream>()?;
    m.add_class::<OleLayout>()?;
    m.add_class::<bruker::AcqusParams>()?;
    m.add_class::<openlab::OpenLabInjection>()?;
    m.add_class::<openlab::AcamlResultSet>()?;
    m.add_function(wrap_pyfunction!(ole_layout, m)?)?;
    m.add_function(wrap_pyfunction!(shimadzu_read_run, m)?)?;
    m.add_function(wrap_pyfunction!(shimadzu_read_lcm, m)?)?;
    m.add_function(wrap_pyfunction!(shimadzu_deltas, m)?)?;
    m.add_function(wrap_pyfunction!(shimadzu_chromatograms, m)?)?;
    m.add_function(wrap_pyfunction!(bruker_parse_acqus, m)?)?;
    m.add_function(wrap_pyfunction!(bruker_read_pdata, m)?)?;
    m.add_function(wrap_pyfunction!(bruker_read_dir, m)?)?;
    m.add_function(wrap_pyfunction!(openlab_parse_acaml, m)?)?;
    m.add_function(wrap_pyfunction!(openlab_read_dx, m)?)?;
    m.add_function(wrap_pyfunction!(openlab_parse_rx_peaks, m)?)?;
    written::register(m)?;
    formats::register(m)?;
    Ok(())
}
