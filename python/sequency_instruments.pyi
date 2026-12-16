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
    polarity: Literal["+", "-"] | None

class Peak:
    rt_min: float | None
    area: float | None
    area_pct: float | None
    height: float | None
    compound: str | None
    x: float | None
    start: float | None
    end: float | None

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
    id: str | None
    data_file: str | None
    sample_type: str | None
    vial: str | None
    status: str | None
    files: list[str]
    logins: list[str]
    runs: list[InstrumentReading]

class Jpeg2000Frame:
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

def detect(filename: str | None, data: bytes) -> str: ...
def read(filename: str | None, data: bytes) -> InstrumentReading: ...
def read_files(files: Sequence[tuple[str, bytes]]) -> InstrumentReading: ...
def read_ranged(filename: str | None, size: int, read: Callable[[int, int], bytes],
                prefetch: Callable[[list[tuple[int, int]]], None] | None = None) -> InstrumentReading: ...
def read_scan(size: int, read: Callable[[int, int], bytes], scan: int) -> Trace: ...
def pick_peaks(x: list[float], y: list[float], max_peaks: int = 50) -> list[Peak]: ...
def jpeg2000_frames(content: bytes) -> list[Jpeg2000Frame]: ...
def export(reading: InstrumentReading, stamp_id: str, origin: str, owner: str) -> list[tuple[str, bytes]]: ...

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

def waters_read_polarities(files: list[tuple[str, bytes]], bin_width: float = 0.1, apex_only: bool = False) -> dict[Literal["+", "-"], WatersPolarityRun]: ...
def masshunter_profile_scans(
    msscan_bin: bytes,
    msscan_xsd: bytes,
    msts_xml: bytes | None = None,
    masscal_bin: bytes | None = None,
    default_masscal_xml: bytes | None = None,
) -> list[MassHunterScan]: ...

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
