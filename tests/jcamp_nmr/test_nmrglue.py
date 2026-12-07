"""nmrglue reads every JCAMP-DX file the NMR writer writes, and finds the axis and arrays the writer was given.

`cargo test` writes these files and `expected.json` (`nmrglue_cases_are_current` in `jcamp_nmr_export.rs`) and fails
when they change, so these are the writer's current output. Every value here is synthetic.
"""

import json
import struct
import warnings
from pathlib import Path

import pytest
from nmrglue.fileio import jcampdx

HERE = Path(__file__).parent
EXPECTED: dict[str, dict[str, list]] = json.loads((HERE / "expected.json").read_text())


def bits(values: list[float]) -> list[bytes]:
    return [struct.pack("<d", v) for v in values]


@pytest.mark.parametrize("name", sorted(EXPECTED))
def test_nmrglue_reads_the_axis_and_every_point(name):
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        dic, data = jcampdx.read(str(HERE / name))
        udic = jcampdx.guess_udic(dic, data)
        first, _, _ = jcampdx._find_firstx_lastx(dic)
    want = EXPECTED[name]
    arrays = data if isinstance(data, list) else [data]
    assert bits([udic[0]["obs"], udic[0]["sw"], first, udic[0]["size"]]) == bits(want["axis"])
    assert len(arrays) == len(want["arrays"])
    for read, written in zip(arrays, want["arrays"]):
        assert bits(list(map(float, read))) == bits(written)
