use crate::export::jcamp_spectrum::Ordinate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpaBlock {
    pub key: u8,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XUnit {
    Wavenumber,
    DataPoints,
    Nanometers,
    Micrometers,
    RamanShift,
}

impl XUnit {
    const ALL: [Self; 5] = [
        Self::Wavenumber,
        Self::DataPoints,
        Self::Nanometers,
        Self::Micrometers,
        Self::RamanShift,
    ];

    #[must_use]
    pub(crate) fn from_code(code: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.code() == code)
    }

    #[must_use]
    pub(crate) const fn code(self) -> u32 {
        match self {
            Self::Wavenumber => 1,
            Self::DataPoints => 2,
            Self::Nanometers => 3,
            Self::Micrometers => 4,
            Self::RamanShift => 32,
        }
    }

    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Wavenumber | Self::RamanShift => "cm-1",
            Self::DataPoints => "data points",
            Self::Nanometers => "nm",
            Self::Micrometers => "um",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedSpa {
    pub title: String,
    pub ordinate: Option<Ordinate>,
    pub x_unit: XUnit,
    pub acquired_epoch_secs: u32,
    pub npts: usize,
    pub wmax: f64,
    pub wmin: f64,
    pub data: SpaBlock,
    pub peak_positions: Option<Vec<f32>>,
}
