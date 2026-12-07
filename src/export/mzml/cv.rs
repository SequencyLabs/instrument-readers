//! The PSI-MS and Unit Ontology terms the mzML writer may write, and nothing else.
//!
//! Every accession and name here is copied from `psi-ms.obo` (data-version 4.2.21), which carries the Unit Ontology
//! terms mzML uses. `tests/python/test_mzml.py` checks every pair here against the OBO.

/// Whether a term takes a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Value {
    /// The term is a flag; its `value` is empty.
    None,
    /// The term's `value` is a number.
    Number,
}

/// One controlled vocabulary term: its accession, its name, and whether it takes a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Term {
    pub(crate) accession: &'static str,
    pub(crate) name: &'static str,
    pub(crate) value: Value,
}

impl Term {
    /// The `cvRef` of the vocabulary this term belongs to: `MS` or `UO`.
    pub(crate) fn cv_ref(self) -> &'static str {
        if self.accession.starts_with("UO:") {
            "UO"
        } else {
            "MS"
        }
    }
}

const fn flag(accession: &'static str, name: &'static str) -> Term {
    Term {
        accession,
        name,
        value: Value::None,
    }
}

const fn number(accession: &'static str, name: &'static str) -> Term {
    Term {
        accession,
        name,
        value: Value::Number,
    }
}

pub(crate) const MS1_SPECTRUM: Term = flag("MS:1000579", "MS1 spectrum");
pub(crate) const MSN_SPECTRUM: Term = flag("MS:1000580", "MSn spectrum");
pub(crate) const EMR_SPECTRUM: Term = flag("MS:1000804", "electromagnetic radiation spectrum");
pub(crate) const LOWEST_OBSERVED_WAVELENGTH: Term =
    number("MS:1000619", "lowest observed wavelength");
pub(crate) const HIGHEST_OBSERVED_WAVELENGTH: Term =
    number("MS:1000618", "highest observed wavelength");
pub(crate) const MS_LEVEL: Term = number("MS:1000511", "ms level");
pub(crate) const POSITIVE_SCAN: Term = flag("MS:1000130", "positive scan");
pub(crate) const NEGATIVE_SCAN: Term = flag("MS:1000129", "negative scan");
pub(crate) const CENTROID_SPECTRUM: Term = flag("MS:1000127", "centroid spectrum");
pub(crate) const PROFILE_SPECTRUM: Term = flag("MS:1000128", "profile spectrum");
pub(crate) const NO_COMBINATION: Term = flag("MS:1000795", "no combination");
pub(crate) const SCAN_START_TIME: Term = number("MS:1000016", "scan start time");

pub(crate) const ISOLATION_TARGET_MZ: Term = number("MS:1000827", "isolation window target m/z");
pub(crate) const ISOLATION_LOWER_OFFSET: Term =
    number("MS:1000828", "isolation window lower offset");
pub(crate) const ISOLATION_UPPER_OFFSET: Term =
    number("MS:1000829", "isolation window upper offset");
pub(crate) const SELECTED_ION_MZ: Term = number("MS:1000744", "selected ion m/z");
pub(crate) const CID: Term = flag("MS:1000133", "collision-induced dissociation");
pub(crate) const COLLISION_ENERGY: Term = number("MS:1000045", "collision energy");

pub(crate) const TIC_CHROMATOGRAM: Term = flag("MS:1000235", "total ion current chromatogram");
pub(crate) const SIC_CHROMATOGRAM: Term = flag("MS:1000627", "selected ion current chromatogram");
pub(crate) const ABSORPTION_CHROMATOGRAM: Term = flag("MS:1000812", "absorption chromatogram");
pub(crate) const DETECTION_WAVELENGTH: Term = number("MS:1004058", "detection wavelength");

pub(crate) const MZ_ARRAY: Term = flag("MS:1000514", "m/z array");
pub(crate) const INTENSITY_ARRAY: Term = flag("MS:1000515", "intensity array");
pub(crate) const TIME_ARRAY: Term = flag("MS:1000595", "time array");
pub(crate) const WAVELENGTH_ARRAY: Term = flag("MS:1000617", "wavelength array");
pub(crate) const FLOAT_64: Term = flag("MS:1000523", "64-bit float");
pub(crate) const NO_COMPRESSION: Term = flag("MS:1000576", "no compression");
pub(crate) const ZLIB_COMPRESSION: Term = flag("MS:1000574", "zlib compression");

pub(crate) const SCAN_NUMBER_NATIVE_ID: Term =
    flag("MS:1000776", "scan number only nativeID format");
pub(crate) const THERMO_RAW_FORMAT: Term = flag("MS:1000563", "Thermo RAW format");
pub(crate) const WATERS_RAW_FORMAT: Term = flag("MS:1000526", "Waters raw format");
pub(crate) const MASSHUNTER_FORMAT: Term = flag("MS:1001509", "Agilent MassHunter format");
pub(crate) const CUSTOM_SOFTWARE: Term = flag("MS:1000799", "custom unreleased software tool");
pub(crate) const CONVERSION_TO_MZML: Term = flag("MS:1000544", "Conversion to mzML");

pub(crate) const INSTRUMENT_MODEL: Term = flag("MS:1000031", "instrument model");
pub(crate) const THERMO_MODEL: Term =
    flag("MS:1000483", "Thermo Fisher Scientific instrument model");
pub(crate) const WATERS_MODEL: Term = flag("MS:1000126", "Waters instrument model");
pub(crate) const AGILENT_MODEL: Term = flag("MS:1000490", "Agilent instrument model");
pub(crate) const SQ_DETECTOR_2: Term = flag("MS:1002274", "SQ Detector 2");
pub(crate) const ACQUITY_QDA: Term = flag("MS:1003505", "ACQUITY QDa");
pub(crate) const AGILENT_6530: Term = flag("MS:1003533", "6530 Q-TOF LC/MS");
pub(crate) const AGILENT_6530A: Term = flag("MS:1002786", "6530A Q-TOF LC/MS");
pub(crate) const AGILENT_6530B: Term = flag("MS:1002787", "6530B Q-TOF LC/MS");

pub(crate) const MINUTE: Term = flag("UO:0000031", "minute");
pub(crate) const MZ: Term = flag("MS:1000040", "m/z");
pub(crate) const DETECTOR_COUNTS: Term = flag("MS:1000131", "number of detector counts");
pub(crate) const ABSORBANCE_UNIT: Term = flag("UO:0000269", "absorbance unit");
pub(crate) const NANOMETER: Term = flag("UO:0000018", "nanometer");
pub(crate) const ELECTRONVOLT: Term = flag("UO:0000266", "electronvolt");

/// Every term a `cvParam` may name.
pub(crate) const TERMS: &[Term] = &[
    MS1_SPECTRUM,
    MSN_SPECTRUM,
    EMR_SPECTRUM,
    LOWEST_OBSERVED_WAVELENGTH,
    HIGHEST_OBSERVED_WAVELENGTH,
    MS_LEVEL,
    POSITIVE_SCAN,
    NEGATIVE_SCAN,
    CENTROID_SPECTRUM,
    PROFILE_SPECTRUM,
    NO_COMBINATION,
    SCAN_START_TIME,
    ISOLATION_TARGET_MZ,
    ISOLATION_LOWER_OFFSET,
    ISOLATION_UPPER_OFFSET,
    SELECTED_ION_MZ,
    CID,
    COLLISION_ENERGY,
    TIC_CHROMATOGRAM,
    SIC_CHROMATOGRAM,
    ABSORPTION_CHROMATOGRAM,
    DETECTION_WAVELENGTH,
    MZ_ARRAY,
    INTENSITY_ARRAY,
    TIME_ARRAY,
    WAVELENGTH_ARRAY,
    FLOAT_64,
    NO_COMPRESSION,
    ZLIB_COMPRESSION,
    SCAN_NUMBER_NATIVE_ID,
    THERMO_RAW_FORMAT,
    WATERS_RAW_FORMAT,
    MASSHUNTER_FORMAT,
    CUSTOM_SOFTWARE,
    CONVERSION_TO_MZML,
    INSTRUMENT_MODEL,
    THERMO_MODEL,
    WATERS_MODEL,
    AGILENT_MODEL,
    SQ_DETECTOR_2,
    ACQUITY_QDA,
    AGILENT_6530,
    AGILENT_6530A,
    AGILENT_6530B,
];

/// Every term a `cvParam` may give as its unit.
pub(crate) const UNITS: &[Term] = &[
    MINUTE,
    MZ,
    DETECTOR_COUNTS,
    ABSORBANCE_UNIT,
    NANOMETER,
    ELECTRONVOLT,
];

pub(crate) fn term(accession: &str) -> Option<Term> {
    TERMS.iter().copied().find(|t| t.accession == accession)
}

pub(crate) fn unit(accession: &str) -> Option<Term> {
    UNITS.iter().copied().find(|t| t.accession == accession)
}
