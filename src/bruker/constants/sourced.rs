//! The closed tables of the measurement document (`document`): each entry a value and its [`Source`].
//!
//! A source is a page of a Bruker TopSpin manual ([`Source::VendorDoc`]), a file of Bruker's TopSpin example data
//! ([`Source::VendorExample`]) with the copy it was read from pinned to a full commit, or a published description by
//! someone else ([`Source::Published`]): an open NMR reader's code, pinned to a full commit and never its test data, or a
//! catalogue page. A lab's files are never a source, and nor is an open reader's test data. A value missing from a table
//! reads as a text slot.

use crate::document::{Entry, Source};

/// Nuclei (`NUC1` to `NUC8`, `AXNUC`, `LOCNUC` and the like), each with its source.
///
/// This and the tables after it are the closed tables of the measurement document (`document.rs`). Every entry records
/// its source: a page of a Bruker TopSpin manual, an open NMR reader's code pinned to a commit, or a file of Bruker's
/// own example data, named by its example set. A lab's files are never a source, and neither is an open reader's test
/// data. A value missing from a table reads as
/// a text slot.
pub const NUCLEI: &[Entry<&str>] = &[
    Entry::new(
        "119Sn",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "11B",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "127I",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "13C",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "14N",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "15N",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "17O",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "19F",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "1H",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "203Tl",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "205Tl",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "23Na",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "25Mg",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "29Si",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "2H",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "31P",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "39K",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "3He",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "79Br",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "7Li",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "81Br",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "9Be",
        Source::Published(
            "ssNake isotope table (spin > 0), smeerten/ssnake@2af3217deb42ae1b98ba397807789e46ff41e831:src/IsotopeProperties",
        ),
    ),
    Entry::new(
        "off",
        Source::VendorDoc(
            "Bruker, TopSpin Acquisition Commands and Parameters (TopSpin 4.2.0), p. 28, https://nmrcore.chem.kuleuven.be/media/files/guides/bruker_manuals_4.2.0/acquisition-reference.pdf",
        ),
    ),
];

/// Solvents (`SOLVENT`), each with its source, spelled as the source writes it.
pub const SOLVENTS: &[Entry<&str>] = &[
    Entry::new(
        "Acetone",
        Source::Published(
            "NMRFx solvent name \"Acetone\", nanalysis/nmrfx@0bfad6979b631ac0e15967c0ee74aa0377829551:nmrfx-analyst/src/main/resources/solvents.yaml",
        ),
    ),
    Entry::new(
        "C6D6",
        Source::VendorDoc(
            "Bruker, TopSpin Processing Commands and Parameters, version 007, p. 84, https://nmr.chem.ucsb.edu/docs/Bruker_NMR_Manuals/processing-reference_v007.pdf: the edlock table entry for the solvent C6D6",
        ),
    ),
    Entry::new(
        "CD2Cl2",
        Source::Published(
            "NMRFx solvent name \"CD2Cl2\", nanalysis/nmrfx@0bfad6979b631ac0e15967c0ee74aa0377829551:nmrfx-analyst/src/main/resources/solvents.yaml",
        ),
    ),
    Entry::new(
        "CD3CN",
        Source::Published(
            "NMRFx solvent name \"CD3CN\", nanalysis/nmrfx@0bfad6979b631ac0e15967c0ee74aa0377829551:nmrfx-analyst/src/main/resources/solvents.yaml",
        ),
    ),
    Entry::new(
        "CDCl3",
        Source::Published(
            "NMRFx solvent name \"CDCl3\", nanalysis/nmrfx@0bfad6979b631ac0e15967c0ee74aa0377829551:nmrfx-analyst/src/main/resources/solvents.yaml",
        ),
    ),
    Entry::new(
        "D2O",
        Source::Published(
            "NMRFx solvent name \"D2O\", nanalysis/nmrfx@0bfad6979b631ac0e15967c0ee74aa0377829551:nmrfx-analyst/src/main/resources/solvents.yaml",
        ),
    ),
    Entry::new(
        "DMSO",
        Source::Published(
            "NMRFx solvent name \"DMSO\", nanalysis/nmrfx@0bfad6979b631ac0e15967c0ee74aa0377829551:nmrfx-analyst/src/main/resources/solvents.yaml",
        ),
    ),
];

/// Pulse programs (`PULPROG`), each with its source.
pub const PULSE_PROGRAMS: &[Entry<&str>] = &[
    Entry::new(
        "cosycwgppsqf",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 136, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "cosydfph",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 144, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "cosygpmfphpp",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 144, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "cosygpmfqf",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 144, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "cosygpppqf",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 136, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "cpmg",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 78, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "deptsp135",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 208, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "deptsp45",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 208, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "deptsp90",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 208, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "hmbcgplpndqf",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 366, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "hmbcgpndqf",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 366, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "hsqcdietgpsisp.2",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 348, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "hsqcedetgp",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 292, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "hsqcedetgpsisp2.3",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 292, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "hsqcetgpsisp2.2",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 256, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "hsqcetgpsiwt",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 110, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "ledbpgp2s",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 398, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "ledbpgp2s1d",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 398, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "mlevphpp",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 156, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "noesygpphpp",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 170, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "noesygppr1d",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 170, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "noesypr1d",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 110, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "p3919gp",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 100, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "roesyphpp.2",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 182, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "selcssfnozs",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 84, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "seldigpzs",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 90, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "selgpse",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 84, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "t1ir",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 64, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "t1irpg",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 78, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "wetdc",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 100, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zg",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 32, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zg2h.2",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 120, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zg30",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 30, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zgesgp",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 100, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zggd30",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 66, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zggpwg",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 100, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zgig",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 48, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zgig30",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 66, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zgpg",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 66, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zgpg30",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 66, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "zgpr",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 34, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
];

/// Acquisition AU programs (`AUNM`), each with its source.
pub const AU_PROGRAMS: &[Entry<&str>] = &[
    Entry::new(
        "au_getlcosy",
        Source::VendorDoc(
            "Bruker, TopSpin Acquisition Commands and Parameters (TopSpin 4.2.0), p. 219, https://nmrcore.chem.kuleuven.be/media/files/guides/bruker_manuals_4.2.0/acquisition-reference.pdf",
        ),
    ),
    Entry::new(
        "au_lc1d",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 114, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "au_lc2d",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 114, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "au_zg",
        Source::VendorDoc(
            "Bruker, TopSpin Acquisition Commands and Parameters (TopSpin 4.2.0), p. 191, https://nmrcore.chem.kuleuven.be/media/files/guides/bruker_manuals_4.2.0/acquisition-reference.pdf",
        ),
    ),
];

/// Processing AU programs (`AUNMP`), each with its source.
pub const PROCESSING_AU_PROGRAMS: &[Entry<&str>] = &[Entry::new(
    "proc_1d",
    Source::VendorDoc(
        "Bruker, TopSpin Acquisition Commands and Parameters (TopSpin 4.2.0), p. 191, https://nmrcore.chem.kuleuven.be/media/files/guides/bruker_manuals_4.2.0/acquisition-reference.pdf",
    ),
)];

/// Scaling region files (`SREGLST`), each with its source. The manual names only `1H.CDCl3`; any other is a text slot.
pub const SCALING_REGION_FILES: &[Entry<&str>] = &[Entry::new(
    "1H.CDCl3",
    Source::VendorDoc(
        "Bruker, TopSpin Processing Commands and Parameters, version 007, p. 30, https://nmr.chem.ucsb.edu/docs/Bruker_NMR_Manuals/processing-reference_v007.pdf: \"the name of a scaling region file is typically of the form NUCLEUS.SOLVENT, e.g. 1H.CDCl3\"",
    ),
)];

/// Shaped pulses (`SPNAM`), each with its source. A shape no Bruker source names is a text slot.
pub const SHAPES: &[Entry<&str>] = &[Entry::new(
    "Q3.1000",
    Source::VendorDoc(
        "Bruker, TopSpin Acquisition Commands and Parameters (TopSpin 4.2.0), p. 34, https://nmrcore.chem.kuleuven.be/media/files/guides/bruker_manuals_4.2.0/acquisition-reference.pdf",
    ),
)];

/// Composite pulse decoupling programs (`CPDPRG`), each with its source.
pub const DECOUPLING_PROGRAMS: &[Entry<&str>] = &[
    Entry::new(
        "garp",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 58, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "p5m4sp180",
        Source::Published(
            "Pulse Program Catalogue: I. 1D and 2D NMR Experiments (T. Parella, TopSpin 3.0, 2010), p. 264, https://pascal-man.com/pulseprogram/avance3/Teodor-Parella.pdf",
        ),
    ),
    Entry::new(
        "waltz16",
        Source::VendorDoc(
            "Bruker, TopSpin Acquisition Commands and Parameters (TopSpin 4.2.0), p. 17, https://nmrcore.chem.kuleuven.be/media/files/guides/bruker_manuals_4.2.0/acquisition-reference.pdf",
        ),
    ),
];

/// Standard parameter sets, the values of `EXP`, each with its source.
pub const PARAMETER_SETS: &[Entry<&str>] = &[
    Entry::new(
        "C13CPD",
        Source::VendorDoc(
            "Bruker, TopSpin Acquisition Commands and Parameters (TopSpin 4.2.0), p. 17, https://nmrcore.chem.kuleuven.be/media/files/guides/bruker_manuals_4.2.0/acquisition-reference.pdf",
        ),
    ),
    Entry::new(
        "PROTON",
        Source::VendorDoc(
            "Bruker, TopSpin Acquisition Commands and Parameters (TopSpin 4.2.0), p. 191, https://nmrcore.chem.kuleuven.be/media/files/guides/bruker_manuals_4.2.0/acquisition-reference.pdf",
        ),
    ),
];

/// Values of the JCAMP-DX `##JCAMPDX=`, `##DATATYPE=` and `##ORIGIN=` records, each with its source.
pub const JCAMP_HEADERS: &[Entry<&str>] = &[
    Entry::new(
        "5.0",
        Source::VendorExample(
            "Bruker TopSpin examdata exam1d_1H, procs (##JCAMPDX), as read at foroozandehgroup/NMR-EsPy@f66873705e754d0ec7c4eb8a65777bcb7316fe98:examples/data/1/procs",
        ),
    ),
    Entry::new(
        "Bruker BioSpin GmbH",
        Source::VendorExample(
            "Bruker TopSpin examdata exam1d_1H, procs (##ORIGIN), as read at foroozandehgroup/NMR-EsPy@f66873705e754d0ec7c4eb8a65777bcb7316fe98:examples/data/1/procs",
        ),
    ),
    Entry::new(
        "Parameter Values",
        Source::VendorExample(
            "Bruker TopSpin examdata exam1d_1H, procs (##DATATYPE), as read at foroozandehgroup/NMR-EsPy@f66873705e754d0ec7c4eb8a65777bcb7316fe98:examples/data/1/procs",
        ),
    ),
];

/// The entry of `table`, one of the sourced tables above, whose value is `value`.
#[must_use]
pub fn sourced(table: &'static [Entry<&'static str>], value: &str) -> Option<&'static str> {
    table
        .binary_search_by(|e| e.value.cmp(value))
        .ok()
        .map(|i| table[i].value)
}

#[cfg(test)]
mod sourced_tables {
    use super::*;

    const TABLES: &[&[Entry<&str>]] = &[
        NUCLEI,
        SOLVENTS,
        PULSE_PROGRAMS,
        AU_PROGRAMS,
        PROCESSING_AU_PROGRAMS,
        SCALING_REGION_FILES,
        SHAPES,
        DECOUPLING_PROGRAMS,
        PARAMETER_SETS,
        JCAMP_HEADERS,
    ];

    /// The commit and path after `@` in `source`, when it pins one: the commit must be a full 40-character hash.
    fn pinned(source: &str) -> Option<(&str, &str)> {
        let (_, rest) = source.split_once('@')?;
        let (commit, path) = rest.split_once(':')?;
        Some((commit, path.split_whitespace().next().unwrap_or_default()))
    }

    fn full_commit(commit: &str) -> bool {
        commit.len() == 40
            && commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }

    /// Whether `path` lies under a directory of tests, fixtures or data.
    fn under_test_data(path: &str) -> bool {
        let dirs: Vec<&str> = path.split('/').collect();
        dirs[..dirs.len().saturating_sub(1)].iter().any(|d| {
            matches!(
                d.to_ascii_lowercase().as_str(),
                "test" | "tests" | "fixtures" | "data"
            )
        })
    }

    /// Each table is sorted for binary search, and each entry's source is one a reviewer can find again:
    ///
    /// - a Bruker manual page;
    /// - a published description: an open reader's code at a full commit, never under a test, fixture or data
    ///   directory, or a catalogue page;
    /// - a file of Bruker's TopSpin example data, named by its example set and file, with the copy read pinned to a
    ///   full commit.
    #[test]
    fn every_entry_is_sorted_and_sourced() {
        for table in TABLES {
            assert!(table.windows(2).all(|w| w[0].value < w[1].value));
            for e in *table {
                let (value, ok) = match e.source {
                    Source::VendorDoc(s) => (s, s.starts_with("Bruker, ") && s.contains(", p. ")),
                    Source::Published(s) => (
                        s,
                        match pinned(s) {
                            Some((commit, path)) => full_commit(commit) && !under_test_data(path),
                            None => s.contains(", p. ") && s.contains("https://"),
                        },
                    ),
                    Source::VendorExample(s) => (
                        s,
                        s.starts_with("Bruker TopSpin examdata ")
                            && s.contains(", as read at ")
                            && pinned(s).is_some_and(|(commit, _)| full_commit(commit)),
                    ),
                    other => panic!("{}: a source no table takes: {other:?}", e.value),
                };
                assert!(ok, "{}: {value}", e.value);
                assert!(!value.contains("test data"), "{}: {value}", e.value);
            }
        }
        assert_eq!(sourced(SOLVENTS, "CDCl3"), Some("CDCl3"));
        assert_eq!(sourced(SOLVENTS, "my solvent"), None);
    }

    /// A test, fixture or data path fails the rule for open-reader code, and a short commit fails every pin.
    #[test]
    fn the_rule_refuses_test_data_and_short_commits() {
        assert!(under_test_data("tests/fixtures/acqus"));
        assert!(under_test_data("examples/data/1/acqus"));
        assert!(!under_test_data("src/IsotopeProperties"));
        assert!(!full_commit("f66873705e"));
    }
}
