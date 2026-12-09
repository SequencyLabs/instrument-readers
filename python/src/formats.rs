//! Format-specific PyO3 wrappers for ANDI, Chromeleon, OMNIC, UV text, Thermo Finnigan, and Waters MassLynx.

use std::collections::{BTreeMap, BTreeSet};

use pyo3::prelude::*;
use pyo3::types::PyBytes;
use sequency_instruments::{andi, bruker, chromeleon, omnic, thermo, uvspe, uvtext, waters};

use crate::{Peak, Trace, f64_bytes, packed, py_result};

/// Little-endian bytes Python reads with `np.frombuffer`.
pub(crate) type Packed = Py<PyBytes>;

/// Parsed ANDI Chromatography netCDF-3 dataset.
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

/// Parses an ANDI Chromatography netCDF-3 `.cdf` buffer.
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
        peaks: ds.peaks.into_iter().map(|p| p.into_peak()).collect(),
        traces: ds.traces.into_iter().map(Into::into).collect(),
    })
}

/// Parses compact numeric 1D NMR peaks from Bruker `pdata/1/peaklist.xml`, stripping all text attributes.
#[pyfunction]
#[pyo3(signature = (data, max_peaks=50))]
pub fn bruker_parse_peaklist_xml(
    py: Python<'_>,
    data: &[u8],
    max_peaks: usize,
) -> PyResult<Vec<bruker::BrukerPeak>> {
    py_result(py.detach(|| bruker::parse_peaklist_xml(data, max_peaks)))
}

/// Extracts compact numeric 1D NMR peaks from a Bruker dataset, preferring `peaklist.xml` and falling back
/// to prominent peaks over `procs` + `1r`.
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
    py_result(py.detach(|| bruker::extract_peaks(peaklist_xml, procs, data_1r, acqus, max_peaks)))
}

/// Extracts normalized baseline-subtracted integration regions from Bruker `pdata/1/intrng` over `procs` + `1r`.
#[pyfunction]
#[pyo3(signature = (intrng, procs, data_1r, acqus=None))]
pub fn bruker_extract_integrals(
    py: Python<'_>,
    intrng: &[u8],
    procs: &[u8],
    data_1r: &[u8],
    acqus: Option<&[u8]>,
) -> PyResult<Vec<bruker::BrukerIntegral>> {
    py_result(py.detach(|| bruker::extract_integrals(intrng, procs, data_1r, acqus)))
}

/// Extracts top prominent positive NMR peaks from a 1D `(ppm, signal)` trace, normalized to relative intensity.
#[pyfunction]
#[pyo3(signature = (ppm, signal, max_peaks=50))]
#[expect(clippy::needless_pass_by_value)]
pub fn nmr_prominent_peaks(
    py: Python<'_>,
    ppm: Vec<f64>,
    signal: Vec<f64>,
    max_peaks: usize,
) -> Vec<bruker::BrukerPeak> {
    py.detach(|| bruker::extract_peaks_from_xy(&ppm, &signal, max_peaks))
}

/// Extracts the channel name from a Thermo Chromeleon `SignHdr` buffer.
#[pyfunction]
pub fn chromeleon_signal_name(py: Python<'_>, data: &[u8]) -> Option<String> {
    py.detach(|| chromeleon::signal_name(data))
}

/// Decodes a Thermo Chromeleon `SignHdr` `.raw` signal into `(minutes, values)` as little-endian `f64` bytes.
#[pyfunction]
pub fn chromeleon_decode_signal<'py>(
    py: Python<'py>,
    data: &[u8],
) -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyBytes>)> {
    let (minutes, values) = py_result(py.detach(|| chromeleon::decode_signal(data)))?;
    Ok((f64_bytes(py, &minutes)?, f64_bytes(py, &values)?))
}

/// Reads the sequences and injections of a Chromeleon `header.xml`.
#[pyfunction]
pub fn chromeleon_read_header(
    py: Python<'_>,
    content: &[u8],
) -> PyResult<chromeleon::ChromeleonHeader> {
    py_result(py.detach(|| chromeleon::read_header(content)))
}

/// The logins a Chromeleon sequence file (`.cmd`) prints in the clear.
#[pyfunction]
pub fn chromeleon_logins(py: Python<'_>, cmd: &[u8]) -> BTreeSet<String> {
    py.detach(|| chromeleon::logins(cmd))
}

/// Parsed Thermo Nicolet OMNIC `.spa` spectrum, its arrays as little-endian `f64` bytes.
#[pyclass(get_all)]
pub struct OmnicSpectrum {
    pub wavenumbers: Packed,
    pub intensities: Packed,
    pub title: String,
    pub y_unit: Option<String>,
    pub acquired_epoch_secs: u32,
}

/// Parses only the header metadata of an OMNIC `.spa` spectrum buffer.
#[pyfunction]
pub fn omnic_parse_header(py: Python<'_>, data: &[u8]) -> PyResult<omnic::OmnicHeader> {
    py_result(py.detach(|| omnic::parse_header(data)))
}

/// Parses a Thermo Nicolet OMNIC `.spa` spectrum buffer.
#[pyfunction]
pub fn omnic_parse_spa(py: Python<'_>, data: &[u8]) -> PyResult<OmnicSpectrum> {
    let s = py_result(py.detach(|| omnic::parse_spa(data)))?;
    Ok(OmnicSpectrum {
        wavenumbers: f64_bytes(py, &s.wavenumbers)?.unbind(),
        intensities: f64_bytes(py, &s.intensities)?.unbind(),
        title: s.title,
        y_unit: s.y_unit,
        acquired_epoch_secs: s.acquired_epoch_secs,
    })
}

/// Extracts compact numeric infrared absorption peaks from an OMNIC `.spa` buffer.
#[pyfunction]
#[pyo3(signature = (data, max_peaks=15))]
pub fn omnic_peaks(
    py: Python<'_>,
    data: &[u8],
    max_peaks: usize,
) -> PyResult<Vec<omnic::OmnicPeak>> {
    py_result(py.detach(|| omnic::extract_peaks(data, max_peaks)))
}

/// Parses the strictly ASCII acquisition date and clock time from a UV `.spe`/`.sp2`/`.sp3`/`.sp4` buffer.
#[pyfunction]
pub fn uvspe_parse_header(py: Python<'_>, data: &[u8]) -> PyResult<uvspe::UvSpeHeader> {
    py_result(py.detach(|| uvspe::parse_header(data)))
}

/// Extracts top-N λ_max absorbance peaks from a UV `.spe`/`.sp2`/`.sp3`/`.sp4` buffer.
#[pyfunction]
#[pyo3(signature = (data, max_peaks=10))]
pub fn uvspe_peaks(py: Python<'_>, data: &[u8], max_peaks: usize) -> PyResult<Vec<uvtext::UvPeak>> {
    py_result(py.detach(|| uvspe::extract_peaks(data, max_peaks)))
}

/// Parsed plain-text UV-Vis tabular export: ascending wavelengths, then each scan's absorbance at every wavelength,
/// scan after scan, as little-endian `f64` bytes.
#[pyclass(get_all)]
pub struct UvTextTable {
    pub wavelengths: Packed,
    pub scans: Packed,
}

/// Parses a plain-text UV-Vis export buffer.
#[pyfunction]
pub fn uvtext_parse(py: Python<'_>, data: &[u8]) -> PyResult<UvTextTable> {
    let t = py_result(py.detach(|| uvtext::parse_uvtext(data)))?;
    Ok(UvTextTable {
        wavelengths: f64_bytes(py, &t.wavelengths)?.unbind(),
        scans: f64_bytes(py, &t.scans.concat())?.unbind(),
    })
}

/// Parses the strictly ASCII mode and acquisition timestamp from a UV `.txt` spectrum export.
#[pyfunction]
pub fn uvtext_parse_txt_header(py: Python<'_>, data: &[u8]) -> PyResult<uvtext::UvTextHeader> {
    py_result(py.detach(|| uvtext::parse_txt_header(data)))
}

/// Extracts `Apex` peak rows from a UV `.sca` peak/valley summary table.
#[pyfunction]
#[pyo3(signature = (data, max_peaks=10))]
pub fn uvtext_sca_peaks(
    py: Python<'_>,
    data: &[u8],
    max_peaks: usize,
) -> PyResult<Vec<uvtext::UvPeak>> {
    py_result(py.detach(|| uvtext::parse_sca_peaks(data, max_peaks)))
}

/// Extracts top-N λ_max absorbance peaks from the first scan of a UV `.all` table.
#[pyfunction]
#[pyo3(signature = (data, max_peaks=10))]
pub fn uvtext_peaks(
    py: Python<'_>,
    data: &[u8],
    max_peaks: usize,
) -> PyResult<Vec<uvtext::UvPeak>> {
    py_result(py.detach(|| uvtext::extract_peaks(data, max_peaks)))
}

/// Decoded Thermo Finnigan scan index entries: minutes and TIC as little-endian `f64` bytes, offsets as `u64`.
#[pyclass(get_all)]
pub struct ThermoScans {
    pub minutes: Packed,
    pub tic: Packed,
    pub offsets: Packed,
    pub data_offset: u64,
}

#[pyfunction]
pub fn thermo_parse_run(py: Python<'_>, data: &[u8]) -> PyResult<thermo::ThermoFile> {
    py_result(py.detach(|| thermo::parse_run(data)))
}

#[pyfunction]
pub fn thermo_parse_run_head(py: Python<'_>, data: &[u8]) -> PyResult<thermo::ThermoFile> {
    py_result(py.detach(|| thermo::parse_run_head(data)))
}

#[pyfunction]
pub fn thermo_parse_sequence(py: Python<'_>, data: &[u8]) -> PyResult<thermo::ThermoFile> {
    py_result(py.detach(|| thermo::parse_sequence(data)))
}

#[pyfunction]
pub fn thermo_ms_header_offset(py: Python<'_>, data: &[u8]) -> PyResult<Option<u64>> {
    py_result(py.detach(|| thermo::ms_header_offset(data)))
}

#[pyfunction]
pub fn thermo_ms_header_ranges(
    py: Python<'_>,
    header_offset: u64,
) -> PyResult<((u64, usize), (u64, usize))> {
    py_result(py.detach(|| thermo::ms_header_ranges(header_offset)))
}

#[pyfunction]
pub fn thermo_decode_scan_range(
    py: Python<'_>,
    bounds: &[u8],
    pointers: &[u8],
) -> PyResult<(u64, usize, u64)> {
    py_result(py.detach(|| thermo::decode_scan_range(bounds, pointers)))
}

#[pyfunction]
pub fn thermo_decode_scan_index(
    py: Python<'_>,
    entries: &[u8],
    data_offset: u64,
) -> PyResult<ThermoScans> {
    let s = py_result(py.detach(|| thermo::decode_scan_index(entries, data_offset)))?;
    Ok(ThermoScans {
        minutes: f64_bytes(py, &s.minutes)?.unbind(),
        tic: f64_bytes(py, &s.tic)?.unbind(),
        offsets: packed(py, &s.offsets, u64::to_le_bytes)?.unbind(),
        data_offset: s.data_offset,
    })
}

#[pyfunction]
pub fn thermo_decode_peak_record(py: Python<'_>, record: &[u8]) -> PyResult<(u32, u32)> {
    py_result(py.detach(|| thermo::decode_peak_record(record)))
}

#[pyfunction]
pub fn thermo_decode_peak_pairs<'py>(
    py: Python<'py>,
    bytes: &[u8],
) -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyBytes>)> {
    let (mz, intensity) = py_result(py.detach(|| thermo::decode_peak_pairs(bytes)))?;
    Ok((f64_bytes(py, &mz)?, f64_bytes(py, &intensity)?))
}

/// Extracts up to `max_ions` strongest background-subtracted ions from a Thermo GC-MS `.raw` buffer.
#[pyfunction]
#[pyo3(signature = (data, max_ions=15))]
pub fn thermo_strongest_ions(
    py: Python<'_>,
    data: &[u8],
    max_ions: usize,
) -> PyResult<Vec<thermo::ThermoIon>> {
    py_result(py.detach(|| thermo::strongest_ions(data, max_ions)))
}

/// One UV channel from a Waters MassLynx `.raw` run, its values as little-endian `f64` bytes.
#[pyclass(get_all)]
pub struct WatersUvChannel {
    pub wavelength: f64,
    pub values: Packed,
}

/// Full 2D MS + UV polarity slice parsed from a Waters MassLynx `.raw` bundle, its arrays as little-endian `f64`
/// bytes, `intensity` row by row of `rt`.
#[pyclass(get_all)]
pub struct WatersPolarityRun {
    pub polarity: String,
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

/// Parses every MS polarity and UV channel from a Waters MassLynx `.raw` file bundle.
#[pyfunction]
#[pyo3(signature = (files, bin_width=0.1, apex_only=false))]
pub fn waters_read_polarities(
    py: Python<'_>,
    files: &Bound<'_, PyAny>,
    bin_width: f64,
    apex_only: bool,
) -> PyResult<BTreeMap<String, WatersPolarityRun>> {
    let files: Vec<(String, pyo3::pybacked::PyBackedBytes)> = files.extract()?;
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_ref()))
        .collect();
    let reader = if apex_only {
        waters::read_plot_spectra
    } else {
        waters::read_polarities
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
                polarity: v.polarity,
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
    m.add_class::<omnic::OmnicHeader>()?;
    m.add_class::<omnic::OmnicPeak>()?;
    m.add_class::<OmnicSpectrum>()?;
    m.add_class::<uvspe::UvSpeHeader>()?;
    m.add_class::<uvtext::UvPeak>()?;
    m.add_class::<uvtext::UvTextHeader>()?;
    m.add_class::<UvTextTable>()?;
    m.add_class::<thermo::ThermoRow>()?;
    m.add_class::<thermo::ThermoFile>()?;
    m.add_class::<thermo::ThermoIon>()?;
    m.add_class::<ThermoScans>()?;
    m.add("THERMO_MAGIC", PyBytes::new(m.py(), thermo::MAGIC))?;
    m.add("THERMO_PEAK_RECORD_LEN", thermo::PEAK_RECORD_LEN)?;
    m.add_class::<WatersUvChannel>()?;
    m.add_class::<WatersPolarityRun>()?;
    m.add_function(wrap_pyfunction!(andi_parse_cdf, m)?)?;
    m.add_function(wrap_pyfunction!(bruker_parse_peaklist_xml, m)?)?;
    m.add_function(wrap_pyfunction!(bruker_extract_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(bruker_extract_integrals, m)?)?;
    m.add_function(wrap_pyfunction!(nmr_prominent_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(chromeleon_signal_name, m)?)?;
    m.add_function(wrap_pyfunction!(chromeleon_decode_signal, m)?)?;
    m.add_function(wrap_pyfunction!(chromeleon_read_header, m)?)?;
    m.add_function(wrap_pyfunction!(chromeleon_logins, m)?)?;
    m.add_function(wrap_pyfunction!(omnic_parse_header, m)?)?;
    m.add_function(wrap_pyfunction!(omnic_parse_spa, m)?)?;
    m.add_function(wrap_pyfunction!(omnic_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(uvspe_parse_header, m)?)?;
    m.add_function(wrap_pyfunction!(uvspe_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(uvtext_parse, m)?)?;
    m.add_function(wrap_pyfunction!(uvtext_parse_txt_header, m)?)?;
    m.add_function(wrap_pyfunction!(uvtext_sca_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(uvtext_peaks, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_parse_run, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_parse_run_head, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_parse_sequence, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_ms_header_offset, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_ms_header_ranges, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_decode_scan_range, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_decode_scan_index, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_decode_peak_record, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_decode_peak_pairs, m)?)?;
    m.add_function(wrap_pyfunction!(thermo_strongest_ions, m)?)?;
    m.add_function(wrap_pyfunction!(waters_read_polarities, m)?)?;
    crate::masshunter::register(m)?;
    crate::mnova::register(m)?;
    Ok(())
}
