import sys
from collections.abc import Callable, Sequence
from typing import Literal

if sys.version_info >= (3, 12):
    from collections.abc import Buffer
else:
    from typing_extensions import Buffer

class GradientStep:
    time_min: float
    b_pct: float
    c_pct: float
    d_pct: float

class InstrumentMethod:
    name: str | None
    column: str | None
    solvents: list[str]
    gradient: list[GradientStep]
    flow_rate_ml_min: float | None
    column_temp_c: float | None
    injection_volume_ul: float | None
    wavelength_nm: float | None
    nucleus: str | None
    frequency_mhz: float | None
    pulse_program: str | None
    scans: int | None
    relaxation_delay_s: float | None

class Peak:
    rt_min: float | None
    area: float | None
    area_pct: float | None
    height: float | None
    compound: str | None
    x: float | None

class Trace:
    label: str
    x_unit: str
    y_unit: str
    points: list[tuple[float, float]]
    points_bytes: bytes

class InstrumentReading:
    technique: str
    vendor_format: str
    acquired_at: str | None
    sample_name: str | None
    instrument: str | None
    method: InstrumentMethod
    peaks: list[Peak]
    traces: list[Trace]

class ShimadzuRun:
    injected: str | None
    sample_name: str | None
    data_file: str | None
    method_file: str | None
    instrument: str
    method: InstrumentMethod
    peaks: list[Peak]

class AcqusParams:
    acquired_at: str | None
    nucleus: str | None
    pulse_program: str | None
    instrument: str | None
    solvent: str | None
    scans: int | None
    relaxation_delay_s: float | None
    sfo1_mhz: float | None
    bf1_mhz: float | None
    sw_h_hz: float | None
    data_path: str | None

class BrukerPeak:
    ppm: float
    intensity: float

class BrukerIntegral:
    from_ppm: float
    to_ppm: float
    area: float

class OpenLabInjection:
    id: str | None
    data_file: str | None
    sample_name: str | None
    sample_type: str | None
    vial: str | None
    instrument: str | None
    acquired_utc: str | None
    method: str | None
    processing_method: str | None
    status: str | None
    result_file: str | None
    injection_volume_ul: float | None

class AcamlResultSet:
    injections: list[OpenLabInjection]
    logins: set[str]

def detect(filename: str | None, data: bytes) -> str: ...
def read(filename: str | None, data: bytes) -> InstrumentReading: ...
def read_files(files: Sequence[tuple[str, bytes]]) -> InstrumentReading: ...
def export(reading: InstrumentReading, stamp_id: str, origin: str, owner: str) -> list[tuple[str, bytes]]: ...
def shimadzu_parse_run(data: bytes) -> ShimadzuRun: ...
def shimadzu_chromatograms_ranged(size: int, read: Callable[[int, int], bytes],
                                  prefetch: Callable[[list[tuple[int, int]]], None] | None = None) -> list[Trace]: ...
def bruker_parse_acqus(text: str) -> AcqusParams: ...
def bruker_extract_peaks(
    peaklist_xml: bytes | None = None,
    procs: bytes | None = None,
    data_1r: bytes | None = None,
    acqus: bytes | None = None,
    max_peaks: int = 50,
) -> list[BrukerPeak]: ...
def bruker_extract_integrals(
    intrng: bytes,
    procs: bytes,
    data_1r: bytes,
    acqus: bytes | None = None,
) -> list[BrukerIntegral]: ...
def nmr_prominent_peaks(ppm: list[float], signal: list[float], max_peaks: int = 50) -> list[BrukerPeak]: ...
def openlab_parse_acaml(acaml: bytes) -> AcamlResultSet: ...

class AndiDataset:
    sample_name: str | None
    operator_name: str | None
    source_file_reference: str | None
    detection_method_name: str | None
    injection_date_time_stamp: str | None
    acquired_at: str | None
    sampling_interval_s: float | None
    peaks: list[Peak]
    traces: list[Trace]

class ChromeleonInjection:
    id: str
    path: str
    sequence: str
    sample_name: str
    injection_type: str
    acquired_at: str | None
    channels: list[str]
    files: list[str]

class ChromeleonSequence:
    path: str
    name: str
    file: str
    methods: list[str]

class ChromeleonHeader:
    host: str
    instrument: str | None
    technique: str | None
    sequences: list[ChromeleonSequence]
    injections: list[ChromeleonInjection]

class ThermoRow:
    sample_name: str
    sample_id: str
    data_file: str
    vial: str
    method: str

class ThermoFile:
    first: str
    second: str
    logins: set[str]
    rows: list[ThermoRow]
    instrument: str | None
    scans: int
    minutes: tuple[float, float] | None

class ThermoScans:
    minutes: bytes
    tic: bytes
    offsets: bytes
    data_offset: int

class ThermoPeaks:
    mz: bytes
    intensity: bytes

class WatersUvChannel:
    wavelength: float
    values: bytes

class WatersPolarityRun:
    polarity: Literal["+", "-"]
    acquired: str | None
    instrument: str | None
    inlet_method: str | None
    ms_method: str | None
    rt: bytes
    mz: bytes
    intensity: bytes
    uv_rt: bytes | None
    uv: list[WatersUvChannel]

class MassHunterScan:
    minutes: float
    polarity: Literal["+", "-"]
    tic: float
    offset: int
    length: int
    points: int
    calibration: list[float]
    flags: int | None

class MassHunterRun:
    sample_name: str | None
    sample_type: str | None
    acquired: str | None
    operator: str
    instrument: str | None
    polarity: Literal["+", "-"] | None
    scans: int

class MassHunterWorklistRow:
    id: str | None
    sample_name: str | None
    data_file: str | None
    sample_type: str | None
    vial: str | None
    method: str | None
    acquired: str | None

class MassHunterTraces:
    polarity: Literal["+", "-"]
    rt: bytes
    mz: bytes
    intensity: bytes

class MassHunterBinner:
    def __init__(self, scans: Sequence[MassHunterScan], max_rows: int, bin_width: float, max_mz: float, chunk: int) -> None: ...
    def wanted(self) -> tuple[int, int] | None: ...
    def feed(self, chunk: bytes) -> None: ...
    def finish(self) -> list[MassHunterTraces]: ...

class MnovaSpectrum:
    dataset: str
    expno: str
    position: int
    acqus: AcqusParams

class MnovaJ2kFrame:
    at: int
    position: int | None
    nucleus: str
    low_hz: float
    mhz: float
    width_hz: float
    low_val: float
    high_val: float
    depth: int
    codestream: bytes

def andi_parse_cdf(data: bytes) -> AndiDataset: ...
def chromeleon_signal_name(data: bytes) -> str | None: ...
def chromeleon_parse_header(content: bytes) -> ChromeleonHeader: ...
def chromeleon_logins(cmd: bytes) -> set[str]: ...
def thermo_parse_run_head(data: bytes) -> ThermoFile: ...
def thermo_parse_sequence(data: bytes) -> ThermoFile: ...
def thermo_scans(head: bytes, read: Callable[[int, int], bytes]) -> ThermoScans | None: ...
def thermo_scan_peaks(read: Callable[[int, int], bytes], data_offset: int, packet_offset: int) -> ThermoPeaks: ...
def waters_read_polarities(files: list[tuple[str, bytes]], bin_width: float = 0.1, apex_only: bool = False) -> dict[Literal["+", "-"], WatersPolarityRun]: ...
def masshunter_profile_scans(
    msscan_bin: bytes,
    msscan_xsd: bytes,
    msts_xml: bytes | None = None,
    masscal_bin: bytes | None = None,
    default_masscal_xml: bytes | None = None,
) -> list[MassHunterScan]: ...
def masshunter_parse_run(
    sample_info: bytes | None = None,
    contents: bytes | None = None,
    devices: bytes | None = None,
    msts: bytes | None = None,
    acq_method: bytes | None = None,
) -> MassHunterRun: ...
def masshunter_parse_worklist(content: bytes) -> tuple[list[MassHunterWorklistRow], str]: ...
def mnova_spectra(content: bytes) -> list[MnovaSpectrum]: ...
def mnova_j2k_frames(content: bytes) -> list[MnovaJ2kFrame]: ...

class WrittenRefused(ValueError): ...
SYSTEM_LOGINS: list[str]
WRITTEN_SOURCE: str
DEPLOYED: str
WRITTEN_DAMAGED: str
WRITTEN_UNREADABLE: str
WRITTEN_UNMEASURED: str
WRITTEN_NO_READER: str
WRITTEN_PARSED: str
WRITTEN_REPORT: str
WRITTEN_SIGNAL: str
WRITTEN_TEXT: str
WRITTEN_BINARY: str
WRITTEN_REPORTS: str
WRITTEN_TOO_TIGHT: str

def written_formats() -> list[tuple[str, list[str]]]: ...
def written_format(paths: Sequence[tuple[str, bytes | None]]) -> str | None: ...
def written_kinds(paths: list[str]) -> dict[str, str | None]: ...
def written_contents(paths: list[str]) -> dict[str, str | None]: ...
def written_changed(files: list[tuple[str, Buffer, Buffer | None]]) -> list[str]: ...
def written_clean(files: Sequence[tuple[str, Buffer]]) -> list[tuple[str, tuple[str, Buffer] | None, list[tuple[int, bytes]]]]: ...
def written_measured(files: list[tuple[str, bytes]], path: str) -> bytes | None: ...
def written_measuring_formats() -> list[str]: ...
def written_values(format: str, path: str, data: bytes) -> list[tuple[bytes, bytes, bytes, int | None]]: ...
def written_unpack(files: list[tuple[str, bytes]]) -> list[tuple[str, bytes]]: ...
def written_pack(files: list[tuple[str, bytes]]) -> dict[str, bytes]: ...
