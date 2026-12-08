"""The Python `jcamp` 1.2.2 reader reads every JCAMP-DX golden the writers write, and finds every point bit for bit.

The goldens are `tests/jcamp_spectrum` (infrared and UV/Vis), `tests/jcamp_nmr` (1D NMR) and `tests/jcamp_nmr_2d` (2D NMR),
each with `expected.json`,
which `cargo test` writes and keeps current. Every value is synthetic.

`jcamp` reads an `(X++(Y..Y))` file into arrays, scaled by `##YFACTOR`. It gives no arrays for an NTUPLES file, such
as an NMR FID: it keeps only the last page's lines, as text, under the `##DATA TABLE` label. For those, this test
splits the pages out of the file and parses each data line with `jcamp.jcamp_parse`, the tokenizer `jcamp` reads every
data line with. That tokenizer is what misread exponent form: it reads `1e-7` as `1`, `-5` and `-7`. Every golden
holds a value near 1e-7.
nmrglue, in `tests/jcamp_nmr/test_nmrglue.py`, is the reader that checks the NMR goldens as files.

A point stored as `f32` prints as the shortest decimal that parses back to it as an `f32`. Its expected value here is
that decimal, found with numpy, parsed as a float and scaled by `##YFACTOR`, as `jcamp` does; the test also checks
the decimal parses back to the stored bits.
"""

import datetime
import json
import struct
from pathlib import Path

import jcamp
import numpy as np
import pytest

TESTS = Path(__file__).parent.parent
SPECTRA = TESTS / "jcamp_spectrum"
NMR = TESTS / "jcamp_nmr"
NMR_2D = TESTS / "jcamp_nmr_2d"
SPECTRUM_EXPECTED: dict[str, dict] = json.loads((SPECTRA / "expected.json").read_text())
NMR_EXPECTED: dict[str, dict] = json.loads((NMR / "expected.json").read_text())
NMR_2D_EXPECTED: dict[str, dict] = json.loads((NMR_2D / "expected.json").read_text())


def bits(values) -> list[bytes]:
    return [struct.pack("<d", float(v)) for v in values]


def f32_decimal(stored_bits: int) -> str:
    value = np.uint32(stored_bits).view(np.float32)
    text = np.format_float_positional(value, unique=True, trim="-")
    assert np.float32(float(text)).view(np.uint32) == stored_bits, text
    return text


def test_jcamp_is_the_version_that_misread_exponent_form():
    assert jcamp.jcamp_parse("1 1e-7") == [1.0, 1.0, -5.0, -7.0]
    assert jcamp.jcamp_parse("1 0.0000001") == [1.0, 1e-07]


@pytest.mark.parametrize("name", sorted(SPECTRUM_EXPECTED))
def test_jcamp_reads_every_point_of_each_spectrum(name):
    want = SPECTRUM_EXPECTED[name]
    got = jcamp.jcamp_readfile(str(SPECTRA / name))
    assert got["npoints"] == want["npoints"] == len(got["y"]) == len(got["x"])
    assert bits([got["firstx"], got["lastx"], got["yfactor"]]) == bits(
        [want["first_x"], want["last_x"], want["y_factor"]]
    )
    factor = got["yfactor"]
    points = want["points"]
    if "f32_bits" in points:
        stored = [float(f32_decimal(b)) for b in points["f32_bits"]]
    else:
        stored = [struct.unpack("<d", struct.pack("<Q", b))[0] for b in points["f64_bits"]]
    assert bits(got["y"]) == bits(np.array(stored) * factor)
    if want["acquired_unix"] is None:
        assert "longdate" not in got
    else:
        assert isinstance(got["longdate"], datetime.datetime)
        assert got["longdate"].timestamp() == want["acquired_unix"]


def pages(path: Path) -> list[list[float]]:
    """Each `##DATA TABLE` page's y values, every data line parsed by `jcamp.jcamp_parse`, its x value dropped."""
    out: list[list[float]] = []
    in_page = False
    for line in path.read_text().splitlines():
        if line.startswith("##"):
            in_page = line.startswith("##DATA TABLE=")
            if in_page:
                out.append([])
        elif in_page:
            out[-1].extend(jcamp.jcamp_parse(line)[1:])
    return out


@pytest.mark.parametrize("name", sorted(NMR_EXPECTED))
def test_jcamp_reads_every_point_of_each_nmr_file(name):
    want = NMR_EXPECTED[name]["arrays"]
    got = jcamp.jcamp_readfile(str(NMR / name))
    if "xydata" in got:
        assert len(want) == 1
        assert bits(got["y"]) == bits(want[0])
        return
    factors = [float(f) for f in got["factor"].split(",")]
    read = pages(NMR / name)
    assert len(read) == len(want) == 2
    for page, written, factor in zip(read, want, factors[1:3]):
        assert bits(np.array(page) * factor) == bits(written)


@pytest.mark.parametrize("name", sorted(NMR_2D_EXPECTED))
def test_jcamp_tokenizer_reads_every_page_of_each_2d_nmr_file(name):
    want = NMR_2D_EXPECTED[name]
    read = pages(NMR_2D / name)
    assert len(read) == len(want["blocks"])
    for page, block in zip(read, want["blocks"]):
        if want["type"] == "f64":
            written = [struct.unpack(">d", bytes.fromhex(b))[0] for b in block]
        else:
            written = [float(f32_decimal(int(b, 16))) for b in block]
        assert bits(page) == bits(written)


def test_a_golden_holds_a_value_near_1e_minus_7():
    near = []
    for name, want in SPECTRUM_EXPECTED.items():
        points = want["points"]
        values = [float(np.uint32(b).view(np.float32)) for b in points.get("f32_bits", [])]
        values += [struct.unpack("<d", struct.pack("<Q", b))[0] for b in points.get("f64_bits", [])]
        near += [name for v in values if 0.5e-7 < abs(v) < 2e-7]
    for name, want in NMR_EXPECTED.items():
        near += [name for array in want["arrays"] for v in array if 0.5e-7 < abs(v) < 2e-7]
    for name, want in NMR_2D_EXPECTED.items():
        width = 8 if want["type"] == "f32" else 16
        for block in want["blocks"]:
            for b in block:
                raw = bytes.fromhex(b.rjust(width, "0"))
                v = struct.unpack(">f" if width == 8 else ">d", raw)[0]
                near += [name] if 0.5e-7 < abs(v) < 2e-7 else []
    assert {
        "ir-absorbance-f32.jdx",
        "ir-transmittance-f32.jdx",
        "uv-absorbance-f64.jdx",
        "fid-2.jdx",
        "float-ser.jdx",
        "float-spectrum-1-rr.jdx",
    } <= set(near)
