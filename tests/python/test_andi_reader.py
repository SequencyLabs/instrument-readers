"""scipy's netCDF reader reads every ANDI chromatography golden the writer writes, and finds every value bit for bit.

The goldens are `tests/andi`, with `expected.json`, which `cargo test` writes and keeps current. Every value is
synthetic. scipy's `netcdf_file` is an independent netCDF classic reader: it shares no code with the `netcdf3` crate
that writes the files or with this crate's own reader.

Every variable is `float`, as the AIA template `CHROM12.CDL` declares (lines 95 to 102), and every value is written
as the exact `float` it is: the writer never rounds. A missing point, NaN in the channel, is written as netCDF's
default fill for `float`, `FILL` here, `NC_FILL_FLOAT` in `netcdf.h`, which `ordinate_values:_FillValue` declares, so
scipy masks it.

A file carries only trainable data: no `detector_minimum_value` or `detector_maximum_value`, and no
`injection_date_time_stamp`. `actual_run_time_length`, `actual_sampling_interval` and `actual_delay_time` hold the
source's own values, in the source's own unit, which `retention_unit` names, and a file whose source names no unit
has no `retention_unit`: the writer converts none, derives none from another and assumes no unit. A time variable the
source does not store is left out, `null` in `expected.json`; evenly spaced points always have a delay and an interval,
and listed points always have `raw_data_retention`. A channel with no
detector has no `detector_name`, and one with no unit an empty `detector_unit`. No file has a wavelength attribute:
the template has no slot for one.
"""

import json
from pathlib import Path

import numpy as np
import pytest
from scipy.io import netcdf_file

ANDI = Path(__file__).parent.parent / "andi"
EXPECTED: dict[str, dict] = json.loads((ANDI / "expected.json").read_text())

STRING_DIMENSIONS = {
    "_2_byte_string": 2,
    "_4_byte_string": 4,
    "_8_byte_string": 8,
    "_16_byte_string": 16,
    "_32_byte_string": 32,
    "_64_byte_string": 64,
    "_128_byte_string": 128,
    "_255_byte_string": 255,
}

ORIGIN = b"Sequency Labs"
FILL = np.float32(9.9692099683868690e36)


def read(name: str) -> netcdf_file:
    return netcdf_file(ANDI / name, mmap=False)


def u32(value: float) -> int:
    """The bits of `value`, which must be exactly a float."""
    single = np.float32(value)
    assert float(single) == float(value) or (np.isnan(single) and np.isnan(value))
    return int(single.view(np.uint32))


def bits(value: np.floating) -> int:
    """A float's bits."""
    array = np.asarray(value)
    assert array.dtype.itemsize == 4
    return int(array.view(np.uint32))


def scalar_bits(variable) -> int:
    """A scalar float variable's bits, as stored: `getValue` would widen it to a Python float."""
    return bits(variable.data.astype(variable.data.dtype.newbyteorder("="))[()])


def stored(want: dict) -> tuple[np.ndarray, np.ndarray]:
    """A golden's points as written, and which of them are missing."""
    values = want["values"]
    return np.array(values["f32_bits"], dtype=np.uint32).view(np.float32), np.array(values["missing"])


def test_every_golden_is_listed() -> None:
    assert sorted(EXPECTED) == sorted(p.name for p in ANDI.glob("*.cdf"))
    assert len(EXPECTED) >= 7


def test_a_missing_point_reads_back_masked() -> None:
    """scipy masks the points that equal `_FillValue`, which are exactly the channel's NaN points."""
    with_missing = 0
    for name, want in EXPECTED.items():
        written, missing = stored(want)
        assert (written[missing].view(np.uint32) == FILL.view(np.uint32)).all()
        with netcdf_file(ANDI / name, mmap=False, maskandscale=True) as f:
            data = f.variables["ordinate_values"][:]
            mask = np.ma.getmaskarray(data)
            assert mask.tolist() == missing.tolist()
            present = ~missing
            assert np.ma.getdata(data)[present].tobytes() == written[present].astype(data.dtype).tobytes()
        with_missing += int(missing.any())
    assert with_missing >= 2


@pytest.mark.parametrize("name", sorted(EXPECTED))
def test_dimensions_and_global_attributes(name: str) -> None:
    want = EXPECTED[name]
    with read(name) as f:
        assert f.version_byte == 1
        assert f.dimensions == {**STRING_DIMENSIONS, "point_number": want["npoints"]}
        attrs = {
            "dataset_completeness": b"C1",
            "aia_template_revision": b"1.0",
            "netcdf_revision": b"2.0",
            "dataset_origin": ORIGIN,
            "dataset_owner": ORIGIN,
            "dataset_date_time_stamp": b"19700101000000+0000",
            "experiment_title": want["experiment_title"].encode(),
            "detector_unit": want["detector_unit"].encode(),
        }
        if want["times"]["retention_unit"] is not None:
            attrs["retention_unit"] = want["times"]["retention_unit"].encode()
        if want["sample_injection_volume"] is not None:
            attrs["sample_injection_volume"] = want["sample_injection_volume"].encode()
        if want["detector_name"] is not None:
            attrs["detector_name"] = want["detector_name"].encode()
        assert dict(f._attributes) == attrs


@pytest.mark.parametrize("name", sorted(EXPECTED))
def test_every_value_bit_for_bit(name: str) -> None:
    want = EXPECTED[name]
    with read(name) as f:
        ordinate = f.variables["ordinate_values"]
        assert ordinate.dimensions == ("point_number",)
        data = ordinate[:].copy()
        assert data.dtype == np.dtype(">f4")
        written, missing = stored(want)
        assert data.view(">u4").tolist() == written.view(np.uint32).tolist()
        assert len(data) == want["npoints"]
        declared = ordinate._attributes["_FillValue"]
        assert np.asarray(declared).dtype.str[1:] == "f4"
        assert np.asarray(declared).astype(">f4").tobytes() == np.asarray(FILL).astype(">f4").tobytes()


def f32(bits: int) -> np.float32:
    return np.uint32(bits).view(np.float32)


SCALARS = ["actual_run_time_length", "actual_sampling_interval", "actual_delay_time"]


@pytest.mark.parametrize("name", sorted(EXPECTED))
def test_the_expected_times_are_the_source_times_unconverted(name: str) -> None:
    """Each expected time is the source's own value, as the float it must be exactly: nothing converts it."""
    times = EXPECTED[name]["times"]
    assert times["retention_unit"] in ("time in seconds", "Minutes", None)
    for var in SCALARS:
        if times[var] is not None:
            assert u32(np.uint64(times[var]["source_bits"]).view(np.float64)) == times[var]["bits"]
    retention = times["raw_data_retention"]
    if retention is not None:
        assert [u32(np.uint64(b).view(np.float64)) for b in retention["source_bits"]] == retention["bits"]


@pytest.mark.parametrize("name", sorted(EXPECTED))
def test_the_time_axis_is_as_stored_bit_for_bit(name: str) -> None:
    """Each time variable holds the source's own value in its own unit: none is converted or derived."""
    times = EXPECTED[name]["times"]
    with read(name) as f:
        unit = times["retention_unit"]
        assert f._attributes.get("retention_unit") == (None if unit is None else unit.encode())
        for var in SCALARS:
            if times[var] is None:
                assert var not in f.variables
                continue
            v = f.variables[var]
            assert v.dimensions == ()
            assert v.data.dtype == np.dtype(">f4")
            assert v._attributes == {}
            assert scalar_bits(v) == times[var]["bits"]
        attrs = f.variables["ordinate_values"]._attributes
        assert sorted(attrs) == ["_FillValue", "uniform_sampling_flag"]
        retention = times["raw_data_retention"]
        if retention is None:
            assert attrs["uniform_sampling_flag"] == b"Y"
            assert "raw_data_retention" not in f.variables
            assert {"actual_delay_time", "actual_sampling_interval"} <= set(f.variables)
        else:
            assert attrs["uniform_sampling_flag"] == b"N"
            written = f.variables["raw_data_retention"]
            assert written.dimensions == ("point_number",)
            assert written._attributes == {}
            assert written[:].copy().view(">u4").tolist() == retention["bits"]


def test_a_run_length_past_the_last_point_is_kept() -> None:
    """At least one golden stores a run length that is not its last point's time, and it is written as stored."""
    differs = 0
    for name, want in EXPECTED.items():
        times = want["times"]
        if times["actual_run_time_length"] is None:
            continue
        run = f32(times["actual_run_time_length"]["bits"])
        if times["raw_data_retention"] is not None:
            last = f32(times["raw_data_retention"]["bits"][-1])
        else:
            delay = np.float64(f32(times["actual_delay_time"]["bits"]))
            interval = np.float64(f32(times["actual_sampling_interval"]["bits"]))
            last = delay + interval * np.float64(want["npoints"] - 1)
        if float(run) != float(last):
            differs += 1
            with read(name) as f:
                assert scalar_bits(f.variables["actual_run_time_length"]) == times["actual_run_time_length"]["bits"]
    assert differs >= 1


@pytest.mark.parametrize("name", sorted(EXPECTED))
def test_only_the_template_variables_and_no_text(name: str) -> None:
    with read(name) as f:
        names = set(f.variables)
        written = {"ordinate_values"} | {v for v in SCALARS if EXPECTED[name]["times"][v] is not None}
        if EXPECTED[name]["times"]["raw_data_retention"] is not None:
            written.add("raw_data_retention")
        assert names == written
        assert all(v.data.dtype == np.dtype(">f4") for v in f.variables.values())


def test_a_time_the_source_does_not_store_is_left_out() -> None:
    """At least one evenly spaced golden and one listed golden leave out a time variable their source does not store."""
    uniform = listed = 0
    for name, want in EXPECTED.items():
        times = want["times"]
        absent = [v for v in SCALARS if times[v] is None]
        if not absent:
            continue
        with read(name) as f:
            assert not set(absent) & set(f.variables)
        if times["raw_data_retention"] is None:
            uniform += 1
        else:
            listed += 1
    assert uniform >= 1 and listed >= 1


def test_a_unit_the_source_does_not_name_is_left_out() -> None:
    """At least one golden's source names no time unit, and its file has no `retention_unit`."""
    names = [n for n, w in EXPECTED.items() if w["times"]["retention_unit"] is None]
    assert names
    for name in names:
        with read(name) as f:
            assert "retention_unit" not in f._attributes


def test_no_detector_and_no_unit() -> None:
    """A golden with no detector has no `detector_name`, and its `detector_unit` is empty."""
    names = [n for n, w in EXPECTED.items() if w["detector_name"] is None and w["detector_unit"] == ""]
    assert names
    for name in names:
        with read(name) as f:
            assert "detector_name" not in f._attributes
            assert f._attributes["detector_unit"] == b""


def test_an_injection_volume_is_written_as_stored_text() -> None:
    """At least one golden carries an injection volume, written as the decimal text the source stores, with no unit."""
    names = [n for n, w in EXPECTED.items() if w["sample_injection_volume"] is not None]
    assert names
    for name in names:
        with read(name) as f:
            assert f._attributes["sample_injection_volume"] == EXPECTED[name]["sample_injection_volume"].encode()
            assert not any("volume" in k and k != "sample_injection_volume" for k in f._attributes)
