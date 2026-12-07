"""nmrglue cannot read a 2D JCAMP-DX file, but its own tokenizer finds every point of every page bit for bit.

`cargo test` writes these files and `expected.json` (`goldens_are_current` in `jcamp_nmr_2d_export.rs`) and fails when
they change, so these are the writer's current output. Every value here is synthetic.

nmrglue 0.12 (commit f4a2c1f3cbb499e6b9d91d38cb5355776fe0b047, `nmrglue/fileio/jcampdx.py`) reads no 2D file:
`read` looks for data only under the data types `NMR SPECTRUM` and `NMR FID`, so an `nD NMR FID` or
`nD NMR SPECTRUM` gives no data. Even with that data type, `getdataarray` keeps only the first real and the first
imaginary `##DATA TABLE` of an NTUPLES file. The first test pins that. Its raw dictionary, `_readrawdic`, does keep
every `##DATA TABLE` and every `##PAGE`, so the second test parses each page with `_parse_data`, the function `read`
parses every data table with, and compares it with the stored values. `jcampconverter.test.mjs` reads the files as a
2D reader does.
"""

import json
import struct
import warnings
from pathlib import Path

import numpy as np
import pytest
from nmrglue.fileio import jcampdx

HERE = Path(__file__).parent
EXPECTED: dict[str, dict] = json.loads((HERE / "expected.json").read_text())


def stored(want: dict, hex_bits: str) -> float:
    """A stored value as a reader parsing its printed decimal as a float gets it: an `f32` widened from the shortest
    decimal that parses back to it as an `f32`, an `f64` as itself."""
    if want["type"] == "f64":
        return struct.unpack(">d", bytes.fromhex(hex_bits))[0]
    value = np.frombuffer(bytes.fromhex(hex_bits)[::-1], dtype="<f4")[0]
    text = np.format_float_positional(value, unique=True, trim="-")
    assert np.float32(float(text)).tobytes() == value.tobytes(), text
    return float(text)


def bits(values) -> list[bytes]:
    return [struct.pack("<d", float(v)) for v in values]


@pytest.mark.parametrize("name", sorted(EXPECTED))
def test_nmrglue_reads_no_2d_data(name):
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        _, data = jcampdx.read(str(HERE / name))
    assert data is None
    assert "no data found either in XYDATA or NTUPLES format" in [str(w.message) for w in caught]


@pytest.mark.parametrize("name", sorted(EXPECTED))
def test_nmrglue_tokenizer_finds_every_page_and_point(name):
    want = EXPECTED[name]
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        raw = jcampdx._readrawdic(str(HERE / name))
    key = "_datatype_" + want["data_type"].upper().replace(" ", "")
    [section] = raw[key]
    tables = section["DATATABLE"]
    assert len(tables) == len(want["blocks"])
    fid = want["data_type"] == "nD NMR FID"
    rows = [r for r in want["rows"] for _ in range(2 if fid else 1)]
    pages = [float(p.split("=", 1)[1]) for p in section["PAGE"]]
    assert bits(pages) == bits(rows)
    dims = [int(v) for v in section["VARDIM"][0].split(",")]
    assert dims[:2] == [len(want["rows"]), want["columns"]]
    bounds = [section[label][0].split(",") for label in ("FIRST", "LAST")]
    assert [b[2:] for b in bounds] == [[" ", ""] if fid else [""]] * 2
    first, last = ([float(v) for v in b[:2]] for b in bounds)
    assert bits(first + last) == bits([want["rows"][0], want["x"][0], want["rows"][-1], want["x"][1]])
    factor = float(section["FACTOR"][0].split(",")[-1])
    assert bits([factor]) == bits([want["factor"]])
    for i, (table, block) in enumerate(zip(tables, want["blocks"])):
        data, part = jcampdx._parse_data(table)
        assert part == ("I" if fid and i % 2 else "R")
        assert len(data) == want["columns"]
        assert bits(data) == bits([stored(want, b) for b in block])
