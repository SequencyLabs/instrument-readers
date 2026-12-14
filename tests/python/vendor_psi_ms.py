import hashlib
import re
import urllib.request
from pathlib import Path

CRATE = Path(__file__).resolve().parents[2]
SUBSET = CRATE / "tests/fixtures/mzml/psi-ms-subset.obo"
URL = "https://raw.githubusercontent.com/HUPO-PSI/psi-ms-CV/27938cc19ebf9693b33a6f18247cf8b306f27b33/psi-ms.obo"
SHA256 = "a1f8278b7c04f425b1eb11c2afbbc0cda99f5c954494bcbd56503362eb8f9f8e"
REMARK = (
    f"remark: Subset of {URL} (SHA-256 {SHA256}): the header, the typedefs, and the terms the sequency-instruments "
    "mzML writer can write with every term they refer to, each copied unchanged. All other terms are left out."
)


def seeds() -> list[str]:
    return re.findall(r'(?:flag|number)\("((?:MS|UO):\d{7})"', (CRATE / "src/export/mzml/cv.rs").read_text())


def subset(obo: str, accessions: list[str]) -> str:
    header, *stanzas = obo.rstrip("\n").split("\n\n")
    terms = {}
    typedefs = []
    for stanza in stanzas:
        if stanza.startswith("[Typedef]"):
            typedefs.append(stanza)
        elif stanza.startswith("[Term]") and (m := re.search(r"^id: (\S+)$", stanza, re.M)):
            terms[m[1]] = stanza
    keep: set[str] = set()
    todo = list(accessions)
    while todo:
        accession = todo.pop()
        if accession in keep:
            continue
        stanza = terms[accession]
        keep.add(accession)
        todo += [ref for ref in re.findall(r"^(?:is_a:|relationship: \S+) (\S+)", stanza, re.M) if ref in terms]
    head = header.replace("\nontology: ms", f"\n{REMARK}\nontology: ms")
    assert REMARK in head, "the OBO header changed shape"
    order = [a for a in terms if a in keep]
    return "\n\n".join([head, *typedefs, *(terms[a] for a in order)]) + "\n"


def main() -> None:
    with urllib.request.urlopen(URL, timeout=60) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise SystemExit(f"{URL} does not have SHA-256 {SHA256}")
    SUBSET.write_text(subset(data.decode(), seeds()))


if __name__ == "__main__":
    main()
