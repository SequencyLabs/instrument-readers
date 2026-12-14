use pyo3::prelude::*;
use sequency_instruments::mnova::{self, MnovaJ2kFrame, MnovaSpectrum};

use crate::py_result;

#[pyfunction]
pub fn mnova_spectra(py: Python<'_>, content: &[u8]) -> PyResult<Vec<MnovaSpectrum>> {
    py_result(py.detach(|| mnova::parse_spectra(content)))
}

#[pyfunction]
pub fn mnova_j2k_frames(py: Python<'_>, content: &[u8]) -> Vec<MnovaJ2kFrame> {
    py.detach(|| mnova::parse_j2k_frames(content))
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MnovaSpectrum>()?;
    m.add_class::<MnovaJ2kFrame>()?;
    m.add_function(wrap_pyfunction!(mnova_spectra, m)?)?;
    m.add_function(wrap_pyfunction!(mnova_j2k_frames, m)?)?;
    Ok(())
}
