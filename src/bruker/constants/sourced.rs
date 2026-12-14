pub(crate) const NUCLEI: &[&str] = &[
    "119Sn", "11B", "127I", "13C", "14N", "15N", "17O", "19F", "1H", "203Tl", "205Tl", "23Na",
    "25Mg", "29Si", "2H", "31P", "39K", "3He", "79Br", "7Li", "81Br", "9Be", "off",
];
pub(crate) const SOLVENTS: &[&str] =
    &["Acetone", "C6D6", "CD2Cl2", "CD3CN", "CDCl3", "D2O", "DMSO"];
pub(crate) const PULSE_PROGRAMS: &[&str] = &[
    "cosycwgppsqf",
    "cosydfph",
    "cosygpmfphpp",
    "cosygpmfqf",
    "cosygpppqf",
    "cpmg",
    "deptsp135",
    "deptsp45",
    "deptsp90",
    "hmbcgplpndqf",
    "hmbcgpndqf",
    "hsqcdietgpsisp.2",
    "hsqcedetgp",
    "hsqcedetgpsisp2.3",
    "hsqcetgpsisp2.2",
    "hsqcetgpsiwt",
    "ledbpgp2s",
    "ledbpgp2s1d",
    "mlevphpp",
    "noesygpphpp",
    "noesygppr1d",
    "noesypr1d",
    "p3919gp",
    "roesyphpp.2",
    "selcssfnozs",
    "seldigpzs",
    "selgpse",
    "t1ir",
    "t1irpg",
    "wetdc",
    "zg",
    "zg2h.2",
    "zg30",
    "zgesgp",
    "zggd30",
    "zggpwg",
    "zgig",
    "zgig30",
    "zgpg",
    "zgpg30",
    "zgpr",
];

#[must_use]
pub(crate) fn sourced(table: &'static [&'static str], value: &str) -> Option<&'static str> {
    table.binary_search(&value).ok().map(|i| table[i])
}
