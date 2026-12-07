"""The Rust mzML writer's golden documents, read back by an independent parser and validated against the standard.

`tests/mzml_export.rs` writes each document under `tests/fixtures/mzml/` from a synthetic run, beside a `.json` of the
run's numbers, and fails when either is stale. This reads each document with pyteomics and checks that it holds every
scan, chromatogram and point of the run bit for bit, validates it against the mzML 1.1.0 XSD, and checks every
controlled vocabulary term the writer can write (`src/export/mzml/cv.rs`) against the PSI-MS OBO.

The XSD is not vendored, since it states no license: it is the copy psims ships (a test dependency, Apache 2.0),
checked by its SHA-256 against HUPO-PSI's at commit 47c499d. The OBO psims ships predates terms the writer uses, such
as MS:1004058, so both pyteomics and the term check read `tests/fixtures/mzml/psi-ms-subset.obo`: the writer's terms
from the PSI-MS OBO (CC BY 4.0) at a pinned commit, written by `vendor_psi_ms.py`. Nothing here reads the network, so
nothing skips.
"""

import hashlib
import io
import json
import re
import xml.etree.ElementTree as ElementTree
from importlib import resources
from pathlib import Path

import numpy as np
import pytest
import xmlschema
from psims.controlled_vocabulary.controlled_vocabulary import ControlledVocabulary
from pyteomics import mzml
from vendor_psi_ms import REMARK, SUBSET, seeds

CRATE = Path(__file__).resolve().parents[2]
FIXTURES = CRATE / "tests/fixtures/mzml"
DOCUMENTS = sorted(FIXTURES.glob("*.mzML"))
XSD_SHA256 = "141877fd774653617ad1c067533bc74d51e63fb9f19f78558faff50a3e14a206"
OBO = SUBSET.read_bytes()


def same_bits(got: np.ndarray, want: list[float]) -> bool:
    a, b = np.asarray(got, dtype=np.float64), np.asarray(want, dtype=np.float64)
    return a.shape == b.shape and np.array_equal(a.view(np.uint64), b.view(np.uint64))


def polarity(item: dict) -> str | None:
    return "positive" if "positive scan" in item else "negative" if "negative scan" in item else None


def test_every_golden_document_has_its_expectation() -> None:
    assert len(DOCUMENTS) >= 4
    assert {p.with_suffix(".json") for p in DOCUMENTS} == set(FIXTURES.glob("*.json"))


@pytest.mark.parametrize("path", DOCUMENTS, ids=lambda p: p.stem)
def test_pyteomics_reads_back_every_scan_chromatogram_and_point(path: Path) -> None:
    cv = ControlledVocabulary.from_obo(io.BytesIO(OBO))
    want = json.loads(path.with_suffix(".json").read_text())
    with mzml.MzML(str(path), use_index=False, decode_binary=True, cv=cv) as reader:
        spectra = list(reader)
    with mzml.MzML(str(path), use_index=False, decode_binary=True, cv=cv) as reader:
        chromatograms = list(reader.iterfind("chromatogram"))

    absorption = want.get("absorption", [])
    assert len(spectra) == len(want["spectra"]) + len(absorption)
    for i, (got, scan) in enumerate(zip(spectra, want["spectra"])):
        assert got["index"] == i and got["id"] == f"scan={i + 1}"
        assert got["ms level"] == scan["ms_level"]
        assert got["scanList"]["scan"][0]["scan start time"] == scan["rt_minutes"]
        assert polarity(got) == scan["polarity"]
        assert ("centroid spectrum" in got) == scan["centroid"] and ("profile spectrum" in got) != scan["centroid"]
        if scan["precursor_mz"] is None:
            assert "precursorList" not in got
        else:
            ion = got["precursorList"]["precursor"][0]["selectedIonList"]["selectedIon"][0]
            assert ion["selected ion m/z"] == scan["precursor_mz"]
        assert got["defaultArrayLength"] == len(scan["mz"])
        assert same_bits(got["m/z array"], scan["mz"])
        assert same_bits(got["intensity array"], scan["intensity"])

    for i, (got, uv) in enumerate(zip(spectra[len(want["spectra"]) :], absorption), start=len(want["spectra"])):
        assert got["index"] == i and got["id"] == f"scan={i + 1}"
        assert "electromagnetic radiation spectrum" in got and "ms level" not in got
        assert "profile spectrum" in got
        assert got["scanList"]["scan"][0]["scan start time"] == uv["rt_minutes"]
        assert got["defaultArrayLength"] == len(uv["wavelength_nm"])
        assert same_bits(got["wavelength array"], uv["wavelength_nm"])
        assert same_bits(got["intensity array"], uv["absorbance"])
        if uv["wavelength_nm"]:
            assert got["lowest observed wavelength"] == min(uv["wavelength_nm"])
            assert got["highest observed wavelength"] == max(uv["wavelength_nm"])

    kinds = {
        "tic": "total ion current chromatogram",
        "sic": "selected ion current chromatogram",
        "absorbance": "absorption chromatogram",
    }
    assert len(chromatograms) == len(want["chromatograms"])
    for got, chrom in zip(chromatograms, want["chromatograms"]):
        assert kinds[chrom["kind"]] in got
        assert polarity(got) == chrom["polarity"]
        assert same_bits(got["time array"], chrom["time"])
        assert same_bits(got["intensity array"], chrom["intensity"])


def test_every_golden_document_validates_against_the_mzml_1_1_0_xsd() -> None:
    xsd = (resources.files("psims") / "validation/xsd/mzML1.1.0.xsd").read_bytes()
    assert hashlib.sha256(xsd).hexdigest() == XSD_SHA256
    schema = xmlschema.XMLSchema(xsd.decode("cp1252"))
    for path in DOCUMENTS:
        schema.validate(str(path))


def obo_terms(obo: bytes) -> dict[str, str]:
    """Each term's accession and name in an OBO file."""
    terms = {}
    for stanza in obo.decode().split("\n\n"):
        accession = re.search(r"^id: (\S+)$", stanza, re.M)
        name = re.search(r"^name: (.+)$", stanza, re.M)
        if stanza.startswith("[Term]") and accession and name:
            terms[accession[1]] = name[1]
    return terms


def test_the_vendored_obo_names_its_pinned_source_and_license() -> None:
    header = OBO.decode().split("\n\n", 1)[0]
    assert REMARK in header
    assert "Creative Commons Attribution 4.0 International (CC BY 4.0)" in header


def test_every_term_the_writer_can_write_is_in_the_psi_ms_obo() -> None:
    terms = obo_terms(OBO)
    missing = sorted(set(seeds()) - terms.keys())
    assert not missing, f"{missing} are not in {SUBSET.name}; run vendor_psi_ms.py"
    table = re.findall(
        r'(?:flag|number)\("((?:MS|UO):\d{7})", "([^"]+)"\)', (CRATE / "src/export/mzml/cv.rs").read_text()
    )
    assert len(table) == (CRATE / "src/export/mzml/cv.rs").read_text().count(": Term =")
    for accession, name in table:
        assert terms.get(accession) == name, accession
    for path in DOCUMENTS:
        for param in ElementTree.parse(path).iter("{http://psi.hupo.org/ms/mzml}cvParam"):
            assert terms.get(param.get("accession")) == param.get("name")
            if param.get("unitAccession"):
                assert terms.get(param.get("unitAccession")) == param.get("unitName")
