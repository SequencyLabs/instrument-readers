use thiserror::Error;

#[derive(Debug, Error)]
pub enum InstrumentError {
    #[error("invalid OLE2 compound file: {0}")]
    InvalidOle(&'static str),

    #[error("missing OLE2 stream: {0}")]
    MissingStream(String),

    #[error("corrupt OLE2 chain at index {0}")]
    CorruptChain(u32),

    #[error("invalid Shimadzu .lcd data: {0}")]
    InvalidShimadzu(String),

    #[error("invalid Bruker NMR data: {0}")]
    InvalidBruker(String),

    #[error("invalid OpenLab data: {0}")]
    InvalidOpenLab(String),

    #[error("invalid ANDI netCDF data: {0}")]
    InvalidAndi(String),

    #[error("invalid Newstyle NU3000 data: {0}")]
    InvalidNewstyle(String),

    #[error("invalid ChemStation data: {0}")]
    InvalidChemStation(String),

    #[error("invalid Chromeleon signal data: {0}")]
    InvalidChromeleon(String),

    #[error("invalid Waters MassLynx data: {0}")]
    InvalidWaters(String),

    #[error("invalid OMNIC .spa data: {0}")]
    InvalidOmnic(String),

    #[error("invalid UV text data: {0}")]
    InvalidUvText(String),

    #[error("invalid Thermo Finnigan data: {0}")]
    InvalidThermo(String),

    #[error("invalid Agilent MassHunter data: {0}")]
    InvalidMassHunter(String),

    #[error("invalid MestReNova data: {0}")]
    InvalidMnova(String),

    #[error("invalid MestReNova data: corrupt zlib stream at byte {0}")]
    CorruptStream(usize),

    #[error("invalid ZIP container: {0}")]
    InvalidZip(&'static str),

    #[error("XML parse error: {0}")]
    Xml(String),

    #[error("unsupported instrument format: {0}")]
    UnsupportedFormat(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, InstrumentError>;
