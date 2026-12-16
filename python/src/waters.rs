use std::collections::BTreeMap;

use pyo3::prelude::*;
use pyo3::types::PyBytes;
use sequency_instruments::{Polarity, waters};

use crate::{f64_bytes, py_result};

pub(crate) type Packed = Py<PyBytes>;

#[pyclass(get_all)]
pub struct WatersUvChannel {
    pub wavelength: f64,
    pub values: Packed,
}

#[pyclass(get_all)]
pub struct WatersPolarityRun {
    pub polarity: Polarity,
    pub acquired: Option<String>,
    pub instrument: Option<String>,
    pub inlet_method: Option<String>,
    pub ms_method: Option<String>,
    pub rt: Packed,
    pub mz: Packed,
    pub intensity: Packed,
    pub uv_rt: Option<Packed>,
    pub uv: Vec<Py<WatersUvChannel>>,
}

#[pyfunction]
#[pyo3(signature = (files, bin_width=0.1, apex_only=false))]
pub fn waters_read_polarities(
    py: Python<'_>,
    files: &Bound<'_, PyAny>,
    bin_width: f64,
    apex_only: bool,
) -> PyResult<BTreeMap<Polarity, WatersPolarityRun>> {
    let files: Vec<(String, pyo3::pybacked::PyBackedBytes)> = files.extract()?;
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_ref()))
        .collect();
    let reader = if apex_only {
        waters::parse_plot_spectra
    } else {
        waters::parse_polarities
    };
    let parsed = py_result(py.detach(|| reader(&refs, bin_width)))?;
    let bytes = |values: &[f64]| f64_bytes(py, values).map(Bound::unbind);
    parsed
        .into_iter()
        .map(|(k, v)| {
            let uv =
                v.uv.iter()
                    .map(|c| {
                        let values = bytes(&c.values)?;
                        Py::new(
                            py,
                            WatersUvChannel {
                                wavelength: c.wavelength,
                                values,
                            },
                        )
                    })
                    .collect::<PyResult<_>>()?;
            let run = WatersPolarityRun {
                polarity: k,
                acquired: v.acquired,
                instrument: v.instrument,
                inlet_method: v.inlet_method,
                ms_method: v.ms_method,
                rt: bytes(&v.rt)?,
                mz: bytes(&v.mz)?,
                intensity: bytes(&v.intensity)?,
                uv_rt: v.uv_rt.as_deref().map(bytes).transpose()?,
                uv,
            };
            Ok((k, run))
        })
        .collect()
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<WatersUvChannel>()?;
    m.add_class::<WatersPolarityRun>()?;
    m.add_function(wrap_pyfunction!(waters_read_polarities, m)?)?;
    Ok(())
}
