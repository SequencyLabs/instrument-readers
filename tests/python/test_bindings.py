import ast
import struct
from pathlib import Path
from types import ModuleType

import pytest
import sequency_instruments as si

STUB = Path(__file__).resolve().parents[2] / "python/sequency_instruments.pyi"


def stubbed() -> set[str]:
    names = set()
    for node in ast.parse(STUB.read_text()).body:
        if isinstance(node, (ast.FunctionDef, ast.ClassDef)):
            names.add(node.name)
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            names.add(node.target.id)
    return names


def test_the_stub_declares_exactly_what_the_extension_exports() -> None:
    exported = {
        name for name, value in vars(si).items() if not name.startswith("_") and not isinstance(value, ModuleType)
    }
    assert stubbed() == exported


def test_the_front_door_detects_and_reads_one_file_or_a_run() -> None:
    export = b"No.\tWL(nm)\t1\n2\t300.0\t0.5\n1\t250.0\t0.25\n"
    assert si.detect("scan.all", export) == "uv_text"
    reading = si.read("scan.all", export)
    assert (reading.technique, reading.vendor_format) == ("uv", "uv_text")
    assert reading.traces[0].points == [(250.0, 0.25), (300.0, 0.5)]
    assert struct.unpack("<4d", reading.traces[0].points_bytes) == (250.0, 0.25, 300.0, 0.5)
    assert si.read_files([("scan.all", export)]).traces[0].label == "UV scan 1"
    with pytest.raises(ValueError, match="^no files to read$"):
        si.read_files([])


def test_errors_surface_as_value_errors_with_the_rust_message() -> None:
    with pytest.raises(ValueError, match="^invalid UV text data: missing data rows$"):
        si.read("scan.all", b"header only\n")


def test_export_writes_back_the_open_file_a_reading_came_from() -> None:
    golden = (Path(__file__).resolve().parents[1] / "andi/uv-absorbance.cdf").read_bytes()
    stamp_id = "prod_000000000000000000000018ph-01"
    reading = si.read("uv-absorbance.cdf", golden)
    assert si.export(reading, stamp_id, "Sequency Labs", "Sequency Labs") == [(f"{stamp_id}.cdf", golden)]
    for stamp in [("not an id", "Sequency Labs", "Sequency Labs"), (stamp_id, "", "Sequency Labs")]:
        with pytest.raises(ValueError):
            si.export(reading, *stamp)
