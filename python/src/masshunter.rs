use pyo3::prelude::*;
use sequency_instruments::masshunter::{
    self, MassHunterRun, MassHunterScan, MassHunterWorklistRow,
};

use sequency_instruments::Polarity;

use crate::formats::Packed;
use crate::{f64_bytes, packed, py_result};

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

#[pyfunction]
#[pyo3(signature = (sample_info=None, contents=None, devices=None, msts=None, acq_method=None))]
pub fn masshunter_parse_run(
    py: Python<'_>,
    sample_info: Option<&[u8]>,
    contents: Option<&[u8]>,
    devices: Option<&[u8]>,
    msts: Option<&[u8]>,
    acq_method: Option<&[u8]>,
) -> PyResult<MassHunterRun> {
    py_result(py.detach(|| masshunter::parse_run(sample_info, contents, devices, msts, acq_method)))
}

#[pyfunction]
pub fn masshunter_parse_worklist(
    py: Python<'_>,
    content: &[u8],
) -> PyResult<(Vec<MassHunterWorklistRow>, String)> {
    py_result(py.detach(|| masshunter::parse_worklist(content).map(|w| (w.rows, w.operator))))
}

#[pyclass(get_all)]
pub struct MassHunterTraces {
    pub polarity: Polarity,
    pub rt: Packed,
    pub mz: Packed,
    pub intensity: Packed,
}

#[pyclass]
pub struct MassHunterBinner {
    binner: Option<masshunter::MassHunterBinner>,
}

#[pymethods]
impl MassHunterBinner {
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

    fn wanted(&self) -> Option<(u64, u64)> {
        self.binner
            .as_ref()
            .and_then(masshunter::MassHunterBinner::wanted)
    }

    fn feed(&mut self, py: Python<'_>, chunk: &[u8]) -> PyResult<()> {
        let Some(binner) = self.binner.as_mut() else {
            return Ok(());
        };
        py_result(py.detach(|| binner.feed(chunk)))
    }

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
    m.add_function(wrap_pyfunction!(masshunter_parse_run, m)?)?;
    m.add_function(wrap_pyfunction!(masshunter_parse_worklist, m)?)?;
    Ok(())
}
