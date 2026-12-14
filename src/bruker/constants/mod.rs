mod sourced;

pub(crate) use sourced::*;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Vocabulary {
    pub sourced: &'static [&'static str],
    pub unsourced: &'static [&'static str],
}

impl Vocabulary {
    #[must_use]
    pub(crate) fn find(&self, value: &str) -> Option<&'static str> {
        sourced(self.sourced, value).or_else(|| sourced(self.unsourced, value))
    }
}

pub(crate) const VENDOR_SOLVENTS: Vocabulary = Vocabulary {
    sourced: SOLVENTS,
    unsourced: &[
        "Acetic",
        "C2Cl4D2",
        "CH3CN",
        "CH3CN+D2O",
        "CH3OH+D2O",
        "H2O",
        "H2O+D2O",
        "MeOD",
        "None",
        "Pyr",
        "TFA-d",
    ],
};

pub(crate) const VENDOR_PULPROGS: Vocabulary = Vocabulary {
    sourced: PULSE_PROGRAMS,
    unsourced: &[
        "19oneshot45cpd1d",
        "cpmg_esgp2d",
        "hoesyetgpsp.2",
        "hoesygpph",
        "noah4_BSCN",
        "noesyigld1d",
        "noesyprigld1d",
        "selnogpzs.2",
        "zgcpfqpr",
    ],
};

pub(crate) const VENDOR_NUCLEI: Vocabulary = Vocabulary {
    sourced: NUCLEI,
    unsourced: &[],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_list_is_sorted_and_the_unsourced_apart_from_the_sourced() {
        for Vocabulary { sourced, unsourced } in [VENDOR_NUCLEI, VENDOR_PULPROGS, VENDOR_SOLVENTS] {
            assert!(sourced.is_sorted_by(|a, b| a < b), "{sourced:?}");
            assert!(unsourced.is_sorted_by(|a, b| a < b), "{unsourced:?}");
            assert!(
                sourced.iter().all(|e| !unsourced.contains(e)),
                "{unsourced:?}"
            );
        }
    }
}
