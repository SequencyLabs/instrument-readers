//! PyO3 wrappers for Agilent MassHunter runs, worklists and profile scans.

use pyo3::prelude::*;
use sequency_instruments::masshunter::{
    self, MassHunterRun, MassHunterScan, MassHunterWorklistRow,
};

use crate::formats::Packed;
use crate::{f64_bytes, packed, py_result};

/// Parses Agilent MassHunter `MSScan.bin` and calibration files into ordered MS1 profile scans.
#[pyfunction]
#[pyo3(signature = (msscan_bin, msscan_xsd, msts_xml=None, masscal_bin=None, default_masscal_xml=None))]
pub fn masshunter_profile_scans(
    py: Python<'_>,
    msscan_bin: &[u8],
    msscan_xsd: &[u8],
    msts_xml: Option<&[u8]>,
    masscal_bin: Option<&[u8]>,
    default_masscal_xml: Option<&[u8]>,
) -> PyResult<Vec<MassHunterScan>> {
    py_result(py.detach(|| {
        masshunter::parse_profile_scans(
            msscan_bin,
            msscan_xsd,
            msts_xml,
            masscal_bin,
            default_masscal_xml,
        )
    }))
}

/// Reads a MassHunter run from the XML files inside its `AcqData/`.
#[pyfunction]
#[pyo3(signature = (sample_info=None, contents=None, devices=None, msts=None, acq_method=None))]
pub fn masshunter_read_run(
    py: Python<'_>,
    sample_info: Option<&[u8]>,
    contents: Option<&[u8]>,
    devices: Option<&[u8]>,
    msts: Option<&[u8]>,
    acq_method: Option<&[u8]>,
) -> PyResult<MassHunterRun> {
    py_result(py.detach(|| masshunter::read_run(sample_info, contents, devices, msts, acq_method)))
}

/// Reads each injection a MassHunter worklist (`.wkl`) lists, and the login that ran it.
#[pyfunction]
pub fn masshunter_read_worklist(
    py: Python<'_>,
    content: &[u8],
) -> PyResult<(Vec<MassHunterWorklistRow>, String)> {
    py_result(py.detach(|| masshunter::read_worklist(content)))
}

/// One polarity's binned MassHunter scans: `rt` and `mz` as little-endian `f64` bytes, and `intensity` as
/// little-endian `f32` bytes, `len(rt)` rows of `len(mz)`.
#[pyclass(get_all)]
pub struct MassHunterTraces {
    pub polarity: String,
    pub rt: Packed,
    pub mz: Packed,
    pub intensity: Packed,
}

/// Bins a MassHunter run's profile scans onto one m/z axis, reading `MSProfile.bin` a chunk at a time: read each
/// range `wanted` names and `feed` it the bytes, then `finish`.
#[pyclass]
pub struct MassHunterBinner {
    binner: Option<masshunter::MassHunterBinner>,
}

#[pymethods]
impl MassHunterBinner {
    /// A binner for `scans`, which `masshunter_profile_scans` gives. Raises `ValueError` for a bin width that is not
    /// positive, or scans out of order.
    #[new]
    fn new(
        py: Python<'_>,
        scans: Vec<PyRef<'_, MassHunterScan>>,
        max_rows: usize,
        bin_width: f64,
        max_mz: f64,
        chunk: u64,
    ) -> PyResult<Self> {
        let scans = scans
            .into_iter()
            .map(|s| MassHunterScan::clone(&s))
            .collect();
        Ok(Self {
            binner: Some(py_result(py.detach(|| {
                masshunter::MassHunterBinner::new(scans, max_rows, bin_width, max_mz, chunk)
            }))?),
        })
    }

    /// The `(start, length)` of `MSProfile.bin` the next scans need, or `None` when reading is done.
    fn wanted(&self) -> Option<(u64, u64)> {
        self.binner
            .as_ref()
            .and_then(masshunter::MassHunterBinner::wanted)
    }

    /// Bins the scans the bytes of the range `wanted` named hold. Raises `ValueError` for a segment that does not
    /// decode.
    fn feed(&mut self, py: Python<'_>, chunk: &[u8]) -> PyResult<()> {
        let Some(binner) = self.binner.as_mut() else {
            return Ok(());
        };
        py_result(py.detach(|| binner.feed(chunk)))
    }

    /// Each polarity's traces, in the order its first scan comes.
    fn finish(&mut self, py: Python<'_>) -> PyResult<Vec<MassHunterTraces>> {
        let Some(binner) = self.binner.take() else {
            return Ok(Vec::new());
        };
        py.detach(|| binner.finish())
            .into_iter()
            .map(|t| {
                Ok(MassHunterTraces {
                    polarity: t.polarity,
                    rt: f64_bytes(py, &t.rt)?.unbind(),
                    mz: f64_bytes(py, &t.mz)?.unbind(),
                    intensity: packed(py, &t.intensity, f32::to_le_bytes)?.unbind(),
                })
            })
            .collect()
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MassHunterScan>()?;
    m.add_class::<MassHunterRun>()?;
    m.add_class::<MassHunterWorklistRow>()?;
    m.add_class::<MassHunterTraces>()?;
    m.add_class::<MassHunterBinner>()?;
    m.add_function(wrap_pyfunction!(masshunter_profile_scans, m)?)?;
    m.add_function(wrap_pyfunction!(masshunter_read_run, m)?)?;
    m.add_function(wrap_pyfunction!(masshunter_read_worklist, m)?)?;
    Ok(())
}
