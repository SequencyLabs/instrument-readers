use std::collections::{BTreeMap, BTreeSet};

use pyo3::prelude::*;
use pyo3::types::PyBytes;
use sequency_instruments::{Polarity, VendorFormat, andi, bruker, chromeleon, thermo, waters};

use crate::{Peak, PyRanges, Trace, f64_bytes, packed, py_result};

pub(crate) type Packed = Py<PyBytes>;

parsers! {
    chromeleon_parse_header(content: &[u8]) -> chromeleon::ChromeleonHeader = chromeleon::parse_header;
    thermo_parse_run_head(data: &[u8]) -> thermo::ThermoFile = thermo::parse_run_head;
    thermo_parse_sequence(data: &[u8]) -> thermo::ThermoFile = thermo::parse_sequence;
}

#[pyclass(get_all)]
#[derive(Clone)]
pub struct AndiDataset {
    pub sample_name: Option<String>,
    pub operator_name: Option<String>,
    pub source_file_reference: Option<String>,
    pub detection_method_name: Option<String>,
    pub injection_date_time_stamp: Option<String>,
    pub acquired_at: Option<String>,
    pub sampling_interval_s: Option<f64>,
    pub peaks: Vec<Peak>,
    pub traces: Vec<Trace>,
}

#[pyfunction]
pub fn andi_parse_cdf(py: Python<'_>, data: &[u8]) -> PyResult<AndiDataset> {
    let ds = py_result(py.detach(|| andi::parse_cdf(data)))?;
    Ok(AndiDataset {
        sample_name: ds.sample_name,
        operator_name: ds.operator_name,
        source_file_reference: ds.source_file_reference,
        detection_method_name: ds.detection_method_name,
        injection_date_time_stamp: ds.injection_date_time_stamp,
        acquired_at: ds.acquired_at,
        sampling_interval_s: ds.sampling_interval_s,
        peaks: ds.peaks.into_iter().map(Into::into).collect(),
        traces: ds.traces,
    })
}

#[pyfunction]
#[pyo3(signature = (peaklist_xml=None, procs=None, data_1r=None, acqus=None, max_peaks=50))]
pub fn bruker_extract_peaks(
    py: Python<'_>,
    peaklist_xml: Option<&[u8]>,
    procs: Option<&[u8]>,
    data_1r: Option<&[u8]>,
    acqus: Option<&[u8]>,
    max_peaks: usize,
) -> PyResult<Vec<bruker::BrukerPeak>> {
    py_result(py.detach(|| {
        bruker::extract_peaks(
            peaklist_xml,
            bruker::Experiment {
                acqus,
                procs,
                data_1r,
                title: None,
            },
            max_peaks,
        )
    }))
}

#[pyfunction]
#[pyo3(signature = (intrng, procs, data_1r, acqus=None))]
pub fn bruker_extract_integrals(
    py: Python<'_>,
    intrng: &[u8],
    procs: &[u8],
    data_1r: &[u8],
    acqus: Option<&[u8]>,
) -> PyResult<Vec<bruker::BrukerIntegral>> {
    py_result(py.detach(|| {
        bruker::extract_integrals(
            intrng,
            bruker::Experiment {
                acqus,
                procs: Some(procs),
                data_1r: Some(data_1r),
                title: None,
            },
        )
    }))
}

#[pyfunction]
#[pyo3(signature = (ppm, signal, max_peaks=50))]
pub fn nmr_prominent_peaks(
    py: Python<'_>,
    ppm: Vec<f64>,
    signal: Vec<f64>,
    max_peaks: usize,
) -> Vec<bruker::BrukerPeak> {
    py.detach(move || bruker::extract_peaks_from_xy(&ppm, &signal, max_peaks))
}

#[pyfunction]
pub fn chromeleon_signal_name(py: Python<'_>, data: &[u8]) -> Option<String> {
    py.detach(|| chromeleon::signal_name(data))
}

#[pyfunction]
pub fn chromeleon_logins(py: Python<'_>, cmd: &[u8]) -> BTreeSet<String> {
    py.detach(|| chromeleon::logins(cmd))
}

#[pyclass(get_all)]
pub struct ThermoScans {
    pub minutes: Packed,
    pub tic: Packed,
    pub offsets: Packed,
    pub data_offset: u64,
}

#[pyclass(get_all)]
pub struct ThermoPeaks {
    pub mz: Packed,
    pub intensity: Packed,
}

#[pyfunction]
pub fn thermo_scans(
    py: Python<'_>,
    head: &[u8],
    read: &Bound<'_, PyAny>,
) -> PyResult<Option<ThermoScans>> {
    let mut ranges = PyRanges::new(VendorFormat::ThermoRaw, usize::MAX, read, None);
    let found = thermo::read_scans(head, &mut ranges);
    let Some((s, data_offset)) = ranges.result(found)? else {
        return Ok(None);
    };
    Ok(Some(ThermoScans {
        minutes: f64_bytes(py, &s.minutes)?.unbind(),
        tic: f64_bytes(py, &s.tic)?.unbind(),
        offsets: packed(py, &s.offsets, u64::to_le_bytes)?.unbind(),
        data_offset,
    }))
}

#[pyfunction]
pub fn thermo_scan_peaks(
    py: Python<'_>,
    read: &Bound<'_, PyAny>,
    data_offset: u64,
    packet_offset: u64,
) -> PyResult<ThermoPeaks> {
    let mut ranges = PyRanges::new(VendorFormat::ThermoRaw, usize::MAX, read, None);
    let found = thermo::read_scan_peaks(&mut ranges, data_offset, packet_offset);
    let peaks = ranges.result(found)?;
    Ok(ThermoPeaks {
        mz: f64_bytes(py, &peaks.mz)?.unbind(),
        intensity: f64_bytes(py, &peaks.intensity)?.unbind(),
    })
}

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
    m.add_class::<AndiDataset>()?;
    m.add_class::<bruker::BrukerPeak>()?;
    m.add_class::<bruker::BrukerIntegral>()?;
    m.add_class::<chromeleon::ChromeleonInjection>()?;
    m.add_class::<chromeleon::ChromeleonSequence>()?;
    m.add_class::<chromeleon::ChromeleonHeader>()?;
    m.add_class::<thermo::ThermoRow>()?;
    m.add_class::<thermo::ThermoFile>()?;
    m.add_class::<ThermoScans>()?;
    m.add_class::<ThermoPeaks>()?;
    m.add_class::<WatersUvChannel>()?;
    m.add_class::<WatersPolarityRun>()?;
    add_parsers(m)?;
    m.add_function(wrap_pyfunction!(andi_parse_cdf, m)?)?;
    m.add_function(wrap_pyfunction!(bruker_extract_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(bruker_extract_integrals, m)?)?;
    m.add_function(wrap_pyfunction!(nmr_prominent_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(chromeleon_signal_name, m)?)?;
    m.add_function(wrap_pyfunction!(chromeleon_logins, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_scans, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_scan_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(waters_read_polarities, m)?)?;
    crate::masshunter::register(m)?;
    crate::mnova::register(m)?;
    Ok(())
}
