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
